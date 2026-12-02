//! Synthetic 50,000-record performance & memory benchmark for Store / Ledger.
//! Run manually with:
//!   cargo test -p usage-engine --release --test perf_benchmark -- --ignored --nocapture

use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::time::Instant;
use usage_engine::normalize::normalize;
use usage_engine::policy;
use usage_engine::sources::AgentResult;
use usage_engine::store::Store;

#[cfg(windows)]
fn process_mem_mib() -> (f64, f64) {
    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessMemoryCountersEx {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
        PrivateUsage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut std::ffi::c_void,
            counters: *mut ProcessMemoryCountersEx,
            cb: u32,
        ) -> i32;
    }
    let mut c: ProcessMemoryCountersEx = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    if ok == 0 {
        return (0.0, 0.0);
    }
    let mib = 1024.0 * 1024.0;
    (
        c.PrivateUsage as f64 / mib,
        c.PeakWorkingSetSize as f64 / mib,
    )
}

#[cfg(not(windows))]
fn process_mem_mib() -> (f64, f64) {
    (0.0, 0.0)
}

fn dir_ledger_bytes(dir: &Path) -> u64 {
    let mut total = 0u64;
    for name in ["statistics.json", "statistics.db", "statistics.db-wal", "statistics.db-shm"] {
        if let Ok(m) = fs::metadata(dir.join(name)) {
            total += m.len();
        }
    }
    total
}

fn seed_synthetic_json_ledger(root: &Path, usage_dir: &Path, count: usize) -> (Value, String) {
    let salt = "synthetic-perf-bench-salt-v1".to_owned();
    let home = root.join("home");
    let roots = policy::roots(home.to_str().unwrap(), &HashMap::new());
    let agents = ["codex", "claude", "opencode", "gemini", "antigravity"];
    let models = [
        ("openai", "gpt-5.4"),
        ("anthropic", "claude-sonnet-4-5"),
        ("google", "gemini-2.5-pro"),
        ("openai", "gpt-4.1"),
        ("deepseek", "deepseek-chat"),
    ];
    let now = usage_engine::time::now_ms();
    let mut records = serde_json::Map::with_capacity(count);
    let mut sessions = serde_json::Map::new();
    for i in 0..count {
        let agent = agents[i % agents.len()];
        let (provider, model) = models[i % models.len()];
        let day_offset = (i % 120) as i64;
        let hour_offset = ((i / 120) % 24) as i64;
        let sec_offset = (i % 3600) as i64;
        let ts_ms = now - day_offset * 86_400_000 - hour_offset * 3_600_000 - sec_offset * 1_000;
        let sess_id = format!("sess-{agent}-{}", i % 500);
        let usage = json!({
            "input_tokens": 1200 + (i % 900) as i64,
            "output_tokens": 250 + (i % 400) as i64,
            "cached_input_tokens": 600 + (i % 500) as i64,
            "cache_creation_input_tokens": 100,
            "reasoning_output_tokens": 50 + (i % 80) as i64,
        });
        let info = json!({
            "id": format!("bench-rec-{i}"),
            "session": sess_id,
            "model": model,
            "provider": provider,
            "entry": if i % 2 == 0 { "cli" } else { "desktop" },
            "time": ts_ms,
            "durationMs": 2400 + (i % 3000) as i64,
            "firstTokenMs": 450 + (i % 400) as i64,
        });
        let rec = normalize(agent, &usage, &info, &salt, "inclusive").unwrap();
        let rec_id = rec["id"].as_str().unwrap().to_owned();
        if let Some(sk) = rec["sessionKey"].as_str() {
            sessions.entry(sk.to_owned()).or_insert_with(|| {
                json!({
                    "agent": agent,
                    "id": sess_id,
                    "cwd": format!("C:/synthetic/proj-{}", i % 10),
                    "title": format!("Synthetic session {}", i % 500),
                })
            });
        }
        records.insert(rec_id, rec);
    }
    let state = json!({
        "version": 1,
        "deviceId": "bench-device-0001",
        "salt": salt,
        "sequence": 10,
        "updatedAt": usage_engine::time::iso_from_ms(now),
        "records": records,
        "duplicateIds": {},
        "sessions": sessions,
        "statuses": {},
    });
    fs::create_dir_all(usage_dir).unwrap();
    usage_engine::store_io::atomic(&usage_dir.join("statistics.json"), &state, true).unwrap();
    (roots, salt)
}

#[test]
#[ignore]
fn bench_50k_ledger_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let usage_dir = tmp.path().join("usage");
    let count = 50_000usize;
    let (roots, salt) = seed_synthetic_json_ledger(tmp.path(), &usage_dir, count);
    let json_bytes = fs::metadata(usage_dir.join("statistics.json")).unwrap().len();
    let usage_str = usage_dir.to_str().unwrap();

    println!("=== SYNTHETIC BENCHMARK ({count} records, seed statistics.json = {:.2} MiB) ===", json_bytes as f64 / (1024.0 * 1024.0));
    let (m0, p0) = process_mem_mib();
    println!("[0] after seed: private={m0:.1} MiB peak_ws={p0:.1} MiB");

    // 1. First open (includes JSON -> SQLite migration on new engine, or JSON parse on old engine)
    let t = Instant::now();
    let mut store = Store::new(usage_str, &roots).unwrap();
    let open1_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (m1, p1) = process_mem_mib();
    println!("[1] Store::new (first open/migrate): {open1_ms:.1} ms | private={m1:.1} MiB peak_ws={p1:.1} MiB | ledger_bytes={:.2} MiB", dir_ledger_bytes(&usage_dir) as f64 / (1024.0 * 1024.0));

    // 2. First snapshot
    let t = Instant::now();
    let snap1 = store.snapshot().unwrap();
    let snap1_ms = t.elapsed().as_secs_f64() * 1000.0;
    let daily_len = snap1["daily"].as_array().unwrap().len();
    let hourly_len = snap1["hourly"].as_array().unwrap().len();
    let (m2, p2) = process_mem_mib();
    println!("[2] Store::snapshot (cold): {snap1_ms:.1} ms (daily={daily_len}, hourly={hourly_len}) | private={m2:.1} MiB peak_ws={p2:.1} MiB");

    // 3. Reopen & snapshot (simulates app restart / cold-tray reopen!)
    drop(store);
    let t = Instant::now();
    let mut store = Store::new(usage_str, &roots).unwrap();
    let open2_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t2 = Instant::now();
    let snap2 = store.snapshot().unwrap();
    let snap2_ms = t2.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(snap2["daily"].as_array().unwrap().len(), daily_len);
    let (m3, p3) = process_mem_mib();
    println!("[3] Store::new (reopen): {open2_ms:.1} ms | snapshot(after reopen): {snap2_ms:.1} ms | private={m3:.1} MiB peak_ws={p3:.1} MiB");

    // 4. Request logs queries
    let t = Instant::now();
    let rl_all = store.request_logs(&json!({"period": "all", "page": 1, "pageSize": 50})).unwrap();
    let rl_all_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(rl_all["total"].as_u64(), Some(count as u64));

    let t = Instant::now();
    let rl_today = store.request_logs(&json!({"period": "today", "agent": "codex", "page": 1, "pageSize": 50})).unwrap();
    let rl_today_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let rl_search = store.request_logs(&json!({"period": "30", "search": "claude", "page": 1, "pageSize": 50})).unwrap();
    let rl_search_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("[4] request_logs: all={rl_all_ms:.2} ms | today+agent={rl_today_ms:.2} ms (total={}) | 30d+search={rl_search_ms:.2} ms (total={})", rl_today["total"], rl_search["total"]);

    // 5. Session summary & recent session list
    let t = Instant::now();
    let ssum = store.session_summary(&json!({})).unwrap();
    let ssum_ms = t.elapsed().as_secs_f64() * 1000.0;

    let t = Instant::now();
    let slist = store.session_list(&json!({"recent": true})).unwrap();
    let slist_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("[5] session_summary={ssum_ms:.2} ms (count={}) | session_list(recent)={slist_ms:.2} ms (rows={})", ssum.count, slist.sessions.len());

    // 6. Pricing view
    let t = Instant::now();
    let _pricing = store.pricing(None).unwrap();
    let pricing_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("[6] pricing(None)={pricing_ms:.2} ms");

    // 7. Incremental ingest of 5 new records
    let now = usage_engine::time::now_ms();
    let mut scan = usage_engine::store::empty_scan();
    let mut new_records = Vec::new();
    for i in 0..5 {
        let rec = normalize(
            "codex",
            &json!({"input_tokens": 500, "output_tokens": 200, "cached_input_tokens": 100, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 20}),
            &json!({"id": format!("bench-inc-{i}"), "session": "sess-inc", "model": "gpt-5.4", "provider": "openai", "entry": "cli", "time": now + i * 1000, "durationMs": 1800, "firstTokenMs": 300}),
            &salt,
            "inclusive",
        ).unwrap();
        new_records.push(rec);
    }
    scan.insert("codex".into(), AgentResult {
        detected: true,
        records: new_records,
        file_count: 1,
        ..Default::default()
    });
    let t = Instant::now();
    let snap3 = store.ingest_collection(Some(&scan), &Value::Null, None).unwrap();
    let ingest_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (m4, p4) = process_mem_mib();
    assert_eq!(snap3["sequence"].as_i64(), Some(11));
    println!("[7] ingest_collection (first +5 records w/ parser2 backup): {ingest_ms:.1} ms | private={m4:.1} MiB peak_ws={p4:.1} MiB");

    // 7b. Steady-state incremental ingest of 5 more records (normal 15s polling tick!)
    let mut scan2 = usage_engine::store::empty_scan();
    let mut new_records2 = Vec::new();
    for i in 5..10 {
        let rec = normalize(
            "codex",
            &json!({"input_tokens": 600, "output_tokens": 220, "cached_input_tokens": 120, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 25}),
            &json!({"id": format!("bench-inc-{i}"), "session": "sess-inc", "model": "gpt-5.4", "provider": "openai", "entry": "cli", "time": now + i * 1000, "durationMs": 1900, "firstTokenMs": 320}),
            &salt,
            "inclusive",
        ).unwrap();
        new_records2.push(rec);
    }
    scan2.insert("codex".into(), AgentResult {
        detected: true,
        records: new_records2,
        file_count: 1,
        ..Default::default()
    });
    let t = Instant::now();
    let snap4 = store.ingest_collection(Some(&scan2), &Value::Null, None).unwrap();
    let ingest2_ms = t.elapsed().as_secs_f64() * 1000.0;
    let (m4b, p4b) = process_mem_mib();
    assert_eq!(snap4["sequence"].as_i64(), Some(12));
    println!("[7b] ingest_collection (steady-state +5 records): {ingest2_ms:.1} ms | private={m4b:.1} MiB peak_ws={p4b:.1} MiB");

    // 8. snapshot_codec pack
    let t = Instant::now();
    let packed = usage_engine::snapshot_codec::pack(&snap4);
    let pack_ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("[8] snapshot_codec::pack: {pack_ms:.2} ms (daily_packed_rows={})", packed["daily"]["rows"].as_array().unwrap().len());
}
