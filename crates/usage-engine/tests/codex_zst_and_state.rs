use rusqlite::Connection;
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use usage_engine::{
    js_json, policy,
    sources::{refresh_cache, scan_sources, ScanCache, ScanOptions},
    store::Store,
    transcript::{self, TranscriptControl},
};

fn write_zst_jsonl(file: &Path, rows: &[serde_json::Value]) {
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut text = String::new();
    for row in rows {
        text.push_str(&serde_json::to_string(row).unwrap());
        text.push('\n');
    }
    let compressed = zstd::stream::encode_all(text.as_bytes(), 3).unwrap();
    fs::write(file, compressed).unwrap();
}

#[test]
fn codex_reads_zst_rollouts_state_db_fallback_without_double_counting() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let root_str = root.to_str().unwrap().to_owned();
    let codex_home = root.join(".codex");
    let sessions_dir = codex_home.join("sessions/2026/08");
    let archived_dir = codex_home.join("archived_sessions");

    let uuid1 = "11111111-1111-4111-8111-111111111111";
    let uuid2 = "22222222-2222-4222-8222-222222222222";
    let uuid_missing = "33333333-3333-4333-8333-333333333333";

    let rows1 = vec![
        json!({"timestamp": "2026-08-05T10:00:00.000Z", "type": "session_meta", "payload": {"id": uuid1, "model_provider": "openai", "originator": "codex_vscode", "cwd": root_str}}),
        json!({"timestamp": "2026-08-05T10:00:01.000Z", "type": "turn_context", "payload": {"model": "gpt-5.4"}}),
        json!({"timestamp": "2026-08-05T10:00:02.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "hello"}]}}),
        json!({"timestamp": "2026-08-05T10:00:05.000Z", "type": "event_msg", "payload": {"type": "token_count", "info": {"last_token_usage": {"input_tokens": 100, "cached_input_tokens": 40, "output_tokens": 20, "reasoning_output_tokens": 3, "total_tokens": 120}, "total_token_usage": {"input_tokens": 100, "cached_input_tokens": 40, "output_tokens": 20, "reasoning_output_tokens": 3, "total_tokens": 120}}}}),
    ];
    write_zst_jsonl(&sessions_dir.join(format!("rollout-2026-08-05T10-00-00-{uuid1}.jsonl.zst")), &rows1);
    let plain_text = rows1
        .iter()
        .map(|r| serde_json::to_string(r).unwrap() + "\n")
        .collect::<String>();
    fs::write(
        sessions_dir.join(format!("rollout-2026-08-05T10-00-00-{uuid1}.jsonl")),
        plain_text,
    )
    .unwrap();

    let rows2 = vec![
        json!({"timestamp": "2026-09-01T10:00:00.000Z", "type": "session_meta", "payload": {"id": uuid2, "model_provider": "openai", "originator": "codex_cli_rs", "cwd": root_str}}),
        json!({"timestamp": "2026-09-01T10:00:01.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "archived"}]}}),
        json!({"timestamp": "2026-09-01T10:00:02.000Z", "type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "ok"}]}}),
        json!({"timestamp": "2026-09-01T10:00:03.000Z", "type": "token_usage_record", "payload": {"response_id": "resp-archived-1", "model": "gpt-5.4", "usage": {"input_tokens": 60, "cached_input_tokens": 10, "output_tokens": 15, "reasoning_output_tokens": 5, "total_tokens": 75}}}),
    ];
    write_zst_jsonl(
        &archived_dir.join(format!("rollout-2026-09-01T10-00-00-{uuid2}.jsonl.zst")),
        &rows2,
    );

    let db4 = Connection::open(codex_home.join("state_4.sqlite")).unwrap();
    db4.execute_batch(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER);
         INSERT INTO threads VALUES ('44444444-4444-4444-8444-444444444444', 999999, 1774104512);",
    )
    .unwrap();
    drop(db4);

    let db5 = Connection::open(codex_home.join("state_5.sqlite")).unwrap();
    db5.execute_batch(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER, updated_at INTEGER, model TEXT, model_provider TEXT, source TEXT, originator TEXT, cwd TEXT, title TEXT);"
    )
    .unwrap();
    db5.execute(
        "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
        rusqlite::params![uuid1, 999i64, 1785924000i64, 1785924005i64, "gpt-5.4", "openai", "vscode", root_str, "Existing rollout"],
    )
    .unwrap();
    db5.execute(
        "INSERT INTO threads VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9)",
        rusqlite::params![uuid_missing, 5000i64, 1774104512i64, 1780272000i64, "gpt-5.4", "openai", "vscode", root_str, "March thread"],
    )
    .unwrap();
    drop(db5);

    let roots = policy::roots(&root_str, &HashMap::new());
    let codex_roots: Vec<String> = roots["codex"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        policy::codex_state_dbs(&codex_roots).len(),
        1,
        "only highest state_N.sqlite selected"
    );

    let mut audit = policy::Audit::new();
    let mut cache = ScanCache::new("test-salt", true);
    let scan = scan_sources(
        &roots,
        "test-salt",
        &mut audit,
        ScanOptions {
            cache: Some(&mut cache),
            prepared: None,
        },
    );
    let codex = &scan["codex"];
    assert!(codex.errors.is_empty(), "errors: {:?}", codex.errors);
    assert_eq!(codex.records.len(), 3);
    let total: i64 = codex
        .records
        .iter()
        .filter_map(|r| r["totalTokens"].as_i64())
        .sum();
    assert_eq!(total, 120 + 75 + 5000);

    let agg = codex
        .records
        .iter()
        .find(|r| r["accountingKind"] == "session-aggregate")
        .unwrap();
    assert_eq!(agg["totalTokens"].as_i64(), Some(5000));
    assert_eq!(agg["model"].as_str(), Some("gpt-5.4"));
    assert_eq!(agg["entry"].as_str(), Some("desktop"));
    assert_eq!(agg["quality"].as_str(), Some("partial"));
    assert!(agg["inputUncached"].is_null());
    assert!(agg["timestamp"].as_str().unwrap().starts_with("2026-03"));

    let _ = refresh_cache(&roots, "test-salt", &mut audit, &mut cache, None);
    let idle = refresh_cache(&roots, "test-salt", &mut audit, &mut cache, None);
    assert!(!idle.changed);
    assert_eq!(idle.failures, 0);
}

#[test]
fn retained_codex_detailed_records_suppress_state_db_after_rollout_removal() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let root_str = root.to_str().unwrap().to_owned();
    let codex_home = root.join(".codex");
    let uuid = "55555555-5555-4555-8555-555555555555";
    let rollout = codex_home
        .join("sessions/2026/10")
        .join(format!("rollout-2026-10-01T00-00-00-{uuid}.jsonl.zst"));
    write_zst_jsonl(
        &rollout,
        &[
            json!({"timestamp": "2026-10-01T00:00:00.000Z", "type": "session_meta", "payload": {"id": uuid, "model_provider": "openai", "originator": "codex_cli_rs", "cwd": root_str}}),
            json!({"timestamp": "2026-10-01T00:00:02.000Z", "type": "token_usage_record", "payload": {"response_id": "r1", "model": "gpt-5.4", "usage": {"input_tokens": 200, "cached_input_tokens": 50, "output_tokens": 100, "reasoning_output_tokens": 10, "total_tokens": 300}}}),
        ],
    );
    let db5 = Connection::open(codex_home.join("state_5.sqlite")).unwrap();
    db5.execute_batch(
        "CREATE TABLE threads (id TEXT PRIMARY KEY, tokens_used INTEGER, created_at INTEGER, model TEXT);"
    )
    .unwrap();
    db5.execute(
        "INSERT INTO threads VALUES (?1, 300, 1790812800, 'gpt-5.4')",
        [uuid],
    )
    .unwrap();
    drop(db5);

    let roots = policy::roots(&root_str, &HashMap::new());
    let usage_dir = root.join("usage");
    let usage_str = usage_dir.to_str().unwrap();
    let mut store = Store::new(usage_str, &roots).unwrap();
    let salt = store.state["salt"].as_str().unwrap().to_owned();
    let scan1 = scan_sources(&roots, &salt, &mut policy::Audit::new(), ScanOptions { cache: None, prepared: None });
    store.ingest(&scan1, &json!({"status": "passed"})).unwrap();

    fs::remove_file(&rollout).unwrap();
    let mut store2 = Store::new(usage_str, &roots).unwrap();
    let scan2 = scan_sources(&roots, &salt, &mut policy::Audit::new(), ScanOptions { cache: None, prepared: None });
    store2.ingest(&scan2, &json!({"status": "passed"})).unwrap();
    let codex_recs: Vec<_> = store2.state["records"]
        .as_object()
        .unwrap()
        .values()
        .filter(|r| r["agent"] == "codex")
        .collect();
    assert_eq!(codex_recs.len(), 1);
    assert_eq!(codex_recs[0]["accountingKind"].as_str(), Some("token-usage-record"));
    assert_eq!(codex_recs[0]["totalTokens"].as_i64(), Some(300));
}

#[test]
fn codex_transcript_reads_zst_by_uuid_and_split_header() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let root_str = root.to_str().unwrap().to_owned();
    let codex_home = root.join(".codex");
    let uuid_main = "66666666-6666-4666-8666-666666666666";
    let uuid_split = "77777777-7777-4777-8777-777777777777";
    let uuid_tail = "88888888-8888-4888-8888-888888888888";

    write_zst_jsonl(
        &codex_home.join(format!("sessions/2026/08/rollout-2026-08-05T10-00-00-{uuid_main}.jsonl.zst")),
        &[
            json!({"timestamp": "2026-08-05T10:00:00.000Z", "type": "session_meta", "payload": {"id": uuid_main, "cwd": root_str}}),
            json!({"timestamp": "2026-08-05T10:00:01.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "check zstd needle alpha"}]}}),
            json!({"timestamp": "2026-08-05T10:00:02.000Z", "type": "response_item", "payload": {"type": "message", "role": "assistant", "content": [{"type": "output_text", "text": "verified compressed rollout"}]}}),
        ],
    );
    write_zst_jsonl(
        &codex_home.join(format!("archived_sessions/rollout-2026-08-06T10-00-00-{uuid_main}_{uuid_tail}.jsonl.zst")),
        &[
            json!({"timestamp": "2026-08-06T10:00:00.000Z", "type": "session_meta", "payload": {"id": uuid_split, "cwd": root_str}}),
            json!({"timestamp": "2026-08-06T10:00:01.000Z", "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "split filename header match"}]}}),
        ],
    );

    let roots = policy::roots(&root_str, &HashMap::new());
    let codex_roots: Vec<String> = roots["codex"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    let control = TranscriptControl::default();
    let view_main = transcript::preview("codex", uuid_main, &codex_roots, None, &control).unwrap();
    let text_main = js_json::stringify(&view_main);
    assert!(text_main.contains("check zstd needle alpha"), "{text_main}");

    let view_split = transcript::preview("codex", uuid_split, &codex_roots, None, &control).unwrap();
    let text_split = js_json::stringify(&view_split);
    assert!(text_split.contains("split filename header match"), "{text_split}");
}
