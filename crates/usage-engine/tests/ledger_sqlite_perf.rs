//! Phase 1 & Phase 2 targeted verification suite:
//! - BucketAcc vs legacy aggregate::add + finish_row exact equivalence
//! - Lossless streaming statistics.json -> statistics.db migration + archival
//! - SQLite corruption quarantine, blocked quarantine, and transient I/O read-only guarantees
//! - Incremental snapshot bucket splicing byte-for-byte parity vs cold full SQLite projection
//! - DST-safe local_day_range_ms bounds (spring-forward, fall-back, fixed offset)
//! - Indexed request_logs and session_summary correctness

use serde_json::{json, Map, Value};
use std::fs;
use usage_engine::aggregate::{add, BucketAcc};
use usage_engine::js_json::stringify;
use usage_engine::normalize::normalize;
use usage_engine::sources::AgentResult;
use usage_engine::store::{empty_scan, Store};
use usage_engine::store_io::atomic;
use usage_engine::time::parse_iso;
use usage_engine::usage_math::{local_day, local_day_range_ms};
use usage_engine::usage_projection::{finish_row, semantics};
use usage_engine::valuation::Pricing;

fn mask_volatile_snapshot_fields(snap: &mut Value) {
    if let Some(obj) = snap.as_object_mut() {
        obj.remove("generatedAt");
        obj.remove("collectedAt");
        if let Some(sources) = obj.get_mut("sources").and_then(Value::as_array_mut) {
            for src in sources {
                if let Some(s) = src.as_object_mut() {
                    s.remove("lastAttempt");
                    s.remove("lastSuccess");
                    s.remove("durationMs");
                }
            }
        }
    }
}

#[test]
fn bucket_acc_matches_aggregate_add_and_finish_row_for_all_edge_cases() {
    let mut pricing = Pricing::new(
        json!({
            "openai/gpt-4.1": {
                "inputUncached": 2e-6,
                "output": 8e-6,
                "cacheRead": 5e-7,
                "cacheWrite": 2.5e-6
            }
        }),
        json!({}),
        json!({"autoSync": false, "defaults": {}, "mappings": {}, "partialLowerBound": true}),
    );

    let cases = vec![
        // 1. Complete measured record with >=1000ms decode & e2e + cache savings
        json!({
            "id": "r1", "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1",
            "timestamp": "2026-11-28T10:00:00Z", "quality": "measured",
            "totalTokens": 1500, "inputUncached": 600, "output": 300, "cacheRead": 500,
            "cacheWrite": 100, "reasoning": 50, "durationMs": 3000, "firstTokenMs": 1000
        }),
        // 2. Sub-second decode burst (<1000ms decode excluded, e2e kept, firstTokenRecords incremented)
        json!({
            "id": "r2", "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1",
            "timestamp": "2026-11-28T10:05:00Z", "quality": "measured",
            "totalTokens": 900, "inputUncached": 400, "output": 500, "cacheRead": 0,
            "cacheWrite": 0, "reasoning": 0, "durationMs": 2200, "firstTokenMs": 1900
        }),
        // 3. Partial record with null cacheWrite (Iron Law #1: null != 0; lower_bound applies)
        json!({
            "id": "r3", "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1",
            "timestamp": "2026-11-28T10:10:00Z", "quality": "partial",
            "totalTokens": 400, "inputUncached": 250, "output": 150, "cacheRead": 0,
            "cacheWrite": null, "reasoning": null, "durationMs": 2500, "firstTokenMs": null
        }),
        // 4. Conflicted record (nullifies all breakdown buckets & excludes perf)
        json!({
            "id": "r4", "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1",
            "timestamp": "2026-11-28T10:15:00Z", "quality": "measured", "usageConflict": true,
            "totalTokens": 800, "inputUncached": 500, "output": 300, "cacheRead": 0,
            "cacheWrite": 0, "reasoning": 0, "durationMs": 4000, "firstTokenMs": 500
        }),
    ];

    // Check incremental prefixes (exact-only, exact+burst, exact+partial, exact+partial+conflict)
    for prefix_len in 1..=cases.len() {
        let mut map = Map::new();
        let mut acc = BucketAcc::new(json!("codex"), json!("cli"), json!("openai"), json!("gpt-4.1"));
        let base = json!({
            "date": "2026-11-28", "hour": 10,
            "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1"
        });
        for rec in &cases[..prefix_len] {
            let full = pricing.estimate_full(rec);
            add(&mut map, "k", &base, rec, &full.eval, &full.parts, full.savings, full.lower_bound);
            acc.add_record(rec, &full.eval, &full.parts, full.savings, full.lower_bound);
        }
        let mut expected = map.remove("k").unwrap();
        finish_row(&mut expected);
        let actual = acc.into_value("2026-11-28", Some(10), semantics());
        assert_eq!(
            stringify(&actual),
            stringify(&expected),
            "BucketAcc diverged from aggregate::add + finish_row at prefix_len={prefix_len}"
        );
    }
}

#[test]
fn streaming_migration_from_statistics_json_is_lossless_and_archives_legacy_file() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("usage");
    fs::create_dir_all(&app).unwrap();

    let mut r1 = normalize(
        "codex",
        &json!({"input_tokens": 1200, "output_tokens": 300, "cached_input_tokens": 400, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 50}),
        &json!({"id": "mig-1", "session": "s-1", "model": "gpt-4.1", "time": "2026-11-20T08:00:00Z", "durationMs": 3200, "firstTokenMs": 600}),
        "migration-salt",
        "inclusive",
    )
    .unwrap();
    // Attach an unknown future field to verify verbatim payload preservation.
    r1.as_object_mut()
        .unwrap()
        .insert("unknownFutureField".into(), json!({"nested": [1, null, "中文🙂"]}));
    let id1 = r1["id"].as_str().unwrap().to_owned();
    let sk1 = r1["sessionKey"].as_str().unwrap().to_owned();

    let r2 = normalize(
        "claude",
        &json!({"input_tokens": 500, "output_tokens": 100}),
        &json!({"id": "mig-2", "session": "s-2", "model": "claude-sonnet-4", "time": "2026-11-21T09:30:00Z"}),
        "migration-salt",
        "inclusive",
    )
    .unwrap();
    let id2 = r2["id"].as_str().unwrap().to_owned();

    let r_dup = normalize(
        "claude",
        &json!({"input_tokens": 500, "output_tokens": 100}),
        &json!({"id": "mig-dup", "session": "s-2", "model": "claude-sonnet-4", "time": "2026-11-21T09:30:00Z"}),
        "migration-salt",
        "inclusive",
    )
    .unwrap();
    let id_dup = r_dup["id"].as_str().unwrap().to_owned();

    let legacy = json!({
        "version": 1,
        "deviceId": "dev-mig-001",
        "salt": "migration-salt",
        "sequence": 7,
        "updatedAt": "2026-11-21T09:31:00.000Z",
        "records": {
            id1.clone(): r1.clone(),
            id2.clone(): r2.clone(),
            id_dup.clone(): r_dup.clone()
        },
        "duplicateIds": { id_dup.clone(): id2.clone() },
        "sessions": {
            sk1.clone(): {"agent": "codex", "id": "s-1", "cwd": "C:/synthetic/proj", "title": "Migration Title"}
        },
        "statuses": {
            "codex": {"agent": "codex", "status": "ok", "observedRecords": 1}
        }
    });
    atomic(&app.join("statistics.json"), &legacy, true).unwrap();

    let app_str = app.to_str().unwrap();
    let store = Store::new(app_str, &json!({})).expect("streaming migration succeeds");
    assert!(store.recovered.is_empty(), "clean migration has zero recoveries");
    assert!(app.join("statistics.db").exists(), "SQLite ledger created");
    assert!(!app.join("statistics.json").exists(), "legacy statistics.json archived out of active slot");
    let archived: Vec<_> = fs::read_dir(app.join("backups"))
        .expect("backups dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("statistics-migrated-v1-7"))
        .collect();
    assert_eq!(archived.len(), 1, "original statistics.json archived to backups/");

    assert_eq!(store.state["sequence"], json!(7));
    assert_eq!(store.state["salt"], json!("migration-salt"));
    assert_eq!(store.record_count(), 2, "duplicate record excluded from active count");
    assert_eq!(store.session_count(), 1);
    let stored_r1 = store.db().get_record_payload(&id1).expect("verbatim r1 payload");
    assert_eq!(
        stored_r1["unknownFutureField"],
        json!({"nested": [1, null, "中文🙂"]}),
        "unknown future field survived lossless migration"
    );
    assert_eq!(
        store.get_session(&sk1).unwrap()["title"],
        json!("Migration Title")
    );
    drop(store);

    // Reopen reads statistics.db directly with zero new archives or recoveries.
    let reopened = Store::new(app_str, &json!({})).expect("reopen from SQLite");
    assert!(reopened.recovered.is_empty());
    assert_eq!(reopened.record_count(), 2);
    assert_eq!(reopened.state["sequence"], json!(7));
}

#[test]
fn sqlite_corruption_quarantines_cleanly_and_transient_io_stays_read_only() {
    // 1. Corrupt statistics.db + sidecars -> quarantined & replaced with fresh valid DB
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::write(app.join("statistics.db"), b"not-a-valid-sqlite-database-file").unwrap();
        fs::write(app.join("statistics.db-wal"), b"stale-wal-bytes").unwrap();
        fs::write(app.join("statistics.db-shm"), b"stale-shm-bytes").unwrap();

        let store = Store::new(app.to_str().unwrap(), &json!({})).expect("quarantines corrupt db");
        assert_eq!(store.recovered.len(), 1);
        assert_eq!(store.recovered[0].code, "INVALID_JSON");
        assert!(store.recovered[0]
            .quarantined
            .as_deref()
            .unwrap()
            .starts_with("quarantine/"));
        assert!(app.join("statistics.db").is_file());
        drop(store);

        let reopened = Store::new(app.to_str().unwrap(), &json!({})).expect("clean reopen");
        assert!(reopened.recovered.is_empty());
    }

    // 2. Corrupt statistics.db with blocked quarantine directory -> read-only error, bytes untouched
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::write(app.join("statistics.db"), b"corrupt-bytes-must-survive").unwrap();
        fs::write(app.join("quarantine"), b"blocker-file").unwrap();

        let err = Store::new(app.to_str().unwrap(), &json!({})).err().unwrap();
        assert_eq!(err, "LOCAL_STORAGE_INVALID");
        assert_eq!(
            fs::read(app.join("statistics.db")).unwrap(),
            b"corrupt-bytes-must-survive"
        );
    }

    // 3. Transient I/O obstacle (directory named statistics.db) -> read-only error, no quarantine
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::create_dir(app.join("statistics.db")).unwrap();

        let err = Store::new(app.to_str().unwrap(), &json!({})).err().unwrap();
        assert_eq!(err, "LOCAL_STORAGE_INVALID");
        assert!(app.join("statistics.db").is_dir());
        assert!(!app.join("quarantine").exists());
    }
}

#[test]
fn incremental_snapshot_update_matches_cold_full_projection_byte_for_byte() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("usage");
    let app_str = app.to_str().unwrap();
    let mut store = Store::new(app_str, &json!({})).unwrap();
    let salt = store.state["salt"].as_str().unwrap().to_owned();

    // Round 1: initial multi-agent, multi-day scan
    let mut scan1 = empty_scan();
    scan1.insert(
        "codex".into(),
        AgentResult {
            detected: true,
            records: vec![
                normalize(
                    "codex",
                    &json!({"input_tokens": 1000, "output_tokens": 200, "cached_input_tokens": 300, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 40}),
                    &json!({"id": "c1", "session": "sc1", "model": "gpt-4.1", "entry": "cli", "time": "2026-11-25T10:00:00Z", "durationMs": 2500, "firstTokenMs": 500}),
                    &salt,
                    "inclusive",
                ).unwrap(),
                normalize(
                    "codex",
                    &json!({"input_tokens": 500, "output_tokens": 150, "cached_input_tokens": 100, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 20}),
                    &json!({"id": "c2", "session": "sc1", "model": "gpt-4.1", "entry": "cli", "time": "2026-11-26T14:00:00Z", "durationMs": 1800, "firstTokenMs": 400}),
                    &salt,
                    "inclusive",
                ).unwrap(),
            ],
            ..Default::default()
        },
    );
    scan1.insert(
        "claude".into(),
        AgentResult {
            detected: true,
            records: vec![
                normalize(
                    "claude",
                    &json!({"input_tokens": 800, "output_tokens": 250, "cache_read_input_tokens": 200, "cache_creation_input_tokens": 50}),
                    &json!({"id": "cl1", "session": "scl1", "model": "claude-sonnet-4", "entry": "cli", "time": "2026-11-26T14:15:00Z", "durationMs": 3000}),
                    &salt,
                    "exclusive",
                ).unwrap(),
            ],
            ..Default::default()
        },
    );
    let _ = store.ingest_collection(Some(&scan1), &Value::Null, None).unwrap();

    // Prime RAM + SQLite snapshot cache so Round 2 & Round 3 exercise the incremental splice path!
    let _ = store.snapshot().unwrap();

    // Round 2: update existing bucket on 2026-11-26 (same date as claude, testing in-place order!)
    // + add a brand new day 2026-11-27 + add a partial record with nulls (null propagation!).
    let mut scan2 = empty_scan();
    scan2.insert(
        "codex".into(),
        AgentResult {
            detected: true,
            records: vec![
                normalize(
                    "codex",
                    &json!({"total_tokens": 900}),
                    &json!({"id": "c3-partial", "session": "sc1", "model": "gpt-4.1", "entry": "cli", "time": "2026-11-26T14:30:00Z"}),
                    &salt,
                    "inclusive",
                ).unwrap(),
                normalize(
                    "codex",
                    &json!({"input_tokens": 400, "output_tokens": 100, "cached_input_tokens": 0, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 0}),
                    &json!({"id": "c4-newday", "session": "sc2", "model": "gpt-4.1", "entry": "desktop", "time": "2026-11-27T08:00:00Z", "durationMs": 1500, "firstTokenMs": 300}),
                    &salt,
                    "inclusive",
                ).unwrap(),
            ],
            ..Default::default()
        },
    );
    let mut inc_snap2 = store.ingest_collection(Some(&scan2), &Value::Null, None).unwrap();
    mask_volatile_snapshot_fields(&mut inc_snap2);

    // Compare against cold full SQLite projection (clearing cache on a fresh Store instance)
    {
        let mut cold_store = Store::new(app_str, &json!({})).unwrap();
        cold_store.db().clear_snapshot_cache();
        let mut cold_snap2 = cold_store.snapshot().unwrap();
        mask_volatile_snapshot_fields(&mut cold_snap2);
        assert_eq!(
            stringify(&inc_snap2),
            stringify(&cold_snap2),
            "Round 2 incremental snapshot must match cold full projection byte-for-byte"
        );
    }

    // Round 3: conflict replacement on an existing record (c1 upgraded with conflicting split -> null buckets)
    let mut scan3 = empty_scan();
    scan3.insert(
        "codex".into(),
        AgentResult {
            detected: true,
            records: vec![
                normalize(
                    "codex",
                    &json!({"input_tokens": 900, "output_tokens": 300, "cached_input_tokens": 300, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 40}),
                    &json!({"id": "c1", "session": "sc1", "model": "gpt-4.1", "entry": "cli", "time": "2026-11-25T10:00:00Z", "durationMs": 2500, "firstTokenMs": 500}),
                    &salt,
                    "inclusive",
                ).unwrap(),
            ],
            ..Default::default()
        },
    );
    let mut inc_snap3 = store.ingest_collection(Some(&scan3), &Value::Null, None).unwrap();
    mask_volatile_snapshot_fields(&mut inc_snap3);
    drop(store);

    let mut cold_store3 = Store::new(app_str, &json!({})).unwrap();
    cold_store3.db().clear_snapshot_cache();
    let mut cold_snap3 = cold_store3.snapshot().unwrap();
    mask_volatile_snapshot_fields(&mut cold_snap3);
    assert_eq!(
        stringify(&inc_snap3),
        stringify(&cold_snap3),
        "Round 3 conflict incremental snapshot must match cold full projection byte-for-byte"
    );
}

#[test]
fn local_day_range_ms_handles_dst_spring_forward_and_fall_back() {
    // 1. Fixed offset timezone (Asia/Shanghai): exact 24h span
    let (start, end, exact) = local_day_range_ms("Asia/Shanghai", "2026-06-15", "2026-06-15").unwrap();
    assert!(exact, "Asia/Shanghai has no DST and must return exact bounds");
    assert_eq!(end - start, 86_400_000);
    assert_eq!(local_day("Asia/Shanghai", start), "2026-06-15");
    assert_eq!(local_day("Asia/Shanghai", end - 1), "2026-06-15");
    assert_eq!(local_day("Asia/Shanghai", start - 1), "2026-06-14");
    assert_eq!(local_day("Asia/Shanghai", end), "2026-06-16");

    // 2. America/New_York spring-forward (2026-03-08, 23h local day): conservative superset (exact=false)
    let (s_sf, e_sf, exact_sf) = local_day_range_ms("America/New_York", "2026-03-08", "2026-03-08").unwrap();
    assert!(!exact_sf, "DST spring-forward day must disable exact SQL shortcut");
    let first_ms = parse_iso("2026-03-08T05:00:00.000Z").unwrap(); // 00:00 EST
    let last_ms = parse_iso("2026-03-09T03:59:59.999Z").unwrap(); // 23:59:59.999 EDT
    assert!(s_sf <= first_ms && last_ms < e_sf, "superset must cover full spring-forward local day");
    assert_eq!(local_day("America/New_York", first_ms), "2026-03-08");
    assert_eq!(local_day("America/New_York", last_ms), "2026-03-08");

    // 3. America/New_York fall-back (2026-11-01, 25h local day): conservative superset (exact=false)
    let (s_fb, e_fb, exact_fb) = local_day_range_ms("America/New_York", "2026-11-01", "2026-11-01").unwrap();
    assert!(!exact_fb, "DST fall-back day must disable exact SQL shortcut");
    let first_fb = parse_iso("2026-11-01T04:00:00.000Z").unwrap(); // 00:00 EDT
    let last_fb = parse_iso("2026-11-02T04:59:59.999Z").unwrap(); // 23:59:59.999 EST
    assert!(s_fb <= first_fb && last_fb < e_fb, "superset must cover full 25-hour fall-back day");
    assert_eq!(local_day("America/New_York", first_fb), "2026-11-01");
    assert_eq!(local_day("America/New_York", last_fb), "2026-11-01");
}

#[test]
fn sqlite_zero_byte_missing_table_and_large_truncated_db_quarantine_cleanly() {
    // 1. 0-byte statistics.db with blocked quarantine -> read-only error, stays 0 bytes with no sidecars
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        fs::write(app.join("statistics.db"), b"").unwrap();
        fs::write(app.join("quarantine"), b"blocker").unwrap();

        let err = Store::new(app.to_str().unwrap(), &json!({})).err().unwrap();
        assert_eq!(err, "LOCAL_STORAGE_INVALID");
        assert_eq!(fs::metadata(app.join("statistics.db")).unwrap().len(), 0);
        assert!(!app.join("statistics.db-wal").exists());
        assert!(!app.join("statistics.db-shm").exists());

        // Unblock quarantine -> 0-byte DB quarantines cleanly with preserved .db name (not .json)
        fs::remove_file(app.join("quarantine")).unwrap();
        let store = Store::new(app.to_str().unwrap(), &json!({})).expect("quarantines 0-byte db");
        assert_eq!(store.recovered.len(), 1);
        let q = store.recovered[0].quarantined.as_deref().unwrap();
        assert!(q.starts_with("quarantine/statistics.db-"), "got {q}");
        assert!(!q.ends_with(".json"), "sqlite quarantine must not append .json: {q}");
    }

    // 2. Valid DELETE-mode SQLite DB missing required ledger tables -> untouched if quarantine blocked,
    //    quarantined cleanly once unblocked
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let db_path = app.join("statistics.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch("PRAGMA journal_mode = DELETE; CREATE TABLE bogus(x INTEGER); INSERT INTO bogus VALUES (1);").unwrap();
        }
        let before_bytes = fs::read(&db_path).unwrap();
        fs::write(app.join("quarantine"), b"blocker").unwrap();
        let err = Store::new(app.to_str().unwrap(), &json!({})).err().unwrap();
        assert_eq!(err, "LOCAL_STORAGE_INVALID");
        assert_eq!(
            fs::read(&db_path).unwrap(),
            before_bytes,
            "missing-table DELETE-mode DB must not be mutated before quarantine"
        );
        assert!(!app.join("statistics.db-wal").exists());

        fs::remove_file(app.join("quarantine")).unwrap();
        let store = Store::new(app.to_str().unwrap(), &json!({})).expect("quarantines missing-table db");
        assert_eq!(store.recovered.len(), 1);
        assert_eq!(store.state["version"], json!(1));
    }

    // 3. >1 MiB truncated SQLite DB -> detected in O(1) via page_count * page_size > db_len & quarantined
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let app_str = app.to_str().unwrap();
        {
            let mut store = Store::new(app_str, &json!({})).unwrap();
            let big_pad = "x".repeat(4096);
            let mut recs = Map::new();
            for i in 0..400 {
                recs.insert(
                    format!("big-{i}"),
                    json!({
                        "id": format!("big-{i}"),
                        "timestamp": "2026-11-20T10:00:00Z",
                        "agent": "codex",
                        "entry": "cli",
                        "provider": "openai",
                        "model": "gpt-4.1",
                        "quality": "measured",
                        "totalTokens": 100,
                        "pad": big_pad
                    }),
                );
            }
            store.replace_state_for_test(&json!({"records": Value::Object(recs)})).unwrap();
            // Switch back to DELETE mode so all pages are flushed into main statistics.db file.
            store.db_mut().conn_mut().execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA journal_mode = DELETE;").unwrap();
        }
        let db_path = app.join("statistics.db");
        let full_len = fs::metadata(&db_path).unwrap().len();
        assert!(full_len > 1024 * 1024, "fixture DB must exceed 1 MiB (got {full_len})");
        // Truncate off last 32 KiB
        let f = fs::OpenOptions::new().write(true).open(&db_path).unwrap();
        f.set_len(full_len - 32_768).unwrap();
        drop(f);

        let store = Store::new(app_str, &json!({})).expect("detects and quarantines truncated >1 MiB db");
        assert_eq!(store.recovered.len(), 1);
        assert_eq!(store.record_count(), 0);
    }
}

#[test]
fn steady_state_rescan_with_shared_key_csv_identity_and_conflict_is_idempotent_without_backup_spam() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("usage");
    let app_str = app.to_str().unwrap();
    let mut store = Store::new(app_str, &json!({})).unwrap();
    let salt = store.state["salt"].as_str().unwrap().to_owned();

    // Build a scan with:
    // - opencode + mimo sharing the same sharedKey AND conflicting token split
    // - two Cursor export records sharing the same csvIdentity
    let mut opencode_rec = normalize(
        "opencode",
        &json!({"input": 100, "output": 20, "reasoning": 0, "cache": {"read": 0, "write": 0}}),
        &json!({"id": "shared-msg-1", "session": "s-shared", "model": "gpt-4.1", "time": "2026-11-25T12:00:00Z"}),
        &salt,
        "exclusive",
    )
    .unwrap();
    let mut mimo_rec = normalize(
        "mimo",
        &json!({"input": 90, "output": 30, "reasoning": 0, "cache": {"read": 0, "write": 0}}),
        &json!({"id": "shared-msg-1", "session": "s-shared", "model": "gpt-4.1", "time": "2026-11-25T12:00:00Z"}),
        &salt,
        "exclusive",
    )
    .unwrap();
    let op_id = opencode_rec["id"].as_str().unwrap().to_owned();
    let mm_id = mimo_rec["id"].as_str().unwrap().to_owned();
    let sk = "shared-key-idem-1";
    opencode_rec["sharedKey"] = json!(sk);
    opencode_rec["sharedRecordIds"] = json!([op_id.clone(), mm_id.clone()]);
    mimo_rec["sharedKey"] = json!(sk);
    mimo_rec["sharedRecordIds"] = json!([op_id, mm_id]);

    let mut csv1 = normalize(
        "cursor",
        &json!({"input_tokens": 200, "output_tokens": 50}),
        &json!({"id": "csv-1", "entry": "export", "model": "claude-sonnet-4", "time": "2026-11-25T13:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    let mut csv2 = normalize(
        "cursor",
        &json!({"input_tokens": 200, "output_tokens": 50}),
        &json!({"id": "csv-2", "entry": "export", "model": "claude-sonnet-4", "time": "2026-11-25T13:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    csv1["csvIdentity"] = json!("cursor-csv-idem-1");
    csv2["csvIdentity"] = json!("cursor-csv-idem-1");

    let mut scan = empty_scan();
    scan.insert(
        "opencode".into(),
        AgentResult { detected: true, records: vec![opencode_rec], ..Default::default() },
    );
    scan.insert(
        "mimo".into(),
        AgentResult { detected: true, records: vec![mimo_rec], ..Default::default() },
    );
    scan.insert(
        "cursor".into(),
        AgentResult { detected: true, records: vec![csv1, csv2], ..Default::default() },
    );

    let _ = store.ingest_collection(Some(&scan), &json!({"status": "passed"}), None).unwrap();
    let seq_after_first = store.state["sequence"].as_i64().unwrap();
    assert_eq!(store.record_count(), 2, "only 1 sharedKey owner + 1 csvIdentity owner active");
    let count_backups = || -> usize {
        fs::read_dir(app.join("backups"))
            .map(|d| d.filter_map(Result::ok).count())
            .unwrap_or(0)
    };
    let backups_after_first = count_backups();

    // Re-ingest the exact same scan 3 times: sequence & backup count MUST stay frozen!
    for round in 1..=3 {
        let snap = store.ingest_collection(Some(&scan), &json!({"status": "passed"}), None).unwrap();
        assert_eq!(
            store.state["sequence"].as_i64().unwrap(),
            seq_after_first,
            "steady-state rescan #{round} must not increment sequence"
        );
        assert_eq!(snap["sequence"].as_i64().unwrap(), seq_after_first);
        assert_eq!(
            count_backups(),
            backups_after_first,
            "steady-state rescan #{round} must not dump redundant backups"
        );
    }
}

#[test]
fn request_logs_rejects_invalid_dates_and_handles_wildcards_and_zero_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::new(dir.path().to_str().unwrap(), &json!({})).unwrap();
    store
        .replace_state_for_test(&json!({
            "records": {
                "r1": {
                    "id": "r1", "timestamp": "2026-11-28T10:00:00Z", "agent": "codex",
                    "provider": "openai", "model": "gpt-5", "entry": "cli",
                    "totalTokens": 100, "quality": "measured"
                },
                "r2": {
                    "id": "r2", "timestamp": "2026-11-28T11:00:00Z", "agent": "claude",
                    "provider": "anthropic", "model": "model_with_100%_tag", "entry": "cli",
                    "totalTokens": 200, "quality": "measured"
                }
            }
        }))
        .unwrap();

    // Invalid calendar date (Feb 30) must return 0 rows, NOT full table!
    let bad_day = store
        .request_logs(&json!({"day": "2026-02-30", "page": 1, "pageSize": 20}))
        .unwrap();
    assert_eq!(bad_day["total"], json!(0));
    assert_eq!(bad_day["rows"].as_array().unwrap().len(), 0);

    // Search containing SQL LIKE wildcards '%' and '_' matches literally only r2
    let pct = store
        .request_logs(&json!({"period": "all", "search": "100%", "page": 1, "pageSize": 20}))
        .unwrap();
    assert_eq!(pct["total"], json!(1));
    assert_eq!(pct["rows"][0]["id"], json!("r2"));

    let under = store
        .request_logs(&json!({"period": "all", "search": "_tag", "page": 1, "pageSize": 20}))
        .unwrap();
    assert_eq!(under["total"], json!(1));
    assert_eq!(under["rows"][0]["id"], json!("r2"));

    // Direct LedgerDb::query_request_logs with page=0, page_size=0 must clamp cleanly without panic
    let clamped = store
        .db()
        .query_request_logs("UTC", "2026-11-28", None, None, None, None, None, 0, 0)
        .unwrap();
    assert_eq!(clamped.total, 2);
    assert_eq!(clamped.rows.len(), 1);
}

#[test]
fn import_legacy_usage_dir_into_existing_sqlite_db_with_leftover_json_succeeds() {
    use usage_engine::store::import_legacy_usage_dir;

    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("legacy");
    let tgt = dir.path().join("target");
    fs::create_dir_all(&src).unwrap();
    fs::create_dir_all(&tgt).unwrap();

    // Create target statistics.db with known salt
    let salt = "shared-import-salt";
    let existing_rec = normalize(
        "codex",
        &json!({"total_tokens": 100}),
        &json!({"time": "2026-11-20T01:00:00Z", "id": "t1", "session": "st1"}),
        salt,
        "inclusive",
    )
    .unwrap();
    let existing_id = existing_rec["id"].as_str().unwrap().to_owned();
    {
        let mut store = Store::new(tgt.to_str().unwrap(), &json!({})).unwrap();
        store
            .replace_state_for_test(&json!({
                "salt": salt,
                "records": { existing_id: existing_rec }
            }))
            .unwrap();
    }
    // Place a leftover corrupt statistics.json beside statistics.db in target_dir!
    // Eager `.or(migrate_from_json)` would fail/quarantine here; lazy match skips it cleanly.
    fs::write(tgt.join("statistics.json"), b"{stale-leftover").unwrap();

    let incoming_rec = normalize(
        "claude",
        &json!({"total_tokens": 250}),
        &json!({"time": "2026-11-21T02:00:00Z", "id": "s1", "session": "ss1"}),
        salt,
        "inclusive",
    )
    .unwrap();
    let incoming_id = incoming_rec["id"].as_str().unwrap().to_owned();
    atomic(
        &src.join("statistics.json"),
        &json!({
            "version": 1, "deviceId": "legacy-dev", "salt": salt, "sequence": 5,
            "records": { incoming_id: incoming_rec }, "duplicateIds": {}, "sessions": {}, "statuses": {}
        }),
        true,
    )
    .unwrap();

    let report = import_legacy_usage_dir(&tgt, &src).expect("import into existing sqlite db succeeds");
    assert_eq!(report.imported_records, 1);
    let reopened = Store::new(tgt.to_str().unwrap(), &json!({})).unwrap();
    assert_eq!(reopened.record_count(), 2);
}

#[test]
fn recovered_config_notice_survives_unchanged_ingest_collection() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path();
    let app_str = app.to_str().unwrap();

    // 1. Prime SQLite ledger + persistent snapshot_cache
    {
        let mut store = Store::new(app_str, &json!({})).unwrap();
        let _ = store.snapshot().unwrap();
    }
    // 2. Corrupt preferences.json -> triggers recovery on next Store::new
    fs::write(app.join("preferences.json"), b"{bad-prefs").unwrap();
    let mut store = Store::new(app_str, &json!({})).unwrap();
    assert_eq!(store.recovered.len(), 1);
    assert_eq!(store.recovered[0].file, "preferences.json");

    // 3. Unchanged ingest_collection hits SQLite snapshot_cache same-seq fast path
    let empty = empty_scan();
    let snap = store.ingest_collection(Some(&empty), &Value::Null, None).unwrap();
    assert_eq!(
        snap["recovered"].as_array().map(Vec::len),
        Some(1),
        "recovered config entry must remain visible after unchanged ingest_collection"
    );
    let snap2 = store.snapshot().unwrap();
    assert_eq!(snap2["recovered"].as_array().map(Vec::len), Some(1));
}

#[test]
fn incremental_snapshot_bucket_removal_and_invalid_tur_timestamp_safety() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("usage");
    let app_str = app.to_str().unwrap();
    let mut store = Store::new(app_str, &json!({})).unwrap();
    let salt = store.state["salt"].as_str().unwrap().to_owned();

    // 1. Seed a workbuddy session-aggregate on 2026-11-10 and a claude record on 2026-11-20,
    //    plus a normal codex record on 2026-11-18 and a malformed-timestamp codex TUR record in same session.
    let mut wb_agg = normalize(
        "workbuddy",
        &json!({"total_tokens": 500}),
        &json!({"id": "wb-agg-1", "session": "wb-s1", "model": "gpt-4.1", "time": "2026-11-10T10:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    wb_agg["accountingKind"] = json!("session-aggregate");
    let claude_rec = normalize(
        "claude",
        &json!({"input_tokens": 300, "output_tokens": 100}),
        &json!({"id": "cl-1", "session": "cl-s1", "model": "claude-sonnet-4", "time": "2026-11-20T10:00:00Z"}),
        &salt,
        "exclusive",
    )
    .unwrap();
    let codex_hist = normalize(
        "codex",
        &json!({"input_tokens": 400, "output_tokens": 100}),
        &json!({"id": "cx-hist", "session": "cx-s1", "model": "gpt-4.1", "time": "2026-11-18T10:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    let mut bad_tur = codex_hist.clone();
    bad_tur["id"] = json!("cx-bad-tur");
    bad_tur["accountingKind"] = json!("token-usage-record");
    bad_tur["timestamp"] = json!("");

    store
        .replace_state_for_test(&json!({
            "records": {
                wb_agg["id"].as_str().unwrap(): wb_agg,
                claude_rec["id"].as_str().unwrap(): claude_rec,
                codex_hist["id"].as_str().unwrap(): codex_hist,
                "cx-bad-tur": bad_tur,
            }
        }))
        .unwrap();
    let snap_before = store.snapshot().unwrap();
    assert!(snap_before["daily"].as_array().unwrap().iter().any(|r| r["date"] == "2026-11-10"));

    // 2. Ingest a detailed workbuddy record on 2026-11-22 for session wb-s1 -> supersedes & REMOVES
    //    the entire 2026-11-10 bucket! Also ingest empty codex scan to verify bad TUR ts_ms=NULL
    //    does NOT delete cx-hist!
    let wb_detail = normalize(
        "workbuddy",
        &json!({"input_tokens": 400, "output_tokens": 100}),
        &json!({"id": "wb-det-1", "session": "wb-s1", "model": "gpt-4.1", "time": "2026-11-22T12:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    let mut scan = empty_scan();
    scan.insert(
        "workbuddy".into(),
        AgentResult { detected: true, records: vec![wb_detail], ..Default::default() },
    );
    scan.insert(
        "codex".into(),
        AgentResult { detected: true, records: vec![], ..Default::default() },
    );
    let mut inc_snap = store.ingest_collection(Some(&scan), &Value::Null, None).unwrap();
    mask_volatile_snapshot_fields(&mut inc_snap);

    // 2026-11-10 bucket must be completely removed and cx-hist must still exist!
    assert!(
        !inc_snap["daily"].as_array().unwrap().iter().any(|r| r["date"] == "2026-11-10"),
        "superseded 2026-11-10 bucket must be removed by incremental update"
    );
    assert!(
        store.db().get_record_payload(codex_hist["id"].as_str().unwrap()).is_some(),
        "malformed-timestamp TUR record (ts_ms = NULL) must not delete valid codex history"
    );
    drop(store);

    // Must match cold full SQLite projection byte-for-byte!
    let mut cold = Store::new(app_str, &json!({})).unwrap();
    cold.db().clear_snapshot_cache();
    let mut cold_snap = cold.snapshot().unwrap();
    mask_volatile_snapshot_fields(&mut cold_snap);
    assert_eq!(
        stringify(&inc_snap),
        stringify(&cold_snap),
        "bucket removal incremental snapshot must match cold full projection byte-for-byte"
    );
}

#[test]
fn large_healthy_wal_db_with_uncheckpointed_growth_and_clean_corrupt_wal_sidecar_safety() {
    // 1. Healthy >1 MiB WAL database with uncheckpointed growth in `-wal` (where
    //    `PRAGMA page_count * page_size > main db_len`) must NEVER trigger false quarantine,
    //    both while live and after an unclean shutdown copy (.db + -wal without -shm).
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join("live");
        let app_str = app.to_str().unwrap();
        let mut store = Store::new(app_str, &json!({})).unwrap();
        let big_pad = "w".repeat(4096);
        let mut recs = Map::new();
        for i in 0..400 {
            recs.insert(
                format!("wal-base-{i}"),
                json!({
                    "id": format!("wal-base-{i}"),
                    "timestamp": "2026-11-20T10:00:00Z",
                    "agent": "codex", "entry": "cli", "provider": "openai", "model": "gpt-4.1",
                    "quality": "measured", "totalTokens": 100, "pad": big_pad
                }),
            );
        }
        store
            .replace_state_for_test(&json!({"records": Value::Object(recs)}))
            .unwrap();
        store
            .db_mut()
            .conn_mut()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
        let main_len = fs::metadata(app.join("statistics.db")).unwrap().len();
        assert!(main_len > 1024 * 1024, "base WAL DB must exceed 1 MiB (got {main_len})");

        // Disable autocheckpoint and append 60 large rows into `-wal` so `PRAGMA page_count * page_size > main_len`!
        store
            .db_mut()
            .conn_mut()
            .execute_batch("PRAGMA wal_autocheckpoint = 0;")
            .unwrap();
        let salt = store.state["salt"].as_str().unwrap().to_owned();
        let mut new_recs = Vec::new();
        for i in 0..60 {
            let mut r = normalize(
                "codex",
                &json!({"input_tokens": 100, "output_tokens": 50}),
                &json!({"id": format!("wal-grow-{i}"), "session": "sw", "model": "gpt-4.1", "time": "2026-11-21T10:00:00Z"}),
                &salt,
                "inclusive",
            )
            .unwrap();
            r.as_object_mut().unwrap().insert("pad".into(), json!(big_pad));
            new_recs.push(r);
        }
        let mut scan = empty_scan();
        scan.insert(
            "codex".into(),
            AgentResult { detected: true, records: new_recs, ..Default::default() },
        );
        let _ = store.ingest_collection(Some(&scan), &Value::Null, None).unwrap();
        assert!(
            fs::metadata(app.join("statistics.db-wal")).map(|m| m.len()).unwrap_or(0) > 0,
            "uncheckpointed WAL frames must exist"
        );

        // Concurrent second open while WAL is uncheckpointed must succeed with ZERO recoveries!
        let concurrent = Store::new(app_str, &json!({})).expect("healthy uncheckpointed WAL must open cleanly");
        assert!(concurrent.recovered.is_empty());
        assert_eq!(concurrent.record_count(), 460);
        drop(concurrent);

        // Simulate unclean crash: copy `.db` + `-wal` (NO `-shm`) into a fresh directory and open!
        let crash_dir = dir.path().join("crash");
        fs::create_dir_all(&crash_dir).unwrap();
        fs::copy(app.join("statistics.db"), crash_dir.join("statistics.db")).unwrap();
        fs::copy(app.join("statistics.db-wal"), crash_dir.join("statistics.db-wal")).unwrap();
        drop(store);

        let recovered_store = Store::new(crash_dir.to_str().unwrap(), &json!({}))
            .expect("unclean WAL crash copy must replay cleanly without false quarantine");
        assert!(recovered_store.recovered.is_empty());
        assert_eq!(recovered_store.record_count(), 460);
    }

    // 2. Corrupt WAL-mode DB without `-wal`/`-shm` + blocked quarantine must leave exact bytes
    //    untouched AND create ZERO stray `-wal`/`-shm` sidecar files!
    {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path();
        let db_path = app.join("statistics.db");
        {
            let conn = rusqlite::Connection::open(&db_path).unwrap();
            conn.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE bogus(x INTEGER); INSERT INTO bogus VALUES (1);").unwrap();
        }
        // Clean close removes -wal/-shm while leaving WAL header bytes [18,19] == [2,2].
        let _ = fs::remove_file(app.join("statistics.db-wal"));
        let _ = fs::remove_file(app.join("statistics.db-shm"));
        let before = fs::read(&db_path).unwrap();
        fs::write(app.join("quarantine"), b"blocker").unwrap();

        let err = Store::new(app.to_str().unwrap(), &json!({})).err().unwrap();
        assert_eq!(err, "LOCAL_STORAGE_INVALID");
        assert_eq!(fs::read(&db_path).unwrap(), before);
        assert!(
            !app.join("statistics.db-wal").exists() && !app.join("statistics.db-shm").exists(),
            "read-only immutable verification must not create stray -wal/-shm sidecars on disk"
        );
    }
}

#[test]
fn incremental_snapshot_falls_back_cleanly_for_null_timestamp_records() {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("usage");
    let app_str = app.to_str().unwrap();
    let mut store = Store::new(app_str, &json!({})).unwrap();
    let salt = store.state["salt"].as_str().unwrap().to_owned();

    // Seed one record with malformed/empty timestamp (`ts_ms = NULL` in SQLite).
    store
        .replace_state_for_test(&json!({
            "records": {
                "bad-ts-1": {
                    "id": "bad-ts-1", "timestamp": "", "agent": "codex", "entry": "cli",
                    "provider": "openai", "model": "gpt-4.1", "quality": "measured", "totalTokens": 120
                }
            }
        }))
        .unwrap();
    let _ = store.snapshot().unwrap();

    // Ingest a second malformed-timestamp record in the same bucket (triggers NULL ts_ms fallback!).
    let mut rec2 = normalize(
        "codex",
        &json!({"input_tokens": 80, "output_tokens": 20}),
        &json!({"id": "bad-ts-2", "session": "s-bad", "model": "gpt-4.1", "entry": "cli", "time": "2026-11-25T10:00:00Z"}),
        &salt,
        "inclusive",
    )
    .unwrap();
    rec2["timestamp"] = json!("");
    let mut scan = empty_scan();
    scan.insert(
        "codex".into(),
        AgentResult { detected: true, records: vec![rec2], ..Default::default() },
    );
    let mut inc_snap = store.ingest_collection(Some(&scan), &Value::Null, None).unwrap();
    mask_volatile_snapshot_fields(&mut inc_snap);
    drop(store);

    let mut cold = Store::new(app_str, &json!({})).unwrap();
    cold.db().clear_snapshot_cache();
    let mut cold_snap = cold.snapshot().unwrap();
    mask_volatile_snapshot_fields(&mut cold_snap);
    assert_eq!(
        stringify(&inc_snap),
        stringify(&cold_snap),
        "NULL ts_ms fallback must match cold full projection byte-for-byte"
    );
}

#[test]
fn open_existing_and_import_handle_special_char_and_relative_paths() {
    use std::path::{Component, Path, PathBuf};
    use usage_engine::ledger_db::LedgerDb;
    use usage_engine::store::import_legacy_usage_dir;

    fn relative_between(from_dir: &Path, to_path: &Path) -> Option<PathBuf> {
        let from_c: Vec<Component<'_>> = from_dir.components().collect();
        let to_c: Vec<Component<'_>> = to_path.components().collect();
        if from_c.first() != to_c.first() {
            return None;
        }
        let mut common = 0;
        while common < from_c.len() && common < to_c.len() && from_c[common] == to_c[common] {
            common += 1;
        }
        let mut rel = PathBuf::new();
        for _ in common..from_c.len() {
            rel.push("..");
        }
        for c in &to_c[common..] {
            rel.push(c.as_os_str());
        }
        Some(rel)
    }

    let dir = tempfile::tempdir().unwrap();
    let special_tgt = dir.path().join("sub dir #1 中文").join("target");
    let special_src = dir.path().join("sub dir #1 中文").join("legacy");
    fs::create_dir_all(&special_tgt).unwrap();
    fs::create_dir_all(&special_src).unwrap();

    let salt = "rel-uri-salt";
    let rec1 = normalize(
        "codex",
        &json!({"total_tokens": 100}),
        &json!({"time": "2026-11-20T01:00:00Z", "id": "rel-1", "session": "sr1"}),
        salt,
        "inclusive",
    )
    .unwrap();
    let id1 = rec1["id"].as_str().unwrap().to_owned();
    {
        let mut store = Store::new(special_tgt.to_str().unwrap(), &json!({})).unwrap();
        store
            .replace_state_for_test(&json!({"salt": salt, "records": { id1: rec1 }}))
            .unwrap();
        // Clean checkpoint so no `-wal` exists -> forces `immutable=1` URI read-only open!
        store
            .db_mut()
            .conn_mut()
            .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let _ = fs::remove_file(special_tgt.join("statistics.db-wal"));
    let _ = fs::remove_file(special_tgt.join("statistics.db-shm"));

    // 1. Absolute path with spaces, '#', and Chinese chars opens cleanly via `immutable=1` URI
    {
        let mut recov = Vec::new();
        let opened = LedgerDb::open_existing(&special_tgt, &mut recov)
            .expect("special-char absolute path opens cleanly")
            .expect("existing db found");
        assert!(recov.is_empty());
        assert_eq!(opened.0.active_record_count(), 1);
    }

    // 2. Relative path (when tempdir shares drive with CWD) opens & imports cleanly via `file:rel?...`
    let cwd = std::env::current_dir().unwrap();
    if let (Some(rel_tgt), Some(rel_src)) = (
        relative_between(&cwd, &special_tgt),
        relative_between(&cwd, &special_src),
    ) {
        assert!(rel_tgt.is_relative());
        let _ = fs::remove_file(special_tgt.join("statistics.db-wal"));
        let _ = fs::remove_file(special_tgt.join("statistics.db-shm"));
        {
            let mut recov = Vec::new();
            let opened = LedgerDb::open_existing(&rel_tgt, &mut recov)
                .expect("relative path open_existing succeeds")
                .expect("existing db found via relative path");
            assert!(recov.is_empty());
            assert_eq!(opened.0.active_record_count(), 1);
        }

        let rec2 = normalize(
            "claude",
            &json!({"total_tokens": 200}),
            &json!({"time": "2026-11-21T02:00:00Z", "id": "rel-2", "session": "sr2"}),
            salt,
            "inclusive",
        )
        .unwrap();
        let id2 = rec2["id"].as_str().unwrap().to_owned();
        atomic(
            &special_src.join("statistics.json"),
            &json!({
                "version": 1, "deviceId": "rel-dev", "salt": salt, "sequence": 3,
                "records": { id2: rec2 }, "duplicateIds": {}, "sessions": {}, "statuses": {}
            }),
            true,
        )
        .unwrap();
        let _ = fs::remove_file(special_tgt.join("statistics.db-wal"));
        let _ = fs::remove_file(special_tgt.join("statistics.db-shm"));

        let report = import_legacy_usage_dir(&rel_tgt, &rel_src)
            .expect("import_legacy_usage_dir succeeds with relative paths");
        assert_eq!(report.imported_records, 1);
        let reopened = Store::new(special_tgt.to_str().unwrap(), &json!({})).unwrap();
        assert_eq!(reopened.record_count(), 2);
    }
}
