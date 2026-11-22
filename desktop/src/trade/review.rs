use super::{LedgerService, PlanService, TradeFill, TradePlan};
use anyhow::Result;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashSet;

#[derive(Serialize)]
pub struct DayExecution {
    pub day: String,
    pub fills: Vec<TradeFill>,
    pub plans: Vec<TradePlan>,
    pub linked_count: usize,
}

impl DayExecution {
    pub fn load(conn: &Connection, account: i64, day: String) -> Result<Self> {
        let fills = LedgerService::new(conn).fills_for_day(account, -1, Some(&day))?;
        let links: HashSet<_> = fills
            .iter()
            .filter_map(|fill| fill.plan_id.map(|id| (id, &fill.symbol, &fill.side)))
            .collect();
        let plans: Vec<_> = if links.is_empty() {
            Vec::new()
        } else {
            PlanService::new(conn)
                .list_plans(Some(account), None)?
                .into_iter()
                .filter(|p| links.contains(&(p.id, &p.symbol, &p.side)))
                .collect()
        };
        let matches: HashSet<_> = plans.iter().map(|p| (p.id, &p.symbol, &p.side)).collect();
        let linked_count = fills
            .iter()
            .filter(|f| {
                f.plan_id
                    .is_some_and(|id| matches.contains(&(id, &f.symbol, &f.side)))
            })
            .count();
        Ok(Self {
            day,
            fills,
            plans,
            linked_count,
        })
    }
}
