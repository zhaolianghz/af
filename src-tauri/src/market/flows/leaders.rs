use super::trade_lots::{self, Stock};
use super::{SECTOR_PAGE, date_from_text, direct, member_funds, members, mentions, sectors};
use chrono::{NaiveDate, Utc};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Industry {
    name: String,
    node: String,
    net_yuan: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct IndustryContext {
    date: NaiveDate,
    industries: Vec<Industry>,
    focus: Option<String>,
    #[serde(default)]
    shown: Vec<Stock>,
    #[serde(default)]
    shown_date: Option<NaiveDate>,
}

impl IndustryContext {
    pub(crate) fn restore_shown(&mut self, content: &str) {
        if self.focus.is_some() && self.shown.is_empty() {
            self.shown = Stock::in_answer(content);
        }
    }
    pub fn from_flow(data: &Value) -> Option<Self> {
        let sectors = &data["sectors"];
        let date: NaiveDate = sectors["date"].as_str()?.parse().ok()?;
        let industries: Vec<Industry> = sectors["rows"]
            .as_array()?
            .iter()
            .filter_map(|r| serde_json::from_value(r.clone()).ok())
            .collect();
        if industries.is_empty() {
            return None;
        }
        let mut context = Self {
            date,
            industries,
            focus: None,
            shown: Vec::new(),
            shown_date: None,
        };
        if let Some(q) = data["request"]["industry_question"].as_str() {
            let names = context.named(q);
            if let [industry] = names.as_slice() {
                context.focus = Some(industry.node.clone());
            }
        }
        Some(context)
    }
    fn named(&self, q: &str) -> Vec<&Industry> {
        self.industries
            .iter()
            .filter(|i| q.contains(i.name.trim_end_matches("行业")) || q.contains(&i.node))
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Metric {
    Price,
    Funds,
    Main,
    Turnover,
    Lots,
    Both,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct LeaderRequest {
    pub date: NaiveDate,
    pub query: String,
    metric: Metric,
    limitation: Option<String>,
}

pub(crate) fn label_question(q: &str) -> bool {
    (mentions(q, &["同花顺", "标签"])
        || mentions(q, &["什么是", "什么叫", "是什么意思", "如何定义"]))
        && mentions(q, &["龙头", "领涨"])
        && mentions(
            q,
            &["为什么", "怎么", "算法", "什么", "含义", "定义", "依据"],
        )
}
pub(crate) const LABEL_EXPLANATION: &str = "板块领涨可以用同一交易日的成分股涨幅排名核验。资金领涨要比较个股同口径净流入。行情软件也可能显示人气或编辑标签，这次没有取得同花顺该标签的规则，不能据此推断它的算法。查询具体行业时可以分别给出涨幅和资金排名。";

impl LeaderRequest {
    pub fn detect(
        q: &str,
        context: Option<&IndustryContext>,
        prior_flow: Option<&super::FlowRequest>,
        today: NaiveDate,
    ) -> Option<Self> {
        let subject = q
            .replace("帮我", "")
            .replace("给我", "")
            .replace("我想知道", "")
            .replace("我想看", "")
            .replace("告诉我", "");
        if mentions(
            q,
            &[
                "买了多少手",
                "买入多少手",
                "买入了多少手",
                "买了几手",
                "买入几手",
                "买入手数",
                "外盘多少",
                "多少手买入",
                "主动买入几手",
            ],
        ) && !subject.contains('我')
            && !mentions(
                q,
                &[
                    "账户",
                    "我的",
                    "我买",
                    "我今天买",
                    "我昨天买",
                    "我自己",
                    "持仓",
                    "能买",
                    "可买",
                    "该买",
                    "应该买",
                    "建议买",
                    "最多可以买",
                ],
            )
        {
            let date = date_from_text(q, today);
            let limitation = if date.is_err() {
                Some("日期无效，请使用 YYYY-MM-DD。".into())
            } else if mentions(q, &["主力", "机构", "北向", "散户", "大单"]) {
                Some(
                    "主动买入手数按个股外盘统计。当前数据缺少买方身份或分单规模对应的买入手数。"
                        .into(),
                )
            } else {
                None
            };
            return Some(Self {
                date: date
                    .ok()
                    .flatten()
                    .or_else(|| context.map(|c| c.shown_date.unwrap_or(c.date)))
                    .unwrap_or(today),
                query: q.into(),
                metric: Metric::Lots,
                limitation,
            });
        }
        let follow_metric = context.is_some_and(|c| c.focus.is_some())
            && mentions(
                q,
                &[
                    "资金呢",
                    "主力呢",
                    "成交额呢",
                    "涨幅呢",
                    "按资金",
                    "按涨幅",
                    "按净流入",
                    "按成交额",
                ],
            );
        let ranking = follow_metric
            || mentions(
                q,
                &[
                    "龙头",
                    "领涨",
                    "涨幅第一",
                    "涨幅最高",
                    "涨幅最大",
                    "涨得最好",
                    "涨得最多",
                    "涨得最强",
                    "谁最强",
                    "资金最强",
                    "吸金最多",
                    "净流入最多",
                    "净流入最高",
                    "成交额最大",
                    "成交额最高",
                ],
            );
        if !ranking
            || label_question(q)
            || mentions(
                q,
                &[
                    "回测",
                    "/screen",
                    "涨停股里",
                    "候选里",
                    "候选中",
                    "怎么办",
                    "南向",
                    "美股",
                    "港股",
                    "北交所全市场",
                ],
            )
        {
            return None;
        }
        // Stock recommendations within a previously screened pool keep their existing route.
        if mentions(
            q,
            &[
                "这些股票",
                "这些股",
                "上面几只",
                "从中挑",
                "这些候选",
                "涨停股中",
                "涨停股的",
            ],
        ) {
            return None;
        }
        let has_sector = mentions(q, &["行业", "板块"]);
        let stock = mentions(
            q,
            &[
                "龙头",
                "领涨股",
                "成分",
                "哪只",
                "个股",
                "股票",
                "谁领涨",
                "谁最强",
            ],
        );
        if has_sector
            && mentions(q, &["哪些板块", "哪个板块", "哪些行业", "哪个行业"])
            && !mentions(q, &["个股", "股票", "成分股", "龙头股"])
        {
            return None;
        }
        if !stock && !has_sector && context.is_none() && prior_flow.is_none() {
            return None;
        }
        let stock_metric = q
            .replace("净流入第一的板块", "")
            .replace("净流入最多的板块", "")
            .replace("净流入第一的行业", "")
            .replace("净流入最多的行业", "");
        let funds = mentions(&stock_metric, &["资金", "净流入", "吸金"]);
        let metric = if mentions(q, &["主力", "大单"]) {
            Metric::Main
        } else if funds && mentions(q, &["涨幅", "领涨股和", "领涨和", "涨幅和"]) {
            Metric::Both
        } else if funds {
            Metric::Funds
        } else if q.contains("成交额") {
            Metric::Turnover
        } else {
            Metric::Price
        };
        let mut limitation = None;
        if mentions(
            q,
            &[
                "业绩",
                "营收",
                "盈利龙头",
                "市值龙头",
                "情绪龙头",
                "人气龙头",
                "连板龙头",
                "北向",
                "大单",
                "连续",
                "本周",
                "上周",
                "本月",
                "近五日",
                "近三日",
                "近5日",
                "近3日",
                "近一周",
                "昨日和今日",
                "昨天和今天",
            ],
        ) || q.matches('-').count() > 2
        {
            limitation=Some("这项排名需要另行核对相应指标或区间。当前能核验单日涨幅、成交额、资金净流入及新浪口径的主力净流入。".into());
        }
        let date = match date_from_text(q, today) {
            Ok(d) => d
                .or_else(|| context.map(|c| c.date))
                .or_else(|| prior_flow.map(|p| p.date))
                .unwrap_or(today),
            Err(_) => {
                limitation = Some("日期无效，请使用 YYYY-MM-DD。".into());
                today
            }
        };
        Some(Self {
            date,
            query: q.into(),
            metric,
            limitation,
        })
    }
}

fn choose<'a>(ctx: &'a IndustryContext, q: &str) -> Result<&'a Industry, String> {
    let named = ctx.named(q);
    if let [one] = named.as_slice() {
        return Ok(one);
    }
    if named.len() > 1 {
        return Err(format!(
            "本次点名了多个行业。请指定要排名的一个：{}。",
            named
                .iter()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>()
                .join("、")
        ));
    }
    if mentions(
        q,
        &[
            "净流入第一",
            "净流入最多的行业",
            "净流入最多的板块",
            "净流入居首",
            "净流入排名第一",
        ],
    ) {
        return ctx
            .industries
            .iter()
            .filter(|i| i.net_yuan.is_some_and(|n| n > 0.0))
            .max_by(|a, b| {
                a.net_yuan
                    .partial_cmp(&b.net_yuan)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .ok_or_else(|| "该日没有已核验的正净流入行业。".into());
    }
    if refers_to_focus(q)
        && let Some(node) = &ctx.focus
        && let Some(i) = ctx.industries.iter().find(|i| &i.node == node)
    {
        return Ok(i);
    }
    let examples = ctx
        .industries
        .iter()
        .take(3)
        .map(|i| i.name.as_str())
        .collect::<Vec<_>>()
        .join("、");
    Err(format!(
        "当前无法唯一匹配新浪行业，请指定行业名称，例如{examples}。"
    ))
}

pub(crate) fn refers_to_focus(q: &str) -> bool {
    let mut residue = q.replace([' ', '？', '?', '，', '、', '。'], "");
    for word in [
        "推荐一下",
        "推荐",
        "这个板块",
        "这个行业",
        "该板块",
        "该行业",
        "其中",
        "它们",
        "它",
        "那",
        "具体",
        "哪些",
        "哪个",
        "哪只",
        "股票",
        "成分股",
        "今天",
        "今日",
        "呢",
        "的",
        "资金",
        "主力",
        "净流入最多",
        "领涨股",
        "领涨",
        "龙头股",
        "龙头",
        "有哪些",
        "是谁",
        "成交额",
        "涨幅",
        "谁",
        "看看",
        "请问",
        "按",
        "净流入",
        "排一下",
        "排名",
        "排序",
        "排",
        "呢",
        "一只",
        "一个",
        "帮我",
        "最强",
        "的股",
    ] {
        residue = residue.replace(word, "");
    }
    residue.is_empty()
}

pub(crate) fn run(
    db: &Connection,
    dir: &Path,
    req: &LeaderRequest,
    previous: Option<&IndustryContext>,
) -> (Value, String) {
    let mut data = json!({"date":req.date,"metric":req.metric});
    let fail = |data: Value, reason: String| (data, format!("{} 行业个股排名：{reason}", req.date));
    if let Some(note) = &req.limitation {
        return fail(data, note.clone());
    }
    let today = Utc::now()
        .with_timezone(&crate::model::shanghai())
        .date_naive();
    if req.metric == Metric::Lots {
        let mut stocks = Stock::in_answer(&req.query);
        if stocks.is_empty() {
            // A named stock narrows a follow-up; explicit codes also work without history.
            let mut stmt = db
                .prepare(
                    "SELECT symbol,name FROM instruments
                 WHERE length(name)>=2 AND (instr(?1,name)>0 OR instr(?1,substr(symbol,1,6))>0)
                 ORDER BY symbol",
                )
                .ok();
            if let Some(stmt) = stmt.as_mut()
                && let Ok(rows) = stmt.query_map([&req.query], |r| {
                    Ok(json!({"symbol":r.get::<_,String>(0)?,"name":r.get::<_,String>(1)?}))
                })
            {
                stocks = rows
                    .filter_map(Result::ok)
                    .filter_map(|r| Stock::from_row(&r))
                    .filter(|s| s.is_named_in(&req.query))
                    .collect();
            }
            if stocks.is_empty()
                && let Some(ctx) = previous
            {
                stocks = ctx
                    .shown
                    .iter()
                    .filter(|s| s.is_named_in(&req.query))
                    .cloned()
                    .collect();
                if stocks.is_empty() && refers_to_shown_stocks(&req.query) {
                    stocks = ctx.shown.clone();
                }
            }
        }
        if stocks.is_empty() {
            return fail(
                data,
                "请指定股票名称或代码，或在个股排名下追问“这几只各买了多少手”。".into(),
            );
        }
        let lots = trade_lots::collect(db, dir, req.date, &stocks, &Value::Null);
        let mut lines = vec![format!(
            "{} 个股主动成交手数（外盘为主动买入，1 手 = 100 股）",
            req.date
        )];
        for s in &stocks {
            lines.push(format!(
                "{}（{}） {}",
                s.name,
                s.symbol,
                trade_lots::describe(&lots, &s.symbol)
            ));
        }
        if let Some(ctx) = previous {
            let mut ctx = ctx.clone();
            ctx.shown = stocks.clone();
            ctx.shown_date = Some(req.date);
            data["context"] = json!(ctx);
        }
        data["stocks"] = json!(stocks);
        data["trade_lots"] = lots;
        return (data, lines.join("\n"));
    }
    let mut ctx = match previous.filter(|p| p.date == req.date).cloned() {
        Some(ctx) => ctx,
        None => {
            let fresh = if req.date == today {
                sectors::fetch(req.date)
            } else {
                Err(anyhow::anyhow!("需要所问交易日的行业快照"))
            };
            let snapshot = direct(db, "sina_industry", req.date, fresh, SECTOR_PAGE);
            let Some(ctx) = IndustryContext::from_flow(&json!({"sectors":snapshot})) else {
                return fail(data, "缺少这个日期可核验的行业清单。".into());
            };
            ctx
        }
    };
    let sector = match choose(&ctx, &req.query) {
        Ok(i) => i.clone(),
        Err(e) => return fail(data, e),
    };
    ctx.focus = Some(sector.node.clone());
    data["context"] = json!(ctx);
    data["industry"] = json!(sector.name);
    let scope_url = format!(
        "https://vip.stock.finance.sina.com.cn/mkt/#{node}",
        node = sector.node
    );
    let only_funds = matches!(req.metric, Metric::Main | Metric::Funds);
    let pull = if req.date == today && only_funds {
        members::fetch_roster(&sector.node, req.date)
    } else if req.date == today {
        members::fetch(&sector.node, req.date, dir)
    } else {
        Err(anyhow::anyhow!("没有该交易日的历史成分股与行情快照"))
    };
    let series = if only_funds {
        "industry_roster"
    } else {
        "industry_members"
    };
    let mut member_data = direct(
        db,
        &format!("{series}/{}", sector.node),
        req.date,
        pull,
        &scope_url,
    );
    if only_funds
        && member_data["unavailable"] == true
        && let Some(quoted) =
            super::cached(db, &format!("industry_members/{}", sector.node), req.date)
    {
        member_data = quoted;
    }
    let symbols: Vec<String> = member_data["membership_symbols"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect();
    data["members"] = member_data;
    if symbols.is_empty() {
        return fail(
            data,
            format!(
                "{}未取得同日成分股，无法核验行业内排名。来源：{scope_url}",
                sector.name
            ),
        );
    }
    if matches!(req.metric, Metric::Funds | Metric::Main | Metric::Both) {
        let fresh = if req.date == today {
            member_funds::fetch(&sector.node, req.date, &symbols)
        } else {
            Err(anyhow::anyhow!("该日未留存逐股资金数据"))
        };
        data["funds"] = direct(
            db,
            &format!("industry_funds/{}", sector.node),
            req.date,
            fresh,
            SECTOR_PAGE,
        );
    }
    let shown = displayed_stocks(&data, req.metric);
    data["trade_lots"] = trade_lots::collect(db, dir, req.date, &shown, &data["members"]["rows"]);
    ctx.shown = shown;
    ctx.shown_date = Some(req.date);
    data["context"] = json!(ctx);
    let answer = render(&data, req.metric);
    (data, answer)
}

fn refers_to_shown_stocks(q: &str) -> bool {
    mentions(
        q,
        &[
            "这些",
            "这几只",
            "这三只",
            "它们",
            "上述",
            "上面",
            "刚才",
            "分别",
            "各自",
            "基于股票",
        ],
    ) || matches!(
        q.trim_matches([' ', '？', '?', '。']),
        "买了多少手" | "买入多少手" | "主动买入多少手" | "买了几手" | "买入手数" | "外盘多少"
    )
}

fn fund_rows<'a>(data: &'a Value, field: &str) -> Vec<(&'a Value, f64)> {
    let m = &data["members"];
    let f = &data["funds"];
    let symbols = m["membership_symbols"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    let mut rows = ranked(&f["rows"], field);
    rows.retain(|(r, _)| r["symbol"].as_str().is_some_and(|s| symbols.contains(s)));
    rows
}

fn displayed_stocks(data: &Value, metric: Metric) -> Vec<Stock> {
    let mut stocks = Vec::new();
    let mut add = |row: &Value| {
        if let Some(s) = Stock::from_row(row)
            && !stocks.iter().any(|old: &Stock| old.symbol == s.symbol)
        {
            stocks.push(s);
        }
    };
    if matches!(metric, Metric::Price | Metric::Turnover | Metric::Both) {
        let field = if metric == Metric::Turnover {
            "amount_yuan"
        } else {
            "change_pct"
        };
        for (r, _) in ranked(&data["members"]["rows"], field).iter().take(3) {
            add(r);
        }
    }
    if matches!(metric, Metric::Funds | Metric::Main | Metric::Both) {
        let field = if metric == Metric::Main {
            "main_net_yuan"
        } else {
            "net_yuan"
        };
        for (r, _) in fund_rows(data, field)
            .iter()
            .take_while(|(_, n)| *n > 0.0)
            .take(3)
        {
            add(r);
        }
    }
    stocks
}

fn render(data: &Value, metric: Metric) -> String {
    let m = &data["members"];
    let day = data["date"].as_str().unwrap_or_default();
    let industry = data["industry"].as_str().unwrap_or_default();
    let mut lines = vec![format!("{day} {industry} · 行业内个股排名")];
    lines.push(format!(
        "新浪成分股列表有 {} 只，数量接口{}。",
        m["listed"],
        m["expected"]
            .as_u64()
            .map(|x| format!("公布 {x} 只"))
            .unwrap_or_else(|| "未返回总数".into())
    ));
    if m["membership_complete"] != true {
        lines.push("成分覆盖尚未完全核对，下列名次限于已核验样本。".into());
    }
    if matches!(metric, Metric::Price | Metric::Turnover | Metric::Both) {
        let turnover = metric == Metric::Turnover;
        let field = if turnover {
            "amount_yuan"
        } else {
            "change_pct"
        };
        let label = if turnover {
            "成交额"
        } else {
            "当日涨幅"
        };
        let rows = ranked(&m["rows"], field);
        lines.push(format!("按{label}排序，有效行情 {} 只。", rows.len()));
        for (r, n) in rows.iter().take(3) {
            let amount = r["amount_yuan"]
                .as_f64()
                .map(|a| format!("，成交额 {:.2} 亿元", a / 1e8))
                .unwrap_or_default();
            let detail = if turnover {
                format!("成交额 {:.2} 亿元", n / 1e8)
            } else {
                format!("{:+.2}%{amount}", n)
            };
            lines.push(format!(
                "{}（{}） {detail} · {}，{}",
                r["name"].as_str().unwrap_or_default(),
                r["symbol"].as_str().unwrap_or_default(),
                r["source"].as_str().unwrap_or("行情源"),
                trade_lots::describe(
                    &data["trade_lots"],
                    r["symbol"].as_str().unwrap_or_default()
                )
            ));
        }
        if let Some(sources) = m["quote_sources"].as_array() {
            let coverage = sources
                .iter()
                .filter_map(|r| {
                    Some(format!(
                        "{} 核验 {} / {} 只",
                        r["source"].as_str()?,
                        r["matched"].as_u64()?,
                        r["requested"].as_u64()?
                    ))
                })
                .collect::<Vec<_>>();
            if !coverage.is_empty() {
                lines.push(format!("行情来源覆盖：{}。", coverage.join("，")));
            }
        }
        if rows.is_empty() {
            lines.push("已取得成分名单，当前行情源未返回可核验的同日排名数据。".into());
        }
    }
    if matches!(metric, Metric::Funds | Metric::Main | Metric::Both) {
        let f = &data["funds"];
        let main = metric == Metric::Main;
        let field = if main { "main_net_yuan" } else { "net_yuan" };
        let label = if main {
            "主力净流入"
        } else {
            "资金净流入"
        };
        let rows = fund_rows(data, field);
        lines.push(format!(
            "按新浪{label}排序，{} 只股票有同日净额。",
            rows.len()
        ));
        if rows.is_empty() {
            lines.push("缺少可核验的逐股净额，无法确定资金领涨股。".into());
        } else if rows[0].1 <= 0.0 {
            lines.push("已覆盖股票均无正净流入。".into());
        }
        for (r, n) in rows.iter().take_while(|(_, n)| *n > 0.0).take(3) {
            lines.push(format!(
                "{}（{}） {label} {:.2} 亿元，{}",
                r["name"].as_str().unwrap_or_default(),
                r["symbol"].as_str().unwrap_or_default(),
                n / 1e8,
                trade_lots::describe(
                    &data["trade_lots"],
                    r["symbol"].as_str().unwrap_or_default()
                )
            ));
        }
        if let Some(def) = f[if main { "main_metric" } else { "metric" }].as_str() {
            lines.push(def.into());
        }
        if let Some(url) = f["url"].as_str() {
            lines.push(format!("资金来源 {url}"));
        }
    }
    if !data["context"]["shown"]
        .as_array()
        .is_none_or(Vec::is_empty)
    {
        lines.push("主动买入按当日累计外盘统计，主动卖出按内盘统计。1 手 = 100 股。".into());
    }
    if m["cached"] == true || data["funds"]["cached"] == true {
        lines.push("部分数据来自该交易日留存的快照。".into());
    }
    if let Some(url) = m["url"].as_str() {
        lines.push(format!("成分来源 {url}"));
    }
    lines.join("\n")
}

fn ranked<'a>(rows: &'a Value, field: &str) -> Vec<(&'a Value, f64)> {
    let mut result = rows
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r, r[field].as_f64().filter(|n| n.is_finite())?)))
        .collect::<Vec<_>>();
    result.sort_by(|(a, x), (b, y)| {
        y.total_cmp(x)
            .then_with(|| a["symbol"].as_str().cmp(&b["symbol"].as_str()))
    });
    result
}
