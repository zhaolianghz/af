use super::*;
use csv::{Reader, ReaderBuilder, StringRecord};
use sha2::{Digest, Sha256};

const FIELDS: [(&str, &[&str]); 10] = [
    (
        "symbol",
        &["symbol", "ticker", "code", "证券代码", "股票代码", "代码"],
    ),
    (
        "date",
        &["date", "day", "trade_date", "交易日", "交易日期", "日期"],
    ),
    ("high", &["high", "最高价", "最高"]),
    ("close", &["close", "收盘价", "收盘"]),
    ("volume", &["volume", "vol", "成交量", "成交股数"]),
    ("open", &["open", "开盘价", "开盘"]),
    ("low", &["low", "最低价", "最低"]),
    (
        "status",
        &["status", "trading_status", "交易状态", "状态", "停牌"],
    ),
    (
        "name",
        &[
            "name",
            "security_name",
            "证券名称",
            "证券简称",
            "股票名称",
            "名称",
        ],
    ),
    ("exchange", &["exchange", "市场", "交易所"]),
];
const REQUIRED: [&str; 5] = ["symbol", "date", "high", "close", "volume"];

#[derive(Default)]
struct Errors {
    count: usize,
    shown: Vec<Value>,
}

impl Errors {
    fn add(&mut self, line: u64, field: &str, message: impl Into<String>) {
        self.count += 1;
        if self.shown.len() < 200 {
            self.shown
                .push(json!({"line":line,"field":field,"message":message.into()}));
        }
    }
}

fn csv_text(a: &Value) -> Result<&str> {
    Ok(a["csv"]
        .as_str()
        .context("请选择 UTF-8 CSV 文件")?
        .trim_start_matches('\u{feff}'))
}

fn reader(text: &str) -> Reader<&[u8]> {
    ReaderBuilder::new()
        .trim(csv::Trim::Headers)
        .flexible(true)
        .from_reader(text.as_bytes())
}

fn header_base(header: &str) -> String {
    let header = header.trim().to_lowercase();
    let base = header
        .split(['(', '（', '[', '【'])
        .next()
        .unwrap_or_default()
        .trim();
    ["_lots", "_shares", "_yuan", "_fen"]
        .into_iter()
        .find_map(|suffix| base.strip_suffix(suffix))
        .unwrap_or(base)
        .to_owned()
}

fn infer(headers: &StringRecord) -> Value {
    let mut mapping = json!({});
    for (key, aliases) in FIELDS {
        if let Some(header) = headers
            .iter()
            .find(|h| aliases.contains(&header_base(h).as_str()))
        {
            mapping[key] = json!(header);
        }
    }
    mapping
}

struct SourceLines<'a> {
    bytes: &'a [u8],
    starts: Vec<usize>,
}

impl<'a> SourceLines<'a> {
    fn new(text: &'a str) -> Self {
        let bytes = text.as_bytes();
        let mut starts = vec![0];
        let mut i = 0;
        while i < bytes.len() {
            match bytes[i] {
                b'\r' if bytes.get(i + 1) == Some(&b'\n') => {
                    i += 2;
                    starts.push(i);
                }
                b'\r' | b'\n' => {
                    i += 1;
                    starts.push(i);
                }
                _ => i += 1,
            }
        }
        Self { bytes, starts }
    }

    fn record(&self, position: Option<&csv::Position>) -> u64 {
        // The CSV parser may position a record before the LF of a CRLF pair
        // or before blank lines that it skips. Count actual source lines.
        let mut offset = position.map(|p| p.byte() as usize).unwrap_or(0);
        while matches!(self.bytes.get(offset), Some(b'\r' | b'\n')) {
            offset += 1;
        }
        self.starts.partition_point(|start| *start <= offset) as u64
    }
}

pub(super) fn inspect(a: &Value) -> Result<Value> {
    let mut r = reader(csv_text(a)?);
    let headers = r.headers().context("CSV 表头无法读取")?.clone();
    let preview: Vec<Vec<String>> = r
        .records()
        .take(20)
        .map(|record| record.map(|r| r.iter().map(str::to_owned).collect()))
        .collect::<csv::Result<_>>()?;
    Ok(
        json!({"headers":headers.iter().collect::<Vec<_>>(),"mapping":infer(&headers),"preview":preview}),
    )
}

struct Columns {
    mapping: Value,
    indices: BTreeMap<&'static str, usize>,
}

impl Columns {
    fn new(a: &Value, headers: &StringRecord, errors: &mut Errors) -> Self {
        let mapping = a.get("mapping").cloned().unwrap_or_else(|| infer(headers));
        let mut header_names = BTreeSet::new();
        for h in headers {
            if h.is_empty() || !header_names.insert(h) {
                errors.add(1, "headers", format!("表头为空或重复：{h}"));
            }
        }
        if !mapping.is_object() {
            errors.add(1, "mapping", "字段映射应为表头名称对应表");
        }
        let mut used = BTreeSet::new();
        let mut indices = BTreeMap::new();
        for (key, _) in FIELDS {
            let target = mapping[key].as_str().unwrap_or("").trim();
            if target.is_empty() {
                if REQUIRED.contains(&key) {
                    errors.add(1, key, "缺少必需列的映射");
                }
            } else if let Some(index) = headers.iter().position(|h| h == target) {
                if !used.insert(index) {
                    errors.add(1, key, format!("表头 {target} 已映射到另一个字段"));
                }
                indices.insert(key, index);
            } else {
                errors.add(1, key, format!("表头中找不到映射列 {target}"));
            }
        }
        Self { mapping, indices }
    }

    fn get<'a>(&self, record: &'a StringRecord, key: &str) -> &'a str {
        self.indices
            .get(key)
            .and_then(|&i| record.get(i))
            .unwrap_or_default()
            .trim()
    }
}

struct Options {
    price: String,
    volume: String,
    adjust: String,
    calendar: String,
    days: BTreeSet<String>,
}

fn declared(a: &Value, key: &str, choices: &[&str], errors: &mut Errors) -> String {
    let value = a[key].as_str().unwrap_or_default();
    if !choices.contains(&value) {
        errors.add(1, key, format!("请声明有效取值（{}）", choices.join(" / ")));
    }
    value.into()
}

fn unit_hint(header: &str) -> Option<&'static str> {
    let h = header
        .to_lowercase()
        .replace('（', "(")
        .replace('）', ")")
        .replace('[', "(")
        .replace(']', ")");
    let units: &[(&str, &[&str])] = &[
        ("lots", &["_lots", "(lots)", "(手)"]),
        ("shares", &["_shares", "(shares)", "(股)"]),
        ("fen", &["_fen", "(fen)", "(分)"]),
        ("yuan", &["_yuan", "(yuan)", "(元)"]),
        (
            "unsupported",
            &[
                "(万股)", "(万手)", "(千股)", "(万元)", "(千元)", "(美元)", "(usd)", "(港元)",
                "(hkd)",
            ],
        ),
    ];
    units
        .iter()
        .find_map(|(unit, suffixes)| suffixes.iter().any(|s| h.ends_with(s)).then_some(*unit))
}

impl Options {
    fn parse(a: &Value, columns: &Columns, errors: &mut Errors) -> Self {
        let price = declared(a, "price_unit", &["yuan", "fen"], errors);
        let volume = declared(a, "volume_unit", &["shares", "lots"], errors);
        let adjust = declared(a, "adjust", &["none", "forward", "backward"], errors);
        let calendar = declared(a, "calendar", &["sample", "explicit"], errors);
        let mut days = BTreeSet::new();
        if calendar == "explicit" {
            if let Some(values) = a["calendar_days"].as_array() {
                for v in values {
                    let s = v.as_str().unwrap_or_default();
                    if parse_date(s).is_err() {
                        errors.add(1, "calendar_days", format!("交易日历含无效日期 {s}"));
                    } else if !days.insert(s.to_owned()) {
                        errors.add(1, "calendar_days", format!("交易日历重复 {s}"));
                    }
                }
            }
            if days.is_empty() {
                errors.add(1, "calendar_days", "显式日历至少需要一个有效交易日");
            }
        }
        for key in ["volume", "open", "high", "low", "close"] {
            if let Some(header) = columns.mapping[key].as_str() {
                let (unit, field) = if key == "volume" {
                    (&volume, "volume_unit")
                } else {
                    (&price, "price_unit")
                };
                if unit_hint(header).is_some_and(|hint| hint != unit) {
                    errors.add(1, field, format!("声明的单位与表头 {header} 不一致"));
                }
            }
        }
        Self {
            price,
            volume,
            adjust,
            calendar,
            days,
        }
    }
}

pub(super) struct Batch {
    headers: Vec<String>,
    mapping: Value,
    examples: Vec<Value>,
    errors: Errors,
    records: Records,
    options: Options,
    nrows: usize,
    duplicates: usize,
    ohlc: bool,
}

impl Batch {
    pub(super) fn preview(&self) -> Value {
        let (valid, suspended, gap) = self.records.counts();
        json!({"ok":self.errors.count==0,"headers":self.headers,"mapping":self.mapping,"preview":self.examples,"errors":self.errors.shown,
            "stats":{"rows":self.nrows,"unique":self.records.rows.len(),"duplicates":self.duplicates,"errors":self.errors.count,
            "symbols":self.records.symbols.len(),"days":self.records.days.len(),"valid":valid,"suspended":suspended,"gap":gap},"ohlc":self.ohlc})
    }

    pub(super) fn ensure_valid(&self) -> Result<()> {
        if let Some(first) = self.errors.shown.first() {
            bail!(
                "CSV 共 {} 项问题；第 {} 行 {}：{}",
                self.errors.count,
                first["line"],
                first["field"].as_str().unwrap_or(""),
                first["message"].as_str().unwrap_or("")
            );
        }
        Ok(())
    }

    pub(super) fn commit(self, db: &Connection, a: &Value) -> Result<Value> {
        let name = title(a)?;
        let filename = a["filename"]
            .as_str()
            .and_then(|s| s.rsplit(['/', '\\']).next())
            .unwrap_or("");
        let digest = format!(
            "{:x}",
            Sha256::digest(a["csv"].as_str().context("缺少文件内容")?.as_bytes())
        );
        let meta = json!({"name":name,"filename":filename,"digest":digest,"source":"import","adjust":self.options.adjust,
            "calendar":self.options.calendar,"input_price_unit":self.options.price,"input_volume_unit":self.options.volume,
            "ohlc":self.ohlc,"mapping":self.mapping,"duplicates":self.duplicates});
        let mut set = save_dataset(db, optional_id(a, "base")?, meta, &self.records)?;
        let pool = save_pool(
            db,
            None,
            &format!("{name} · 全部证券"),
            &self.records.symbols,
        )?;
        update_project(
            db,
            &json!({"id":a["project"],"dataset":set["id"],"pool":pool["id"]}),
        )?;
        set["default_pool"] = pool["id"].clone();
        Ok(set)
    }
}

struct MappedRow<'a> {
    record: &'a StringRecord,
    columns: &'a Columns,
    line: u64,
}

impl MappedRow<'_> {
    fn get(&self, key: &str) -> &str {
        self.columns.get(self.record, key)
    }

    fn amount(
        &self,
        key: &str,
        required: bool,
        options: &Options,
        errors: &mut Errors,
    ) -> Option<f64> {
        let s = self.get(key);
        if s.is_empty() {
            if required {
                errors.add(self.line, key, "缺少必需数值");
            }
            return None;
        }
        let val = s.parse::<f64>().ok().map(|v| match key {
            "volume" if options.volume == "lots" => v * 100.0,
            "volume" => v,
            _ if options.price == "fen" => v / 100.0,
            _ => v,
        });
        let Some(v) = val.filter(|v| v.is_finite()) else {
            errors.add(self.line, key, format!("非有限数值或无效数字 {s}"));
            return None;
        };
        if (key == "volume" && v < 0.0) || (key != "volume" && v <= 0.0) {
            errors.add(
                self.line,
                key,
                if key == "volume" {
                    "成交量不能为负"
                } else {
                    "价格须大于零"
                },
            );
            return None;
        }
        Some(v)
    }

    fn decode(
        &self,
        raw: Value,
        options: &Options,
        errors: &mut Errors,
    ) -> (String, String, Record) {
        let symbol = match ticker(self.get("symbol"), Some(self.get("exchange"))) {
            Ok(t) => t,
            Err(e) => {
                errors.add(self.line, "symbol", e.to_string());
                self.get("symbol").to_owned()
            }
        };
        let day = self.get("date").to_owned();
        if let Err(e) = parse_date(&day) {
            errors.add(self.line, "date", format!("{day}：{e}"));
        } else if options.calendar == "explicit" && !options.days.contains(&day) {
            errors.add(self.line, "date", format!("{day} 不在所选交易日历内"));
        }
        let suspended = match self.get("status").to_lowercase().as_str() {
            "" | "0" | "false" | "ok" | "trading" | "active" | "正常" | "交易" | "正常交易"
            | "否" => false,
            "1" | "true" | "suspended" | "halted" | "停牌" | "是" => true,
            x => {
                errors.add(self.line, "status", format!("未知交易状态 {x}"));
                false
            }
        };
        let open = self.amount("open", false, options, errors);
        let high = self.amount("high", !suspended, options, errors);
        let low = self.amount("low", false, options, errors);
        let close = self.amount("close", !suspended, options, errors);
        let volume = self.amount("volume", !suspended, options, errors);
        if high.zip(close).is_some_and(|(h, c)| c > h) {
            errors.add(self.line, "close", "收盘价高于最高价");
        }
        if high.zip(open).is_some_and(|(h, o)| o > h) {
            errors.add(self.line, "open", "开盘价高于最高价");
        }
        if low.is_some_and(|l| [open, close, high].into_iter().flatten().any(|p| l > p)) {
            errors.add(self.line, "low", "最低价超过开盘、收盘或最高价");
        }
        (
            symbol,
            day,
            Record {
                open,
                high,
                low,
                close,
                volume,
                suspended,
                line: Some(self.line as usize),
                raw,
            },
        )
    }
}

pub(super) fn validate(a: &Value) -> Result<Batch> {
    let text = csv_text(a)?;
    let lines = SourceLines::new(text);
    let mut r = reader(text);
    let headers = r.headers().context("CSV 表头无法读取")?.clone();
    let mut errors = Errors::default();
    if title(a).is_err() {
        errors.add(1, "name", "请填写数据集名称");
    }
    if a["filename"]
        .as_str()
        .and_then(|s| s.rsplit(['/', '\\']).next())
        .is_none_or(|s| s.trim().is_empty())
    {
        errors.add(1, "filename", "请提供来源文件名");
    }
    let cols = Columns::new(a, &headers, &mut errors);
    let options = Options::parse(a, &cols, &mut errors);
    let mut data = Records {
        days: options.days.clone(),
        ..Records::default()
    };
    let mut seen = BTreeSet::new();
    let mut examples = Vec::new();
    let (mut nrows, mut duplicates) = (0, 0);
    let mapped = REQUIRED.iter().all(|k| cols.indices.contains_key(k));
    for item in r.records() {
        nrows += 1;
        let rec = match item {
            Ok(rec) => rec,
            Err(e) => {
                errors.add(
                    lines.record(e.position()),
                    "csv",
                    format!("行列数与表头不符或 CSV 格式错误：{e}"),
                );
                continue;
            }
        };
        let row = MappedRow {
            record: &rec,
            columns: &cols,
            line: lines.record(rec.position()),
        };
        if rec.len() != headers.len() {
            errors.add(
                row.line,
                "csv",
                format!("此行有 {} 列，表头有 {} 列", rec.len(), headers.len()),
            );
            if examples.len() < 20 {
                examples.push(json!({"line":row.line,"raw":rec.iter().collect::<Vec<_>>()}));
            }
            continue;
        }
        let raw: Value = headers
            .iter()
            .zip(rec.iter())
            .map(|(h, v)| (h.to_owned(), json!(v)))
            .collect();
        if !mapped {
            if examples.len() < 20 {
                examples.push(json!({"line":row.line,"raw":raw}));
            }
            continue;
        }
        let prior_errors = errors.count;
        let (symbol, day, record) = row.decode(raw, &options, &mut errors);
        if examples.len() < 20 {
            examples.push(json!({"line":row.line,"symbol":symbol,"date":day,"open":record.open,"high":record.high,"low":record.low,
                "close":record.close,"volume":record.volume,"status":if record.suspended {"suspended"}else{"ok"},"raw":record.raw}));
        }
        let key = (symbol.clone(), day.clone());
        if let Some(first) = data.rows.get(&key) {
            if record.raw == first.raw {
                duplicates += 1;
            } else {
                let diff: Vec<_> = headers
                    .iter()
                    .filter(|h| record.raw[*h] != first.raw[*h])
                    .map(|h| format!("{h}（{} → {}）", first.raw[h], record.raw[h]))
                    .collect();
                errors.add(
                    row.line,
                    "duplicate",
                    format!(
                        "{symbol} {day} 与第 {} 行冲突：{}",
                        first.line.unwrap_or(0),
                        diff.join("、")
                    ),
                );
            }
            continue;
        }
        if prior_errors != errors.count {
            continue;
        }
        if seen.insert(symbol.clone()) {
            data.symbols.push(symbol.clone());
        }
        let name = row.get("name");
        if !name.is_empty() {
            data.names.entry(symbol).or_insert_with(|| name.to_owned());
        }
        data.days.insert(day);
        data.rows.insert(key, record);
    }
    if nrows == 0 {
        errors.add(1, "csv", "文件没有日线记录");
    }
    if data.rows.is_empty() && errors.count == 0 {
        errors.add(1, "csv", "文件中缺少可入库的记录");
    }
    let ohlc = data.rows.values().any(|r| !r.suspended)
        && data
            .rows
            .values()
            .filter(|r| !r.suspended)
            .all(|r| r.low.is_some() && r.open.is_some());
    Ok(Batch {
        headers: headers.iter().map(str::to_owned).collect(),
        mapping: cols.mapping,
        examples,
        errors,
        records: data,
        options,
        nrows,
        duplicates,
        ohlc,
    })
}
