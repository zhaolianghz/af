//! Join Sina's current industry directory to independently dated, traded stock quotes.
use crate::{
    model::{Config, Kind, shanghai},
    source::Source,
    store::Store,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use encoding_rs::GBK;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    path::Path,
    time::Duration,
};

const DIRECTORY: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center.";
const SINA_QUOTES: &str = "https://hq.sinajs.cn/list=";
const PAGE_SIZE: usize = 80;

fn list_url(node: &str, page: usize) -> String {
    format!("{DIRECTORY}getHQNodeData?node={node}&page={page}&num={PAGE_SIZE}&sort=symbol&asc=1")
}

fn count_url(node: &str) -> String {
    format!("{DIRECTORY}getHQNodeStockCount?node={node}")
}

fn canonical(id: &str) -> Option<String> {
    let (exchange, code) = id.split_at_checked(2)?;
    if !matches!(exchange, "sh" | "sz" | "bj")
        || code.len() != 6
        || !code.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    Some(format!("{code}.{}", exchange.to_ascii_uppercase()))
}

struct Roster {
    names: BTreeMap<String, String>,
    other_classes: BTreeSet<String>,
    expected: Option<usize>,
    complete: bool,
    warnings: Vec<String>,
}

fn roster(node: &str, mut get: impl FnMut(&str) -> Result<Value>) -> Result<Roster> {
    ensure!(
        node.strip_prefix("new_").is_some_and(|s| !s.is_empty()
            && s.len() <= 32
            && s.bytes().all(|b| b.is_ascii_alphanumeric())),
        "新浪行业代码无效"
    );
    let mut warnings = Vec::new();
    let expected = match get(&count_url(node)).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str()?.parse().ok())
            .and_then(|n| usize::try_from(n).ok())
            .context("总数无效")
    }) {
        Ok(count) => Some(count),
        Err(e) => {
            warnings.push(format!("新浪成分股总数读取失败（{e}）"));
            None
        }
    };
    let mut names = BTreeMap::new();
    let mut other_classes = BTreeSet::new();
    let mut exhausted = false;
    for page in 1..=100 {
        let raw = match get(&list_url(node, page)) {
            Ok(v) => v,
            Err(e) => {
                warnings.push(format!("新浪成分股第 {page} 页读取失败（{e}）"));
                break;
            }
        };
        let Some(items) = raw.as_array() else {
            warnings.push(format!("新浪成分股第 {page} 页没有列表"));
            break;
        };
        if items.is_empty() {
            exhausted = true;
            break;
        }
        let before = names.len() + other_classes.len();
        let mut overlap = false;
        let mut invalid = false;
        for item in items {
            let Some(symbol) = item["symbol"]
                .as_str()
                .and_then(canonical)
                .filter(|s| item["code"].as_str() == s.split_once('.').map(|p| p.0))
            else {
                invalid = true;
                continue;
            };
            // Other-industry nodes can also include B shares, quoted in USD/HKD.
            if symbol.starts_with("900") && symbol.ends_with(".SH")
                || symbol.starts_with("200") && symbol.ends_with(".SZ")
            {
                overlap |= !other_classes.insert(symbol);
                continue;
            }
            let name = item["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&symbol)
                .to_owned();
            overlap |= names.insert(symbol, name).is_some();
        }
        if invalid {
            warnings.push(format!("新浪成分股第 {page} 页包含无效证券代码"));
        }
        if overlap {
            warnings.push(format!("新浪成分股第 {page} 页有重复代码"));
        }
        if before == names.len() + other_classes.len() {
            break;
        }
        // A short page or a matching headline count need not be the last page.
    }
    ensure!(
        !names.is_empty() || !other_classes.is_empty(),
        "新浪未返回行业 {node} 的可核对成分股（{}）",
        warnings.join("；")
    );
    if !exhausted {
        warnings.push("未能确认新浪成分股末页".into());
    }
    let listed = names.len() + other_classes.len();
    if let Some(count) = expected
        && count != listed
    {
        warnings.push(format!(
            "新浪目录列出 {} 只，总数接口公布 {count} 只",
            listed
        ));
    }
    Ok(Roster {
        complete: warnings.is_empty() && expected == Some(listed),
        names,
        other_classes,
        expected,
        warnings,
    })
}

struct Quote {
    symbol: String,
    as_of: DateTime<chrono::FixedOffset>,
    change_pct: f64,
    amount_yuan: f64,
    active_buy_lots: Option<u64>,
    active_sell_lots: Option<u64>,
    url: Option<String>,
}

fn public_id(symbol: &str) -> String {
    let (code, exchange) = symbol.split_once('.').expect("validated directory symbol");
    format!("{}{code}", exchange.to_ascii_lowercase())
}

fn configured_batch(
    cfg: &Config,
    data_dir: &Path,
    symbols: &[String],
    date: NaiveDate,
) -> Result<Vec<Quote>> {
    let mut cfg = cfg.clone();
    cfg.symbols = symbols.to_vec();
    ensure!(
        cfg.kind.is_public() || cfg.kind.is_mcp(),
        "该行情连接未提供带日期、涨跌幅和成交额的批量快照"
    );
    let source = Source::new_at(&cfg, data_dir).context("行情连接无法打开")?;
    if cfg.kind.is_public() {
        return Ok(source
            .public_quote_batch(symbols, date)?
            .into_iter()
            .filter_map(|r| {
                let time = DateTime::from_timestamp_millis(r.quote_ms?)?.with_timezone(&shanghai());
                let id = public_id(&r.symbol);
                let url = match cfg.kind {
                    Kind::Tencent => format!("https://qt.gtimg.cn/q={id}"),
                    _ => format!("https://quote.eastmoney.com/{id}.html"),
                };
                Some(Quote {
                    symbol: r.symbol,
                    as_of: time,
                    change_pct: *r.values.get("price_change_ratio_pct")?,
                    amount_yuan: *r.values.get("turnover")?,
                    active_buy_lots: r.values.get("active_buy_lots").map(|v| *v as u64),
                    active_sell_lots: r.values.get("active_sell_lots").map(|v| *v as u64),
                    url: Some(url),
                })
            })
            .collect());
    }
    // A custom MCP error can contain a private URL, path or server-supplied content.
    let snapshots = source
        .mcp_snapshot()
        .context("行情 MCP 未返回可用的成分股快照")?;
    Ok(snapshots["snapshots"]
        .as_array()
        .context("行情 MCP 缺少快照列表")?
        .iter()
        .filter_map(|r| {
            let as_of = DateTime::parse_from_rfc3339(r["as_of"].as_str()?)
                .ok()?
                .with_timezone(&shanghai());
            Some(Quote {
                symbol: r["symbol"].as_str()?.to_owned(),
                as_of,
                change_pct: r["price_change_ratio_pct"].as_f64()?,
                amount_yuan: r["turnover"].as_f64()?,
                active_buy_lots: r["active_buy_lots"].as_u64(),
                active_sell_lots: r["active_sell_lots"].as_u64(),
                url: None,
            })
        })
        .collect())
}

fn sina_batch(agent: &ureq::Agent, symbols: &[String]) -> Result<Vec<Quote>> {
    let ids = symbols
        .iter()
        .map(|s| public_id(s))
        .collect::<Vec<_>>()
        .join(",");
    let mut bytes = Vec::new();
    agent
        .get(&format!("{SINA_QUOTES}{ids}"))
        .set("Referer", "https://finance.sina.com.cn/")
        .call()?
        .into_reader()
        .take(1_048_577)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 1_048_576, "新浪批量报价响应过大");
    let (body, _, malformed) = GBK.decode(&bytes);
    ensure!(
        !malformed && !body.trim().is_empty(),
        "新浪批量报价格式无效"
    );
    Ok(body
        .split(';')
        .filter_map(|line| {
            let (id, payload) = line.trim().strip_prefix("var hq_str_")?.split_once("=\"")?;
            let symbol = canonical(id)?;
            let f: Vec<_> = payload.strip_suffix('"')?.split(',').collect();
            let number = |i: usize| f.get(i)?.parse::<f64>().ok().filter(|n| n.is_finite());
            let previous = number(2).filter(|v| *v > 0.)?;
            let last = number(3).filter(|v| *v > 0.)?;
            let as_of = NaiveDateTime::parse_from_str(
                &format!("{} {}", f.get(30)?, f.get(31)?),
                "%Y-%m-%d %H:%M:%S",
            )
            .ok()?
            .and_local_timezone(shanghai())
            .single()?;
            Some(Quote {
                symbol,
                as_of,
                change_pct: (last / previous - 1.) * 100.,
                amount_yuan: number(9)?,
                active_buy_lots: None,
                active_sell_lots: None,
                url: Some(format!("{SINA_QUOTES}{id}")),
            })
        })
        .collect())
}

fn label(config: &Config) -> String {
    let kind = match config.kind {
        Kind::Eastmoney => "东方财富",
        Kind::Tencent => "腾讯行情",
        Kind::HithinkMcp => "同花顺 MCP",
        Kind::TdxMcp => "通达信 MCP",
        Kind::Mcp => "行情 MCP",
        Kind::Http => "HTTP 行情源",
        Kind::Cli => "CLI 行情源",
        Kind::Hithink => "同花顺 REST",
    };
    if config.mcp_profile.is_empty() {
        kind.to_owned()
    } else {
        format!("{kind}（{}）", config.mcp_profile)
    }
}

fn fill_quotes(
    roster: &Roster,
    rows: &mut BTreeMap<String, Value>,
    date: NaiveDate,
    source: &str,
    mut fetch: impl FnMut(&[String]) -> Result<Vec<Quote>>,
) -> Value {
    let missing: Vec<_> = roster
        .names
        .keys()
        .filter(|s| !rows.contains_key(*s))
        .cloned()
        .collect();
    let before = rows.len();
    let mut failures = Vec::new();
    for batch in missing.chunks(80) {
        match fetch(batch) {
            Ok(quotes) => {
                for quote in quotes {
                    if batch.binary_search(&quote.symbol).is_err()
                        || quote.as_of.date_naive() != date
                        || !quote.change_pct.is_finite()
                        || !quote.amount_yuan.is_finite()
                        || quote.amount_yuan <= 0.
                    {
                        continue;
                    }
                    rows.entry(quote.symbol.clone()).or_insert_with(|| json!({
                        "symbol":quote.symbol,"name":roster.names[&quote.symbol],"date":date,"as_of":quote.as_of.to_rfc3339(),
                        "active_buy_lots":quote.active_buy_lots,"active_sell_lots":quote.active_sell_lots,
                        "change_pct":quote.change_pct,"amount_yuan":quote.amount_yuan,"source":source,"url":quote.url
                    }));
                }
            }
            Err(e) => {
                let message = e.to_string();
                if !failures.contains(&message) {
                    failures.push(message);
                }
            }
        }
    }
    json!({"source":source,"requested":missing.len(),"matched":rows.len()-before,"errors":failures})
}

pub(super) fn fetch(node: &str, date: NaiveDate, data_dir: &Path) -> Result<Value> {
    snapshot(node, date, Some(data_dir))
}

pub(super) fn fetch_roster(node: &str, date: NaiveDate) -> Result<Value> {
    snapshot(node, date, None)
}

fn snapshot(node: &str, date: NaiveDate, quote_source_dir: Option<&Path>) -> Result<Value> {
    let now = || Utc::now().with_timezone(&shanghai());
    let observed = now();
    ensure!(
        observed.date_naive() == date,
        "新浪仅提供当前行业名录，缺少 {date} 的历史成分股快照"
    );
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(5))
        .build();
    let mut roster = roster(node, |url| {
        agent
            .get(url)
            .set("Referer", "https://finance.sina.com.cn/")
            .call()?
            .into_json()
            .context("新浪成分股目录 JSON 无法解析")
    })?;
    let mut rows = BTreeMap::new();
    let mut attempts = Vec::new();
    if let Some(data_dir) = quote_source_dir {
        let sources = match Store::open(data_dir).and_then(|s| s.configured_sources()) {
            Ok(configs) => configs,
            Err(_) => {
                roster.warnings.push("读取行情源设置失败".into());
                Vec::new()
            }
        };
        for cfg in sources {
            attempts.push(fill_quotes(&roster, &mut rows, date, &label(&cfg), |ids| {
                configured_batch(&cfg, data_dir, ids, date)
            }));
            if rows.len() == roster.names.len() {
                break;
            }
        }
        if rows.len() < roster.names.len() {
            attempts.push(fill_quotes(
                &roster,
                &mut rows,
                date,
                "新浪财经·个股行情",
                |ids| sina_batch(&agent, ids),
            ));
        }
    }
    if now().date_naive() != date {
        bail!("取数期间上海日期发生变化，当前行业名录无法归属于 {date}");
    }
    let members: Vec<_> = roster
        .names
        .iter()
        .map(|(symbol, name)| json!({"symbol":symbol,"name":name}))
        .collect();
    let listed = members.len();
    let matched = rows.len();
    let expected = roster.expected;
    let count = expected.map_or_else(|| "总数接口缺失".into(), |v| format!("总数接口公布 {v} 只"));
    let directory_listed = listed + roster.other_classes.len();
    let mut coverage =
        format!("新浪目录列出 {directory_listed} 只，{count}，其中 A 股 {listed} 只");
    if quote_source_dir.is_some() {
        coverage.push_str(&format!("，同日涨跌幅及正成交额可核验 {matched} 只"));
    }
    Ok(json!({
        "node":node,"date":date,"membership_observed_at":observed.to_rfc3339(),"source":"新浪财经·行业成分股",
        "url":list_url(node,1),"count_url":count_url(node),"expected":expected,"listed":listed,"matched":matched,
        "directory_listed":directory_listed,"excluded_b_shares":roster.other_classes.len(),
        "membership_complete":roster.complete,"quotes_requested":quote_source_dir.is_some(),
        "complete":roster.complete && (quote_source_dir.is_none() || matched==listed),
        "coverage":coverage,"warnings":roster.warnings,"quote_sources":attempts,
        "membership_symbols":roster.names.keys().collect::<Vec<_>>(),"members":members,"rows":rows.into_values().collect::<Vec<_>>()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_does_not_cut_off_pages_and_overlap_or_errors_never_certify_membership() {
        let item = |code: &str| json!({"symbol":format!("sh{code}"),"code":code,"name":"成分股"});
        let directory = |last: Option<Value>| {
            roster("new_ysjs", |url| {
                if url == count_url("new_ysjs") {
                    return Ok(json!("1"));
                }
                if url == list_url("new_ysjs", 1) {
                    return Ok(json!([item("600111")]));
                }
                if url == list_url("new_ysjs", 2) {
                    return last.clone().context("断线");
                }
                Ok(json!([]))
            })
            .unwrap()
        };
        let roster = directory(Some(json!([item("600219")])));
        assert_eq!(roster.expected, Some(1));
        assert_eq!(roster.names.len(), 2);
        assert!(!roster.complete);
        assert!(!directory(None).complete);
        assert!(!directory(Some(json!([item("600111")]))).complete);
        assert!(directory(Some(json!([]))).complete);
    }

    #[test]
    fn b_shares_contribute_to_directory_count_but_never_to_a_share_amounts() {
        let roster = roster("new_qtxy", |url| {
            Ok(if url == count_url("new_qtxy") {
                json!("2")
            } else if url == list_url("new_qtxy", 1) {
                json!([{"symbol":"sh600111","code":"600111"},{"symbol":"sh900901","code":"900901"}])
            } else {
                json!([])
            })
        })
        .unwrap();
        assert!(roster.complete);
        assert_eq!(roster.other_classes.len(), 1);
        assert_eq!(roster.names.keys().collect::<Vec<_>>(), ["600111.SH"]);
    }

    #[test]
    fn fallback_only_fills_missing_traded_quotes_with_matching_day_and_identity() {
        let roster = Roster {
            other_classes: BTreeSet::new(),
            names: ["600111.SH", "600139.SH", "600219.SH"]
                .map(|s| (s.to_owned(), s.to_owned()))
                .into_iter()
                .collect(),
            expected: Some(3),
            complete: true,
            warnings: Vec::new(),
        };
        let time = DateTime::parse_from_rfc3339("2026-12-01T15:00:00+08:00").unwrap();
        let q = |symbol: &str, as_of, amount_yuan| Quote {
            symbol: symbol.into(),
            as_of,
            amount_yuan,
            change_pct: 0.,
            active_buy_lots: None,
            active_sell_lots: None,
            url: None,
        };
        let mut rows = BTreeMap::new();
        let one = fill_quotes(&roster, &mut rows, time.date_naive(), "源甲", |_| {
            Ok(vec![
                q("600111.SH", time, 1000.),
                q("600139.SH", time, 0.),
                q("600219.SH", time - chrono::Duration::days(1), 300.),
                q("999999.SH", time, 50.),
            ])
        });
        assert_eq!(one["matched"], 1);
        let two = fill_quotes(&roster, &mut rows, time.date_naive(), "源乙", |missing| {
            assert_eq!(missing, ["600139.SH", "600219.SH"]);
            Ok(vec![q("600111.SH", time, 2.), q("600219.SH", time, 500.)])
        });
        assert_eq!(two["matched"], 1);
        assert_eq!(rows["600111.SH"]["amount_yuan"], 1000.);
        assert_eq!(rows["600111.SH"]["source"], "源甲");
        assert_eq!(rows["600219.SH"]["source"], "源乙");
        assert!(!rows.contains_key("600139.SH"));
    }

    #[test]
    fn past_dates_cannot_use_a_current_constituent_list() {
        let date = Utc::now()
            .with_timezone(&shanghai())
            .date_naive()
            .pred_opt()
            .unwrap();
        assert!(
            fetch("new_ysjs", date, Path::new("."))
                .unwrap_err()
                .to_string()
                .contains("历史成分股")
        );
    }

    #[test]
    #[ignore = "requires current Sina, Tencent and Eastmoney market data"]
    fn live_dated_members() {
        let date = Utc::now().with_timezone(&shanghai()).date_naive();
        let dir = tempfile::tempdir().unwrap();
        let ids = vec!["600111.SH".into(), "000060.SZ".into()];
        for kind in [Kind::Tencent, Kind::Eastmoney] {
            let cfg = Config {
                kind,
                ..Config::default()
            };
            let quotes = configured_batch(&cfg, dir.path(), &ids, date).unwrap();
            assert!(quotes.iter().any(|q| q.symbol == "600111.SH"
                && q.as_of.date_naive() == date
                && q.amount_yuan > 0.));
        }
        let result = fetch("new_ysjs", date, dir.path()).unwrap();
        let members_only = fetch_roster("new_ysjs", date).unwrap();
        assert_eq!(
            members_only["membership_symbols"],
            result["membership_symbols"]
        );
        assert_eq!(members_only["quotes_requested"], false);
        assert_eq!(members_only["quote_sources"], json!([]));
        println!(
            "{}。行情取数 {}。样本 {}",
            result["coverage"], result["quote_sources"], result["rows"][0]
        );
        assert!(result["matched"].as_u64().unwrap() > 0);
        assert_eq!(
            result["membership_symbols"].as_array().unwrap().len() as u64,
            result["listed"].as_u64().unwrap()
        );
        if result["expected"] != result["listed"] {
            assert_eq!(result["complete"], false);
        }
        // Exercise the persisted lookup order with an unavailable private connection,
        // a disabled Tencent connection and a working Eastmoney secondary.
        let store = Store::open(dir.path()).unwrap();
        let private = Config {
            kind: Kind::Http,
            address: "http://127.0.0.1/private-test-path".into(),
            symbols: ids.clone(),
            ..Config::default()
        };
        store.save_source(None, private, "", true, true).unwrap();
        store
            .save_source(None, Config::default(), "", false, false)
            .unwrap();
        store
            .save_source(
                None,
                Config {
                    kind: Kind::Eastmoney,
                    ..Config::default()
                },
                "",
                true,
                false,
            )
            .unwrap();
        let configured = fetch("new_ysjs", date, dir.path()).unwrap();
        println!("配置主源不可用时 {}", configured["quote_sources"]);
        let attempts = configured["quote_sources"].as_array().unwrap();
        assert_eq!(attempts[0]["source"], "HTTP 行情源");
        assert!(!attempts[0]["errors"].as_array().unwrap().is_empty());
        assert_eq!(attempts[1]["source"], "东方财富");
        assert!(attempts[1]["matched"].as_u64().unwrap() > 0);
        assert!(attempts.iter().all(|row| row["source"] != "腾讯行情"));
        assert!(!configured.to_string().contains("private-test-path"));
    }
}
