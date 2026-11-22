use anyhow::{Context, Result, bail};
use chrono::Utc;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeeConfig {
    pub commission_rate: f64,
    pub min_commission: f64,
    pub transfer_rate: f64,
    pub stamp_rate: f64,
}

impl Default for FeeConfig {
    fn default() -> Self {
        Self {
            commission_rate: 0.00025, // 万2.5
            min_commission: 5.0,      // 最低5元
            transfer_rate: 0.00001,   // 十万分之一
            stamp_rate: 0.0005,       // 印花税 0.05% (仅卖出)
        }
    }
}

impl From<&crate::market::FeeTemplate> for FeeConfig {
    fn from(t: &crate::market::FeeTemplate) -> Self {
        Self {
            commission_rate: t.commission_rate,
            min_commission: t.min_commission,
            transfer_rate: t.transfer_fee_rate,
            stamp_rate: t.stamp_duty_sell,
        }
    }
}

pub fn calculate_fees(side: &str, price: f64, qty: i64, config: &FeeConfig) -> (f64, f64, f64) {
    let amount = price * qty as f64;
    let commission = (amount * config.commission_rate).max(config.min_commission);
    let transfer = amount * config.transfer_rate;
    let stamp = if side.to_uppercase() == "SELL" {
        amount * config.stamp_rate
    } else {
        0.0
    };
    (commission, stamp, transfer)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub mode: String, // "paper", "live_manual", "live_broker"
    pub initial_cash: f64,
    pub cash: f64,
    pub fee_config: FeeConfig,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeFill {
    pub id: i64,
    pub account_id: i64,
    pub symbol: String,
    pub side: String,
    pub qty: i64,
    pub price: f64,
    pub fee_commission: f64,
    pub fee_stamp: f64,
    pub fee_transfer: f64,
    pub trade_time: String,
    pub broker_ref: Option<String>,
    pub plan_id: Option<i64>,
    pub source_run_id: Option<i64>,
}

impl TradeFill {
    fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            account_id: r.get(1)?,
            symbol: r.get(2)?,
            side: r.get(3)?,
            qty: r.get(4)?,
            price: r.get(5)?,
            fee_commission: r.get(6)?,
            fee_stamp: r.get(7)?,
            fee_transfer: r.get(8)?,
            trade_time: r.get(9)?,
            broker_ref: r.get(10)?,
            plan_id: r.get(11)?,
            source_run_id: r.get(12)?,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub symbol: String,
    pub total_qty: i64,
    pub sellable_qty: i64,
    pub avg_cost: f64,
    pub close_price: f64,
    pub market_val: f64,
    pub unrealized_pnl: f64,
    pub pnl_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountSummary {
    pub account: Account,
    pub total_asset: f64,
    pub market_val: f64,
    pub total_pnl: f64,
    pub total_pnl_ratio: f64,
    pub position_ratio: f64,
    pub positions: Vec<Position>,
}

pub struct LedgerService<'a> {
    pub(super) conn: &'a Connection,
}

impl<'a> LedgerService<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }

    pub fn list_accounts(&self) -> Result<Vec<Account>> {
        let mut stmt = self.conn.prepare("SELECT id, name, mode, initial_cash, cash, fee_config_json, created_at FROM accounts ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| {
            let fee_raw: String = r.get(5)?;
            let fee_config = serde_json::from_str(&fee_raw).unwrap_or_default();
            Ok(Account {
                id: r.get(0)?,
                name: r.get(1)?,
                mode: r.get(2)?,
                initial_cash: r.get(3)?,
                cash: r.get(4)?,
                fee_config,
                created_at: r.get(6)?,
            })
        })?;
        let mut list = Vec::new();
        for r in rows {
            list.push(r?);
        }
        Ok(list)
    }

    pub fn get_account(&self, account_id: i64) -> Result<Account> {
        self.conn.query_row(
            "SELECT id, name, mode, initial_cash, cash, fee_config_json, created_at FROM accounts WHERE id = ?1",
            params![account_id],
            |r| {
                let fee_raw: String = r.get(5)?;
                let fee_config = serde_json::from_str(&fee_raw).unwrap_or_default();
                Ok(Account {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    mode: r.get(2)?,
                    initial_cash: r.get(3)?,
                    cash: r.get(4)?,
                    fee_config,
                    created_at: r.get(6)?,
                })
            },
        ).context("账户不存在")
    }

    pub fn create_account(
        &self,
        name: &str,
        mode: &str,
        initial_cash: f64,
        fee_config: Option<FeeConfig>,
    ) -> Result<Account> {
        let now = Utc::now().to_rfc3339();
        let fees = fee_config.unwrap_or_default();
        let fees_json = serde_json::to_string(&fees)?;
        self.conn.execute(
            "INSERT INTO accounts (name, mode, initial_cash, cash, fee_config_json, created_at)
             VALUES (?1, ?2, ?3, ?3, ?4, ?5)",
            params![name, mode, initial_cash, fees_json, now],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(Account {
            id,
            name: name.to_string(),
            mode: mode.to_string(),
            initial_cash,
            cash: initial_cash,
            fee_config: fees,
            created_at: now,
        })
    }

    pub fn record_fill(
        &self,
        account_id: i64,
        symbol: &str,
        side: &str,
        qty: i64,
        price: f64,
        trade_time: Option<&str>,
        broker_ref: Option<&str>,
        plan_id: Option<i64>,
        source_run_id: Option<i64>,
    ) -> Result<TradeFill> {
        let tx = rusqlite::Transaction::new_unchecked(
            self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let fill = self.insert_fill(
            account_id,
            symbol,
            side,
            qty,
            price,
            trade_time,
            broker_ref,
            plan_id,
            source_run_id,
        )?;
        tx.commit()?;
        Ok(fill)
    }

    pub(super) fn insert_fill(
        &self,
        account_id: i64,
        symbol: &str,
        side: &str,
        qty: i64,
        price: f64,
        trade_time: Option<&str>,
        broker_ref: Option<&str>,
        plan_id: Option<i64>,
        source_run_id: Option<i64>,
    ) -> Result<TradeFill> {
        let account = self.get_account(account_id)?;
        let norm_side = side.to_uppercase();
        if norm_side != "BUY" && norm_side != "SELL" {
            bail!("交易方向必须为 BUY 或 SELL");
        }
        if qty <= 0 {
            bail!("成交数量必须大于0");
        }
        if price <= 0.0 {
            bail!("成交价格必须大于0");
        }

        let (commission, stamp, transfer) =
            calculate_fees(&norm_side, price, qty, &account.fee_config);
        let total_fee = commission + stamp + transfer;
        let total_amount = price * qty as f64;

        let time_str = trade_time
            .map(|s| s.to_string())
            .unwrap_or_else(|| Utc::now().to_rfc3339());

        // Check cash or sellable holdings
        let current_positions = self.get_positions(account_id)?;
        let existing = current_positions.iter().find(|p| p.symbol == symbol);

        let mut new_cash = account.cash;
        if norm_side == "BUY" {
            let required_cash = total_amount + total_fee;
            if account.cash < required_cash {
                bail!(
                    "账户可用资金不足: 需要 {:.2}, 可用 {:.2}",
                    required_cash,
                    account.cash
                );
            }
            new_cash -= required_cash;
        } else {
            let sellable = existing.map(|p| p.sellable_qty).unwrap_or(0);
            if sellable < qty {
                bail!(
                    "A 股 T+1 规则限制: 可卖数量不足 (持有总额 {}, 今日可卖 {}, 拟卖出 {})",
                    existing.map(|p| p.total_qty).unwrap_or(0),
                    sellable,
                    qty
                );
            }
            new_cash += total_amount - total_fee;
        }

        // Write fill record
        self.conn.execute(
            "INSERT INTO trades_fills (account_id, symbol, side, qty, price, fee_commission, fee_stamp, fee_transfer, trade_time, broker_ref, plan_id, source_run_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                account_id, symbol, norm_side, qty, price,
                commission, stamp, transfer, time_str, broker_ref, plan_id, source_run_id
            ],
        )?;
        let fill_id = self.conn.last_insert_rowid();

        // Update cash
        self.conn.execute(
            "UPDATE accounts SET cash = ?1 WHERE id = ?2",
            params![new_cash, account_id],
        )?;

        // If plan_id exists and side matches, update plan status
        if let Some(pid) = plan_id {
            let updated = self.conn.execute(
                "UPDATE trade_plans SET status = 'executed', updated_at = ?1 WHERE id = ?2 AND account_id=?3 AND symbol=?4 AND side=?5",
                params![time_str, pid, account_id, symbol, norm_side],
            )?;
            anyhow::ensure!(updated == 1, "成交与关联计划的账户、标的或方向不匹配");
        }

        Ok(TradeFill {
            id: fill_id,
            account_id,
            symbol: symbol.to_string(),
            side: norm_side,
            qty,
            price,
            fee_commission: commission,
            fee_stamp: stamp,
            fee_transfer: transfer,
            trade_time: time_str,
            broker_ref: broker_ref.map(|s| s.to_string()),
            plan_id,
            source_run_id,
        })
    }

    pub fn get_positions(&self, account_id: i64) -> Result<Vec<Position>> {
        // Compute holdings deterministically from fills
        let mut stmt = self.conn.prepare(
            "SELECT symbol, side, qty, price, fee_commission, fee_stamp, fee_transfer, trade_time
             FROM trades_fills WHERE account_id = ?1 ORDER BY trade_time ASC, id ASC",
        )?;
        let rows = stmt.query_map(params![account_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, f64>(3)?,
                r.get::<_, f64>(4)?,
                r.get::<_, f64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, String>(7)?,
            ))
        })?;

        let shanghai = crate::model::shanghai();
        let today = Utc::now().with_timezone(&shanghai).date_naive();

        use std::collections::HashMap;
        struct PosCalc {
            total_qty: i64,
            today_bought_qty: i64,
            total_cost: f64,
            last_price: f64,
        }

        let mut map: HashMap<String, PosCalc> = HashMap::new();

        for r in rows {
            let (sym, side, qty, price, comm, stamp, trans, time) = r?;
            let entry = map.entry(sym.clone()).or_insert(PosCalc {
                total_qty: 0,
                today_bought_qty: 0,
                total_cost: 0.0,
                last_price: price,
            });

            entry.last_price = price;
            let fee = comm + stamp + trans;

            if side == "BUY" {
                entry.total_qty += qty;
                entry.total_cost += price * qty as f64 + fee;
                let day = chrono::DateTime::parse_from_rfc3339(&time)
                    .map(|instant| instant.with_timezone(&shanghai).date_naive())
                    .ok()
                    .or_else(|| {
                        chrono::NaiveDate::parse_from_str(time.get(..10)?, "%Y-%m-%d").ok()
                    });
                if day == Some(today) {
                    entry.today_bought_qty += qty;
                }
            } else if side == "SELL" {
                if entry.total_qty > 0 {
                    let avg = entry.total_cost / entry.total_qty as f64;
                    entry.total_qty -= qty;
                    entry.total_cost -= avg * qty as f64;
                    if entry.total_qty <= 0 {
                        entry.total_qty = 0;
                        entry.total_cost = 0.0;
                    }
                }
            }
        }

        let mut positions = Vec::new();
        for (symbol, calc) in map {
            if calc.total_qty > 0 {
                // T+1 rule: sellable = total - today_bought
                let sellable = (calc.total_qty - calc.today_bought_qty).max(0);
                let avg_cost = if calc.total_qty > 0 {
                    calc.total_cost / calc.total_qty as f64
                } else {
                    0.0
                };
                let market_val = calc.total_qty as f64 * calc.last_price;
                let unrealized_pnl = market_val - (avg_cost * calc.total_qty as f64);
                let pnl_ratio = if avg_cost > 0.0 {
                    (calc.last_price - avg_cost) / avg_cost
                } else {
                    0.0
                };

                positions.push(Position {
                    symbol,
                    total_qty: calc.total_qty,
                    sellable_qty: sellable,
                    avg_cost,
                    close_price: calc.last_price,
                    market_val,
                    unrealized_pnl,
                    pnl_ratio,
                });
            }
        }

        positions.sort_by(|a, b| b.market_val.partial_cmp(&a.market_val).unwrap());
        Ok(positions)
    }

    pub fn get_account_summary(&self, account_id: i64) -> Result<AccountSummary> {
        let account = self.get_account(account_id)?;
        let positions = self.get_positions(account_id)?;

        let market_val: f64 = positions.iter().map(|p| p.market_val).sum();
        let total_asset = account.cash + market_val;
        let total_pnl = total_asset - account.initial_cash;
        let total_pnl_ratio = if account.initial_cash > 0.0 {
            total_pnl / account.initial_cash
        } else {
            0.0
        };
        let position_ratio = if total_asset > 0.0 {
            market_val / total_asset
        } else {
            0.0
        };

        Ok(AccountSummary {
            account,
            total_asset,
            market_val,
            total_pnl,
            total_pnl_ratio,
            position_ratio,
            positions,
        })
    }

    pub(super) fn fill_by_reference(
        &self,
        account_id: i64,
        reference: &str,
    ) -> Result<Option<TradeFill>> {
        Ok(self.conn.query_row(
            "SELECT id, account_id, symbol, side, qty, price, fee_commission, fee_stamp, fee_transfer, trade_time, broker_ref, plan_id, source_run_id
             FROM trades_fills WHERE account_id=?1 AND broker_ref=?2",
            params![account_id, reference], TradeFill::from_row,
        ).optional()?)
    }

    pub fn list_fills(&self, account_id: i64, limit: i64) -> Result<Vec<TradeFill>> {
        self.fills_for_day(account_id, limit, None)
    }

    pub fn fills_for_day(
        &self,
        account_id: i64,
        limit: i64,
        day: Option<&str>,
    ) -> Result<Vec<TradeFill>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, account_id, symbol, side, qty, price, fee_commission, fee_stamp, fee_transfer, trade_time, broker_ref, plan_id, source_run_id
             FROM trades_fills WHERE account_id = ?1 AND (?3 IS NULL OR
               CASE WHEN substr(trade_time, -1)='Z' OR (length(trade_time)>10 AND substr(trade_time, -6, 1) IN ('+','-'))
                    THEN date(trade_time, '+8 hours') ELSE substr(trade_time, 1, 10) END = ?3)
             ORDER BY trade_time DESC, id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![account_id, limit, day], TradeFill::from_row)?;
        let mut fills = Vec::new();
        for r in rows {
            fills.push(r?);
        }
        Ok(fills)
    }

    pub fn import_csv(&self, account_id: i64, csv_content: &str) -> Result<usize> {
        let mut rdr = csv::ReaderBuilder::new()
            .flexible(true)
            .trim(csv::Trim::All)
            .from_reader(csv_content.as_bytes());

        let headers = rdr.headers()?.clone();
        let find_col = |names: &[&str]| -> Option<usize> {
            for name in names {
                if let Some(pos) = headers
                    .iter()
                    .position(|h| h.trim().eq_ignore_ascii_case(name))
                {
                    return Some(pos);
                }
            }
            None
        };

        let date_idx = find_col(&[
            "成交日期",
            "交易日期",
            "成交时间",
            "date",
            "time",
            "trade_date",
        ])
        .context("缺少成交日期列")?;
        let sym_idx =
            find_col(&["证券代码", "代码", "symbol", "code"]).context("缺少证券代码列")?;
        let side_idx = find_col(&["操作", "买卖标志", "买卖方向", "方向", "side", "type"])
            .context("缺少交易方向列")?;
        let qty_idx =
            find_col(&["成交数量", "数量", "qty", "volume", "shares"]).context("缺少成交数量列")?;
        let price_idx =
            find_col(&["成交价格", "成交均价", "价格", "price"]).context("缺少成交价格列")?;

        let tx = rusqlite::Transaction::new_unchecked(
            self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let mut imported = 0;
        for result in rdr.records() {
            let record = result?;
            let date = record.get(date_idx).unwrap_or("").trim();
            let raw_sym = record.get(sym_idx).unwrap_or("").trim();
            let raw_side = record.get(side_idx).unwrap_or("").trim();
            let raw_qty = record.get(qty_idx).unwrap_or("").trim();
            let raw_price = record.get(price_idx).unwrap_or("").trim();

            if date.is_empty() || raw_sym.is_empty() {
                continue;
            }

            let side = if raw_side.contains("买") || raw_side.eq_ignore_ascii_case("buy") {
                "BUY"
            } else if raw_side.contains("卖") || raw_side.eq_ignore_ascii_case("sell") {
                "SELL"
            } else {
                continue;
            };

            let qty: i64 = raw_qty.replace(',', "").parse().unwrap_or(0);
            let price: f64 = raw_price.replace(',', "").parse().unwrap_or(0.0);
            if qty <= 0 || price <= 0.0 {
                continue;
            }

            let symbol = if raw_sym.contains('.') {
                raw_sym.to_string()
            } else if raw_sym.starts_with('6') {
                format!("{raw_sym}.SH")
            } else {
                format!("{raw_sym}.SZ")
            };

            let broker_ref = format!("csv_{}_{}_{}_{}", date, symbol, side, qty);
            // Check if already imported
            let count: i64 = self.conn.query_row(
                "SELECT count(*) FROM trades_fills WHERE account_id = ?1 AND broker_ref = ?2",
                params![account_id, broker_ref],
                |r| r.get(0),
            )?;
            if count > 0 {
                continue;
            }

            self.insert_fill(
                account_id,
                &symbol,
                side,
                qty,
                price,
                Some(date),
                Some(&broker_ref),
                None,
                None,
            )?;
            imported += 1;
        }

        tx.commit()?;
        Ok(imported)
    }
}
