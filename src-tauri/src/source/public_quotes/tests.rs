use super::*;
use crate::model::Config;
use std::collections::BTreeSet;

fn live_snapshot(kind: Kind) -> Result<()> {
    let cfg = Config {
        kind,
        symbols: vec![],
        ..Config::default()
    };
    let dir = tempfile::tempdir()?;
    let source = Source::new_at(&cfg, dir.path())?;
    let universe = source.public_universe(&|_, _| Ok(()))?;
    let exchanges: BTreeSet<_> = universe
        .rows
        .iter()
        .filter(|row| row.quote_ms.is_some())
        .map(|row| row.symbol.split_once('.').unwrap().1)
        .collect();
    assert_eq!(exchanges, BTreeSet::from(["BJ", "SH", "SZ"]));
    assert!(universe.total > 3_000);
    assert_eq!(universe.total, universe.rows.len());
    assert!(universe.rows.windows(2).all(|r| r[0].symbol < r[1].symbol));
    let quoted = universe
        .rows
        .iter()
        .filter(|row| row.quote_ms.is_some())
        .count();
    let pe = universe
        .rows
        .iter()
        .filter(|row| row.values.contains_key("pe_ttm"))
        .count();
    eprintln!(
        "{:?} 股票 {}，有交易时间 {}，有滚动市盈率 {}，行情时间 {:?} 至 {:?}",
        cfg.kind, universe.total, quoted, pe, universe.start_ms, universe.end_ms
    );
    assert!(quoted > 3_000 && pe > 3_000);
    Ok(())
}

#[test]
#[ignore = "requires public Eastmoney services"]
fn live_eastmoney_full_market() -> Result<()> {
    live_snapshot(Kind::Eastmoney)
}

#[test]
#[ignore = "requires public Tencent services"]
fn live_tencent_full_market() -> Result<()> {
    live_snapshot(Kind::Tencent)
}
