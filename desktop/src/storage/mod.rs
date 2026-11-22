pub mod market;
pub mod migrate;
pub mod workbench;

pub use market::MarketDb;
pub use workbench::WorkbenchDb;

use anyhow::Result;
use std::path::Path;

pub fn init_databases(dir: &Path) -> Result<(WorkbenchDb, MarketDb)> {
    let wb = WorkbenchDb::open(dir)?;
    let mkt = MarketDb::open(dir)?;
    let _ = migrate::check_and_migrate(dir);
    Ok((wb, mkt))
}
