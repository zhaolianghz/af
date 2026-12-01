use super::indicator::{aggregate_bars, atr, sma};
use super::provider::{IntradayBar, MarketQuote};
use anyhow::Result;
use chrono::{Datelike, NaiveDate};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartCandle {
    pub time: String,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    pub turnover: f64,
    pub ma5: Option<f64>,
    pub ma20: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartSeriesResponse {
    pub symbol: String,
    pub name: String,
    pub period: String,
    pub candles: Vec<ChartCandle>,
    pub latest_price: f64,
    pub price_as_of: Option<String>,
    pub prev_close: f64,
    pub pct_chg: f64,
    pub atr14: Option<f64>,
    pub high_20d: Option<f64>,
    pub low_20d: Option<f64>,
}

pub struct QuoteHub;

impl QuoteHub {
    pub fn chart_series(
        mkt_conn: &Connection,
        symbol: &str,
        period: &str,
    ) -> Result<ChartSeriesResponse> {
        let name: String = mkt_conn
            .query_row(
                "SELECT name FROM instruments WHERE symbol = ?1",
                params![symbol],
                |r| r.get(0),
            )
            .unwrap_or_else(|_| symbol.to_string());

        let mut stmt = mkt_conn.prepare(
            "SELECT day, open, high, low, close, volume, turnover
             FROM bars_1d WHERE symbol = ?1 ORDER BY day ASC",
        )?;
        let daily: Vec<IntradayBar> = stmt
            .query_map(params![symbol], |r| {
                Ok(IntradayBar {
                    timestamp: r.get(0)?,
                    open: r.get(1)?,
                    high: r.get(2)?,
                    low: r.get(3)?,
                    close: r.get(4)?,
                    volume: r.get(5)?,
                    turnover: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let raw_bars = match period {
            "1d" => daily.clone(),
            "1w" => aggregate_weekly(&daily),
            "1m" => Self::load_intraday_period(mkt_conn, symbol, "1m", 1),
            "5m" | "5d" => Self::load_intraday_period(mkt_conn, symbol, "5m", 5),
            "15m" => Self::load_intraday_period(mkt_conn, symbol, "15m", 15),
            "60m" => Self::load_intraday_period(mkt_conn, symbol, "60m", 60),
            _ => daily.clone(),
        };

        let closes: Vec<f64> = raw_bars.iter().map(|b| b.close).collect();
        let ma5_vec = sma(&closes, 5);
        let ma20_vec = sma(&closes, 20);
        let cutoff_day: Option<String> = match period {
            "5d" => {
                let mut days: Vec<String> = Vec::new();
                for b in &raw_bars {
                    if let Some(d) = b.timestamp.get(..10)
                        && days.last().map(String::as_str) != Some(d)
                    {
                        days.push(d.to_string());
                    }
                }
                let start_idx = days.len().saturating_sub(5);
                days.get(start_idx).cloned()
            }
            _ => None,
        };

        let candles: Vec<ChartCandle> = raw_bars
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                cutoff_day
                    .as_deref()
                    .is_none_or(|cd| b.timestamp.get(..10).is_some_and(|d| d >= cd))
            })
            .map(|(i, b)| ChartCandle {
                time: b.timestamp.clone(),
                open: round2(b.open),
                high: round2(b.high),
                low: round2(b.low),
                close: round2(b.close),
                volume: b.volume.round(),
                turnover: round2(b.turnover),
                ma5: ma5_vec.get(i).and_then(|v| *v).map(round2),
                ma20: ma20_vec.get(i).and_then(|v| *v).map(round2),
            })
            .collect();

        let latest = daily
            .last()
            .into_iter()
            .chain(raw_bars.last())
            .filter(|b| b.close.is_finite() && b.close > 0.0)
            .max_by_key(|b| &b.timestamp);
        let latest_price = latest.map_or(0.0, |b| b.close);
        let price_as_of = latest.map(|b| b.timestamp.clone());
        let prev_close = latest
            .and_then(|b| b.timestamp.get(..10))
            .and_then(|day| daily.iter().rev().find(|d| d.timestamp.as_str() < day))
            .map_or(0.0, |bar| bar.close);
        let pct_chg = if prev_close > 0.0 {
            round2((latest_price - prev_close) / prev_close * 100.0)
        } else {
            0.0
        };

        let d_highs: Vec<f64> = daily.iter().map(|b| b.high).collect();
        let d_lows: Vec<f64> = daily.iter().map(|b| b.low).collect();
        let d_closes: Vec<f64> = daily.iter().map(|b| b.close).collect();
        let atr14 = atr(&d_highs, &d_lows, &d_closes, 14)
            .last()
            .and_then(|v| *v)
            .map(round2);

        let window20 = &daily[daily.len().saturating_sub(20)..];
        let high_20d = window20.iter().map(|b| b.high).reduce(f64::max).map(round2);
        let low_20d = window20.iter().map(|b| b.low).reduce(f64::min).map(round2);

        Ok(ChartSeriesResponse {
            symbol: symbol.to_string(),
            name,
            period: period.to_string(),
            candles,
            latest_price: round2(latest_price),
            price_as_of,
            prev_close: round2(prev_close),
            pct_chg,
            atr14,
            high_20d,
            low_20d,
        })
    }

    fn query_stored_intraday(
        mkt_conn: &Connection,
        symbol: &str,
        period: &str,
    ) -> Vec<IntradayBar> {
        if let Ok(mut stmt) = mkt_conn.prepare(
            "SELECT timestamp, open, high, low, close, volume, turnover
             FROM bars_intraday WHERE symbol = ?1 AND period = ?2 ORDER BY timestamp ASC",
        ) && let Ok(rows) = stmt.query_map(params![symbol, period], |r| {
            Ok(IntradayBar {
                timestamp: r.get(0)?,
                open: r.get(1)?,
                high: r.get(2)?,
                low: r.get(3)?,
                close: r.get(4)?,
                volume: r.get(5)?,
                turnover: r.get(6)?,
            })
        }) {
            return rows.flatten().collect();
        }
        Vec::new()
    }

    fn load_intraday_period(
        mkt_conn: &Connection,
        symbol: &str,
        period: &str,
        minutes: usize,
    ) -> Vec<IntradayBar> {
        let exact = Self::query_stored_intraday(mkt_conn, symbol, period);
        if !exact.is_empty() {
            return exact;
        }
        let base_1m = Self::query_stored_intraday(mkt_conn, symbol, "1m");
        if minutes <= 1 {
            base_1m
        } else {
            aggregate_bars(&base_1m, minutes)
        }
    }

    pub fn snapshots_from_cache(
        mkt_conn: &Connection,
        symbols: &[String],
    ) -> Result<Vec<MarketQuote>> {
        let mut quotes = Vec::with_capacity(symbols.len());

        for sym in symbols {
            let name: Option<String> = mkt_conn
                .query_row(
                    "SELECT name FROM instruments WHERE symbol = ?1",
                    params![sym],
                    |r| r.get(0),
                )
                .ok();
            let mut stmt = mkt_conn.prepare(
                "SELECT open, high, low, close, volume, turnover, day FROM bars_1d
                 WHERE symbol = ?1 ORDER BY day DESC LIMIT 6",
            )?;
            let recent: Vec<(f64, f64, f64, f64, f64, f64, String)> = stmt
                .query_map(params![sym], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;

            if let Some(&(open, high, low, close, vol, turnover, ref day)) = recent.first()
                && close > 0.0
                && close.is_finite()
            {
                let close_prev = recent.get(1).map(|r| r.3).unwrap_or(0.0);
                let pct_chg = if close_prev > 0.0 {
                    round2((close - close_prev) / close_prev * 100.0)
                } else {
                    0.0
                };
                quotes.push(MarketQuote {
                    symbol: sym.clone(),
                    name,
                    last: round2(close),
                    open: round2(open),
                    high: round2(high),
                    low: round2(low),
                    close_prev: round2(close_prev),
                    volume: vol,
                    turnover: round2(turnover),
                    pct_chg,
                    time: day.clone(),
                });
            }
        }
        Ok(quotes)
    }

    pub fn watchlist_quotes_with_ratio(
        mkt_conn: &Connection,
        symbols: &[String],
    ) -> Result<Vec<Value>> {
        let base_quotes = Self::snapshots_from_cache(mkt_conn, symbols)?;
        Self::quote_rows(mkt_conn, base_quotes, &[])
    }

    pub fn refresh_watchlist_quotes(
        mkt_conn: &Connection,
        symbols: &[String],
    ) -> Result<(Vec<MarketQuote>, Vec<Value>)> {
        let provider = crate::storage::market::fetch_and_cache_quotes(mkt_conn, symbols);
        let cached = Self::snapshots_from_cache(mkt_conn, symbols)?;
        let rows = Self::quote_rows(mkt_conn, cached, &provider)?;
        Ok((provider, rows))
    }

    fn quote_rows(
        mkt_conn: &Connection,
        cached: Vec<MarketQuote>,
        provider: &[MarketQuote],
    ) -> Result<Vec<Value>> {
        let mut base_quotes: BTreeMap<_, _> = cached
            .into_iter()
            .map(|q| (q.symbol.clone(), (q, "cache")))
            .collect();
        for q in provider {
            if base_quotes
                .get(&q.symbol)
                .is_none_or(|(old, _)| old.time <= q.time)
            {
                base_quotes.insert(q.symbol.clone(), (q.clone(), "provider"));
            }
        }
        let mut out = Vec::with_capacity(base_quotes.len());
        for (q, source) in base_quotes.into_values() {
            let avg_vol: Option<f64> = mkt_conn.query_row(
                "SELECT AVG(volume) FROM (SELECT volume FROM bars_1d WHERE symbol = ?1 AND day < ?2 ORDER BY day DESC LIMIT 5)",
                params![q.symbol, q.time.get(..10)], |r| r.get(0),
            )?;
            let mut val = serde_json::to_value(&q)?;
            val["source"] = json!(source);
            val["volume_ratio"] = json!(
                avg_vol
                    .filter(|v| *v > 0.0)
                    .map(|avg| round2(q.volume / avg))
            );
            out.push(val);
        }
        Ok(out)
    }
}

fn aggregate_weekly(daily: &[IntradayBar]) -> Vec<IntradayBar> {
    let mut by_week: BTreeMap<(i32, u32), Vec<&IntradayBar>> = BTreeMap::new();
    for bar in daily {
        if let Ok(d) = NaiveDate::parse_from_str(&bar.timestamp, "%Y-%m-%d") {
            let iw = d.iso_week();
            by_week.entry((iw.year(), iw.week())).or_default().push(bar);
        }
    }
    by_week
        .into_values()
        .map(|chunk| {
            let first = chunk.first().unwrap();
            let last = chunk.last().unwrap();
            let high = chunk
                .iter()
                .map(|b| b.high)
                .reduce(f64::max)
                .unwrap_or(first.high);
            let low = chunk
                .iter()
                .map(|b| b.low)
                .reduce(f64::min)
                .unwrap_or(first.low);
            let volume = chunk.iter().map(|b| b.volume).sum();
            let turnover = chunk.iter().map(|b| b.turnover).sum();
            IntradayBar {
                timestamp: last.timestamp.clone(),
                open: first.open,
                high,
                low,
                close: last.close,
                volume,
                turnover,
            }
        })
        .collect()
}

fn round2(v: f64) -> f64 {
    if v.is_finite() {
        (v * 100.0).round() / 100.0
    } else {
        0.0
    }
}
