pub mod backup;
pub mod diagnostics;
pub mod market;
pub mod migrate;
pub mod workbench;

#[cfg(test)]
mod tests;

pub use backup::{DbStats, db_stats, export_encrypted_backup, restore_encrypted_backup};
pub use diagnostics::{append_diag_log, export_redacted_diagnostics, sanitize_log_text};
#[cfg(test)]
pub use market::seed_offline_market_data;
pub use market::{
    ActivePoolSyncReport, MarketDb, hydrate_active_pool, hydrate_bars_from_tencent,
    hydrate_intraday_from_tencent, refresh_live_quotes_batch, refresh_symbol_daily_from_tencent,
    resolve_instrument_symbol, sync_active_pool_incremental,
};
pub use workbench::WorkbenchDb;

use anyhow::Result;
use std::path::Path;

pub fn init_databases(dir: &Path) -> Result<(WorkbenchDb, MarketDb)> {
    let wb = WorkbenchDb::open(dir)?;
    crate::lab::legacy::import_conversations(dir, &wb.conn)?;
    crate::lab::legacy::recover_runs(dir)?;
    let mkt = MarketDb::open(dir)?;
    let _ = migrate::check_and_migrate(dir);
    let _ = crate::skills::SkillService::new(&wb.conn).seed_builtins();
    Ok((wb, mkt))
}
