use super::{Source, read_json};
use crate::{
    ai_pick::{Row, Universe},
    model::Kind,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::BTreeMap;

mod eastmoney;
mod tencent;

type Progress<'a> = &'a dyn Fn(usize, usize) -> Result<()>;
const MAX_LISTED: usize = 100_000;

impl Source<'_> {
    /// Fetch only the requested securities, using the same normalization as the full market.
    pub(crate) fn public_quote_batch(
        &self,
        symbols: &[String],
        date: chrono::NaiveDate,
    ) -> Result<Vec<Row>> {
        ensure!(
            (1..=100).contains(&symbols.len()),
            "报价批次应为 1 至 100 只"
        );
        for id in symbols {
            let (code, exchange) = id.split_once('.').context("股票代码缺少交易所")?;
            symbol(code, exchange)?;
        }
        match self.cfg.kind {
            Kind::Tencent => {
                let mut rows = symbols
                    .iter()
                    .map(|s| directory_row(s.clone(), None))
                    .collect::<Vec<_>>();
                rows.sort_by(|a, b| a.symbol.cmp(&b.symbol));
                tencent::quote_batch(self, &mut rows)?;
                Ok(rows)
            }
            Kind::Eastmoney => eastmoney::quote_batch(self, symbols, date),
            _ => bail!("该行情源不提供公开批量报价"),
        }
    }

    pub(super) fn public_universe(&self, progress: Progress<'_>) -> Result<Universe> {
        match self.cfg.kind {
            Kind::Eastmoney => eastmoney::universe(self, progress),
            Kind::Tencent => tencent::universe(self, progress),
            _ => bail!("请选择东方财富或腾讯行情"),
        }
    }
}

// Built-in services use fixed public URLs. In particular they never inherit the
// X-api-key header that Source::http attaches for compatible services.
fn response(req: ureq::Request) -> Result<ureq::Response> {
    match req.call() {
        Ok(r) if (200..300).contains(&r.status()) => Ok(r),
        Ok(r) | Err(ureq::Error::Status(_, r)) => bail!("行情服务返回 HTTP {}", r.status()),
        Err(ureq::Error::Transport(e)) => bail!("无法连接行情服务（{}）", e.kind()),
    }
}

fn json(req: ureq::Request) -> Result<Value> {
    read_json(response(req)?.into_reader())
}

fn count(value: &Value) -> Result<usize> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| (1..=MAX_LISTED).contains(n))
        .context("A 股行情目录总数无效")
}

pub(super) fn symbol(code: &str, exchange: &str) -> Result<String> {
    let listed = match exchange {
        "SH" => code.starts_with("60") || code.starts_with("68"),
        "SZ" => code.starts_with("00") || code.starts_with("30"),
        "BJ" => code.starts_with(['4', '8']) || code.starts_with("92"),
        _ => false,
    };
    ensure!(
        listed && code.len() == 6 && code.bytes().all(|c| c.is_ascii_digit()),
        "行情目录包含无效的 A 股代码 {code}.{exchange}"
    );
    Ok(format!("{code}.{exchange}"))
}

fn name(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|n| !matches!(*n, "" | "-" | "--"))
        .map(str::to_owned)
}

fn directory_row(symbol: String, stock_name: Option<&str>) -> Row {
    Row {
        symbol,
        name: name(stock_name),
        values: BTreeMap::new(),
        quote_ms: None,
        valuation_ms: None,
    }
}

struct Quote {
    time_ms: Option<i64>,
    last: Option<f64>,
    change: Option<f64>,
    change_pct: Option<f64>,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    previous: Option<f64>,
    lots: Option<f64>,
    yuan: Option<f64>,
    pe_ttm: Option<f64>,
}

impl Quote {
    fn apply(self, row: &mut Row) {
        let (Some(stamp), Some(last)) = (self.time_ms, self.last.filter(|n| *n > 0.)) else {
            return;
        };
        let positive = |value: Option<f64>| value.filter(|n| *n > 0.);
        for (field, value) in [
            ("last_price", Some(last)),
            ("price_change", self.change),
            ("price_change_ratio_pct", self.change_pct),
            ("open_price", positive(self.open)),
            ("high_price", positive(self.high)),
            ("low_price", positive(self.low)),
            ("prev_price", positive(self.previous)),
            ("volume", self.lots.filter(|n| *n >= 0.).map(|n| n * 100.)),
            ("turnover", self.yuan.filter(|n| *n >= 0.)),
        ] {
            if let Some(n) = value.filter(|n| n.is_finite()) {
                row.values.insert(field.to_owned(), n);
            }
        }
        row.quote_ms = Some(stamp);
        // Both providers use zero as an unavailable P/E. Loss-making companies
        // can have a valid negative rolling P/E.
        if let Some(pe) = self.pe_ttm.filter(|n| n.is_finite() && *n != 0.) {
            row.values.insert("pe_ttm".into(), pe);
            row.valuation_ms = Some(stamp);
        }
    }
}

fn finish(rows: Vec<Row>) -> Result<Universe> {
    let start_ms = rows.iter().filter_map(|r| r.quote_ms).min();
    let end_ms = rows.iter().filter_map(|r| r.quote_ms).max();
    ensure!(end_ms.is_some(), "行情服务未返回任何带交易时间的最新报价");
    Ok(Universe {
        total: rows.len(),
        rows,
        start_ms,
        end_ms,
    })
}

#[cfg(test)]
mod tests;
