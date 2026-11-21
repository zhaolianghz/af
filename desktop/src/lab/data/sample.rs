use super::*;
use chrono::{Datelike, Days, Weekday};

const MEMBERS: [(&str, &str); 3] = [
    ("600001.SH", "云岚样本"),
    ("000001.SZ", "澄海样本"),
    ("830001.BJ", "青禾样本"),
];

pub(super) fn generate() -> (Value, Records) {
    let mut data = Records::default();
    let mut day = Date::from_ymd_opt(2026, 11, 20).unwrap();
    while data.days.len() < 90 {
        if !matches!(day.weekday(), Weekday::Sat | Weekday::Sun) {
            data.days.insert(day.to_string());
        }
        day = day.checked_sub_days(Days::new(1)).unwrap();
    }
    for (s, (symbol, name)) in MEMBERS.iter().enumerate() {
        data.symbols.push((*symbol).into());
        data.names.insert((*symbol).into(), (*name).into());
        let (cycle, peak) = [(11, 1), (12, 5), (13, 2)][s];
        for (i, day) in data.days.iter().enumerate() {
            let pulse = i % cycle == peak;
            let strong = (i / cycle) % 2 == 0;
            // A gentle trend with predictable isolated breakouts. Alternating pulses
            // exercise both the 2.0 and the 1.5 volume gates in recent history.
            let close = 1200 + 535 * s + i * (4 + s) + ((i * 7 + s) % 11) + 18 * usize::from(pulse);
            let open = close - (i + s) % 9;
            let base = 100_000 + 38_000 * s;
            let volume = if pulse {
                base * if strong { 260 } else { 175 } / 100
            } else {
                base * (96 + (i + s) % 9) / 100
            };
            let price = |cents: usize| Some(cents as f64 / 100.0);
            data.rows.insert(
                ((*symbol).into(), day.clone()),
                Record {
                    suspended: false,
                    open: price(open),
                    high: price(close + 3),
                    low: price(open - 4),
                    close: price(close),
                    volume: Some(volume as f64),
                    line: None,
                    raw: Value::Null,
                },
            );
        }
    }
    let meta = json!({"name":"合成日线示例","source":"sample","filename":null,
        "digest":"synthetic-daily-20261120-v1","input_price_unit":"yuan","input_volume_unit":"shares",
        "adjust":"none","calendar":"sample","ohlc":true,"mapping":{}});
    (meta, data)
}

pub(super) fn download() -> Result<Value> {
    let (_, data) = generate();
    let mut w = csv::Writer::from_writer(Vec::new());
    w.write_record([
        "symbol", "name", "date", "open", "high", "low", "close", "volume", "status",
    ])?;
    for ((symbol, date), row) in &data.rows {
        w.serialize((
            symbol,
            &data.names[symbol],
            date,
            row.open,
            row.high,
            row.low,
            row.close,
            row.volume,
            "ok",
        ))?;
    }
    let csv = String::from_utf8(w.into_inner()?)?;
    Ok(json!({"filename":"合成日线示例.csv","csv":csv}))
}
