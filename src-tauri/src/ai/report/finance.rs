use super::{Block, Column, Request, Section};
use crate::model::Date;
use anyhow::{Context, Result, ensure};
use chrono::Datelike;
use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Duration};

const ENDPOINT: &str = "https://datacenter-web.eastmoney.com/api/data/v1/get";
const FIELDS: [(&str, &str, &str); 9] = [
    ("TOTALOPERATEREVE", "营业收入（亿元）", "amount"),
    ("TOTALOPERATEREVETZ", "营收同比", "change"),
    ("PARENTNETPROFIT", "归母净利润（亿元）", "amount"),
    ("PARENTNETPROFITTZ", "净利同比", "change"),
    ("XSMLL", "毛利率", "percent"),
    ("ROEJQ", "加权 ROE", "percent"),
    ("ZCFZL", "资产负债率", "percent"),
    ("NETCASH_OPERATE_PK", "经营现金流（亿元）", "amount"),
    ("EPSJB", "基本 EPS（元）", "number"),
];

fn query(filter: &str, size: usize) -> Result<Value> {
    let res = ureq::get(ENDPOINT)
        .timeout(Duration::from_secs(10))
        .set("Referer", "https://data.eastmoney.com/")
        .query("reportName", "RPT_F10_FINANCE_MAINFINADATA")
        .query("sortColumns", "REPORT_DATE")
        .query("sortTypes", "-1")
        .query("columns", "ALL")
        .query("pageSize", &size.to_string())
        .query("source", "WEB")
        .query("client", "WEB")
        .query("filter", filter)
        .call()
        .context("东方财富 F10 暂时无法连接")?;
    let data: Value = res.into_json().context("无法读取 F10 响应")?;
    ensure!(
        data["result"]["data"].is_array(),
        "东方财富 F10 暂无匹配的财报"
    );
    Ok(data["result"]["data"].clone())
}

pub(super) fn find_symbol(name: &str) -> Result<String> {
    let rows = query(&format!("(SECURITY_NAME_ABBR=\"{name}\")"), 1)
        .context("无法匹配证券简称，请输入六位 A 股代码")?;
    ensure!(
        rows[0]["SECURITY_NAME_ABBR"] == name,
        "请核对股票简称或输入六位代码"
    );
    Ok(rows[0]["SECUCODE"]
        .as_str()
        .context("财报缺少证券代码")?
        .into())
}

fn date(v: &Value) -> Option<Date> {
    v.as_str()?.get(..10)?.parse().ok()
}

fn metric(row: &Value, key: &str, format: &str) -> Option<f64> {
    let v = &row[key];
    let number = v
        .as_f64()
        .or_else(|| v.as_str()?.parse().ok())
        .filter(|n| n.is_finite())?;
    Some(if format == "amount" {
        number / 1e8
    } else {
        number
    })
}

fn table(req: &Request, today: Date, items: &Value) -> Result<(String, Section)> {
    let mut periods = BTreeMap::new();
    for row in items.as_array().context("财报格式异常")? {
        ensure!(row["SECUCODE"] == req.symbol, "F10 返回的证券与请求不符");
        if let Some(end) = date(&row["REPORT_DATE"])
            && let Some(notice) = date(&row["NOTICE_DATE"])
            && end <= notice
            && notice <= today
            && matches!(end.month(), 3 | 6 | 9 | 12)
        {
            ensure!(
                row["CURRENCY"].as_str().is_none_or(|c| c == "CNY"),
                "仅支持人民币财报"
            );
            periods.entry(end).or_insert(row);
        }
    }
    let (latest, first) = periods.last_key_value().context("暂无已披露的报告期")?;
    let name = first["SECURITY_NAME_ABBR"]
        .as_str()
        .unwrap_or(&req.name)
        .to_owned();
    let mut columns = vec![Column::new("报告期", "text")];
    columns.extend(FIELDS.map(|(_, label, format)| Column::new(label, format)));
    let mut rows = Vec::new();
    for (end, row) in periods.iter().rev().take(req.periods) {
        let period = match end.month() {
            3 => "一季报",
            6 => "中报",
            9 => "三季报",
            _ => "年报",
        };
        let mut cells = vec![json!(format!("{} {period}", end.year()))];
        cells.extend(FIELDS.map(|(key, _, format)| json!(metric(row, key, format))));
        rows.push(cells);
    }
    let mut notes = Vec::new();
    for (idx, label) in [(1, "营收"), (3, "归母净利润"), (8, "经营现金流净额")] {
        if let Some(n) = rows[0][idx].as_f64() {
            let mut text = format!("{label} {n:.2} 亿元");
            if idx != 8
                && let Some(yoy) = rows[0][idx + 1].as_f64()
            {
                text.push_str(&format!("（同比 {yoy:+.2}%）"));
            }
            notes.push(text);
        }
    }
    let mut summary = format!("{} 已披露 {} 期", req.symbol, rows.len());
    if !notes.is_empty() {
        summary = format!(
            "{}，{}。",
            rows[0][0].as_str().unwrap_or_default(),
            notes.join("，")
        );
    }
    let count = rows.len();
    let notice = date(&first["NOTICE_DATE"]).unwrap();
    Ok((
        name,
        Section {
            title: "主要财务数据".into(),
            source: format!("东方财富 F10 · 截至 {latest} · 最新披露 {notice}"),
            summary,
            note: format!(
                "取得 {count}/{} 期。营收、归母净利润和经营现金流净额为年初至报告期末累计值。同比取自财报，— 表示缺失。",
                req.periods
            ),
            blocks: vec![Block::Table { columns, rows }],
        },
    ))
}

pub(super) fn load(req: &Request, today: Date) -> Result<(String, Section)> {
    let rows = query(
        &format!("(SECURITY_CODE=\"{}\")", &req.symbol[..6]),
        req.periods + 2,
    )?;
    table(req, today, &rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_checks_symbol_disclosure_order_and_missing_values() {
        let req = Request {
            symbol: "601012.SH".into(),
            name: String::new(),
            financial: true,
            dca: false,
            periods: 4,
            years: 3,
            monthly: false,
            amount: 1000,
            ai: false,
        };
        let today = "2026-10-31".parse().unwrap();
        let mut rows = json!([
            {"SECUCODE":"601012.SH","REPORT_DATE":"2026-06-30","NOTICE_DATE":"2026-08-15"},
            {"SECUCODE":"601012.SH","REPORT_DATE":"2026-09-30","NOTICE_DATE":"2026-10-31","TOTALOPERATEREVE":250000000,"PARENTNETPROFIT":-140000000,"NETCASH_OPERATE_PK":0,"PARENTNETPROFITTZ":-12.3},
            {"SECUCODE":"601012.SH","REPORT_DATE":"2026-12-31","NOTICE_DATE":"2027-03-22"}
        ]);
        let (_, sec) = table(&req, today, &rows).unwrap();
        let Block::Table { rows: cells, .. } = &sec.blocks[0] else {
            panic!()
        };
        assert_eq!(cells.len(), 2);
        assert_eq!(
            cells[0],
            json!([
                "2026 三季报",
                2.5,
                null,
                -1.4,
                -12.3,
                null,
                null,
                null,
                0.0,
                null
            ])
            .as_array()
            .unwrap()
            .clone()
        );
        rows[0]["SECUCODE"] = json!("600519.SH");
        assert!(table(&req, today, &rows).is_err());
    }
}
