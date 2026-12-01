use super::*;
use crate::market::AlertEvent;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn no_quotes_cannot_generate_evidence_or_a_trade_plan() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let tools = ToolRegistry::new(&wb.conn, &mkt.conn, dir.path());
    let request = json!({"symbol":"600519.SH"});
    assert!(tools.call_tool("market.snapshot", &request).is_err());
    assert!(tools.call_tool("market.levels", &request).is_err());
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    assert!(rt.run_planner("600519.SH", 1, None).is_err());
    mkt.conn
        .execute(
            "INSERT INTO bars_1d (symbol,day,open,high,low,close,volume,turnover)
         VALUES ('600519.SH','2025-01-02',12,13,11,12,100,1)",
            [],
        )
        .unwrap();
    let first_bar = tools.call_tool("market.snapshot", &request).unwrap();
    assert_eq!(first_bar.data["last"], 12.0);
    assert!(first_bar.data["pct_chg"].is_null());
    assert!(first_bar.data["volume_ratio"].is_null());
    assert!(first_bar.summary.contains("2025-01-02"));
    assert!(!first_bar.summary.contains("涨跌幅"));
}

#[test]
fn unified_runtime_executes_all_four_modes_deterministically_offline() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    crate::storage::seed_offline_market_data(&mkt.conn).unwrap();

    let offline_cfg = LlmConfig {
        provider: "offline-test".into(),
        ..LlmConfig::default()
    };
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), offline_cfg);

    // 1. Harness mode
    let h = rt
        .run_harness(
            "thr_test",
            "执行 20 日放量突破对比回测",
            Some("af/volume-breakout"),
            None,
            false,
            None,
        )
        .unwrap();
    assert_eq!(h.mode, "harness");
    assert!(!h.evidence_ids.is_empty());
    assert!(h.artifacts.iter().any(|a| a.kind == "candidates"));
    assert!(h.artifacts.iter().any(|a| a.kind == "backtest_ab"));

    // 2. Planner mode
    let p = rt.run_planner("603728.SH", 1, Some(10_000.0)).unwrap();
    assert_eq!(p["mode"], "planner");
    assert!(p["draft"]["planned_qty"].as_i64().unwrap() >= 100);
    assert!(!p["evidence_ids"].as_array().unwrap().is_empty());

    // 3. EventRouter + Watcher single-hop with cooldown debounce
    let router = EventRouter::new(120);
    let ev = AlertEvent {
        id: 1,
        rule_id: Some(1),
        symbol: "603728.SH".into(),
        triggered_at: "2026-11-25T10:15:00Z".into(),
        message: "价格突破买入上限".into(),
        snapshot: json!({"last": 72.2}),
    };
    let r1 = router
        .route_alert(
            &wb.conn,
            &mkt.conn,
            dir.path(),
            LlmConfig::default(),
            &ev,
            72.2,
            "price_entry",
        )
        .unwrap();
    assert!(r1.routed);
    assert!(r1.card.is_some());

    // Immediate duplicate event must be debounced by EventRouter
    let r2 = router
        .route_alert(
            &wb.conn,
            &mkt.conn,
            dir.path(),
            LlmConfig::default(),
            &ev,
            72.2,
            "price_entry",
        )
        .unwrap();
    assert!(!r2.routed);

    // 4. Reviewer mode
    let rev = rt.run_reviewer(1, Some("2026-11-25")).unwrap();
    assert_eq!(rev["mode"], "reviewer");
    assert_eq!(rev["adherence_pct"], 100.0);
}

fn spawn_mock_http_server(
    responses: Vec<serde_json::Value>,
) -> (String, std::thread::JoinHandle<Vec<String>>) {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = std::thread::spawn(move || {
        let mut paths = Vec::new();
        for body_val in responses {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&stream);
            let mut header = String::new();
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                header.push_str(&line);
            }
            let len: usize = header
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse().ok())
                .unwrap_or(0);
            let mut req_body = vec![0u8; len];
            if len > 0 {
                reader.read_exact(&mut req_body).unwrap();
            }
            if let Some(first_line) = header.lines().next() {
                paths.push(first_line.to_string());
            }
            let body = serde_json::to_string(&body_val).unwrap();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        }
        paths
    });
    (format!("http://{addr}"), handle)
}

#[test]
fn jev_used_when_configured_and_falls_back_to_llm_on_low_confidence_or_disabled() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    crate::storage::seed_offline_market_data(&mkt.conn).unwrap();

    // 1. JEV configured with high confidence -> Watcher & Harness & Planner & Reviewer & Intent use JEV directly
    let (jev_url, jev_handle) = spawn_mock_http_server(vec![
        // 1) classify_command_intent
        json!({
            "model": "jev-latest",
            "answers": {
                "intent": { "type": "choice", "choice": "planner", "confidence": 0.94 }
            },
            "usage": { "input_tokens": 30, "output_tokens": 5 }
        }),
        // 2) run_watcher_single_hop
        json!({
            "model": "jev-latest",
            "answers": {
                "action_bias": { "type": "choice", "choice": "tighten_stop", "confidence": 0.91 },
                "risk_severity": { "type": "score", "score": 2.1, "confidence": 0.88 },
                "impacts_active_plan": { "type": "noul", "noul": 0.84 }
            },
            "usage": { "input_tokens": 80, "output_tokens": 12 }
        }),
        // 3) run_harness routing (needs_deep_llm=0.1 -> skips LLM ReAct)
        json!({
            "model": "jev-latest",
            "answers": {
                "matched_skill": { "type": "choice", "choice": "af/quiet-pullback", "confidence": 0.90 },
                "wants_whole_market": { "type": "noul", "noul": 0.05 },
                "wants_backtest_ab": { "type": "noul", "noul": 0.85 },
                "needs_deep_llm": { "type": "noul", "noul": 0.10 }
            },
            "usage": { "input_tokens": 60, "output_tokens": 10 }
        }),
        // 4) run_planner
        json!({
            "model": "jev-latest",
            "answers": {
                "setup_quality": { "type": "score", "score": 2.4, "confidence": 0.89 },
                "position_stance": { "type": "choice", "choice": "standard", "confidence": 0.92 },
                "discipline_compliant": { "type": "noul", "noul": 0.95 }
            },
            "usage": { "input_tokens": 50, "output_tokens": 8 }
        }),
        // 5) run_reviewer
        json!({
            "model": "jev-latest",
            "answers": {
                "discipline_grade": { "type": "score", "score": 2.8, "confidence": 0.93 },
                "primary_bias": { "type": "choice", "choice": "disciplined", "confidence": 0.91 },
                "needs_rule_tightening": { "type": "noul", "noul": 0.12 }
            },
            "usage": { "input_tokens": 45, "output_tokens": 7 }
        }),
    ]);

    let mut cfg = LlmConfig {
        provider: "ollama".into(),
        base_url: "http://127.0.0.1:9".into(), // unreachable regular LLM; proves JEV skips it when confident
        model_strong: "qwen-test-strong".into(),
        model_fast: "qwen-test-fast".into(),
        ..LlmConfig::default()
    };
    cfg.jev.enabled = true;
    cfg.jev.base_url = jev_url;
    cfg.jev.confidence_threshold = 0.75;

    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), cfg);

    assert_eq!(rt.classify_command_intent("看看这只票怎么买"), "planner");

    let card = rt
        .run_watcher_single_hop("603728.SH", "price_entry", 72.2)
        .unwrap();
    assert_eq!(card["model_used"], "jev:jev-latest");
    assert_eq!(card["jev_decision"]["action_bias"], "tighten_stop");
    assert_eq!(card["jev_decision"]["escalated_to_llm"], false);

    let h = rt
        .run_harness("thr_jev", "帮我选一下", None, None, false, None)
        .unwrap();
    assert_eq!(h.model_used, "jev:jev-latest");
    assert!(h.jev_routing.is_some());
    assert!(
        h.artifacts
            .iter()
            .any(|a| a.title.contains("af/quiet-pullback"))
    );
    assert!(h.artifacts.iter().any(|a| a.kind == "backtest_ab"));

    let p = rt.run_planner("603728.SH", 1, Some(10_000.0)).unwrap();
    assert_eq!(p["model_used"], "jev:jev-latest");
    assert_eq!(p["jev_assessment"]["position_stance"], "standard");

    let rev = rt.run_reviewer(1, Some("2026-11-25")).unwrap();
    assert_eq!(rev["model_used"], "jev:jev-latest");
    assert_eq!(rev["jev_assessment"]["primary_bias"], "disciplined");

    let jev_paths = jev_handle.join().unwrap();
    assert_eq!(jev_paths.len(), 5);
    assert!(
        jev_paths
            .iter()
            .all(|p| p.starts_with("POST /v1/systemone"))
    );
    assert_eq!(rt.gateway.config.used_tokens, 307);

    // 2. Low-confidence JEV escalates to configured regular LLM
    let (low_jev_url, low_jev_handle) = spawn_mock_http_server(vec![json!({
        "model": "jev-latest",
        "answers": {
            "action_bias": { "type": "choice", "choice": "hold_observe", "confidence": 0.42 },
            "risk_severity": { "type": "score", "score": 1.2, "confidence": 0.50 },
            "impacts_active_plan": { "type": "noul", "noul": 0.51 }
        },
        "usage": { "input_tokens": 40, "output_tokens": 6 }
    })]);
    let (llm_url, llm_handle) = spawn_mock_http_server(vec![
        // Escalation from low-confidence JEV watcher
        json!({
            "choices": [{ "message": { "content": "普通大模型复核：维持观察，关注成交量变化。" } }],
            "usage": { "total_tokens": 55 }
        }),
        // Direct regular LLM watcher when JEV is not configured
        json!({
            "choices": [{ "message": { "content": "未配置 JEV，直接由普通大模型完成盘中归因。" } }],
            "usage": { "total_tokens": 48 }
        }),
    ]);

    let mut esc_cfg = LlmConfig {
        provider: "ollama".into(),
        base_url: llm_url.clone(),
        model_strong: "qwen-test-strong".into(),
        model_fast: "qwen-test-fast".into(),
        ..LlmConfig::default()
    };
    esc_cfg.jev.enabled = true;
    esc_cfg.jev.base_url = low_jev_url;
    esc_cfg.jev.confidence_threshold = 0.75;

    let mut rt_esc = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), esc_cfg);
    let card_esc = rt_esc
        .run_watcher_single_hop("603728.SH", "price_entry", 72.2)
        .unwrap();
    assert_eq!(card_esc["model_used"], "jev:jev-latest->qwen-test-fast");
    assert_eq!(card_esc["jev_decision"]["escalated_to_llm"], true);
    assert!(
        card_esc["attribution"]
            .as_str()
            .unwrap()
            .contains("普通大模型复核")
    );
    let _ = low_jev_handle.join().unwrap();

    // 3. When JEV is NOT configured/enabled, uses configured regular LLM directly
    let mut no_jev_cfg = LlmConfig {
        provider: "ollama".into(),
        base_url: llm_url,
        model_strong: "qwen-test-strong".into(),
        model_fast: "qwen-test-fast".into(),
        ..LlmConfig::default()
    };
    no_jev_cfg.jev.enabled = false;
    let mut rt_plain = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), no_jev_cfg);
    let card_plain = rt_plain
        .run_watcher_single_hop("603728.SH", "price_entry", 72.2)
        .unwrap();
    assert_eq!(card_plain["model_used"], "qwen-test-fast");
    assert!(card_plain["jev_decision"].is_null());
    assert!(
        card_plain["attribution"]
            .as_str()
            .unwrap()
            .contains("未配置 JEV")
    );

    let llm_paths = llm_handle.join().unwrap();
    assert_eq!(llm_paths.len(), 2);
}

#[test]
fn jev_url_resolution_handles_trailing_paths() {
    assert_eq!(
        crate::ai::jev::resolve_systemone_url("https://api.typesafe.ai"),
        "https://api.typesafe.ai/v1/systemone"
    );
    assert_eq!(
        crate::ai::jev::resolve_systemone_url("https://api.typesafe.ai/v1/"),
        "https://api.typesafe.ai/v1/systemone"
    );
    assert_eq!(
        crate::ai::jev::resolve_systemone_url("https://jevtypesafeai.com/api/v1/decide"),
        "https://jevtypesafeai.com/api/v1/decide"
    );
}

#[test]
fn harness_inherits_prior_candidates_and_streams_phases() {
    use chrono::Utc;
    use rusqlite::params;
    use std::cell::RefCell;

    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();

    // Seed a prior turn in thr_ctx with limit-up candidates artifact
    let now = Utc::now().to_rfc3339();
    wb.conn
        .execute(
            "INSERT INTO harness_threads (id, title, pool_scope, created_at, updated_at)
             VALUES ('thr_ctx', '涨停测试', '全市场', ?1, ?1)",
            params![now],
        )
        .unwrap();
    let prior_art = json!([{
        "kind": "candidates",
        "title": "全市场实时选股与题材板块分类",
        "payload": {
            "target_date": "2026-11-26",
            "hits": [
                {
                    "symbol": "603728.SH",
                    "name": "鸣志电器",
                    "date": "2026-11-26",
                    "close": 58.0,
                    "pct_chg": 10.0,
                    "sector": "机器人",
                    "concepts": ["人形机器人", "减速器"],
                    "board_tag": "2连板 (2天2板) · 首封 09:35:00 · 炸板 0次",
                    "evidence": { "close": 58.0, "pct_chg": 10.0, "lbc": 2.0, "turnover_rate": 8.5, "seal_wan": 12000.0 }
                },
                {
                    "symbol": "000001.SZ",
                    "name": "平安银行",
                    "date": "2026-11-26",
                    "close": 11.4,
                    "pct_chg": 9.95,
                    "sector": "银行",
                    "concepts": ["破净股"],
                    "board_tag": "首板 · 首封 14:40:00 · 炸板 2次",
                    "evidence": { "close": 11.4, "pct_chg": 9.95, "lbc": 1.0, "turnover_rate": 3.2, "seal_wan": 800.0 }
                }
            ]
        }
    }]);
    wb.conn
        .execute(
            "INSERT INTO harness_steps (id, thread_id, role, mode, content, artifact_kind, artifact_json, evidence_ids_json, created_at)
             VALUES ('stp_prev', 'thr_ctx', 'assistant', 'harness', '已筛选 2 只涨停股', 'candidates', ?1, '[\"evi_prev\"]', ?2)",
            params![prior_art.to_string(), now],
        )
        .unwrap();

    let offline_cfg = LlmConfig {
        provider: "offline-test".into(),
        ..LlmConfig::default()
    };
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), offline_cfg);
    let streamed_phases = RefCell::new(Vec::new());
    let phase_cb = |p: &HarnessPhaseEvent| {
        streamed_phases.borrow_mut().push(p.clone());
    };

    let reply = rt
        .run_harness_with_phases(
            "thr_ctx",
            "在这些涨停股票中给我推荐一只明早开盘买入的股票",
            None,
            None,
            false,
            None,
            Some(&phase_cb),
        )
        .unwrap();

    assert!(reply.summary.contains("603728.SH"));
    assert!(reply.summary.contains("鸣志电器"));
    assert!(!reply.phases.is_empty());
    assert!(streamed_phases.borrow().iter().any(|p| p.kind == "intent"));
    assert!(streamed_phases.borrow().iter().any(|p| p.kind == "context"));
    assert!(
        streamed_phases
            .borrow()
            .iter()
            .any(|p| p.kind == "decision")
    );
    assert_eq!(reply.artifacts[0].kind, "candidates");
}

#[test]
fn harness_chat_prompt_and_tool_call_names_work_without_forcing_breakout() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();

    // 1. Offline conversational prompt "1" should NEVER force-execute af/volume-breakout
    let offline_cfg = LlmConfig {
        provider: "offline-test".into(),
        ..LlmConfig::default()
    };
    let mut rt_off = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), offline_cfg);
    let reply_off = rt_off
        .run_harness("thr_chat", "1", None, None, false, None)
        .unwrap();
    assert!(reply_off.tool_traces.is_empty());
    assert!(!reply_off.summary.contains("af/volume-breakout"));

    // 2. Online OpenAI-compatible ReAct: verify wire tool names sanitize `.` -> `_` and map back!
    let first_reply = json!({
        "choices": [{
            "message": {
                "content": "",
                "tool_calls": [{
                    "id": "call_1",
                    "type": "function",
                    "function": {
                        "name": "skill_list",
                        "arguments": "{}"
                    }
                }]
            }
        }],
        "usage": {"total_tokens": 25}
    });
    let second_reply = json!({
        "choices": [{
            "message": {
                "content": "已确认你的指令，当前工作台内共有多个已就绪选股心法。",
                "tool_calls": []
            }
        }],
        "usage": {"total_tokens": 30}
    });
    let (base_url, handle) = spawn_mock_http_server(vec![first_reply, second_reply]);
    let online_cfg = LlmConfig {
        provider: "ollama".into(),
        base_url,
        model_strong: "deepseek-chat".into(),
        model_fast: "deepseek-chat".into(),
        ..LlmConfig::default()
    };
    let mut rt_on = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), online_cfg);
    let reply_on = rt_on
        .run_harness(
            "thr_chat_on",
            "有哪些可用的选股技能？",
            None,
            None,
            false,
            None,
        )
        .unwrap();

    let _ = handle.join().unwrap();
    assert_eq!(reply_on.tool_traces.len(), 1);
    assert_eq!(reply_on.tool_traces[0].tool_name, "skill.list");
    assert!(reply_on.summary.contains("选股心法"));
}

#[test]
fn harness_synthesizes_final_answer_when_tool_hops_exhausted_and_prefers_winning_candidates() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    crate::storage::seed_offline_market_data(&mkt.conn).unwrap();

    // 6 tool-calling hops (exhausting `for hop in 0..6`), followed by forced tool-free 7th synthesis response!
    // Hop 0 runs af/quiet-pullback (hits offline stocks) AND af/first-yin-rebound (hits 0 offline stocks, last).
    let tool_hop_1 = json!({
        "choices": [{
            "message": {
                "content": "",
                "tool_calls": [
                    {
                        "id": "call_hit",
                        "type": "function",
                        "function": {
                            "name": "skill_run",
                            "arguments": "{\"skill_id\":\"af/quiet-pullback\"}"
                        }
                    },
                    {
                        "id": "call_zero",
                        "type": "function",
                        "function": {
                            "name": "skill_run",
                            "arguments": "{\"skill_id\":\"af/first-yin-rebound\"}"
                        }
                    }
                ]
            }
        }],
        "usage": {"total_tokens": 20}
    });
    let repeated_tool_hop = json!({
        "choices": [{
            "message": {
                "content": "",
                "tool_calls": [{
                    "id": "call_lvl",
                    "type": "function",
                    "function": {
                        "name": "market_levels",
                        "arguments": "{\"symbol\":\"600519.SH\"}"
                    }
                }]
            }
        }],
        "usage": {"total_tokens": 15}
    });
    let forced_final_synthesis = json!({
        "choices": [{
            "message": {
                "content": "重点关注 **600519.SH 贵州茅台**：符合缩量回踩形态，明早关注开盘承接。仅作量化研究参考，不构成投资建议。",
                "tool_calls": []
            }
        }],
        "usage": {"total_tokens": 35}
    });

    let (base_url, handle) = spawn_mock_http_server(vec![
        tool_hop_1,
        repeated_tool_hop.clone(),
        repeated_tool_hop.clone(),
        repeated_tool_hop.clone(),
        repeated_tool_hop.clone(),
        repeated_tool_hop,
        forced_final_synthesis,
    ]);
    let cfg = LlmConfig {
        provider: "ollama".into(),
        base_url,
        model_strong: "deepseek-reasoner".into(),
        model_fast: "deepseek-chat".into(),
        ..LlmConfig::default()
    };
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), cfg);
    let reply = rt
        .run_harness(
            "thr_synth",
            "明天早上我想买入一只股票，你给我推荐一下",
            None,
            None,
            false,
            None,
        )
        .unwrap();

    let paths = handle.join().unwrap();
    assert_eq!(paths.len(), 7);
    assert!(reply.summary.contains("600519.SH"));
    assert!(!reply.summary.starts_with("已完成确定性研究工具执行"));
    let first_hits = reply.artifacts[0].payload["hits"].as_array().unwrap();
    assert!(
        !first_hits.is_empty(),
        "must pick non-empty winning candidates instead of trailing 0-hit skill"
    );
    assert!(reply.artifacts[0].title.contains("af/quiet-pullback"));
}

#[test]
fn harness_slash_and_at_skill_invocation_binds_exact_skill_offline() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    crate::storage::seed_offline_market_data(&mkt.conn).unwrap();
    let offline_cfg = LlmConfig {
        provider: "offline-test".into(),
        ..LlmConfig::default()
    };
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), offline_cfg);

    let slash_reply = rt
        .run_harness(
            "thr_slash",
            "/缩量回踩 推荐观察标的",
            None,
            None,
            false,
            None,
        )
        .unwrap();
    assert!(slash_reply.artifacts[0].title.contains("af/quiet-pullback"));
    assert!(
        slash_reply
            .tool_traces
            .iter()
            .any(|t| t.tool_name == "skill.run" && t.data["skill_id"] == "af/quiet-pullback")
    );

    let at_reply = rt
        .run_harness("thr_at", "@af/quiet-pullback", None, None, false, None)
        .unwrap();
    assert!(at_reply.artifacts[0].title.contains("af/quiet-pullback"));
}

#[test]
fn market_flow_question_and_source_followup_use_only_market_evidence() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    let reply = rt
        .run_harness(
            "scope_test",
            "2025-01-06 北向资金净流入多少？",
            None,
            None,
            true,
            None,
        )
        .unwrap();
    assert_eq!(reply.tool_traces.len(), 1);
    assert_eq!(reply.tool_traces[0].tool_name, "market.fund_flow");
    assert!(reply.summary.contains("2025-01-06") && reply.summary.contains("无法计算"));
    assert!(!reply.summary.contains("账户"));
    let reply = rt
        .run_harness("scope_test", "哪里能查？", None, None, false, None)
        .unwrap();
    assert_eq!(reply.tool_traces[0].data["request"]["date"], "2025-01-06");
    assert!(
        !reply.tool_traces[0].data["request"]["sectors"]
            .as_bool()
            .unwrap()
    );
    let stored: String = wb
        .conn
        .query_row(
            "SELECT evidence_ids_json FROM harness_steps WHERE id=?1",
            [reply.step_id],
            |r| r.get(0),
        )
        .unwrap();
    assert!(stored.contains(&reply.evidence_ids[0]));
}

#[test]
#[ignore = "联网核验实际 Harness 问答及同一线程的板块追问"]
fn live_harness_market_flow_and_sector_followup() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    for prompt in ["今天的资金走势", "哪些板块流入多、卖出少？"] {
        let reply = rt
            .run_harness("live_flow", prompt, None, None, false, None)
            .unwrap();
        println!("{}\n{}", prompt, reply.summary);
        assert_eq!(reply.tool_traces.len(), 1);
        let tr = &reply.tool_traces[0];
        assert_eq!(tr.tool_name, "market.fund_flow");
        if tr.data["request"]["market"] == true {
            assert!(tr.data["market"]["main_net_yuan"].is_number());
        }
        assert!(
            tr.data["sectors"]["rows"]
                .as_array()
                .is_some_and(|v| !v.is_empty())
        );
    }
}

#[test]
fn industry_leader_question_has_a_scoped_tool_even_without_quote_history() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    let reply = rt
        .run_harness(
            "leader_test",
            "2018-01-03 有色金属 龙头推荐",
            None,
            None,
            false,
            None,
        )
        .unwrap();
    assert_eq!(
        reply
            .tool_traces
            .iter()
            .map(|t| t.tool_name.as_str())
            .collect::<Vec<_>>(),
        ["market.industry_leaders"]
    );
    assert!(reply.summary.contains("2018-01-03"));
    assert!(!reply.summary.contains("账户") && !reply.summary.contains("补齐日线"));
}

#[test]
fn industry_rankings_keep_the_day_scope_and_metric_across_turns() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let date = "2020-08-03";
    let cache = |name: &str, mut value: serde_json::Value| {
        value["retrieved_at"] = json!("2020-08-03T15:05:00+08:00");
        value["date"] = json!(date);
        mkt.conn
            .execute(
                "INSERT INTO fund_flow_cache(series,day,payload) VALUES(?1,?2,?3)",
                rusqlite::params![name, date, value.to_string()],
            )
            .unwrap();
    };
    cache(
        "sina_industry",
        json!({"rows":[{"name":"有色金属","node":"new_ysjs","net_yuan":90000000.0}]}),
    );
    cache(
        "industry_members/new_ysjs",
        json!({"expected":3,"listed":2,"membership_complete":false,
        "membership_symbols":["600111.SH","000831.SZ"],"rows":[
            {"symbol":"600111.SH","name":"甲","change_pct":3.5,"amount_yuan":8000000000.0,"source":"源一"},
            {"symbol":"000831.SZ","name":"乙","change_pct":4.0,"amount_yuan":80000000.0,"source":"源二","active_buy_lots":0,"active_sell_lots":123,"as_of":"2020-08-03T15:00:00+08:00"}
        ]}),
    );
    cache(
        "industry_funds/new_ysjs",
        json!({"source":"新浪","rows":[
            {"symbol":"600111.SH","name":"甲","net_yuan":123000000.0,"main_net_yuan":1000000.0},
            {"symbol":"000831.SZ","name":"乙","net_yuan":12000000.0,"main_net_yuan":9000000.0},
            {"symbol":"600000.SH","name":"行业外股票","net_yuan":99999000000.0,"main_net_yuan":99999000000.0}
        ]}),
    );
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    for (prompt, first) in [
        ("2020-08-03 有色金属 龙头推荐", "乙"),
        ("这个行业的资金龙头呢？", "甲"),
        ("那主力龙头呢？", "乙"),
    ] {
        let r = rt
            .run_harness("dated", prompt, None, None, false, None)
            .unwrap();
        assert_eq!(r.tool_traces.len(), 1);
        assert_eq!(r.tool_traces[0].tool_name, "market.industry_leaders");
        assert!(
            r.summary.contains(date) && r.summary.contains("已核验样本"),
            "{}",
            r.summary
        );
        assert_eq!(
            r.summary
                .lines()
                .find(|s| s.contains(".SH）") || s.contains(".SZ）"))
                .unwrap()
                .chars()
                .next(),
            first.chars().next()
        );
        assert!(!r.summary.contains("行业外股票"));
    }
    let lots = rt
        .run_harness("dated", "这几只股票各买了多少手？", None, None, false, None)
        .unwrap();
    assert!(
        lots.summary
            .contains("乙（000831.SZ） 主动买入 0 手，主动卖出 123 手"),
        "{}",
        lots.summary
    );
    assert!(lots.summary.contains("甲（600111.SH） 主动买入手数未取得"));
    let named = rt
        .run_harness("dated", "甲买了多少手？", None, None, false, None)
        .unwrap();
    assert!(named.summary.contains("600111.SH") && !named.summary.contains("000831.SZ"));
    let r = rt
        .run_harness(
            "dated",
            "同花顺为什么有领涨龙头标签？",
            None,
            None,
            false,
            None,
        )
        .unwrap();
    assert!(r.tool_traces.is_empty() && r.summary.contains("规则"));
}

#[test]
#[ignore = "联网验证行业成分、逐股行情和资金"]
fn live_industry_leader_followup_uses_today_and_registered_sources() {
    let dir = tempdir().unwrap();
    let (wb, mkt) = crate::storage::init_databases(dir.path()).unwrap();
    let sources = crate::store::Store::open(dir.path()).unwrap();
    sources.save(crate::model::Config::default(), "").unwrap();
    sources
        .save_source(
            None,
            crate::model::Config {
                kind: crate::model::Kind::Eastmoney,
                ..Default::default()
            },
            "",
            true,
            false,
        )
        .unwrap();
    assert_eq!(sources.configured_sources().unwrap().len(), 2);
    let mut rt = AgentRuntime::new(&wb.conn, &mkt.conn, dir.path(), LlmConfig::default());
    let first = rt
        .run_harness("live", "今天的资金走势", None, None, false, None)
        .unwrap();
    assert!(
        first.tool_traces[0].data["sectors"]["rows"]
            .as_array()
            .is_some_and(|r| r.iter().any(|s| s["node"] == "new_ysjs"))
    );
    for (q, k) in [
        ("有色金属  龙头推荐", "members"),
        ("这个行业的资金龙头呢？", "funds"),
    ] {
        let r = rt.run_harness("live", q, None, None, false, None).unwrap();
        println!("{}", r.summary);
        let tr = &r.tool_traces[0];
        assert_eq!(tr.tool_name, "market.industry_leaders");
        if k == "members" {
            assert!(tr.data["trade_lots"].as_object().is_some_and(
                |rows| rows.len() >= 3 && rows.values().all(|r| r["active_buy_lots"].is_u64())
            ));
            let follow = rt
                .run_harness(
                    "live",
                    "这几只股票分别买了多少手？",
                    None,
                    None,
                    false,
                    None,
                )
                .unwrap();
            assert_eq!(
                follow.tool_traces[0].data["stocks"],
                tr.data["context"]["shown"]
            );
            assert!(follow.summary.contains("主动买入"));
        }
        assert_eq!(tr.data["industry"], "有色金属");
        assert!(tr.data[k]["rows"].as_array().is_some_and(|xs| xs.len() > 1));
    }
}
