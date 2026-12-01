use super::{CONNECT_RULE, MARKET_PAGE, SECTOR_PAGE};
use serde_json::Value;

fn asof(data: &Value) -> String {
    let stamp = data["as_of"].as_str().unwrap_or_default().replace('T', " ");
    let mut label = stamp.trim_end_matches("+08:00").to_owned();
    if data["cached"] == true {
        let retrieved = data["retrieved_at"].as_str().unwrap_or_default();
        label = format!("{label}（同日缓存，采集于 {retrieved}）");
    }
    label
}

fn ranked(rows: &[Value], field: &str, descending: bool, keep: impl Fn(f64) -> bool) -> String {
    let mut values: Vec<_> = rows
        .iter()
        .filter_map(|r| {
            let n = r[field].as_f64().filter(|n| n.is_finite() && keep(*n))?;
            Some((r["name"].as_str()?, n))
        })
        .collect();
    values.sort_by(|a, b| {
        let ord = a.1.total_cmp(&b.1);
        (if descending { ord.reverse() } else { ord }).then(a.0.cmp(b.0))
    });
    values
        .iter()
        .take(3)
        .map(|(name, amount)| format!("{name} {:.2}", amount.abs() / 1e8))
        .collect::<Vec<_>>()
        .join("、")
}

// Absolute sell amounts favour small industries. Compare the sell share among
// heavily traded industries as a second, explicitly defined measure.
fn active_net_buyers(rows: &[Value]) -> Option<String> {
    let mut traded: Vec<_> = rows
        .iter()
        .filter_map(|r| {
            let buy = r["gross_in_yuan"].as_f64()?;
            let sell = r["gross_out_yuan"].as_f64()?;
            (buy >= 0.0 && sell >= 0.0 && buy + sell > 0.0).then_some((
                r["name"].as_str()?,
                buy,
                sell,
            ))
        })
        .collect();
    if traded.is_empty() {
        return None;
    }
    traded.sort_by(|a, b| b.1.total_cmp(&a.1));
    let cutoff = traded[traded.len().div_ceil(4) - 1].1;
    traded.retain(|(_, buy, sell)| *buy >= cutoff && buy > sell);
    traded.sort_by(|a, b| {
        (a.2 / (a.1 + a.2))
            .total_cmp(&(b.2 / (b.1 + b.2)))
            .then(a.0.cmp(b.0))
    });
    let leaders: Vec<_> = traded
        .into_iter()
        .take(3)
        .map(|(name, buy, sell)| {
            format!(
                "{name}（流入 {:.2}、卖出 {:.2}、卖出占比 {:.1}%）",
                buy / 1e8,
                sell / 1e8,
                100.0 * sell / (buy + sell)
            )
        })
        .collect();
    Some(if leaders.is_empty() {
        "在有双边金额的行业中，流入额排名前四分之一的行业均无正净流入。".into()
    } else {
        format!(
            "在有双边金额的行业中，取流入额前四分之一且净额为正，按卖出占双边金额的比例从低到高：{}。",
            leaders.join("、")
        )
    })
}

pub(crate) fn render(facts: &Value) -> String {
    let q = &facts["request"];
    if let Some(reason) = q["limitation"].as_str() {
        return reason.to_owned();
    }
    let mut sections = vec![format!(
        "{} 资金流向（金额单位：亿元人民币）",
        q["date"].as_str().unwrap_or_default()
    )];
    if q["market"] == true {
        let m = &facts["market"];
        if m["unavailable"] == true {
            sections.push(format!(
                "沪深大盘｜本次未取得该日主力、大单净额。可查东方财富大盘资金流：{MARKET_PAGE}"
            ));
        } else {
            let mut lines = Vec::new();
            for (key, label) in [
                ("main_net_yuan", "主力"),
                ("large_net_yuan", "大单"),
                ("extra_large_net_yuan", "超大单"),
            ] {
                lines.push(match m[key].as_f64() {
                    Some(n) if n != 0.0 => format!(
                        "{label}净{} {:.2}",
                        if n > 0.0 { "流入" } else { "流出" },
                        n.abs() / 1e8
                    ),
                    Some(_) => format!("{label}净额 0"),
                    None => format!("{label}净额未取得"),
                });
            }
            sections.push(format!(
                "沪深大盘｜{}。主力按订单规模统计，包含大单和超大单。\n{} {}  {}",
                lines.join("，"),
                m["source"].as_str().unwrap_or("东方财富"),
                asof(m),
                MARKET_PAGE
            ));
        }
    }
    if q["sectors"] == true {
        let s = &facts["sectors"];
        if let Some(rows) = s["rows"].as_array().filter(|r| !r.is_empty()) {
            let mut lines = vec![format!(
                "行业｜{}。金额按新浪的成交方向分类，流入含主动买盘和中性盘，流出为主动卖盘。",
                s["coverage"].as_str().unwrap_or("本次取得的行业样本")
            )];
            if q["northbound"] == true && q["industry_question"].is_string() {
                lines.push(
                    "本表覆盖行业所有参与者。北向投资者的分行业净买入额无法从中识别。".into(),
                );
            }
            let named: Vec<_> = rows
                .iter()
                .filter(|r| {
                    r["name"].as_str().is_some_and(|name| {
                        q["industry_question"]
                            .as_str()
                            .is_some_and(|text| text.contains(name.trim_end_matches("行业")))
                    })
                })
                .collect();
            if !named.is_empty() {
                for r in named {
                    if let (Some(buy), Some(sell), Some(net)) = (
                        r["gross_in_yuan"].as_f64(),
                        r["gross_out_yuan"].as_f64(),
                        r["net_yuan"].as_f64(),
                    ) {
                        lines.push(format!(
                            "{}：流入 {:.2}、主动卖出 {:.2}、净额 {:+.2}。",
                            r["name"].as_str().unwrap_or_default(),
                            buy / 1e8,
                            sell / 1e8,
                            net / 1e8
                        ));
                    }
                }
            } else {
                for (label, key, desc) in [
                    ("净流入居前", "net_yuan", true),
                    ("净流出居前", "net_yuan", false),
                ] {
                    let list = ranked(rows, key, desc, |v| if desc { v > 0.0 } else { v < 0.0 });
                    if !list.is_empty() {
                        lines.push(format!("{label}：{list}。"));
                    }
                }
                if q["gross_in"] == true || q["selling"] == true {
                    let high_selling = q["high_selling"] == true;
                    for (label, key, desc) in [
                        ("流入总额最高", "gross_in_yuan", true),
                        (
                            if high_selling {
                                "主动卖出总额最高"
                            } else {
                                "主动卖出总额最低"
                            },
                            "gross_out_yuan",
                            high_selling,
                        ),
                    ] {
                        if key == "gross_out_yuan" && q["selling"] != true {
                            continue;
                        }
                        let list = ranked(rows, key, desc, |v| v >= 0.0);
                        if list.is_empty() {
                            lines.push(format!("{label}：缺少单边成交金额，无法排名。"));
                        } else {
                            lines.push(format!("{label}：{list}。"));
                        }
                    }
                    if q["selling"] == true && !high_selling {
                        if let Some(comparison) = active_net_buyers(rows) {
                            lines.push(comparison);
                        }
                        lines.push("卖出总额受行业规模和交易活跃度影响。".into());
                    }
                }
            }
            if q["industry_orders"] == true {
                lines.push("这份行业表没有按订单规模分拆；行业主力或大单排名需另查东方财富行业资金流：https://data.eastmoney.com/bkzj/hy.html".into());
            }
            lines.push(format!("新浪财经 {}  {SECTOR_PAGE}", asof(s)));
            sections.push(lines.join("\n"));
        } else {
            sections.push(format!("行业｜本次未取得该日的行业资金明细，无法确认流入或卖出排名。可查新浪财经行业资金流：{SECTOR_PAGE}"));
        }
    }
    if q["northbound"] == true {
        let note = if facts["northbound"]["daily_net_disclosed"] == false {
            "交易所收市后披露沪股通、深股通成交总额等数据。公开日度口径缺少全市场买入和卖出分项，无法计算当日北向净流入。成交总额可用于衡量活跃度。"
        } else {
            "当前工具未接入该日期的北向净买入历史明细。"
        };
        sections.push(format!("北向资金｜{note}\n交易所披露说明 {CONNECT_RULE}"));
    }
    if !facts["activity"].is_null() {
        let a = &facts["activity"];
        let note = if let Some(row) = a["rows"].as_array().and_then(|rows| rows.first()) {
            format!(
                "本地行情中有 {} 只股票可与 {} 比较，上涨 {} 只、下跌 {} 只、持平 {} 只。该样本只能说明涨跌分布，无法据此判断资金净额或买方身份。",
                row["symbol_count"],
                a["comparison_date"].as_str().unwrap_or_default(),
                row["advancers"],
                row["decliners"],
                row["unchanged"]
            )
        } else {
            "本地缺少该日可核对的连续行情样本，无法从涨跌分布补充判断。".into()
        };
        sections.push(format!("量价旁证｜{note}"));
    }
    sections.join("\n\n")
}
