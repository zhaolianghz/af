use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use rusqlite::Connection;
use serde_json::{Value, json};
use tempfile::NamedTempFile;

use super::super::data;
use super::graph::Node;

fn rows(v: &Value) -> Result<&[Value]> {
    v["rows"]
        .as_array()
        .map(Vec::as_slice)
        .context("产物缺少证券明细")
}

fn days(v: &Value) -> Result<&[Value]> {
    v["days"]
        .as_array()
        .map(Vec::as_slice)
        .context("产物缺少交易日")
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn valid(v: &Value) -> bool {
    matches!(v["status"].as_str(), Some("hit" | "miss"))
}

pub(super) fn differences(a: &Value, b: &Value) -> Vec<&'static str> {
    let mut diff: Vec<_> = ["dataset", "pool", "start", "end", "coverage"]
        .into_iter()
        .filter(|k| a["context"][k] != b["context"][k])
        .collect();
    diff.extend(
        ["source", "adjust", "symbols", "price_unit", "volume_unit"]
            .into_iter()
            .filter(|k| a[k] != b[k]),
    );
    if let (Some(ad), Some(bd)) = (a["days"].as_array(), b["days"].as_array())
        && (ad.len() != bd.len() || ad.iter().zip(bd).any(|(x, y)| x["date"] != y["date"]))
    {
        diff.push("calendar");
    }
    diff
}

pub(super) fn compare(a: &Value, b: &Value) -> Result<Value> {
    let diff = differences(a, b);
    if !diff.is_empty() {
        return Ok(json!({"comparable":false,"differences":diff}));
    }
    let mut by_day = Vec::new();
    let (mut added, mut removed, mut common) = (0, 0, 0);
    for (left, right) in days(a)?.iter().zip(days(b)?) {
        let b_rows: HashMap<_, _> = rows(right)?
            .iter()
            .map(|r| (text(&r["symbol"]), r))
            .collect();
        let (mut plus, mut minus, mut same, mut details) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut shared = 0;
        for ra in rows(left)? {
            let symbol = text(&ra["symbol"]);
            let rb = b_rows.get(symbol).context("两支产物的证券成员不一致")?;
            let change = if valid(ra) && valid(rb) {
                shared += 1;
                match (text(&ra["status"]), text(&rb["status"])) {
                    ("hit", "hit") => {
                        same.push(symbol);
                        "common"
                    }
                    ("miss", "hit") => {
                        plus.push(symbol);
                        "added"
                    }
                    ("hit", "miss") => {
                        minus.push(symbol);
                        "removed"
                    }
                    _ => "unchanged",
                }
            } else {
                "unavailable"
            };
            details.push(json!({"symbol":symbol,"change":change,"a":ra,"b":rb}));
        }
        added += plus.len();
        removed += minus.len();
        common += same.len();
        by_day.push(json!({"date":left["date"],"added":plus,"removed":minus,"common":same,
            "valid_a":left["valid"],"valid_b":right["valid"],"hits_a":left["hits"],"hits_b":right["hits"],"shared_valid":shared,"rows":details}));
    }
    Ok(
        json!({"comparable":true,"context":a["context"],"context_a":a["context"],"context_b":b["context"],
        "rules_a":a["rules"],"rules_b":b["rules"],"source":a["source"],"adjust":a["adjust"],
        "filename":a["filename"],"digest":a["digest"],"captured_at":a["captured_at"],
        "endpoint":a["endpoint"],"history_tool":a["history_tool"],
        "price_unit":a["price_unit"],"volume_unit":a["volume_unit"],"as_of":a["as_of"],"symbols":a["symbols"],
        "partial":a["partial"]==true || b["partial"]==true,"days":by_day,
        "totals":{"added":added,"removed":removed,"common":common}}),
    )
}

fn evidence(
    row: &Value,
    rules: &Value,
    bars: &[Value],
    day: &str,
    dataset: &Value,
    run: i64,
    node: &str,
) -> Value {
    let start = text(&row["price_start"]);
    let last = text(&row["previous_date"]);
    let highs: Vec<_> = bars
        .iter()
        .filter(|b| {
            let d = text(&b["date"]);
            !start.is_empty()
                && d >= start
                && d <= last
                && b["high"].is_number()
                && b["high"] == row["previous_high"]
        })
        .map(|b| &b["date"])
        .collect();
    let actual = bars.iter().find(|b| b["date"] == day);
    let actual = actual.map(|b| {
        json!({"date":b["date"],"status":b["status"],"high":b["high"],
        "close":b["close"],"volume":b["volume"],"line":b["line"]})
    });
    json!({"run":run,"node":node,"dataset":dataset,"symbol":row["symbol"],"date":day,"record":actual,
        "price_start":row["price_start"],"volume_start":row["volume_start"],"previous_date":row["previous_date"],
        "window_start":row["window_start"],"previous_high_dates":highs,"previous_high_date":row["previous_high_date"],"n":rules["n"],"m":rules["m"],"missing_dates":row["missing_dates"]})
}

fn explanation(row: &Value, rules: &Value, ev: Value) -> Value {
    let conditions = if let Some(checks) = row["checks"].as_array() {
        checks.clone()
    } else if valid(row) {
        vec![
            json!({"field":"price","label":"收盘价突破前高","actual":row["close"],"operator":">",
                "threshold":row["previous_high"],"passed":row["price_pass"],"unit":"元"}),
            json!({"field":"volume","label":"成交量达到倍数且历史均量大于零","actual":row["volume"],"operator":">=",
                "threshold":row["volume_threshold"],"average":row["average_volume"],"k":rules["k"],
                "average_positive":row["average_volume"].as_f64().is_some_and(|x|x>0.0),
                "passed":row["volume_pass"],"unit":"股"}),
        ]
    } else {
        vec![]
    };
    json!({"symbol":row["symbol"],"status":row["status"],"reason":row["reason"],"rules":rules,
        "volume_ratio":row["volume_ratio"],"conditions":conditions,"evidence":ev})
}

pub(super) fn explain(
    db: &mut Connection,
    dir: &Path,
    run: i64,
    n: &Node,
    src: &Value,
    poll: &dyn Fn() -> Result<()>,
) -> Result<Value> {
    let date = n.params["date"]
        .as_str()
        .or_else(|| src["as_of"].as_str())
        .context("请选择解释交易日")?;
    let day = days(src)?
        .iter()
        .find(|d| d["date"] == date)
        .ok_or_else(|| anyhow!("交易日 {date} 不在本次回放区间"))?;
    let focus = n.params["symbol"].as_str();
    let is_comparison = src["comparable"] == true;
    let valid_count = if is_comparison {
        &day["shared_valid"]
    } else {
        &day["valid"]
    };
    let hits = if is_comparison {
        &day["hits_b"]
    } else {
        &day["hits"]
    };
    let mut out = Vec::new();
    for r in rows(day)? {
        let selected = match focus {
            Some(symbol) => r["symbol"] == symbol,
            None if valid_count.as_u64() == Some(0) => true,
            None if is_comparison => r["a"]["status"] == "hit" || r["b"]["status"] == "hit",
            None => r["status"] == "hit",
        };
        if !selected {
            continue;
        }
        poll()?;
        let bars = data::call(
            db,
            dir,
            "data.bars",
            &json!({"dataset":src["context"]["dataset"],"symbol":r["symbol"],"end":date,"limit":121}),
        )?;
        let bars = rows(&bars)?;
        let side = |row: &Value, rules: &Value| {
            explanation(
                row,
                rules,
                evidence(
                    row,
                    rules,
                    bars,
                    date,
                    &src["context"]["dataset"],
                    run,
                    &n.inputs["result"],
                ),
            )
        };
        if is_comparison {
            let left = side(&r["a"], &src["rules_a"]);
            let right = side(&r["b"], &src["rules_b"]);
            let mut item = right.clone();
            item["a"] = left;
            item["b"] = right;
            item["change"] = r["change"].clone();
            out.push(item);
        } else {
            out.push(side(r, &src["rules"]));
        }
    }
    if let Some(symbol) = focus
        && out.is_empty()
    {
        if src["hits_only"] == true {
            bail!("入选明细中没有 {symbol}；请以全部证券明细运行心法以解释落选原因");
        }
        bail!("所选证券 {symbol} 不在本次交易日的股票池中");
    }
    Ok(
        json!({"date":date,"symbol":focus,"context":src["context"],"source":src["source"],"adjust":src["adjust"],
        "price_unit":src["price_unit"],"volume_unit":src["volume_unit"],"valid":valid_count,
        "hits":hits,"partial":src["partial"],"rows":out}),
    )
}

fn source_label(v: &Value) -> &'static str {
    match v["source"].as_str() {
        Some("sample") => "合成示例",
        Some("import") => "本地导入",
        Some("cli") => "本机 CLI",
        Some("http") => "自定义 HTTP",
        Some("hithink") => "同花顺 API",
        Some("hithink_mcp") => "同花顺 MCP",
        Some("mcp") => "自定义 MCP",
        _ => "本地数据",
    }
}

fn display(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        _ => v.to_string(),
    }
}

pub(super) fn markdown(run: i64, node: &str, v: &Value) -> Result<String> {
    let c = &v["context"];
    if let Some(pattern) = v["pattern"].as_str() {
        let mut md = format!(
            "# {pattern}复盘 · v{}\n\n运行 #{run} · 节点 {node} · {} · 数据集 #{} · 股票池 #{} · {} 至 {} · 复权 {}。\n",
            v["pattern_version"],
            source_label(v),
            c["dataset"],
            c["pool"],
            text(&c["start"]),
            text(&c["end"]),
            text(&v["adjust"])
        );
        for key in ["t1", "t5"] {
            let f = &v["follow_up"][key];
            writeln!(
                md,
                "\n{} 收盘高于{} {} / {} 个可观察信号。未到期 {}，停牌 {}，缺行情 {}。",
                key.to_uppercase(),
                text(&v["reference_label"]),
                f["above_reference"],
                f["observed"],
                f["pending"],
                f["suspended"],
                f["gap"]
            )?;
        }
        if let Some(years) = v["performance"].as_array() {
            md.push_str("\n| 信号年份 | 观察期 | 有效数 | 胜率 | 平均涨跌幅 | 剔除贡献前五 | 剔除贡献前十 | 个股等权 |\n|---|---|---:|---:|---:|---:|---:|---:|\n");
            let percent = |value: &Value| {
                value
                    .as_f64()
                    .map(|v| format!("{:.3}%", v * 100.))
                    .unwrap_or_else(|| "—".into())
            };
            for year in years {
                for (key, label) in [("t1", "T+1"), ("t5", "T+5")] {
                    let s = &year[key];
                    writeln!(
                        md,
                        "| {} | {label} | {} | {} | {} | {} | {} | {} |",
                        text(&year["year"]),
                        s["observed"],
                        percent(&s["win_rate"]),
                        percent(&s["mean"]),
                        percent(&s["without_top5"]),
                        percent(&s["without_top10"]),
                        percent(&s["stock_equal_mean"])
                    )?;
                }
            }
        }
        md.push_str(
            "\n| 交易日 | 入选 / 有效 | 停牌 / 历史不足 / 缺口 | 入选证券 |\n|---|---|---|---|\n",
        );
        for day in days(v)? {
            let hits = rows(day)?
                .iter()
                .filter(|r| r["status"] == "hit")
                .map(|r| text(&r["symbol"]))
                .collect::<Vec<_>>();
            writeln!(
                md,
                "| {} | {} / {} | {} / {} / {} | {} |",
                text(&day["date"]),
                day["hits"],
                day["valid"],
                day["suspended"],
                day["short"],
                day["gap"],
                hits.join("、")
            )?;
        }
        return Ok(md);
    }
    let mut md = format!(
        "# 盘后研究复盘\n\n运行 #{run} · 节点 {node} · {}\n\n研究区间 {} 至 {}，数据截至 {}。\n\n数据集版本 #{}，股票池版本 #{}，策略版本 #{}。价格单位为元，成交量单位为股。复权口径 {}，覆盖口径 {}。\n\n",
        source_label(v),
        text(&c["start"]),
        text(&c["end"]),
        text(&v["as_of"]),
        c["dataset"],
        c["pool"],
        c["strategy"],
        text(&v["adjust"]),
        text(&c["coverage"])
    );
    writeln!(
        md,
        "快照采集时间 {}。运行开始时间 {}。",
        text(&v["captured_at"]),
        text(&v["report_time"])
    )?;
    if v["source"] == "import" {
        writeln!(
            md,
            "导入文件 {}，摘要 {}。",
            text(&v["filename"]),
            text(&v["digest"])
        )?;
    } else if let Some(endpoint) = v["endpoint"].as_str() {
        writeln!(
            md,
            "MCP 行情服务 {endpoint}，历史日线工具 {}，数据摘要 {}。",
            text(&v["history_tool"]),
            text(&v["digest"])
        )?;
    }
    md.push('\n');
    if v["partial"] == true {
        md.push_str("本次部分覆盖，缺少数据的证券日不计入有效分母。\n\n");
    }
    if v["comparable"] == true {
        writeln!(md, "策略 A {}，策略 B {}。\n", v["rules_a"], v["rules_b"])?;
        md.push_str("|交易日|共同有效|新增|退出|共同入选|\n|---|---:|---|---|---|\n");
        for d in days(v)? {
            let names = |k: &str| {
                d[k].as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("、")
            };
            writeln!(
                md,
                "|{}|{}|{}|{}|{}|",
                text(&d["date"]),
                d["shared_valid"],
                names("added"),
                names("removed"),
                names("common")
            )?;
        }
    } else {
        writeln!(
            md,
            "冻结规则 N={}，M={}，K={}。\n",
            v["rules"]["n"], v["rules"]["m"], v["rules"]["k"]
        )?;
        md.push_str(
            "|交易日|入选 / 有效|停牌|历史不足|未知缺口|入选标的|\n|---|---|---:|---:|---:|---|\n",
        );
        for d in days(v)? {
            let hits = rows(d)?
                .iter()
                .filter(|r| r["status"] == "hit")
                .filter_map(|r| r["symbol"].as_str())
                .collect::<Vec<_>>()
                .join("、");
            writeln!(
                md,
                "|{}|{} / {}|{}|{}|{}|{}|",
                text(&d["date"]),
                d["hits"],
                d["valid"],
                d["suspended"],
                d["short"],
                d["gap"],
                hits
            )?;
        }
        let series = days(v)?;
        if series.len() > 1 {
            let prev: HashMap<_, _> = rows(&series[series.len() - 2])?
                .iter()
                .map(|r| (text(&r["symbol"]), r))
                .collect();
            let mut plus = Vec::new();
            let mut minus = Vec::new();
            for r in rows(&series[series.len() - 1])? {
                let sym = text(&r["symbol"]);
                if let Some(p) = prev.get(sym) {
                    match (text(&p["status"]), text(&r["status"])) {
                        ("miss", "hit") => plus.push(sym),
                        ("hit", "miss") => minus.push(sym),
                        _ => {}
                    }
                }
            }
            writeln!(
                md,
                "\n截至日与上一个交易日相比，新增 {} 只（{}），退出 {} 只（{}）。",
                plus.len(),
                plus.join("、"),
                minus.len(),
                minus.join("、")
            )?;
        }
        if let Some(d) = series.last() {
            md.push_str("\n### 截至日判定依据\n\n|证券|状态|收盘 / 前高（元）|当日量 / 前均量（股）|量比|说明|\n|---|---|---|---|---|---|\n");
            for r in rows(d)? {
                writeln!(
                    md,
                    "|{}|{}|{} / {}|{} / {}|{}|{}|",
                    text(&r["symbol"]),
                    status(&r["status"]),
                    display(&r["close"]),
                    display(&r["previous_high"]),
                    display(&r["volume"]),
                    display(&r["average_volume"]),
                    display(&r["volume_ratio"]),
                    text(&r["reason"])
                )?;
            }
        }
    }
    writeln!(
        md,
        "\n证据定位：工作台 → 任务与档案 → 运行 #{run} → 节点 {node}。"
    )?;
    Ok(md)
}

fn status(v: &Value) -> &str {
    match v.as_str() {
        Some("hit") => "入选",
        Some("miss") => "落选",
        Some("short") => "历史不足",
        Some("gap") => "数据缺口",
        Some("suspended") => "停牌",
        _ => "",
    }
}

fn csv_row(w: &mut impl Write, row: impl IntoIterator<Item = String>) -> Result<()> {
    for (i, s) in row.into_iter().enumerate() {
        if i > 0 {
            w.write_all(b",")?;
        }
        if s.contains([',', '"', '\r', '\n']) {
            write!(w, "\"{}\"", s.replace('"', "\"\""))?;
        } else {
            w.write_all(s.as_bytes())?;
        }
    }
    w.write_all(b"\r\n")?;
    Ok(())
}

fn csv(w: &mut impl Write, run: i64, node: &str, v: &Value) -> Result<()> {
    let c = &v["context"];
    if v["pattern"].is_string() {
        csv_row(
            w,
            [
                "run",
                "node",
                "pattern",
                "version",
                "source",
                "dataset",
                "pool",
                "adjust",
                "as_of",
                "date",
                "symbol",
                "status",
                "reason",
                "window_start",
                "previous_date",
                "close",
                "reference",
                "checks",
                "t1",
                "t5",
            ]
            .into_iter()
            .map(String::from),
        )?;
        for day in days(v)? {
            for row in rows(day)? {
                csv_row(
                    w,
                    [
                        run.to_string(),
                        node.into(),
                        display(&v["pattern"]),
                        display(&v["pattern_version"]),
                        display(&v["source"]),
                        display(&c["dataset"]),
                        display(&c["pool"]),
                        display(&v["adjust"]),
                        display(&c["end"]),
                        display(&day["date"]),
                        display(&row["symbol"]),
                        display(&row["status"]),
                        display(&row["reason"]),
                        display(&row["window_start"]),
                        display(&row["previous_date"]),
                        display(&row["close"]),
                        display(&row["reference"]),
                        display(&row["checks"]),
                        display(&row["t1"]),
                        display(&row["t5"]),
                    ],
                )?;
            }
        }
        return Ok(());
    }
    let columns = [
        "run",
        "node",
        "source",
        "source_label",
        "dataset",
        "pool",
        "strategy",
        "start",
        "as_of",
        "date",
        "side",
        "change",
        "valid",
        "hits",
        "symbol",
        "status",
        "n",
        "m",
        "k",
        "close",
        "previous_high",
        "volume",
        "average_volume",
        "volume_ratio",
        "volume_threshold",
        "price_unit",
        "volume_unit",
        "adjust",
        "coverage",
        "price_start",
        "volume_start",
        "previous_date",
        "reason",
        "filename",
        "digest",
        "captured_at",
        "report_time",
    ];
    csv_row(w, columns.into_iter().map(String::from))?;
    for d in days(v)? {
        for r in rows(d)? {
            let mut write_row = |side: &str,
                                 change: &str,
                                 row: &Value,
                                 rules: &Value,
                                 valid: &Value,
                                 hits: &Value,
                                 strategy: &Value|
             -> Result<()> {
                csv_row(
                    w,
                    [
                        run.to_string(),
                        node.into(),
                        display(&v["source"]),
                        source_label(v).into(),
                        display(&c["dataset"]),
                        display(&c["pool"]),
                        display(strategy),
                        display(&c["start"]),
                        display(&v["as_of"]),
                        display(&d["date"]),
                        side.into(),
                        change.into(),
                        display(valid),
                        display(hits),
                        display(&row["symbol"]),
                        display(&row["status"]),
                        display(&rules["n"]),
                        display(&rules["m"]),
                        display(&rules["k"]),
                        display(&row["close"]),
                        display(&row["previous_high"]),
                        display(&row["volume"]),
                        display(&row["average_volume"]),
                        display(&row["volume_ratio"]),
                        display(&row["volume_threshold"]),
                        display(&v["price_unit"]),
                        display(&v["volume_unit"]),
                        display(&v["adjust"]),
                        display(&c["coverage"]),
                        display(&row["price_start"]),
                        display(&row["volume_start"]),
                        display(&row["previous_date"]),
                        display(&row["reason"]),
                        display(&v["filename"]),
                        display(&v["digest"]),
                        display(&v["captured_at"]),
                        display(&v["report_time"]),
                    ],
                )
            };
            if v["comparable"] == true {
                let ch = text(&r["change"]);
                write_row(
                    "A",
                    ch,
                    &r["a"],
                    &v["rules_a"],
                    &d["valid_a"],
                    &d["hits_a"],
                    &v["context_a"]["strategy"],
                )?;
                write_row(
                    "B",
                    ch,
                    &r["b"],
                    &v["rules_b"],
                    &d["valid_b"],
                    &d["hits_b"],
                    &v["context_b"]["strategy"],
                )?;
            } else {
                write_row(
                    "",
                    "",
                    r,
                    &v["rules"],
                    &d["valid"],
                    &d["hits"],
                    &c["strategy"],
                )?;
            }
        }
    }
    Ok(())
}

pub(super) fn report_root(dir: &Path, run: i64, staging: bool) -> PathBuf {
    dir.join("reports").join(if staging {
        format!(".attempt-{run}")
    } else {
        format!("attempt-{run}")
    })
}

pub(super) fn write_file(
    folder: &Path,
    run: i64,
    node: &str,
    format: &str,
    v: &Value,
) -> Result<PathBuf> {
    let extension = match format {
        "md" | "markdown" => "md",
        "csv" => "csv",
        _ => bail!("请选择 Markdown 或 CSV"),
    };
    fs::create_dir_all(folder).context("无法创建本地报告目录")?;
    let mut tmp = NamedTempFile::new_in(folder).context("无法在报告目录创建临时文件")?;
    {
        let mut writer = BufWriter::new(tmp.as_file_mut());
        if extension == "md" {
            writer.write_all(markdown(run, node, v)?.as_bytes())?;
        } else {
            csv(&mut writer, run, node, v)?;
        }
        writer.flush()?;
    }
    tmp.as_file().sync_all()?;
    let path = folder.join(format!("{node}.{extension}"));
    tmp.persist(&path).context("无法保存本地报告文件")?;
    Ok(path)
}

pub(super) fn stage_report(dir: &Path, run: i64, n: &Node, v: &Value) -> Result<Value> {
    let stage = report_root(dir, run, true);
    let published = report_root(dir, run, false);
    write_file(&stage, run, &n.id, "md", v)?;
    write_file(&stage, run, &n.id, "csv", v)?;
    let summary = markdown(run, &n.id, v)?;
    Ok(json!({"input":n.inputs["result"],"summary":summary,
        "files":{"md":published.join(format!("{}.md",n.id)),"csv":published.join(format!("{}.csv",n.id))},
        "context":v["context"],"source":v["source"],"partial":v["partial"],"report_time":v["report_time"]}))
}

pub(super) fn summary(tool: &str, v: &Value) -> Value {
    let count = |field: &str| v[field].as_array().map(Vec::len).unwrap_or(0);
    let day_sum = |metric: &str| {
        v["days"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|day| day[metric].as_u64())
            .sum::<u64>()
    };
    match tool {
        "load" => json!({"symbols":count("symbols"),"days":count("days"),"source":v["source"]}),
        "check" => {
            json!({"coverage":v["coverage"],"waiting":v["waiting"],"partial":v["partial"],"issues":count("issues")})
        }
        "replay" | "volume-breakout" | "quiet-pullback" => {
            json!({"days":count("days"),"symbols":count("symbols"),"coverage":v["coverage"],
            "hits":day_sum("hits"),"partial":v["partial"]})
        }
        "compare" => {
            json!({"days":count("days"),"totals":v["totals"],"shared_valid":day_sum("shared_valid"),
                "comparable":v["comparable"],"partial":v["partial"]})
        }
        "explain" => json!({"date":v["date"],"symbols":count("rows"),"symbol":v["symbol"]}),
        "report" => json!({"files":v["files"],"input":v["input"]}),
        _ => Value::Null,
    }
}
