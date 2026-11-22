//! Freeze the online worker's actual input before handing it to the local runner.
use super::*;
use crate::model::{Config, Series};
use sha2::{Digest, Sha256};

pub(in crate::lab) fn freeze(
    db: &mut Connection,
    cfg: &Config,
    days: &[Date],
    series: &Series,
    suspended: &BTreeSet<String>,
    history_tool: Option<&str>,
) -> Result<(i64, Value)> {
    let day = days.last().context("缺少目标交易日")?;
    let scope = cfg.scope();
    let digest = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&(
            &scope,
            days,
            series,
            suspended,
            history_tool
        ))?)
    );
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let saved: Option<(i64, i64, i64)> = tx
        .query_row(
            "SELECT project,dataset,pool FROM lab_live_inputs WHERE digest=?",
            [&digest],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let strategy: i64 = tx.query_row(
        "SELECT sample_strategy FROM data_workspace WHERE id=1",
        [],
        |r| r.get(0),
    )?;
    let (project, dataset, pool) = if let Some(ids) = saved {
        ids
    } else {
        let previous:Option<(i64,i64,i64)> = tx.query_row(
            "SELECT project,dataset,pool FROM lab_live_inputs WHERE scope=? ORDER BY dataset DESC LIMIT 1",
            [&scope],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        let mut records = Records {
            symbols: cfg.symbols.clone(),
            days: days.iter().map(ToString::to_string).collect(),
            ..Default::default()
        };
        for symbol in &cfg.symbols {
            for d in days {
                let halted = d == day && suspended.contains(symbol);
                let bar = series.get(symbol).and_then(|v| v.get(d));
                if halted || bar.is_some() {
                    records.rows.insert(
                        (symbol.clone(), d.to_string()),
                        Record {
                            suspended: halted,
                            open: None,
                            low: None,
                            high: bar.map(|b| b.high),
                            close: bar.map(|b| b.close),
                            volume: bar.map(|b| b.volume),
                            line: None,
                            raw: Value::Null,
                        },
                    );
                }
            }
        }
        let set = save_dataset(
            &tx,
            previous.map(|(_, s, _)| s),
            json!({"name":"在线盘后日线","source":cfg.kind,
            "adjust":cfg.adjust,"endpoint":cfg.mcp_url(),"history_tool":history_tool,"calendar":"source","digest":digest,"ohlc":false}),
            &records,
        )?;
        let (project, pool) = if let Some((p, prior, pool)) = previous {
            // Only advance the dedicated project if it still points at the previous capture.
            tx.execute("UPDATE data_projects SET dataset=?1,date=?2,run=NULL WHERE id=?3 AND dataset=?4 AND pool=?5",
                params![id(&set)?,day.to_string(),p,prior,pool])?;
            (p, pool)
        } else {
            let pool = save_pool(&tx, None, "在线筛选股票池", &cfg.symbols)?;
            (
                insert_project(&tx, "在线盘后选股", &set, &pool, strategy)?,
                id(&pool)?,
            )
        };
        let dataset = id(&set)?;
        tx.execute(
            "INSERT INTO lab_live_inputs(digest,scope,project,dataset,pool) VALUES (?,?,?,?,?)",
            params![digest, scope, project, dataset, pool],
        )?;
        (project, dataset, pool)
    };
    tx.commit()?;
    Ok((
        project,
        json!({"dataset":dataset,"pool":pool,"strategy":strategy,"start":day,"end":day,"coverage":"strict"}),
    ))
}
