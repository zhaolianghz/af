use super::provider::IntradayBar;

pub fn aggregate_bars(bars_1m: &[IntradayBar], target_mins: usize) -> Vec<IntradayBar> {
    if bars_1m.is_empty() || target_mins <= 1 {
        return bars_1m.to_vec();
    }

    let mut result = Vec::new();
    let mut chunk: Vec<&IntradayBar> = Vec::new();

    for bar in bars_1m {
        chunk.push(bar);
        if chunk.len() == target_mins {
            let open = chunk[0].open;
            let close = chunk.last().unwrap().close;
            let high = chunk
                .iter()
                .map(|b| b.high)
                .fold(f64::NEG_INFINITY, f64::max);
            let low = chunk.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
            let volume: f64 = chunk.iter().map(|b| b.volume).sum();
            let turnover: f64 = chunk.iter().map(|b| b.turnover).sum();

            result.push(IntradayBar {
                timestamp: chunk.last().unwrap().timestamp.clone(),
                open,
                high,
                low,
                close,
                volume,
                turnover,
            });
            chunk.clear();
        }
    }

    // Trailing partial bar
    if !chunk.is_empty() {
        let open = chunk[0].open;
        let close = chunk.last().unwrap().close;
        let high = chunk
            .iter()
            .map(|b| b.high)
            .fold(f64::NEG_INFINITY, f64::max);
        let low = chunk.iter().map(|b| b.low).fold(f64::INFINITY, f64::min);
        let volume: f64 = chunk.iter().map(|b| b.volume).sum();
        let turnover: f64 = chunk.iter().map(|b| b.turnover).sum();

        result.push(IntradayBar {
            timestamp: chunk.last().unwrap().timestamp.clone(),
            open,
            high,
            low,
            close,
            volume,
            turnover,
        });
    }

    result
}

pub fn sma(prices: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut result = Vec::with_capacity(prices.len());
    if period == 0 {
        return vec![None; prices.len()];
    }

    let mut sum = 0.0;
    for (i, &p) in prices.iter().enumerate() {
        sum += p;
        if i + 1 >= period {
            if i >= period {
                sum -= prices[i - period];
            }
            result.push(Some(sum / period as f64));
        } else {
            result.push(None);
        }
    }
    result
}

pub fn ema(prices: &[f64], period: usize) -> Vec<Option<f64>> {
    let mut result = Vec::with_capacity(prices.len());
    if period == 0 || prices.is_empty() {
        return vec![None; prices.len()];
    }

    let multiplier = 2.0 / (period as f64 + 1.0);
    let mut prev_ema = None;

    for (i, &p) in prices.iter().enumerate() {
        if i + 1 < period {
            result.push(None);
        } else if i + 1 == period {
            let sum: f64 = prices[..period].iter().sum();
            let initial = sum / period as f64;
            prev_ema = Some(initial);
            result.push(Some(initial));
        } else if let Some(last) = prev_ema {
            let val = (p - last) * multiplier + last;
            prev_ema = Some(val);
            result.push(Some(val));
        }
    }
    result
}

pub fn macd(
    prices: &[f64],
    fast_period: usize,
    slow_period: usize,
    signal_period: usize,
) -> Vec<(Option<f64>, Option<f64>, Option<f64>)> {
    let fast_ema = ema(prices, fast_period);
    let slow_ema = ema(prices, slow_period);

    let mut dif_vec = Vec::with_capacity(prices.len());
    let mut dif_valid_series = Vec::new();
    let mut valid_indices = Vec::new();

    for (i, (&f, &s)) in fast_ema.iter().zip(slow_ema.iter()).enumerate() {
        match (f, s) {
            (Some(f_val), Some(s_val)) => {
                let dif = f_val - s_val;
                dif_vec.push(Some(dif));
                dif_valid_series.push(dif);
                valid_indices.push(i);
            }
            _ => dif_vec.push(None),
        }
    }

    let dea_on_dif = ema(&dif_valid_series, signal_period);
    let mut result = Vec::with_capacity(prices.len());

    let mut dea_idx = 0;
    for (i, &dif) in dif_vec.iter().enumerate() {
        if valid_indices.contains(&i) {
            let dea = dea_on_dif[dea_idx];
            dea_idx += 1;
            let macd_bar = match (dif, dea) {
                (Some(d), Some(e)) => Some((d - e) * 2.0),
                _ => None,
            };
            result.push((dif, dea, macd_bar));
        } else {
            result.push((None, None, None));
        }
    }

    result
}

pub fn boll(prices: &[f64], period: usize, k: f64) -> Vec<(Option<f64>, Option<f64>, Option<f64>)> {
    let ma = sma(prices, period);
    let mut result = Vec::with_capacity(prices.len());

    for (i, &mid_opt) in ma.iter().enumerate() {
        match mid_opt {
            Some(mid) => {
                let slice = &prices[i + 1 - period..=i];
                let variance: f64 =
                    slice.iter().map(|&x| (x - mid).powi(2)).sum::<f64>() / period as f64;
                let std_dev = variance.sqrt();
                let upper = mid + k * std_dev;
                let lower = mid - k * std_dev;
                result.push((Some(mid), Some(upper), Some(lower)));
            }
            None => result.push((None, None, None)),
        }
    }

    result
}

pub fn atr(highs: &[f64], lows: &[f64], closes: &[f64], period: usize) -> Vec<Option<f64>> {
    let len = highs.len().min(lows.len()).min(closes.len());
    if len == 0 || period == 0 {
        return vec![None; len];
    }

    let mut tr = Vec::with_capacity(len);
    for i in 0..len {
        if i == 0 {
            tr.push(highs[i] - lows[i]);
        } else {
            let tr1 = highs[i] - lows[i];
            let tr2 = (highs[i] - closes[i - 1]).abs();
            let tr3 = (lows[i] - closes[i - 1]).abs();
            tr.push(tr1.max(tr2).max(tr3));
        }
    }

    sma(&tr, period)
}

pub fn volume_ratio(current_vol: f64, avg_vol_5d: f64) -> f64 {
    if avg_vol_5d > 0.0 {
        current_vol / avg_vol_5d
    } else {
        1.0
    }
}
