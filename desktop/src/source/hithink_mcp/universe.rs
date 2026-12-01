use super::{
    SNAPSHOT, Session, Source, advertised, check_arguments, check_symbol, market_items,
    optional_number, provider_payload, shanghai_time,
};
use crate::ai_pick::{Row, Universe};
use crate::model::Kind;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

const VALUATIONS: &str = "get_a_share_valuations_snapshot";
const TICKERS: &str = "get_meta_tickers_list";
const OFFICIAL_META: &str = "https://fuyao.aicubes.cn/mcp/meta";
const PRICE_PAGE: usize = 100;
const VALUATION_BATCH: usize = 100;
const TICKER_PAGE: usize = 1000;
// Six decimal digits on each of the three supported exchanges.
const MAX_SYMBOLS: usize = 3_000_000;
const QUOTE_FIELDS: &[&str] = &[
    "last_price",
    "price_change",
    "price_change_ratio_pct",
    "open_price",
    "high_price",
    "low_price",
    "prev_price",
    "volume",
    "turnover",
];
const VALUATION_FIELDS: &[&str] = &["pe_ttm", "pe_mrq", "pb_mrq", "ps_ttm", "pcf_ttm"];

fn invoke(session: &mut Session<'_>, catalog: &Value, tool: &str, args: Value) -> Result<Value> {
    check_arguments(catalog, tool, &args)?;
    provider_payload(tool, session.invoke(tool, &args)?)
}

fn symbol(raw: &Value) -> Result<&str> {
    let symbol = raw["thscode"].as_str().context("行情缺少完整的 A 股代码")?;
    let (code, exchange) = symbol.split_once('.').context("A 股代码缺少交易所")?;
    ensure!(
        code.len() == 6
            && code.bytes().all(|n| n.is_ascii_digit())
            && matches!(exchange, "SH" | "SZ" | "BJ"),
        "行情返回了无效的 A 股代码"
    );
    check_symbol(raw, symbol)?;
    Ok(symbol)
}

fn name(raw: &Value) -> Result<Option<String>> {
    let Some(value) = raw.get("name").filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let name = value.as_str().context("股票名称格式无效")?.trim();
    Ok((!name.is_empty()).then(|| name.to_owned()))
}

fn total(payload: &Value) -> Result<usize> {
    payload["total"]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .context("行情快照缺少有效的 total")
}

fn timestamp(payload: &Value) -> Result<Option<i64>> {
    let value = payload.get("timestamp").context("行情快照缺少 timestamp")?;
    if value.is_null() {
        return Ok(None);
    }
    let ms = value
        .as_i64()
        .filter(|ms| *ms > 0)
        .context("行情毫秒时间戳无效")?;
    shanghai_time(ms)?;
    Ok(Some(ms))
}

fn numbers(raw: &Value, fields: &[&str]) -> Result<BTreeMap<String, f64>> {
    let mut values = BTreeMap::new();
    for &field in fields {
        if let Some(n) = optional_number(raw, field)? {
            let trade_price = matches!(
                field,
                "last_price" | "open_price" | "high_price" | "low_price" | "prev_price"
            );
            if trade_price || matches!(field, "volume" | "turnover") {
                ensure!(n >= 0., "快照字段 {field} 不能为负数");
            }
            // Only a positive quote represents a traded A-share price.
            if trade_price && n == 0. {
                continue;
            }
            values.insert(field.to_owned(), n);
        }
    }
    Ok(values)
}

fn read_quotes(
    mut page: impl FnMut(usize) -> Result<Value>,
    progress: &dyn Fn(usize, usize) -> Result<()>,
) -> Result<Universe> {
    let mut rows = Vec::new();
    let mut previous = String::new();
    let mut directory_total = None;
    let mut offset = 0;
    let total = loop {
        let mut payload =
            page(offset).with_context(|| format!("全 A 股行情分页失败（offset={offset}）"))?;
        let count = total(&payload)?;
        ensure!(
            (1..=MAX_SYMBOLS).contains(&count),
            "全 A 股代码表总数无效或为空"
        );
        ensure!(
            *directory_total.get_or_insert(count) == count,
            "分页期间全 A 股代码表总数发生变化，请重新筛选"
        );
        let span = PRICE_PAGE.min(count - offset);
        let stamp = timestamp(&payload)?;
        let items = market_items(&mut payload)?;
        ensure!(items.len() <= span, "全 A 股快照返回数量超出分页范围");
        for item in items {
            let code = symbol(&item)?;
            ensure!(
                code > previous.as_str(),
                "全 A 股快照代码重复或分页顺序回退（{code}）"
            );
            previous.clear();
            previous.push_str(code);
            let mut values = numbers(&item, QUOTE_FIELDS)?;
            if stamp.is_none() {
                values.clear();
            }
            rows.push(Row {
                symbol: code.to_owned(),
                name: name(&item)?,
                quote_ms: stamp.filter(|_| !values.is_empty()),
                values,
                valuation_ms: None,
            });
        }
        // The provider slices its complete code table before loading quotes. A short
        // or empty item array consumes the whole directory window, including gaps.
        offset += span;
        progress(offset, count)?;
        if offset == count {
            break count;
        }
    };
    let start_ms = rows.iter().filter_map(|row| row.quote_ms).min();
    let end_ms = rows.iter().filter_map(|row| row.quote_ms).max();
    Ok(Universe {
        rows,
        total,
        start_ms,
        end_ms,
    })
}

fn join_valuations(rows: &mut [Row], mut payload: Value) -> Result<()> {
    let count = total(&payload)?;
    let stamp = timestamp(&payload)?;
    let items = market_items(&mut payload)?;
    ensure!(
        count == items.len() && count <= rows.len(),
        "估值快照 total 与本批返回条数不符"
    );
    let mut seen = BTreeSet::new();
    for item in items {
        let code = symbol(&item)?;
        let i = rows
            .binary_search_by(|row| row.symbol.as_str().cmp(code))
            .ok()
            .with_context(|| format!("估值快照返回了本批未请求的代码 {code}"))?;
        ensure!(seen.insert(i), "估值快照重复返回 {code}");
        let row = &mut rows[i];
        let values = numbers(&item, VALUATION_FIELDS)?;
        if row.name.is_none() {
            row.name = name(&item)?;
        }
        if stamp.is_some() && !values.is_empty() {
            row.values.extend(values);
            row.valuation_ms = stamp;
        }
    }
    Ok(())
}

type Directory = BTreeMap<String, Option<String>>;

fn read_directory(
    session: &mut Session<'_>,
    catalog: &Value,
    checkpoint: &dyn Fn() -> Result<()>,
) -> Result<Directory> {
    let mut names = Directory::new();
    loop {
        checkpoint()?;
        let mut payload = invoke(
            session,
            catalog,
            TICKERS,
            json!({
                "asset_type":"a-share", "limit":TICKER_PAGE, "offset":names.len(),
            }),
        )?;
        let items = market_items(&mut payload)?;
        let n = items.len();
        ensure!(n <= TICKER_PAGE, "A 股名称目录返回数量超出分页范围");
        for item in items {
            ensure!(
                item.get("asset_type")
                    .is_none_or(|asset| asset == "a-share"),
                "名称目录返回了其它资产类型"
            );
            let code = symbol(&item)?;
            ensure!(
                names.insert(code.to_owned(), name(&item)?).is_none(),
                "A 股名称目录重复返回 {code}"
            );
        }
        if n < TICKER_PAGE {
            return Ok(names);
        }
    }
}

fn merge_directory(universe: &mut Universe, mut directory: Directory) {
    // Admission of identities missing from prices needs a complete A-share directory
    // with the same cardinality and every identity the price traversal observed.
    let mut consistent = directory.len() == universe.total;
    for row in &mut universe.rows {
        match directory.remove(&row.symbol) {
            Some(name) => {
                if row.name.is_none() {
                    row.name = name;
                }
            }
            None => consistent = false,
        }
    }
    if consistent && !directory.is_empty() {
        universe
            .rows
            .extend(directory.into_iter().map(|(symbol, name)| Row {
                symbol,
                name,
                values: BTreeMap::new(),
                quote_ms: None,
                valuation_ms: None,
            }));
        universe
            .rows
            .sort_unstable_by(|a, b| a.symbol.cmp(&b.symbol));
    }
}

impl Source<'_> {
    fn universe_directory(
        &self,
        session: &mut Session<'_>,
        catalog: &Value,
        poll: &dyn Fn() -> Result<()>,
        checkpoint: &dyn Fn() -> Result<()>,
    ) -> Result<Directory> {
        if advertised(catalog, TICKERS).is_ok() {
            return read_directory(session, catalog, checkpoint);
        }
        // Only the built-in configuration shares its key with the fixed Hithink
        // meta endpoint. A custom service must advertise this tool on its own URL.
        ensure!(
            self.cfg.kind == Kind::HithinkMcp,
            "行情 MCP 未提供 A 股代码目录"
        );
        if let Some(dir) = &self.dir {
            ensure!(
                self.profile
                    .as_ref()
                    .is_some_and(|cfg| cfg["url"] == "https://fuyao.aicubes.cn/mcp/a-share"),
                "所选 MCP 未提供 A 股代码目录"
            );
            let profile = crate::market_mcp::resolve(dir, "hithink-finance-meta")?;
            ensure!(
                profile["url"].as_str() == Some(OFFICIAL_META),
                "已导入的同花顺目录服务地址不匹配"
            );
            return crate::mcp_client::with_session(&profile, false, poll, |meta| {
                let catalog = meta.discover()?;
                read_directory(meta, &catalog, checkpoint)
            });
        }
        self.mcp_session_at(OFFICIAL_META, poll, |meta| {
            let catalog = meta.discover()?;
            read_directory(meta, &catalog, checkpoint)
        })
    }

    pub(in crate::source) fn hithink_universe(
        &self,
        valuations: bool,
        progress: &dyn Fn(usize, usize) -> Result<()>,
    ) -> Result<Universe> {
        self.require_market_key()?;
        let position = Cell::new((0, 0));
        let last_report = Cell::new(Instant::now());
        let interrupted = Cell::new(false);
        let report = |done, total| {
            position.set((done, total));
            last_report.set(Instant::now());
            progress(done, total).inspect_err(|_| interrupted.set(true))
        };
        // A market traversal can take several minutes. Each wire call has its own
        // timeout, and the progress callback can stop it while awaiting a response.
        let poll = || {
            if last_report.get().elapsed() >= Duration::from_secs(2) {
                let (done, total) = position.get();
                report(done, total)?;
            }
            Ok(())
        };
        report(0, 0)?;
        self.screen_session(&poll, |session| {
            let catalog = session.discover()?;
            if valuations {
                advertised(&catalog, VALUATIONS)?;
            }
            let mut universe = read_quotes(
                |offset| {
                    invoke(
                        session,
                        &catalog,
                        SNAPSHOT,
                        json!({"limit":PRICE_PAGE, "offset":offset}),
                    )
                },
                &report,
            )?;
            let total = universe.total;
            let directory = |session: &mut Session<'_>, universe: &mut Universe| {
                match self.universe_directory(session, &catalog, &poll, &|| report(total, total)) {
                    Ok(entries) => merge_directory(universe, entries),
                    Err(error) if interrupted.get() => return Err(error),
                    // Unrecoverable identities are reflected in total minus known rows.
                    Err(error) if universe.rows.is_empty() => {
                        return Err(error.context("已遍历全 A 股行情，无法从代码目录恢复股票身份"));
                    }
                    Err(_) => {}
                }
                Ok(())
            };
            let price_gaps = universe.rows.len() < total;
            if price_gaps {
                directory(session, &mut universe)?;
            }
            ensure!(
                !universe.rows.is_empty(),
                "已遍历全 A 股行情，代码目录与行情总数不符或没有可核实的股票代码"
            );
            if valuations {
                for batch in universe.rows.chunks_mut(VALUATION_BATCH) {
                    let codes = batch
                        .iter()
                        .map(|row| row.symbol.as_str())
                        .collect::<Vec<_>>()
                        .join(",");
                    let payload = invoke(session, &catalog, VALUATIONS, json!({"thscodes":codes}))?;
                    join_valuations(batch, payload)?;
                    report(total, total)?;
                }
            }
            if !price_gaps && universe.rows.iter().any(|row| row.name.is_none()) {
                directory(session, &mut universe)?;
            }
            report(total, total)?;
            Ok(universe)
        })
    }
}

#[cfg(test)]
mod tests;
