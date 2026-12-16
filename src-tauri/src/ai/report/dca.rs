use super::{Block, Column, Request, Section};
use crate::{
    model::{Bar, Config, Date, Kind},
    source::Source,
};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Days, Months};
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

#[derive(Default)]
struct Account {
    units: f64,
    cash: f64,
    assets: f64,
    peak: f64,
    max_drawdown: f64,
    nav: f64,
}

impl Account {
    fn close(&mut self, price: f64, deposit: f64, multiplier: f64) {
        // Mark existing holdings before the new cash flow. Drawdown uses a
        // time-weighted index so a deposit cannot conceal a loss.
        let before = self.units * price + self.cash;
        self.nav = if self.assets > 0.0 {
            self.nav * before / self.assets
        } else {
            1.0
        };
        self.peak = self.peak.max(self.nav);
        self.max_drawdown = self.max_drawdown.max(100.0 * (1.0 - self.nav / self.peak));
        self.cash += deposit;
        let buy = self.cash.min(deposit * multiplier);
        self.units += buy / price;
        self.cash -= buy;
        self.assets = before + deposit;
    }
    fn gain(&self, total: f64) -> f64 {
        100.0 * (self.assets / total - 1.0)
    }
}

fn multiplier(history: &[f64]) -> f64 {
    if history.len() < 20 {
        return 1.0;
    }
    let recent = &history[history.len() - 20..];
    let average = recent.iter().sum::<f64>() / 20.0;
    if recent[19] > average * 1.05 {
        0.5
    } else if recent[19] < average * 0.95 {
        1.5
    } else {
        1.0
    }
}

fn simulate(
    req: &Request,
    bars: &BTreeMap<Date, Bar>,
    start: Date,
    end: Date,
    provider: &str,
) -> Result<Section> {
    let mut smart = Account::default();
    let mut regular = Account::default();
    let mut history = Vec::new();
    let mut points = Vec::new();
    let mut previous = None;
    let mut count = 0;
    let mut total = 0.0;
    let mut partial = false;
    for (&day, bar) in bars.range(..=end) {
        bar.validate()?;
        if bar.volume == 0.0 {
            continue;
        }
        if day >= start {
            if let Some((last, _, _)) = points.last() {
                partial |= day.signed_duration_since(*last).num_days() > 15;
            }
            let period = if req.monthly {
                (day.year(), day.month())
            } else {
                let week = day.iso_week();
                (week.year(), week.week())
            };
            let deposit = if previous != Some(period) {
                previous = Some(period);
                count += 1;
                req.amount as f64
            } else {
                0.0
            };
            total += deposit;
            smart.close(bar.close, deposit, multiplier(&history));
            regular.close(bar.close, deposit, 1.0);
            points.push((day, smart.gain(total), regular.gain(total)));
        }
        history.push(bar.close);
    }
    ensure!(
        count >= 2,
        "有效日线不足两个定投周期，请检查上市日期或行情源"
    );
    let first = points[0].0;
    let (last, a, b) = *points.last().unwrap();
    partial |= (first - start).num_days() > 15 || (end - last).num_days() > 15;
    let frequency = if req.monthly { "每月" } else { "每周" };
    let gap = a - b;
    let summary = format!(
        "{frequency}入金 {} 元，共 {count} 期，累计投入 {total:.0} 元。智能定投收益 {a:+.2}%，普通定投 {b:+.2}%，相差 {gap:+.2} 个百分点。",
        req.amount
    );
    let coverage = if partial {
        "行情存在超过 15 天的空档，仅按有成交的日期回测。"
    } else {
        ""
    };
    let row = |label: &str, account: &Account| {
        vec![
            json!(label),
            json!(total),
            json!(account.assets),
            json!(account.cash),
            json!(account.gain(total)),
            json!(account.max_drawdown),
        ]
    };
    Ok(Section {
        title: "智能定投与普通定投".into(),
        source: format!(
            "{provider} · 后复权日线 · {first} 至 {last} · {} 个交易日",
            points.len()
        ),
        note: format!(
            "{coverage}计划区间 {start} 至 {end}。每个周期首个有成交的交易日按收盘价买入。普通组全额买入。智能组按前一交易日收盘价相对当时 20 日均价的偏离幅度决定买入额。偏离超过 +5% 买半份，低于 −5% 买 1.5 份，其余或历史不足时买一份，最多用完可用现金。收益率 =（持仓市值 + 现金）÷ 累计入金 − 1。最大回撤按剔除入金的净值计算。模拟允许碎股，忽略税费、滑点及现金利息。"
        ),
        summary,
        blocks: vec![
            Block::Comparison {
                labels: ["智能定投", "普通定投"],
                points,
            },
            Block::Table {
                columns: vec![
                    Column::new("策略", "text"),
                    Column::new("累计入金（元）", "amount"),
                    Column::new("期末资产（元）", "amount"),
                    Column::new("剩余现金（元）", "amount"),
                    Column::new("收益率", "change"),
                    Column::new("最大回撤", "percent"),
                ],
                rows: vec![row("智能定投", &smart), row("普通定投", &regular)],
            },
        ],
    })
}

pub(super) fn load(req: &Request, end: Date, dir: &Path) -> Result<Section> {
    let start = end
        .checked_sub_months(Months::new(12 * req.years))
        .context("回测日期越界")?;
    let warmup = start
        .checked_sub_days(Days::new(60))
        .context("均线日期越界")?;
    let mut errors = Vec::new();
    for (kind, provider) in [(Kind::Eastmoney, "东方财富"), (Kind::Tencent, "腾讯财经")] {
        let cfg = Config {
            kind,
            symbols: vec![req.symbol.clone()],
            adjust: "backward".into(),
            ..Config::default()
        };
        let result = Source::new_at(&cfg, dir)
            .and_then(|s| s.bars(warmup, end))
            .and_then(|data| {
                let bars = data.series.get(&req.symbol).context("没有后复权行情")?;
                simulate(req, bars, start, end, provider)
            });
        match result {
            Ok(section) => return Ok(section),
            Err(e) => errors.push(format!("{provider} · {e:#}")),
        }
    }
    anyhow::bail!("{}", errors.join(" / "))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deposits_are_neutral_and_purchases_are_cash_limited() {
        let mut a = Account::default();
        a.close(10.0, 100.0, 0.5);
        assert_eq!(a.cash, 50.0);
        a.close(8.0, 100.0, 1.5);
        assert_eq!(a.cash, 0.0);
        assert_eq!(a.assets, 190.0);
        assert!((a.max_drawdown - 10.0).abs() < 1e-9);
        a.close(8.0, 100.0, 1.5);
        assert_eq!(a.cash, 0.0);
        assert!((a.assets - 290.0).abs() < 1e-9);
    }

    #[test]
    fn first_trading_day_uses_only_previous_closes_and_skips_suspensions() {
        let mut req = Request {
            symbol: "601012.SH".into(),
            name: String::new(),
            financial: false,
            dca: true,
            periods: 4,
            years: 1,
            monthly: false,
            amount: 1000,
            ai: false,
        };
        let start: Date = "2026-01-05".parse().unwrap();
        let mut bars = BTreeMap::new();
        for i in -20..=9 {
            let close = if i == -1 {
                12.0
            } else if i >= 1 {
                8.0
            } else {
                10.0
            };
            bars.insert(
                start + chrono::Duration::days(i),
                Bar {
                    high: close,
                    close,
                    volume: if i == 7 { 0.0 } else { 100.0 },
                },
            );
        }
        let end = start + Days::new(9);
        let section = simulate(&req, &bars, start, end, "test").unwrap();
        let Block::Comparison { points, .. } = &section.blocks[0] else {
            panic!()
        };
        assert_eq!(points.len(), 9);
        assert_eq!(points[0], (start, 0.0, 0.0));
        assert!((points[1].1 + 10.0).abs() < 1e-9);
        assert!((points[1].2 + 20.0).abs() < 1e-9);
        assert!((points[7].1 + 5.0).abs() < 1e-9);
        assert_eq!(points[7].0, start + Days::new(8));
        req.monthly = true;
        assert!(simulate(&req, &bars, start, end, "test").is_err());
    }
}
