use super::{MarketData, Source, insert, read_json};
use crate::model::{Bar, Date, Kind};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::collections::BTreeMap;

const EM: &str = "https://push2his.eastmoney.com/api/qt/stock/kline/get";
const QQ: &str = "https://web.ifzq.gtimg.cn/appstock/app/fqkline/get";

fn parts(symbol: &str) -> Result<(&str, &str)> {
    let (code, exchange) = symbol.split_once('.').context("缺少市场后缀")?;
    ensure!(
        code.len() == 6
            && code.bytes().all(|v| v.is_ascii_digit())
            && matches!(exchange, "SH" | "SZ" | "BJ"),
        "无效证券代码"
    );
    Ok((code, exchange))
}

fn stock_parts(symbol: &str, to: Date) -> Result<(&str, &str)> {
    let (code, exchange) = parts(symbol)?;
    super::public_quotes::symbol(code, exchange)?;
    if exchange == "BJ" && to >= Date::from_ymd_opt(2025, 10, 9).unwrap() {
        ensure!(code.starts_with("920"), "当前北交所股票代码须以 920 开头");
    }
    Ok((code, exchange))
}

fn parse_bar(
    day: &str,
    close: &str,
    high: &str,
    lots: &str,
    start: Date,
    end: Date,
    result: &mut BTreeMap<Date, Bar>,
) -> Result<()> {
    let date: Date = day.parse().context("行情交易日格式无效")?;
    if date < start || date > end {
        return Ok(());
    }
    let bar = Bar {
        high: high.parse()?,
        close: close.parse()?,
        volume: lots.parse::<f64>()? * 100.,
    };
    bar.validate()?;
    ensure!(result.insert(date, bar).is_none(), "行情重复返回同一交易日");
    Ok(())
}

fn eastmoney(payload: &Value, symbol: &str, start: Date, end: Date) -> Result<BTreeMap<Date, Bar>> {
    ensure!(
        payload["rc"].as_i64() == Some(0),
        "东方财富日线服务未返回成功状态"
    );
    let data = &payload["data"];
    if data.is_null() {
        return Ok(BTreeMap::new());
    }
    let (code, exchange) = parts(symbol)?;
    ensure!(
        data["code"] == code
            && data["market"].as_u64() == Some(if exchange == "SH" { 1 } else { 0 }),
        "东方财富日线代码或市场不匹配"
    );
    let mut result = BTreeMap::new();
    for row in data["klines"]
        .as_array()
        .context("东方财富响应缺少日线列表")?
    {
        let fields: Vec<_> = row
            .as_str()
            .context("东方财富日线格式无效")?
            .split(',')
            .collect();
        ensure!(fields.len() >= 6, "东方财富日线缺少价格或成交量");
        parse_bar(
            fields[0],
            fields[2],
            fields[3],
            fields[5],
            start,
            end,
            &mut result,
        )?;
    }
    Ok(result)
}

fn tencent(
    payload: &Value,
    ticker: &str,
    adj: &str,
    start: Date,
    end: Date,
) -> Result<BTreeMap<Date, Bar>> {
    ensure!(
        payload["code"].as_i64() == Some(0),
        "腾讯财经日线服务未返回成功状态"
    );
    let data = payload["data"]
        .get(ticker)
        .context("腾讯财经响应缺少所请求的证券")?;
    let rows = data
        .get(format!("{adj}day"))
        .and_then(Value::as_array)
        .context("腾讯财经缺少所选复权口径的日线")?;
    let mut out = BTreeMap::new();
    for row in rows {
        let fields = row.as_array().context("腾讯日线格式无效")?;
        ensure!(fields.len() >= 6, "腾讯日线缺少价格或成交量");
        let field = |i: usize| fields[i].as_str().context("腾讯日线字段格式无效");
        parse_bar(
            field(0)?,
            field(2)?,
            field(3)?,
            field(5)?,
            start,
            end,
            &mut out,
        )?;
    }
    Ok(out)
}

impl Source<'_> {
    fn public_days(
        &self,
        symbol: &str,
        start: Date,
        end: Date,
        adjust: &str,
    ) -> Result<BTreeMap<Date, Bar>> {
        let (code, exchange) = parts(symbol)?;
        let request = if self.cfg.kind == Kind::Eastmoney {
            let adj = match adjust {
                "none" => "0",
                "forward" => "1",
                "backward" => "2",
                _ => bail!("未知复权口径"),
            };
            self.agent
                .get(EM)
                .set("Referer", "https://quote.eastmoney.com/")
                .query(
                    "secid",
                    &format!("{}.{code}", if exchange == "SH" { 1 } else { 0 }),
                )
                .query("klt", "101")
                .query("fqt", adj)
                .query("beg", &start.format("%Y%m%d").to_string())
                .query("end", &end.format("%Y%m%d").to_string())
                .query("fields1", "f1,f2,f3,f4,f5,f6")
                .query("fields2", "f51,f52,f53,f54,f55,f56,f57")
        } else {
            let adj = match adjust {
                "none" => "",
                "forward" => "qfq",
                "backward" => "hfq",
                _ => bail!("未知复权口径"),
            };
            let ticker = format!("{}{code}", exchange.to_ascii_lowercase());
            let payload: Value = read_json(
                self.http(
                    self.agent
                        .get(QQ)
                        .set("Referer", "https://gu.qq.com/")
                        .query("param", &format!("{ticker},day,{start},{end},640,{adj}")),
                    None,
                )
                .context("腾讯财经日线连接失败")?
                .into_reader(),
            )?;
            return tencent(&payload, &ticker, adj, start, end);
        };
        let payload: Value = read_json(
            self.http(request, None)
                .context("东方财富日线连接失败")?
                .into_reader(),
        )?;
        eastmoney(&payload, symbol, start, end)
    }

    pub(super) fn public_calendar(&self, as_of: Date) -> Result<Vec<Date>> {
        // Shanghai composite candles supply actual session dates, including holiday gaps.
        let start = as_of
            .checked_sub_days(chrono::Days::new(210))
            .context("日历日期越界")?;
        let rows = self.public_days("000001.SH", start, as_of, "none")?;
        ensure!(!rows.is_empty(), "等待行情：基准指数没有返回交易日");
        Ok(rows.into_keys().collect())
    }

    pub(super) fn public_bars(&self, start: Date, end: Date) -> Result<MarketData> {
        ensure!(start <= end, "日线起止日期不正确");
        let mut data = MarketData::default();
        for symbol in &self.cfg.symbols {
            stock_parts(symbol, end)?;
            // Tencent caps a daily series at 640 records. Split long ranges for both sources.
            let mut from = start;
            loop {
                let to = from
                    .checked_add_days(chrono::Days::new(500))
                    .unwrap_or(end)
                    .min(end);
                let rows = self
                    .public_days(symbol, from, to, &self.cfg.adjust)
                    .with_context(|| format!("读取 {symbol} 日线失败"))?;
                for (date, bar) in rows {
                    insert(&mut data.series, symbol, date, bar, start, end)?;
                }
                if to == end {
                    break;
                }
                from = to.succ_opt().context("日线日期越界")?;
            }
        }
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn daily_adapters_keep_units_dates_and_adjustment_separate() {
        let start = "2026-11-19".parse().unwrap();
        let day = "2026-11-20".parse().unwrap();
        let em = json!({"rc":0,"data":{"code":"000001","market":0,"klines":["2026-11-20,15,17,19,14,1200,1900000"]}});
        let tx = json!({"code":0,"data":{"sz000001":{"qfqday":[["2026-11-20","15","17","19","14","1200"]]}}});
        for rows in [
            eastmoney(&em, "000001.SZ", start, day).unwrap(),
            tencent(&tx, "sz000001", "qfq", start, day).unwrap(),
        ] {
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[&day].volume, 120000.);
            assert_eq!(rows[&day].close, 17.);
        }
        assert!(eastmoney(&em, "000001.SH", start, day).is_err());
        assert!(tencent(&tx, "sz000001", "hfq", start, day).is_err());
        for wrong in ["000001.BJ", "920001.SZ", "000001.SH", "830001.BJ"] {
            assert!(stock_parts(wrong, day).is_err());
        }
        assert!(stock_parts("920001.BJ", day).is_ok());
    }
    #[test]
    #[ignore = "requires live Tencent daily bars and index calendar"]
    fn live_tencent_scheduled_study_and_repeat_wakeup() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut store = crate::store::Store::open(dir.path())?;
        let config = crate::model::Config {
            kind: Kind::Tencent,
            ..Default::default()
        };
        store.save(config, "")?;
        let now = chrono::Utc::now();
        ensure!(store.tick(now)?.contains("筛选完成"), "首次盘后筛选未完成");
        ensure!(store.tick(now)?.contains("已完成"), "重复唤醒再次取数");
        let view = store.view()?;
        let runs = view["runs"].as_array().context("缺少盘后记录")?;
        ensure!(
            runs.len() == 1 && runs[0]["source"] == "tencent",
            "盘后补跑产生多条或来源错误的记录"
        );
        let review = store.review(runs[0]["id"].as_i64().context("缺少运行 ID")?)?;
        ensure!(
            review["days"].as_array().is_some_and(|v| v.len() == 21)
                && review["metrics"].as_array().is_some_and(|v| v.len() == 2),
            "日线覆盖不完整"
        );
        println!(
            "腾讯财经盘后筛选 {}，{} 个交易日，{} 只股票；两次唤醒共 {} 条记录",
            runs[0]["day"],
            21,
            2,
            runs.len()
        );
        Ok(())
    }
}
