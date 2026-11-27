use serde_json::{json, Value};
use usage_engine::batch1_extra as extra;
use usage_engine::batch1_sources as batch1;
use usage_engine::extended_sources as extended;
use usage_engine::js_json::stringify;
use usage_engine::normalize::normalize;
use usage_engine::parsed::Parsed;
use usage_engine::pathx as path;
use usage_engine::sources::parse_objects;
use usage_engine::usage_snapshot::select_usage_snapshot;

fn canon(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut out = serde_json::Map::new();
            for key in keys {
                out.insert(key.clone(), canon(&map[key]));
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(canon).collect()),
        other => other.clone(),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    stringify(&canon(a)) == stringify(&canon(b))
}

fn packed(parsed: &Parsed) -> Value {
    json!({"records": parsed.records, "warnings": parsed.warnings, "sessions": parsed.sessions})
}

#[test]
fn parser_matrix_matches_js_reference() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/sources-expected.json")).unwrap();
    let salt = fixture["salt"].as_str().unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let kind = case["kind"].as_str().unwrap();
        let empty = Vec::new();
        let objects = case.get("objects").and_then(|v| v.as_array()).unwrap_or(&empty);
        let rows = case.get("rows").and_then(|v| v.as_array()).unwrap_or(&empty);
        let file = case.get("file").and_then(|v| v.as_str()).unwrap_or("");
        let actual = match kind {
            "objects" => parse_objects(case["agent"].as_str().unwrap(), objects, salt, case["fallback"].as_str().unwrap()),
            "gemini" => extended::gemini(objects, salt, case["fallback"].as_str().unwrap()),
            "cursor" => extended::cursor(objects, salt),
            "csv" => extended::cursor_csv(case["text"].as_str().unwrap(), salt).unwrap(),
            "deepseek" => extended::deepseek(objects, salt, file).unwrap(),
            "zcode" => extended::zcode(rows, salt),
            "batch1" => batch1::parse(case["agent"].as_str().unwrap(), objects, salt, file),
            "intervals" => batch1::copilot_intervals(case["records"].as_array().unwrap()),
            "extra" => match case["agent"].as_str().unwrap() {
                "qwen" => extra::qwen(objects, salt),
                "kilo" => extra::kilo(objects, salt),
                "kimi" => extra::kimi(objects, salt, file),
                "continue" => extra::continue_rows(rows, salt),
                other => panic!("unknown extra agent {other}"),
            },
            other => panic!("unknown kind {other}"),
        };
        assert!(same(&packed(&actual), &case["expected"]), "case {name}\nactual {}\nwant {}", stringify(&packed(&actual)), stringify(&case["expected"]));
    }
}

#[test]
fn csv_identity_and_generation_match_js() {
    let record = json!({"timestamp": "2026-10-05T12:00:00.000Z", "model": "gpt-4.1", "inputUncached": 90, "output": 20, "cacheRead": 10, "cacheWrite": 5});
    assert_eq!(extended::csv_identity(&record), stringify(&json!(["2026-10-05T12:00:00.000Z", "gpt-4.1", 90, 20, 10, 5])));
    assert_eq!(extended::generation("E:/x/session.v3.jsonl.zstd"), Some(3));
    assert_eq!(extended::generation("E:/x/session.jsonl"), Some(0));
    assert_eq!(extended::generation("E:/x/other.jsonl"), None);
    let files = vec![
        "E:/x/a/session.jsonl".to_string(),
        "E:/x/a/session.v2.jsonl".to_string(),
        "E:/x/b/session.v2.jsonl".to_string(),
        "E:/x/b/session.v2.jsonl.zstd".to_string(),
    ];
    assert_eq!(extended::canonical_files(&files), vec!["E:/x/a/session.v2.jsonl".to_string(), "E:/x/b/session.v2.jsonl".to_string(), "E:/x/b/session.v2.jsonl.zstd".to_string()]);
    let _ = path::basename("x");
}

#[test]
fn deepseek_incomplete_frame_marks_partial() {
    // A truncated zstd frame reports DEEPSEEK_LOG_INCOMPLETE through the callback.
    let mut called = false;
    let bytes = [0x28u8, 0xb5, 0x2f, 0xfd, 0x00, 0x00, 0x09, 0x00, 0x00];
    let result = extended::decode_deepseek(&bytes, true, &mut || called = true);
    assert!(result.is_ok());
    assert!(called);
}

#[test]
fn codex_token_usage_record_dedupes_and_extracts_timing() {
    let rows = vec![
        json!({"type": "session_meta", "timestamp": "2026-11-20T01:00:00.000Z", "payload": {"id": "codex-tur-sess", "source": "cli"}}),
        json!({"type": "turn_context", "timestamp": "2026-11-20T01:00:00.000Z", "payload": {"turn_id": "t1", "model": "gpt-6.2-sol"}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:02.000Z", "payload": {"type": "agent_reasoning", "message": "hi"}}),
        json!({"type": "token_usage_record", "timestamp": "2026-11-20T01:00:05.000Z", "payload": {"response_id": "resp_1", "usage": {"input_tokens": 100, "output_tokens": 50, "cached_input_tokens": 20, "total_tokens": 150}}}),
        json!({"type": "token_usage_record", "timestamp": "2026-11-20T01:00:06.000Z", "payload": {"response_id": "resp_1", "usage": {"input_tokens": 100, "output_tokens": 50, "cached_input_tokens": 20, "total_tokens": 150}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:07.000Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 100, "output_tokens": 50, "total_tokens": 150}, "last_token_usage": {"input_tokens": 100, "output_tokens": 50, "total_tokens": 150}}}}),
    ];
    let parsed = parse_objects("codex", &rows, "salt", "fallback");
    assert_eq!(parsed.records.len(), 1);
    assert_eq!(parsed.records[0]["accountingKind"], json!("token-usage-record"));
    assert_eq!(parsed.records[0]["totalTokens"], json!(150));
    assert_eq!(parsed.records[0]["durationMs"], json!(5000));
    assert_eq!(parsed.records[0]["firstTokenMs"], json!(2000));
}

#[test]
fn claude_synthetic_iterations_and_1h_cache_match_js() {
    let rows = vec![
        json!({"type": "user", "timestamp": "2026-11-20T01:00:00.000Z", "sessionId": "s1", "message": {"role": "user", "content": "hi"}}),
        json!({"type": "assistant", "timestamp": "2026-11-20T01:00:01.000Z", "sessionId": "s1", "uuid": "u-syn", "message": {"id": "m-syn", "model": "<synthetic>", "usage": {"input_tokens": 0, "output_tokens": 0, "speed": null}}}),
        json!({"type": "assistant", "timestamp": "2026-11-20T01:00:02.000Z", "sessionId": "s1", "uuid": "u-nullspeed", "message": {"id": "m-ns", "model": "claude-opus-4-6", "usage": {"input_tokens": 10, "output_tokens": 5, "speed": null}}}),
        json!({"type": "assistant", "timestamp": "2026-11-20T01:00:04.000Z", "sessionId": "s1", "uuid": "u-iter", "message": {"id": "m-iter", "model": "claude-opus-4-6", "usage": {"input_tokens": 0, "output_tokens": 0, "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "iterations": [{"input_tokens": 120, "output_tokens": 30, "cache_read_input_tokens": 500, "cache_creation": {"ephemeral_5m_input_tokens": 10, "ephemeral_1h_input_tokens": 40}}]}}}),
    ];
    let parsed = parse_objects("claude", &rows, "salt", "fallback");
    assert_eq!(parsed.records.len(), 1);
    assert_eq!(parsed.records[0]["durationMs"], json!(4000));
    assert_eq!(parsed.records[0]["inputUncached"], json!(120));
    assert_eq!(parsed.records[0]["output"], json!(30));
    assert_eq!(parsed.records[0]["cacheRead"], json!(500));
    assert_eq!(parsed.records[0]["cacheWrite"], json!(50));
    assert_eq!(parsed.records[0]["cacheWrite1h"], json!(40));
}

#[test]
fn codex_empty_usage_service_tier_and_auto_review_match_js() {
    let rows = vec![
        json!({"type": "session_meta", "timestamp": "2026-11-20T01:00:00.000Z", "payload": {"id": "cs1", "source": "cli"}}),
        json!({"type": "turn_context", "timestamp": "2026-11-20T01:00:00.000Z", "payload": {"model": "codex-auto-review"}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:01.000Z", "payload": {"type": "thread_settings_applied", "thread_settings": {"service_tier": "priority"}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:02.000Z", "payload": {"type": "thread_settings_applied", "thread_settings": {"model": "codex-auto-review"}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:03.000Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 100, "output_tokens": 50, "total_tokens": 150}, "last_token_usage": {"input_tokens": 0, "output_tokens": 0, "cached_input_tokens": 0, "reasoning_output_tokens": 0, "total_tokens": 150}}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:05.000Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 200, "output_tokens": 80, "total_tokens": 280}, "last_token_usage": {"input_tokens": 100, "output_tokens": 30, "cached_input_tokens": 20, "total_tokens": 130}}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:06.000Z", "payload": {"type": "thread_settings_applied", "thread_settings": {"service_tier": null}}}),
        json!({"type": "event_msg", "timestamp": "2026-11-20T01:00:07.000Z", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": 250, "output_tokens": 90, "total_tokens": 340}, "last_token_usage": {"input_tokens": 50, "output_tokens": 10, "total_tokens": 60}}}}),
    ];
    let parsed = parse_objects("codex", &rows, "salt", "fallback");
    assert_eq!(parsed.records.len(), 2);
    assert_eq!(parsed.records[0]["model"], json!("gpt-5.6-luna"));
    assert_eq!(parsed.records[0]["serviceTier"], json!("fast"));
    assert!(parsed.records[1].get("serviceTier").is_none());
}

#[test]
fn counter_d1_zcode_ttft_d6_dsh_compaction_d21_and_snapshot_merge() {
    let norm = normalize(
        "workbuddy",
        &json!({"input_tokens": 10, "output_tokens": 5, "cache_read_input_tokens": 0, "prompt_cache_hit_tokens": 7}),
        &json!({"time": "2026-11-20T01:00:00Z", "model": "gpt-4.1", "id": "c1"}),
        "salt",
        "exclusive",
    ).unwrap();
    assert_eq!(norm["cacheRead"], json!(7));

    let norm_nested = normalize(
        "opencode",
        &json!({"input_tokens": 10, "output_tokens": 5, "cache": {"read": 9, "write": 3}}),
        &json!({"time": "2026-11-20T01:00:00Z", "model": "gpt-4.1", "id": "c2"}),
        "salt",
        "exclusive",
    ).unwrap();
    assert_eq!(norm_nested["cacheRead"], json!(9));
    assert_eq!(norm_nested["cacheWrite"], json!(3));

    let zcode = extended::zcode(
        &[
            json!({
                "id": "z1",
                "session_id": "zs1",
                "provider_id": "openai",
                "model_id": "gpt-4.1",
                "started_at": "2026-11-20T01:00:00.000Z",
                "completed_at": "2026-11-20T01:00:04.000Z",
                "time_to_first_token_ms": 350,
                "input_tokens": 10,
                "output_tokens": 5
            }),
            json!({
                "id": "z2",
                "session_id": "zs1",
                "provider_id": "openai",
                "model_id": "gpt-4.1",
                "started_at": "2026-11-20T01:00:00.000Z",
                "completed_at": "2026-11-20T01:00:04.000Z",
                "first_token_at": "2026-11-20T01:00:01.200Z",
                "time_to_first_token_ms": 0,
                "input_tokens": 10,
                "output_tokens": 5
            }),
        ],
        "salt",
    );
    assert_eq!(zcode.records.len(), 2);
    assert_eq!(zcode.records[0]["firstTokenMs"], json!(350));
    assert_eq!(zcode.records[1]["firstTokenMs"], json!(1200));

    let dsh = extended::deepseek(
        &[
            json!({
                "type": "session",
                "id": "dsh-s1",
                "isSeeded": false,
                "version": 3
            }),
            json!({
                "seq": 0,
                "time": "2026-11-20T01:00:00.000Z",
                "type": "compaction/summary",
                "data": {
                    "compactionId": "c1",
                    "model": "deepseek-chat",
                    "usage": {
                        "inputTokens": 80,
                        "outputTokens": 20,
                        "cacheReadTokens": 10
                    }
                }
            }),
        ],
        "salt",
        "E:/logs/session.v3.jsonl",
    )
    .unwrap();
    assert_eq!(dsh.records.len(), 1);
    assert_eq!(dsh.records[0]["totalTokens"], json!(110));

    let prev = json!({"provider": "anthropic", "model": "claude-opus-4-6", "timestamp": "2026-11-20T01:00:00Z", "quality": "measured", "inputUncached": 10, "output": 5, "cacheRead": 0, "cacheWrite": 100, "totalTokens": 115});
    let mut next = prev.clone();
    next["cacheWrite1h"] = json!(60);
    next["serviceTier"] = json!("fast");
    let sel = select_usage_snapshot(Some(&prev), &next);
    assert_eq!(sel.record["cacheWrite1h"], json!(60));
    assert_eq!(sel.record["serviceTier"], json!("fast"));
}
