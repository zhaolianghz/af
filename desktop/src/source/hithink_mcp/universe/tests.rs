use super::*;
use std::cell::RefCell;

const TIME: i64 = 1_795_152_600_000;

fn quote(code: &str) -> Value {
    json!({"thscode":code, "last_price":10.3})
}

fn page(total: usize, items: Value) -> Value {
    json!({"total":total, "timestamp":TIME, "item":items})
}

fn read(pages: Vec<Value>) -> Result<Universe> {
    let mut pages = pages.into_iter();
    read_quotes(|_| pages.next().context("意外请求额外分页"), &|_, _| Ok(()))
}

#[test]
fn sparse_pages_consume_directory_slots_and_keep_verifiable_rows() {
    let mut offsets = Vec::new();
    let progress = RefCell::new(Vec::new());
    let universe = read_quotes(|offset| {
        offsets.push(offset);
        Ok(match offset {
            0 => page(204, json!([
                {"thscode":"000001.SZ", "last_price":null, "volume":12043, "turnover":123522.02, "price_change_ratio_pct":-1.72},
                {"thscode":"000002.SZ", "last_price":null},
            ])),
            100 => json!({"total":204,"timestamp":null, "item":[]}),
            200 => json!({"total":204,"timestamp":TIME-123, "item":[
                {"thscode":"920001.BJ", "name":" 测试名称 ", "last_price":18.6}]}),
            _ => anyhow::bail!("意外的分页偏移"),
        })
    }, &|loaded, total| {
        progress.borrow_mut().push((loaded, total));
        Ok(())
    }).unwrap();
    assert_eq!(offsets, [0, 100, 200]);
    assert_eq!(*progress.borrow(), [(100, 204), (200, 204), (204, 204)]);
    assert_eq!(universe.total, 204);
    assert_eq!(universe.rows.len(), 3);
    assert_eq!(
        (universe.start_ms, universe.end_ms),
        (Some(TIME - 123), Some(TIME))
    );
    let first = &universe.rows[0];
    assert_eq!(first.quote_ms, Some(TIME));
    assert_eq!(first.name, None);
    assert_eq!(first.values["volume"], 12043.);
    assert_eq!(first.values["turnover"], 123522.02);
    assert_eq!(first.values["price_change_ratio_pct"], -1.72);
    assert!(!first.values.contains_key("last_price"));
    assert_eq!(universe.rows[1].symbol, "000002.SZ");
    assert_eq!(universe.rows[1].quote_ms, None);
    assert!(universe.rows[1].values.is_empty());
    assert_eq!(universe.rows[2].name.as_deref(), Some("测试名称"));

    let universe = read(vec![
        json!({"total":101,"timestamp":null,"item":[quote("000001.SZ")]}),
        page(101, json!([quote("600000.SH")])),
    ])
    .unwrap();
    assert_eq!(universe.total, 101);
    assert_eq!(universe.rows.len(), 2);
    assert_eq!(universe.rows[0].symbol, "000001.SZ");
    assert_eq!(universe.rows[0].quote_ms, None);
    assert!(universe.rows[0].values.is_empty());
    assert_eq!(universe.rows[1].symbol, "600000.SH");
}

#[test]
fn invalid_total_shape_timestamp_code_or_number_fails_the_scan() {
    for invalid in [
        json!({"timestamp":TIME,"item":[quote("000001.SZ")]}),
        json!({"total":1.5,"timestamp":TIME,"item":[]}),
        page(0, json!([])),
        page(MAX_SYMBOLS + 1, json!([])),
        page(1, json!([quote("600000.SH"), quote("600001.SH")])),
        json!({"total":1,"item":[quote("000001.SZ")]}),
        json!({"total":1,"timestamp":"bad","item":[quote("000001.SZ")]}),
        json!({"total":1,"timestamp":0,"item":[quote("000001.SZ")]}),
        json!({"total":1,"timestamp":TIME,"item":{}}),
        page(1, json!([{"ticker":"600000","last_price":18}])),
        page(
            1,
            json!([{"thscode":"600000.SH","ticker":"000001","last_price":18}]),
        ),
        page(1, json!([quote("600000.HK")])),
        page(1, json!([quote("ABCDE1.SZ")])),
        page(1, json!([{"thscode":"600000.SH","volume":-1}])),
        page(1, json!([{"thscode":"600000.SH","volume":"--"}])),
    ] {
        assert!(read(vec![invalid.clone()]).is_err(), "accepted {invalid}");
    }
}

#[test]
fn zero_prices_remain_unavailable_and_zero_turnover_volume_and_change_are_observations() {
    let universe = read(vec![page(1, json!([{
        "thscode":"000001.SZ", "last_price":0, "open_price":0, "high_price":0, "low_price":0,
        "prev_price":7.4, "price_change":0, "price_change_ratio_pct":0, "volume":0, "turnover":0,
    }]))]).unwrap();
    let values = &universe.rows[0].values;
    for price in ["last_price", "open_price", "high_price", "low_price"] {
        assert!(!values.contains_key(price));
    }
    assert_eq!(values["prev_price"], 7.4);
    for observed in [
        "volume",
        "turnover",
        "price_change",
        "price_change_ratio_pct",
    ] {
        assert_eq!(values[observed], 0.);
    }
}

#[test]
fn changed_total_repeated_page_or_rollback_cannot_publish_earlier_quotes() {
    for bad in [
        page(105, json!([quote("920001.BJ")])),
        page(101, json!([quote("600000.SH")])),
        page(101, json!([quote("000001.SZ")])),
    ] {
        let first = page(101, json!([quote("600000.SH")]));
        assert!(read(vec![first, bad]).is_err());
    }
    assert!(read(vec![page(101, json!([quote("000001.SZ")]))]).is_err());
    assert!(
        read(vec![page(
            2,
            json!([quote("000001.SZ"), quote("000001.SZ")])
        )])
        .is_err()
    );
}

#[test]
fn cancelling_a_quote_page_prevents_the_next_request() {
    let mut offsets = Vec::new();
    let result = read_quotes(
        |offset| {
            offsets.push(offset);
            Ok(page(101, json!([quote("000001.SZ")])))
        },
        &|_, _| anyhow::bail!("本轮已取消"),
    );
    assert_eq!(offsets, [0]);
    assert_eq!(result.err().unwrap().to_string(), "本轮已取消");
}

#[test]
fn valuations_join_by_code_and_leave_gaps_and_untimed_metrics_unknown() {
    let mut rows = read(vec![page(
        4,
        json!([
            quote("000001.SZ"),
            quote("000002.SZ"),
            quote("000003.SZ"),
            quote("600000.SH")
        ]),
    )])
    .unwrap()
    .rows;
    let payload = json!({"total":2,"timestamp":TIME-456,"item":[
        {"thscode":"600000.SH","name":null,"pe_ttm":0},
        {"thscode":"000001.SZ","name":"*ST测试","pe_ttm":-6.12345,"pb_mrq":null}
    ]});
    join_valuations(&mut rows, payload).unwrap();
    assert_eq!(rows[0].values["pe_ttm"], -6.12345);
    assert_eq!(rows[0].valuation_ms, Some(TIME - 456));
    assert_eq!(rows[0].quote_ms, Some(TIME));
    assert_eq!(rows[0].name.as_deref(), Some("*ST测试"));
    assert!(!rows[0].values.contains_key("pb_mrq"));
    assert_eq!(rows[1].valuation_ms, None);
    assert!(!rows[1].values.contains_key("pe_ttm"));
    assert_eq!(rows[3].values["pe_ttm"], 0.);
    assert_eq!(rows[3].name, None);

    let untimed = json!({"total":1,"timestamp":null,"item":[
        {"thscode":"000002.SZ","name":"另一名称","pe_ttm":10}
    ]});
    join_valuations(&mut rows[1..=1], untimed).unwrap();
    assert_eq!(rows[1].name.as_deref(), Some("另一名称"));
    assert_eq!(rows[1].valuation_ms, None);
    assert!(!rows[1].values.contains_key("pe_ttm"));
    join_valuations(
        &mut rows[2..=2],
        json!({"total":0,"timestamp":null,"item":[]}),
    )
    .unwrap();
    assert_eq!(rows[2].valuation_ms, None);
}

#[test]
fn conflicting_or_short_directory_keeps_unproven_members_unknown() {
    for entries in [
        &["000001.SZ", "600000.SH"][..],
        &["000001.SZ", "000002.SZ", "600000.SH"][..],
    ] {
        let mut universe = read(vec![page(
            3,
            json!([quote("000001.SZ"), quote("920001.BJ")]),
        )])
        .unwrap();
        let directory = entries
            .iter()
            .map(|code| (code.to_string(), Some(format!("名称{code}"))))
            .collect();
        merge_directory(&mut universe, directory);
        assert_eq!(universe.total, 3);
        assert_eq!(universe.rows.len(), 2);
        assert_eq!(universe.rows[0].name.as_deref(), Some("名称000001.SZ"));
        assert_eq!(universe.rows[1].symbol, "920001.BJ");
        assert_eq!(universe.rows[1].name, None);
    }
}

#[test]
fn malformed_duplicate_or_unrequested_valuations_fail_the_batch() {
    for invalid in [
        page(2, json!([{"thscode":"000001.SZ"}])),
        page(1, json!([{"thscode":"600000.SH"}])),
        page(2, json!([{"thscode":"000001.SZ"},{"thscode":"000001.SZ"}])),
        page(1, json!([{"thscode":"000001.SZ","pe_ttm":"bad"}])),
    ] {
        let mut rows = read(vec![page(
            2,
            json!([quote("000001.SZ"), quote("000002.SZ")]),
        )])
        .unwrap()
        .rows;
        assert!(
            join_valuations(&mut rows, invalid.clone()).is_err(),
            "accepted {invalid}"
        );
    }
}
