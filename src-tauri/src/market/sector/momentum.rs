use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, Timelike, Utc, Weekday};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, time::Duration};

const FEED: &str =
    "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/MoneyFlow.";
const INDEX_DAYS: &str = "https://quotes.sina.cn/cn/api/json_v2.php/CN_MarketDataService.getKLineData?symbol=sh000001&scale=240&ma=no&datalen=12";

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct MomentumSnapshot {
    as_of: DateTime<FixedOffset>,
    covered: usize,
    total: usize,
    rows: Vec<Industry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Industry {
    code: String,
    name: String,
    change_pct: f64,
    five_day_pct: Option<f64>,
    members: Option<Members>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Members {
    listed: usize,
    traded: usize,
    advancers: usize,
    decliners: usize,
    leader: Option<Stock>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Stock {
    symbol: String,
    name: String,
    change_pct: f64,
}

fn get(agent: &ureq::Agent, path: &str) -> Result<Value> {
    Ok(agent.get(&format!("{FEED}{path}")).call()?.into_json()?)
}

fn count(value: &Value) -> Result<usize> {
    value
        .as_u64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| (1..=10_000).contains(n))
        .map(|n| n as usize)
        .context("新浪未返回有效的总数")
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|n| n.is_finite())
}

fn market_clock(agent: &ureq::Agent) -> Result<DateTime<FixedOffset>> {
    let value = get(agent, "ssi_get_extend?id=2")?;
    let stamp = value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .and_then(|n| DateTime::<Utc>::from_timestamp(n, 0))
        .context("新浪行业行情缺少有效更新时间")?
        .with_timezone(&crate::model::shanghai());
    ensure!(
        stamp <= Utc::now() + chrono::Duration::minutes(1)
            && !matches!(stamp.weekday(), Weekday::Sat | Weekday::Sun)
            && (stamp.hour(), stamp.minute()) >= (9, 30),
        "新浪行业行情时间异常：{stamp}"
    );
    Ok(stamp)
}

// Pages must describe one full directory. A duplicate or truncated page cannot establish a rank.
fn pages(
    total: usize,
    mut page: impl FnMut(usize) -> Result<Value>,
    key: &str,
) -> Result<BTreeMap<String, Value>> {
    let mut result = BTreeMap::new();
    for n in 1..=total.div_ceil(100) {
        let data = page(n)?;
        for row in data.as_array().context("新浪缺少行情列表")? {
            let code = row[key]
                .as_str()
                .filter(|s| !s.is_empty())
                .context("行情行缺少代码")?;
            ensure!(
                result.insert(code.into(), row.clone()).is_none(),
                "行情分页包含重复代码"
            );
        }
    }
    ensure!(
        result.len() == total,
        "行情分页不完整（{}/{total}）",
        result.len()
    );
    Ok(result)
}

fn ranked(rows: BTreeMap<String, Value>) -> (usize, Vec<Industry>) {
    let mut valid: Vec<_> = rows
        .into_iter()
        .filter_map(|(code, row)| {
            let name = row["name"].as_str()?.trim();
            let ratio = number(&row["avg_changeratio"])?;
            if row["cate_type"] != "0"
                || name.is_empty()
                || number(&row["avg_price"])? <= 0.
                || ratio < -1.
                || !code.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return None;
            }
            Some(Industry {
                code,
                name: name.into(),
                change_pct: ratio * 100.,
                five_day_pct: None,
                members: None,
            })
        })
        .collect();
    valid.sort_by(|a, b| {
        b.change_pct
            .total_cmp(&a.change_pct)
            .then(a.code.cmp(&b.code))
    });
    let covered = valid.len();
    let gain_count = valid
        .iter()
        .take(3)
        .take_while(|r| r.change_pct > 0.)
        .count();
    let loss_count = valid
        .iter()
        .rev()
        .take(3)
        .take_while(|r| r.change_pct < 0.)
        .count();
    let losses = valid.split_off(covered - loss_count);
    valid.truncate(gain_count);
    valid.extend(losses.into_iter().rev());
    (covered, valid)
}

fn member_summary(rows: BTreeMap<String, Value>, gain: bool) -> Members {
    let mut result = Members {
        listed: rows.len(),
        traded: 0,
        advancers: 0,
        decliners: 0,
        leader: None,
    };
    for (ticker, row) in rows {
        let Some((ex, code)) = ticker.get(..2).zip(ticker.get(2..)) else {
            continue;
        };
        if !matches!(ex, "sh" | "sz" | "bj")
            || code.len() != 6
            || !code.bytes().all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Some(pct) = number(&row["changeratio"])
            .filter(|r| *r >= -1.)
            .map(|r| r * 100.)
        else {
            continue;
        };
        if !number(&row["trade"]).is_some_and(|v| v > 0.)
            || !number(&row["amount"]).is_some_and(|v| v > 0.)
        {
            continue;
        }
        result.traded += 1;
        result.advancers += usize::from(pct > 0.);
        result.decliners += usize::from(pct < 0.);
        if let Some(name) = row["name"].as_str().filter(|s| !s.trim().is_empty())
            && (if gain { pct > 0. } else { pct < 0. })
            && result.leader.as_ref().is_none_or(|old| {
                if gain {
                    pct > old.change_pct
                } else {
                    pct < old.change_pct
                }
            })
        {
            result.leader = Some(Stock {
                symbol: format!("{code}.{}", ex.to_ascii_uppercase()),
                name: name.into(),
                change_pct: pct,
            });
        }
    }
    result
}

fn members(agent: &ureq::Agent, row: &Industry) -> Result<Members> {
    let code = &row.code;
    let total = count(&get(agent, &format!("ssc_bkzj_ssggzj?bankuai={code}"))?)?;
    let rows = pages(
        total,
        |n| {
            get(
                agent,
                &format!("ssl_bkzj_ssggzj?bankuai={code}&sort=symbol&asc=1&page={n}&num=100"),
            )
        },
        "symbol",
    )?;
    Ok(member_summary(rows, row.change_pct > 0.))
}

fn prior_sessions(agent: &ureq::Agent, date: NaiveDate) -> Result<Vec<NaiveDate>> {
    let daily: Vec<Value> = agent.get(INDEX_DAYS).call()?.into_json()?;
    let days: Vec<NaiveDate> = daily
        .iter()
        .map(|v| {
            v["day"]
                .as_str()
                .context("指数日线缺少日期")?
                .parse()
                .context("指数日期格式无效")
        })
        .collect::<Result<_>>()?;
    ensure!(days.windows(2).all(|p| p[0] < p[1]), "指数日历次序无效");
    let end = days
        .iter()
        .position(|d| *d == date)
        .context("行业行情与指数交易日未对齐")?;
    ensure!(end >= 4, "指数交易日不足");
    Ok(days[end - 4..end].to_vec())
}

fn five_day(history: &Value, previous: &[NaiveDate], current_pct: f64) -> Option<f64> {
    let mut daily = BTreeMap::new();
    for row in history.as_array()? {
        let day: NaiveDate = row["opendate"].as_str()?.parse().ok()?;
        if previous.contains(&day) {
            let ratio = number(&row["avg_changeratio"]).filter(|r| *r >= -1.)?;
            if number(&row["avg_price"])? <= 0. || daily.insert(day, ratio).is_some() {
                return None;
            }
        }
    }
    if previous.len() != 4 || daily.len() != 4 {
        return None;
    }
    let factor = daily
        .values()
        .fold(1. + current_pct / 100., |factor, ratio| {
            factor * (1. + ratio)
        });
    let result = (factor - 1.) * 100.;
    result.is_finite().then_some(result)
}

fn fetch(agent: &ureq::Agent, stamp: DateTime<FixedOffset>) -> Result<MomentumSnapshot> {
    let total = count(&get(agent, "ssc_bkzj_bk?fenlei=0")?)?;
    let rows = pages(
        total,
        |n| {
            get(
                agent,
                &format!("ssl_bkzj_bk?fenlei=0&sort=category&asc=1&page={n}&num=100"),
            )
        },
        "category",
    )?;
    let (covered, mut rows) = ranked(rows);
    ensure!(covered > 0, "新浪未返回有效的行业涨跌幅");
    let previous = prior_sessions(agent, stamp.date_naive()).ok();
    // At most six highlighted industries. Missing details do not invalidate the published daily rank.
    std::thread::scope(|s| {
        for row in &mut rows {
            let previous = &previous;
            s.spawn(move || {
                if let Some(days) = previous {
                    let path = format!(
                        "ssl_bkzj_zjlrqs?bankuai={}&sort=opendate&asc=0&page=1&num=6",
                        row.code
                    );
                    row.five_day_pct = get(agent, &path)
                        .ok()
                        .and_then(|v| five_day(&v, days, row.change_pct));
                }
                row.members = members(agent, row).ok();
            });
        }
    });
    Ok(MomentumSnapshot {
        as_of: stamp,
        covered,
        total,
        rows,
    })
}

pub(crate) fn cached(db: &Connection) -> Result<Option<MomentumSnapshot>> {
    let payload: Option<String> = db
        .query_row(
            "SELECT payload FROM desk_sector_snapshot WHERE id=1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    payload
        .map(|raw| Ok(serde_json::from_str(&raw)?))
        .transpose()
}

fn save(db: &Connection, mut snapshot: MomentumSnapshot) -> Result<MomentumSnapshot> {
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    if let Some(previous) = cached(&tx)? {
        if previous.as_of > snapshot.as_of {
            return Ok(previous);
        }
        if previous.as_of == snapshot.as_of {
            for row in &mut snapshot.rows {
                if let Some(old) = previous
                    .rows
                    .iter()
                    .find(|old| old.code == row.code && old.change_pct == row.change_pct)
                {
                    row.five_day_pct = row.five_day_pct.or(old.five_day_pct);
                    if row.members.is_none() {
                        row.members.clone_from(&old.members);
                    }
                }
            }
        }
    }
    tx.execute(
        "INSERT INTO desk_sector_snapshot (id, as_of, payload) VALUES (1, ?1, ?2)
        ON CONFLICT(id) DO UPDATE SET as_of=excluded.as_of, payload=excluded.payload",
        params![
            snapshot.as_of.timestamp(),
            serde_json::to_string(&snapshot)?
        ],
    )?;
    tx.commit()?;
    Ok(snapshot)
}

pub(crate) fn refresh(db: &Connection) -> Result<MomentumSnapshot> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(4))
        .build();
    let mut stamp = market_clock(&agent)?;
    if let Some(cache) = cached(db)? {
        ensure!(stamp >= cache.as_of, "来源返回了早于本地快照的行情");
        if stamp == cache.as_of
            && cache.covered == cache.total
            && cache
                .rows
                .iter()
                .all(|r| r.five_day_pct.is_some() && r.members.is_some())
        {
            return Ok(cache);
        }
    }
    for _ in 0..2 {
        let snapshot = fetch(&agent, stamp)?;
        let end = market_clock(&agent)?;
        if end == stamp {
            return save(db, snapshot);
        }
        ensure!(end > stamp, "来源更新时间回退，请稍后刷新");
        stamp = end;
    }
    anyhow::bail!("取数期间行情持续更新，请稍后刷新")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::MarketDb;
    use serde_json::json;

    #[test]
    fn ranks_valid_signed_moves_and_checks_directory_coverage() {
        let rows = json!([
            ["a", ".01"],
            ["b", ".03"],
            ["c", "0"],
            ["d", "-.04"],
            ["e", "-.01"],
            ["f", "--"],
            ["g", ".02"],
            ["h", ".015"]
        ]);
        let values: Vec<_> = rows.as_array().unwrap().iter().map(|r|
            json!({"category":r[0],"name":r[0],"cate_type":"0","avg_price":"10","avg_changeratio":r[1]})).collect();
        let (covered, ranked) = ranked(pages(8, |_| Ok(json!(values)), "category").unwrap());
        assert_eq!(covered, 7);
        assert_eq!(
            ranked.iter().map(|r| r.code.as_str()).collect::<Vec<_>>(),
            ["b", "g", "h", "d", "e"]
        );
        assert_eq!(ranked[0].change_pct, 3.);
        assert!(pages(2, |_| Ok(json!([{"x":"a"},{"x":"a"}])), "x").is_err());
        assert!(pages(2, |_| Ok(json!([{"x":"a"}])), "x").is_err());
    }

    #[test]
    fn history_compounds_only_the_four_matching_prior_sessions() {
        let days =
            ["2026-11-25", "2026-11-26", "2026-11-27", "2026-11-30"].map(|s| s.parse().unwrap());
        let rows: Vec<_> = days
            .iter()
            .map(|day| json!({"opendate":day,"avg_changeratio":"0.01","avg_price":12}))
            .collect();
        let mut with_today = rows.clone();
        with_today.push(json!({"opendate":"2026-12-01","avg_changeratio":0.99}));
        let actual = five_day(&json!(with_today), &days, -2.).unwrap();
        assert!((actual - (1.01_f64.powi(4) * 0.98 - 1.) * 100.).abs() < 1e-9);
        assert!(five_day(&json!(&rows[1..]), &days, -2.).is_none());
        with_today.push(rows[1].clone());
        assert!(five_day(&json!(with_today), &days, -2.).is_none());
    }

    #[test]
    fn breadth_excludes_suspensions_and_selects_the_correct_side() {
        let raw = [
            ("sz000001", ".03", 100),
            ("sh600519", "-.04", 50),
            ("sz000002", ".1", 0),
            ("sz000003", "0", 10),
        ];
        let rows: BTreeMap<_, _> = raw
            .into_iter()
            .map(|(k, chg, amt)| {
                (
                    k.into(),
                    json!({"trade":12,"amount":amt,"changeratio":chg,"name":k}),
                )
            })
            .collect();
        let up = member_summary(rows.clone(), true);
        assert_eq!(
            (up.listed, up.traded, up.advancers, up.decliners),
            (4, 3, 1, 1)
        );
        assert_eq!(up.leader.unwrap().symbol, "000001.SZ");
        assert_eq!(
            member_summary(rows, false).leader.unwrap().symbol,
            "600519.SH"
        );
    }

    #[test]
    fn persisted_snapshot_cannot_regress_on_out_of_order_refresh() -> Result<()> {
        let db = Connection::open_in_memory()?;
        MarketDb::init_schema(&db)?;
        assert!(cached(&db)?.is_none());
        for stamp in ["2026-12-01T15:02:27+08:00", "2026-11-30T15:03:00+08:00"] {
            save(
                &db,
                MomentumSnapshot {
                    as_of: stamp.parse()?,
                    covered: 1,
                    total: 2,
                    rows: vec![],
                },
            )?;
        }
        assert_eq!(
            cached(&db)?.unwrap().as_of.date_naive().to_string(),
            "2026-12-01"
        );
        Ok(())
    }

    #[test]
    #[ignore = "uses the public Sina industry feed"]
    fn live_desk_sector_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = MarketDb::open(dir.path())?;
        let snapshot = refresh(&db.conn)?;
        println!("{}", serde_json::to_string_pretty(&snapshot)?);
        ensure!(
            snapshot.covered > 0 && snapshot.covered <= snapshot.total,
            "缺少行业覆盖"
        );
        ensure!(!snapshot.rows.is_empty(), "行情无涨跌");
        ensure!(
            snapshot
                .rows
                .iter()
                .all(|r| r.five_day_pct.is_some()
                    && r.members.as_ref().is_some_and(|m| m.traded > 0)),
            "成分股或五日数据缺失"
        );
        ensure!(
            cached(&MarketDb::open(dir.path())?.conn)?.is_some(),
            "重开后快照不可用"
        );
        Ok(())
    }
}
