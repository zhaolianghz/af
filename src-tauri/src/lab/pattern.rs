//! Fixed close-of-day screening rules. Inputs end at the signal day.
use crate::model::{Bar, BreakoutRules};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(super) enum Pattern {
    VolumeBreakout,
    QuietPullback,
}

impl Pattern {
    pub fn from_tool(tool: &str) -> Option<Self> {
        match tool {
            "volume-breakout" => Some(Self::VolumeBreakout),
            "quiet-pullback" => Some(Self::QuietPullback),
            _ => None,
        }
    }

    pub fn lookback(self) -> usize {
        match self {
            Self::VolumeBreakout => 20,
            Self::QuietPullback => 25,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::VolumeBreakout => "放量突破",
            Self::QuietPullback => "缩量回踩",
        }
    }

    pub fn signal(self, symbol: &str, today: Bar, history: &[Bar]) -> (bool, Value) {
        let (checks, reference) = match self {
            Self::VolumeBreakout => {
                let rules = BreakoutRules {
                    n: 20,
                    m: 5,
                    k: 2.0,
                };
                let p = rules.evaluate(symbol, history, today);
                (
                    vec![
                        json!({"label":"今日收盘 > 前20日最高价","actual":p.close,"threshold":p.previous_high,"passed":p.price_pass()}),
                        json!({"label":"今日量 ≥ 前5日均量×2，均量须为正","actual":p.volume,"threshold":p.average_volume*rules.k,"passed":p.volume_pass(rules.k)}),
                    ],
                    p.previous_high,
                )
            }
            Self::QuietPullback => {
                // h[24] is yesterday; h[19] is six sessions before today.
                let h = &history[history.len() - 25..];
                let yesterday = h[24];
                let sma = |bars: &[Bar]| {
                    let first = bars[0].close;
                    first
                        + bars
                            .iter()
                            .map(|b| (b.close - first) / bars.len() as f64)
                            .sum::<f64>()
                };
                let trend = sma(&h[5..]);
                let earlier = sma(&h[..20]);
                let prior_ma5 = sma(&h[20..]);
                let today_ma5 = sma(&[h[21], h[22], h[23], h[24], today]);
                let prior_volume = h[19].volume
                    + h[19..24]
                        .iter()
                        .map(|b| (b.volume - h[19].volume) / 5.)
                        .sum::<f64>();
                (
                    vec![
                        json!({"label":"昨日MA20 > 五个交易日前的MA20","actual":trend,"threshold":earlier,"passed":trend>earlier}),
                        json!({"label":"昨日收盘 < 前日收盘","actual":yesterday.close,"threshold":h[23].close,"passed":yesterday.close<h[23].close}),
                        json!({"label":"昨日收盘 ≤ 昨日MA5","actual":yesterday.close,"threshold":prior_ma5,"passed":yesterday.close<=prior_ma5}),
                        json!({"label":"0 < 昨日量 < 此前5日均量","actual":yesterday.volume,"threshold":prior_volume,"passed":yesterday.volume>0. && yesterday.volume<prior_volume}),
                        json!({"label":"今日收盘 > 今日MA5","actual":today.close,"threshold":today_ma5,"passed":today.close>today_ma5}),
                        json!({"label":"今日收盘 > 昨日收盘","actual":today.close,"threshold":yesterday.close,"passed":today.close>yesterday.close}),
                    ],
                    yesterday.close,
                )
            }
        };
        let hit = checks.iter().all(|c| c["passed"] == true);
        (
            hit,
            json!({"symbol":symbol, "status":if hit {"hit"} else {"miss"}, "checks":checks,
            "close":today.close,"reference":reference}),
        )
    }
}

/// Summarize only observable close-to-close outcomes, grouping by signal date.
pub(super) fn performance(days: &[Value]) -> Value {
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Returns {
        count: usize,
        wins: usize,
        sum: f64,
        by_stock: BTreeMap<String, (usize, f64)>,
    }
    impl Returns {
        fn add(&mut self, symbol: &str, change: f64) {
            self.count += 1;
            self.wins += usize::from(change > 0.);
            self.sum += change;
            let stock = self.by_stock.entry(symbol.to_owned()).or_default();
            stock.0 += 1;
            stock.1 += change;
        }
        fn finish(self) -> Value {
            let mut ranked: Vec<_> = self.by_stock.into_iter().collect();
            ranked.sort_by(|(a, (_, x)), (b, (_, y))| y.total_cmp(x).then_with(|| a.cmp(b)));
            let mean = |sum: f64, n: usize| (n > 0).then(|| sum / n as f64);
            let without = |n| {
                let (count, sum) = ranked
                    .iter()
                    .skip(n)
                    .map(|(_, s)| s)
                    .fold((0, 0.), |(n, s), (count, total)| (n + count, s + total));
                mean(sum, count)
            };
            json!({"observed":self.count,"wins":self.wins,"win_rate":mean(self.wins as f64,self.count),
                "mean":mean(self.sum,self.count),"stocks":ranked.len(),
                "stock_equal_mean":mean(ranked.iter().map(|(_, (n,s))|s / *n as f64).sum(),ranked.len()),
                "without_top5":without(5),"without_top10":without(10),
                "top5":ranked.iter().take(5).map(|(s,_)|s).collect::<Vec<_>>()})
        }
    }
    let mut groups = BTreeMap::<&str, [Returns; 2]>::new();
    for day in days {
        let year = &day["date"].as_str().expect("validated trading day")[..4];
        for group in [year, "全期"] {
            let stats = groups.entry(group).or_default();
            for row in day["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["status"] == "hit")
            {
                for (slot, key) in stats.iter_mut().zip(["t1", "t5"]) {
                    if let Some(change) = row[key]["change"].as_f64() {
                        slot.add(row["symbol"].as_str().expect("frozen pool member"), change);
                    }
                }
            }
        }
    }
    Value::Array(
        groups
            .into_iter()
            .map(|(year, [t1, t5])| json!({"year":year,"t1":t1.finish(),"t5":t5.finish()}))
            .collect(),
    )
}
