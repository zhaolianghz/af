use anyhow::{Context, Result, bail, ensure};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::model::{Bar, BreakoutRules, Date};

mod csv_import;
pub(super) mod live;
pub(crate) mod mcp_study;
mod replay;
mod sample;
#[cfg(test)]
mod tests;

pub(super) use replay::run_pattern;
pub use replay::{check, describe, replay};

const SETS: &str = "data_sets";
const POOLS: &str = "data_pools";
const STRATEGIES: &str = "data_strategies";

pub fn init(db: &Connection) -> Result<()> {
    // The schema and the first study become visible in the same commit. Most
    // read-only IPC calls take this fast path without contending for a writer.
    let ready: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='data_workspace')",
        [],
        |r| r.get(0),
    )?;
    if ready
        && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM data_workspace WHERE id=1)",
            [],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    tx.execute_batch(include_str!("data/schema.sql"))?;
    let seeded: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM data_workspace WHERE id=1)",
        [],
        |r| r.get(0),
    )?;
    if !seeded {
        let (meta, records) = sample::generate();
        let set = save_dataset(&tx, None, meta, &records)?;
        let pool = save_pool(&tx, None, "离线示例股票池", &records.symbols)?;
        let strategy = save_strategy(&tx, None, "放量突破", BreakoutRules::default(), true)?;
        let project = insert_project(&tx, "离线研究项目", &set, &pool, id(&strategy)?)?;
        tx.execute(
            "INSERT INTO data_workspace(id,active,sample_pool,sample_strategy) VALUES(1,?1,?2,?3)",
            params![project, id(&pool)?, id(&strategy)?],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn call(db: &mut Connection, _dir: &Path, op: &str, a: &Value) -> Result<Value> {
    match op {
        "data.import.inspect" => return csv_import::inspect(a),
        "data.import.preview" => return Ok(csv_import::validate(a)?.preview()),
        "data.import.confirm" => {
            let batch = csv_import::validate(a)?;
            batch.ensure_valid()?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = batch.commit(&tx, a)?;
            tx.commit()?;
            return Ok(value);
        }
        "data.sample.csv" => return sample::download(),
        "data.state" | "data.bars" => {
            let tx = db.transaction()?;
            let value = if op == "data.state" {
                state(&tx)?
            } else {
                bars(&tx, a)?
            };
            tx.commit()?;
            return Ok(value);
        }
        _ => {}
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let value = match op {
        "data.project.create" => {
            let current = project(&tx, active_id(&tx)?)?;
            let dataset = version(&tx, SETS, param_or(a, "dataset", &current)?)?;
            let pool = version(&tx, POOLS, param_or(a, "pool", &current)?)?;
            let strategy = param_or(a, "strategy", &current)?;
            version(&tx, STRATEGIES, strategy)?;
            let new_id = insert_project(&tx, title(a)?, &dataset, &pool, strategy)?;
            select_project(&tx, new_id)?
        }
        "data.project.select" => select_project(&tx, id(a)?)?,
        "data.project.update" => update_project(&tx, a)?,
        "data.pool.save" | "data.pool.copy" => {
            let copy = op == "data.pool.copy";
            let base = if copy {
                Some(id(a)?)
            } else {
                optional_id(a, "base")?
            };
            let previous = base
                .map(|id| version(&tx, POOLS, id))
                .transpose()?
                .unwrap_or_default();
            let members = parse_members(if copy {
                &previous["symbols"]
            } else {
                &a["symbols"]
            })?;
            let mut snapshot = json!({"name":title(a)?, "symbols":members});
            if let Some(periods) = a.get("membership").or_else(|| previous.get("membership")) {
                let mut periods: Membership = serde_json::from_value(periods.clone())
                    .context("成分区间应按股票代码列出纳入日与调出日")?;
                if a.get("membership").is_none() {
                    periods.retain(|symbol, _| members.contains(symbol));
                }
                ensure!(
                    periods.len() == members.len(),
                    "各期股票池的每只股票都须提供成分区间"
                );
                for symbol in &members {
                    let ranges = periods
                        .get_mut(symbol)
                        .with_context(|| format!("{symbol} 缺少成分区间"))?;
                    ensure!(!ranges.is_empty(), "{symbol} 缺少成分区间");
                    ranges.sort();
                    for (i, (start, end)) in ranges.iter().enumerate() {
                        parse_date(start)?;
                        if let Some(end) = end {
                            parse_date(end)?;
                            ensure!(start < end, "调出日须晚于纳入日");
                        }
                        ensure!(
                            i == 0 || ranges[i - 1].1.as_ref().is_some_and(|e| e <= start),
                            "{symbol} 成分区间重叠"
                        );
                    }
                }
                snapshot["membership"] = json!(periods);
            }
            insert_version(&tx, POOLS, if copy { None } else { base }, snapshot)?
        }
        "data.strategy.save" => save_strategy(
            &tx,
            optional_id(a, "base")?,
            title(a)?,
            parse_rules(&a["rules"])?,
            false,
        )?,
        "data.strategy.from_template" => {
            let key = a["template"].as_str().context("请选择研究模板")?;
            let template = strategy_templates()
                .into_iter()
                .find(|t| t["key"] == key)
                .context("未知研究模板")?;
            let rules = parse_rules(&template["rules"])?;
            let draft = insert_version(
                &tx,
                STRATEGIES,
                None,
                json!({
                    "name": template["name"], "template": key, "rules": rules,
                    "published": false, "trial": false
                }),
            )?;
            update_project(&tx, &json!({"id":id(a)?, "strategy":id(&draft)?}))?
        }
        "data.strategy.publish" => {
            let strategy = version(&tx, STRATEGIES, id(a)?)?;
            ensure!(
                strategy["trial"] == true,
                "请先用该版本的保存参数完成一次完整试跑"
            );
            tx.execute("UPDATE data_strategies SET snapshot=json_set(snapshot,'$.published',json('true')) WHERE id=?1", [id(a)?])?;
            version(&tx, STRATEGIES, id(a)?)?
        }
        "data.sample.reset" => {
            let (pool, seed): (i64, i64) = tx.query_row(
                "SELECT sample_pool,(SELECT MAX(id) FROM data_sets WHERE json_extract(snapshot,'$.source')='sample') FROM data_workspace WHERE id=1",
                [], |r| Ok((r.get(0)?,r.get(1)?)))?;
            let (meta, records) = sample::generate();
            let set = save_dataset(&tx, Some(seed), meta, &records)?;
            update_project(
                &tx,
                &json!({"id":a["project"],"dataset":set["id"],"pool":pool}),
            )?;
            set
        }
        _ => bail!("未知数据操作 {op}"),
    };
    tx.commit()?;
    Ok(value)
}

pub fn rules(db: &Connection, strategy: i64) -> Result<Value> {
    Ok(version(db, STRATEGIES, strategy)?["rules"].clone())
}

pub fn mark_trial(db: &Connection, strategy: i64, trial_rules: &Value) -> Result<()> {
    if parse_rules(&rules(db, strategy)?)? == parse_rules(trial_rules)? {
        db.execute("UPDATE data_strategies SET snapshot=json_set(snapshot,'$.trial',json('true')) WHERE id=?1 AND json_extract(snapshot,'$.trial')=0", [strategy])?;
    }
    Ok(())
}

fn parse_rules(value: &Value) -> Result<BreakoutRules> {
    serde_json::from_value::<BreakoutRules>(value.clone())
        .context("策略需要整数窗口 N、M 和数值倍数 K")?
        .validate()
}

fn title(a: &Value) -> Result<&str> {
    let value = a["name"].as_str().unwrap_or_default().trim();
    ensure!(!value.is_empty(), "请填写名称");
    Ok(value)
}

fn id(a: &Value) -> Result<i64> {
    required_id(a, "id")
}

fn required_id(a: &Value, key: &str) -> Result<i64> {
    optional_id(a, key)?.with_context(|| format!("缺少标识 {key}"))
}

fn optional_id(a: &Value, key: &str) -> Result<Option<i64>> {
    if a[key].is_null() {
        return Ok(None);
    }
    Ok(Some(
        a[key]
            .as_i64()
            .filter(|id| *id > 0)
            .with_context(|| format!("无效标识 {key}"))?,
    ))
}

fn param_or(a: &Value, key: &str, fallback: &Value) -> Result<i64> {
    Ok(optional_id(a, key)?.unwrap_or(required_id(fallback, key)?))
}

fn version_row(r: &Row<'_>) -> rusqlite::Result<(i64, i64, i64, String)> {
    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
}

fn unpack((id, family, version, snapshot): (i64, i64, i64, String)) -> Result<Value> {
    let mut v: Value = serde_json::from_str(&snapshot)?;
    v["id"] = json!(id);
    v["family"] = json!(family);
    v["version"] = json!(version);
    Ok(v)
}

fn version(db: &Connection, table: &str, id: i64) -> Result<Value> {
    let sql = format!("SELECT id,COALESCE(family,id),version,snapshot FROM {table} WHERE id=?1");
    let row = db.query_row(&sql, [id], version_row).optional()?;
    let label = match table {
        SETS => "数据集",
        POOLS => "股票池",
        _ => "策略",
    };
    unpack(row.with_context(|| format!("{label}版本 {id} 不存在"))?)
}

fn versions(db: &Connection, table: &str) -> Result<Vec<Value>> {
    let sql = format!("SELECT id,COALESCE(family,id),version,snapshot FROM {table} ORDER BY id");
    let mut stmt = db.prepare(&sql)?;
    stmt.query_map([], version_row)?
        .map(|r| unpack(r?))
        .collect()
}

fn insert_version(
    db: &Connection,
    table: &str,
    base: Option<i64>,
    mut snapshot: Value,
) -> Result<Value> {
    let (family, number) = if let Some(base) = base {
        let family = required_id(&version(db, table, base)?, "family")?;
        let number: i64 = db.query_row(
            &format!("SELECT MAX(version)+1 FROM {table} WHERE COALESCE(family,id)=?1"),
            [family],
            |r| r.get(0),
        )?;
        (Some(family), number)
    } else {
        (None, 1)
    };
    snapshot["created_at"] = json!(Utc::now().to_rfc3339());
    db.execute(
        &format!("INSERT INTO {table}(family,version,snapshot) VALUES(?1,?2,?3)"),
        params![family, number, serde_json::to_string(&snapshot)?],
    )?;
    version(db, table, db.last_insert_rowid())
}

fn save_strategy(
    db: &Connection,
    base: Option<i64>,
    name: &str,
    rules: BreakoutRules,
    builtin: bool,
) -> Result<Value> {
    insert_version(
        db,
        STRATEGIES,
        base,
        json!({"name":name,"rules":rules,"published":builtin,"trial":builtin}),
    )
}

fn ticker(value: &str, exchange: Option<&str>) -> Result<String> {
    let s = value.trim().to_ascii_uppercase();
    let exchange = exchange.map(|v| v.trim().to_ascii_uppercase());
    let suffix = exchange.as_deref().filter(|s| !s.is_empty());
    let (code, ex) = if let Some((code, ex)) = s.split_once('.') {
        (code, ex)
    } else if s.starts_with("SH") || s.starts_with("SZ") || s.starts_with("BJ") {
        (&s[2..], &s[..2])
    } else {
        (
            s.as_str(),
            suffix.context("代码应带交易所后缀，如 600001.SH，或映射交易所列")?,
        )
    };
    ensure!(suffix.is_none_or(|v| v == ex), "代码和交易所列不一致");
    ensure!(
        code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
        "证券代码应为六位数字"
    );
    ensure!(
        matches!(ex, "SH" | "SZ" | "BJ"),
        "未知交易所 {ex}，应为 SH、SZ 或 BJ"
    );
    let valid_exchange = match ex {
        "SH" => code.starts_with('6') || code.starts_with("900"),
        "SZ" => code.starts_with(['0', '2', '3']),
        "BJ" => code.starts_with(['4', '8']) || code.starts_with("920"),
        _ => false,
    };
    ensure!(valid_exchange, "代码 {code} 与交易所 {ex} 不匹配");
    Ok(format!("{code}.{ex}"))
}

fn parse_members(value: &Value) -> Result<Vec<String>> {
    let mut seen = BTreeSet::new();
    let mut members = Vec::new();
    for s in value.as_array().context("股票池成员应为有序代码列表")? {
        let symbol = ticker(s.as_str().context("无效股票代码")?, None)?;
        if seen.insert(symbol.clone()) {
            members.push(symbol);
        }
    }
    ensure!(!members.is_empty(), "请至少添加一个股票池成员");
    Ok(members)
}

type Membership = BTreeMap<String, Vec<(String, Option<String>)>>;

fn save_pool(db: &Connection, base: Option<i64>, name: &str, members: &[String]) -> Result<Value> {
    insert_version(db, POOLS, base, json!({"name":name,"symbols":members}))
}

fn parse_date(s: &str) -> Result<Date> {
    let d = Date::parse_from_str(s, "%Y-%m-%d").context("日期应为有效的 YYYY-MM-DD")?;
    ensure!(
        s.len() == 10 && d.format("%Y-%m-%d").to_string() == s,
        "日期应为 YYYY-MM-DD"
    );
    Ok(d)
}

#[derive(Clone, Debug)]
struct Record {
    suspended: bool,
    open: Option<f64>,
    high: Option<f64>,
    low: Option<f64>,
    close: Option<f64>,
    volume: Option<f64>,
    line: Option<usize>,
    raw: Value,
}

#[derive(Default)]
struct Records {
    symbols: Vec<String>,
    names: BTreeMap<String, String>,
    days: BTreeSet<String>,
    rows: BTreeMap<(String, String), Record>,
}

impl Records {
    fn counts(&self) -> (usize, usize, usize) {
        let suspended = self.rows.values().filter(|r| r.suspended).count();
        let valid = self.rows.len() - suspended;
        let gap = (self.days.len() * self.symbols.len()).saturating_sub(self.rows.len());
        (valid, suspended, gap)
    }
}

fn save_dataset(
    db: &Connection,
    base: Option<i64>,
    mut meta: Value,
    data: &Records,
) -> Result<Value> {
    if let Some(id) = base {
        ensure!(
            version(db, SETS, id)?["source"] == meta["source"],
            "新版本必须与原数据集来源类型一致"
        );
    }
    let (valid, suspended, gap) = data.counts();
    meta["symbols"] = json!(data.symbols);
    meta["names"] = json!(data.names);
    meta["days"] = json!(data.days);
    meta["as_of"] = json!(data.days.last());
    meta["price_unit"] = json!("yuan");
    meta["volume_unit"] = json!("shares");
    meta["coverage"] =
        json!({"records":data.rows.len(),"valid":valid,"suspended":suspended,"gap":gap});
    let set = insert_version(db, SETS, base, meta)?;
    let set_id = id(&set)?;
    let mut stmt = db.prepare("INSERT INTO data_bars(dataset,symbol,day,suspended,open,high,low,close,volume,line,raw) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)")?;
    for ((symbol, day), r) in &data.rows {
        let raw = (!r.raw.is_null())
            .then(|| serde_json::to_string(&r.raw))
            .transpose()?;
        stmt.execute(params![
            set_id,
            symbol,
            day,
            r.suspended,
            r.open,
            r.high,
            r.low,
            r.close,
            r.volume,
            r.line,
            raw
        ])?;
    }
    Ok(set)
}

fn project_row(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(
        json!({"id":row.get::<_,i64>(0)?,"name":row.get::<_,String>(1)?,"dataset":row.get::<_,i64>(2)?,
        "pool":row.get::<_,i64>(3)?,"strategy":row.get::<_,i64>(4)?,"date":row.get::<_,String>(5)?,
        "symbol":row.get::<_,String>(6)?,"run":row.get::<_,Option<i64>>(7)?}),
    )
}

fn active_id(db: &Connection) -> Result<i64> {
    Ok(
        db.query_row("SELECT active FROM data_workspace WHERE id=1", [], |r| {
            r.get(0)
        })?,
    )
}

pub(super) fn project_id(db: &Connection, requested: Option<i64>) -> Result<i64> {
    match requested {
        Some(id) => db
            .query_row("SELECT id FROM data_projects WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()?
            .context("研究项目不存在"),
        None => active_id(db),
    }
}

pub(super) fn project(db: &Connection, id: i64) -> Result<Value> {
    db.query_row(
        "SELECT id,name,dataset,pool,strategy,date,symbol,run FROM data_projects WHERE id=?1",
        [id],
        project_row,
    )
    .optional()?
    .context("研究项目不存在")
}

fn select_project(db: &Connection, id: i64) -> Result<Value> {
    let selected = project(db, id)?;
    db.execute("UPDATE data_workspace SET active=?1 WHERE id=1", [id])?;
    Ok(selected)
}

fn insert_project(
    db: &Connection,
    name: &str,
    dataset: &Value,
    pool: &Value,
    strategy: i64,
) -> Result<i64> {
    let date = dataset["as_of"].as_str().context("数据集缺少交易日")?;
    let symbol = pool["symbols"][0].as_str().context("股票池为空")?;
    db.execute("INSERT INTO data_projects(name,dataset,pool,strategy,date,symbol) VALUES(?1,?2,?3,?4,?5,?6)",
        params![name,id(dataset)?,id(pool)?,strategy,date,symbol])?;
    Ok(db.last_insert_rowid())
}

fn update_project(db: &Connection, a: &Value) -> Result<Value> {
    let project_id = project_id(db, optional_id(a, "id")?)?;
    let current = project(db, project_id)?;
    let dataset = version(db, SETS, param_or(a, "dataset", &current)?)?;
    let pool = version(db, POOLS, param_or(a, "pool", &current)?)?;
    let strategy = param_or(a, "strategy", &current)?;
    version(db, STRATEGIES, strategy)?;
    let new_set = dataset["id"] != current["dataset"];
    let new_pool = pool["id"] != current["pool"];
    let date = a
        .get("date")
        .or_else(|| (!new_set).then_some(&current["date"]))
        .unwrap_or(&dataset["as_of"]);
    ensure!(
        dataset["days"].as_array().is_some_and(|d| d.contains(date)),
        "所选日期不在数据集日历中"
    );
    let symbol_default = if new_set || new_pool {
        &pool["symbols"][0]
    } else {
        &current["symbol"]
    };
    let symbol = a.get("symbol").unwrap_or(symbol_default);
    ensure!(
        pool["symbols"]
            .as_array()
            .is_some_and(|v| v.contains(symbol)),
        "所选证券不在股票池版本中"
    );
    let run = if a.get("run").is_some()
        || new_set
        || new_pool
        || strategy != required_id(&current, "strategy")?
    {
        optional_id(a, "run")?
    } else {
        optional_id(&current, "run")?
    };
    let name = if a.get("name").is_some() {
        title(a)?
    } else {
        current["name"].as_str().unwrap_or_default()
    };
    db.execute("UPDATE data_projects SET name=?2,dataset=?3,pool=?4,strategy=?5,date=?6,symbol=?7,run=?8 WHERE id=?1",
        params![project_id,name,id(&dataset)?,id(&pool)?,strategy,date.as_str(),symbol.as_str(),run])?;
    project(db, project_id)
}

fn strategy_templates() -> [Value; 3] {
    [
        json!({"key":"breakout-20-v1", "name":"20 日突破 · 短期放量",
            "rules": BreakoutRules::default(),
            "idea":"检验突破近一个月前高时，当日成交量能否达到前一周均量的两倍。"}),
        json!({"key":"volume-20-v1", "name":"20 日突破 · 月均量确认",
            "rules":{"n":20,"m":20,"k":1.5},
            "idea":"固定 20 日前高，把放量基准改为前 20 日均量的 1.5 倍，观察哪些信号发生变化。"}),
        json!({"key":"channel-55-v1", "name":"55 日突破 · 短期放量",
            "rules":{"n":55,"m":5,"k":2.0},
            "idea":"沿用短期放量条件，把前高窗口拉长到 55 日，观察哪些短期新高仍能入选。"}),
    ]
}

fn state(db: &Connection) -> Result<Value> {
    let mut stmt = db.prepare(
        "SELECT id,name,dataset,pool,strategy,date,symbol,run FROM data_projects ORDER BY id",
    )?;
    let projects = stmt
        .query_map([], project_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(
        json!({"active":project(db,active_id(db)?)?,"projects":projects,"datasets":versions(db,SETS)?,
        "pools":versions(db,POOLS)?,"strategies":versions(db,STRATEGIES)?,"strategy_templates":strategy_templates()}),
    )
}

fn bars(db: &Connection, a: &Value) -> Result<Value> {
    let set_id = required_id(a, "dataset")?;
    let set = version(db, SETS, set_id)?;
    let symbol = ticker(a["symbol"].as_str().context("请选择证券")?, None)?;
    let days = set["days"].as_array().context("缺少交易日历")?;
    let start = a["start"]
        .as_str()
        .unwrap_or(days.first().and_then(Value::as_str).unwrap_or(""));
    let end = a["end"]
        .as_str()
        .unwrap_or(set["as_of"].as_str().unwrap_or(""));
    parse_date(start)?;
    parse_date(end)?;
    ensure!(start <= end, "结束日早于起始日");
    let limit = if a.get("limit").is_some() {
        a["limit"].as_u64().context("时间窗应为非负整数")? as usize
    } else {
        days.len()
    };
    let from = days.partition_point(|d| d.as_str().unwrap_or("") < start);
    let to = days.partition_point(|d| d.as_str().unwrap_or("") <= end);
    let slice = &days[from.max(to.saturating_sub(limit))..to];
    let mut out = BTreeMap::new();
    if let (Some(first), Some(last)) = (slice.first(), slice.last()) {
        let mut stmt=db.prepare("SELECT day,suspended,open,high,low,close,volume,line,raw FROM data_bars WHERE dataset=?1 AND symbol=?2 AND day BETWEEN ?3 AND ?4 ORDER BY day")?;
        let mut rows = stmt.query(params![set_id, symbol, first.as_str(), last.as_str()])?;
        while let Some(r) = rows.next()? {
            let day: String = r.get(0)?;
            let raw: Option<String> = r.get(8)?;
            let raw = raw.map(|v| serde_json::from_str::<Value>(&v)).transpose()?;
            out.insert(day.clone(),json!({"symbol":symbol,"date":day,"status":if r.get::<_,bool>(1)? {"suspended"}else{"ok"},
                "open":r.get::<_,Option<f64>>(2)?,"high":r.get::<_,Option<f64>>(3)?,"low":r.get::<_,Option<f64>>(4)?,
                "close":r.get::<_,Option<f64>>(5)?,"volume":r.get::<_,Option<f64>>(6)?,"line":r.get::<_,Option<usize>>(7)?,"raw":raw}));
        }
    }
    let rows:Vec<_>=slice.iter().map(|d|out.remove(d.as_str().unwrap_or_default()).unwrap_or_else(||json!({
        "symbol":symbol,"date":d,"status":"gap","high":null,"close":null,"volume":null,"open":null,"low":null
    }))).collect();
    Ok(
        json!({"dataset":set_id,"symbol":symbol,"source":set["source"],"adjust":set["adjust"],"ohlc":set["ohlc"],
        "price_unit":set["price_unit"],"volume_unit":set["volume_unit"],"rows":rows}),
    )
}
