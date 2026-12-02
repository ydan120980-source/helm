use serde_json::{json, Value};
use usage_engine::js_json::stringify;
use usage_engine::normalize::normalize;
use usage_engine::pricing::{cache_write_1h_rate, evaluate, lower_bound, price, service_tier_multiplier, validate};
use usage_engine::store::Store;

#[test]
fn pricing_projects_the_observed_models_of_a_large_ledger() -> Result<(), Box<dyn std::error::Error>> {
    let directory = tempfile::tempdir()?;
    let mut store = Store::new(directory.path().to_str().ok_or("test path")?, &json!({}))?;
    let timestamp = "2026-11-20T03:00:00Z";
    let mut records = serde_json::Map::new();
    for (model, prefix) in [("gpt-4.1", "priced"), ("gpt-unpriced-fixture", "unpriced")] {
        let record = normalize(
            "codex",
            &json!({"total_tokens": 100}),
            &json!({"time": timestamp, "model": model, "id": prefix, "session": "fixture"}),
            "fixture",
            "inclusive",
        ).ok_or("fixture record")?;
        for index in 0..28_000 {
            let id = format!("{prefix}-{index}");
            let mut row = record.clone();
            row["id"] = json!(id);
            records.insert(id, row);
        }
    }
    store.replace_state_for_test(&json!({"records": Value::Object(records)}))?;
    let started = std::time::Instant::now();
    let pricing = store.pricing(None)?;
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    let observed = pricing["observed"].as_array().ok_or("observed list")?;
    assert_eq!(observed.len(), 2);
    assert!(observed.iter().any(|row| row["model"] == "gpt-4.1" && row["priced"] == true));
    assert!(observed.iter().any(|row| row["model"] == "gpt-unpriced-fixture" && row["priced"] == false));
    Ok(())
}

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

#[test]
fn evaluate_matrix_matches_reference() {
    let fixture: Value = serde_json::from_str(include_str!("fixtures/pricing-expected.json")).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let actual = evaluate(&case["record"], &json!({}), Some(&case["rates"])).to_value();
        assert!(same(&actual, &case["expected"]), "case {} actual {} want {}", stringify(&case["record"]), stringify(&actual), stringify(&case["expected"]));
    }
    for case in fixture["validations"].as_array().unwrap() {
        match validate(&case["entry"]) {
            Ok(value) => assert!(same(&value, &case["ok"]), "validate {}", stringify(&case["entry"])),
            Err(code) => assert_eq!(code, case["error"].as_str().unwrap()),
        }
    }
    for case in fixture["floors"].as_array().unwrap() {
        let actual = lower_bound(&case["record"], &case["rates"]);
        assert!(same(&json!(actual), &case["expected"]));
    }
}

#[test]
fn missing_fields_stay_null_and_unpriced_models_price_null() {
    let info = json!({"time": "2026-10-01T00:00:00Z", "model": "gpt-4.1", "id": "id"});
    let record = normalize(
        "codex",
        &json!({"input_tokens": 100, "output_tokens": 20, "cached_input_tokens": 40, "reasoning_output_tokens": 10, "cache_creation_input_tokens": 0}),
        &info,
        "s",
        "inclusive",
    )
    .unwrap();
    assert_eq!(record["totalTokens"], json!(120));
    assert_eq!(record["inputUncached"], json!(60));
    assert_eq!(record["reasoning"], json!(10));
    let partial = normalize("codex", &json!({"total_tokens": 10}), &info, "s", "inclusive").unwrap();
    assert_eq!(partial["inputUncached"], Value::Null);
    assert_eq!(price(&partial, &json!({})), None);
    assert!(normalize("codex", &json!({"total_tokens": 10}), &json!({"time": null, "model": "gpt-4.1", "id": "id"}), "s", "inclusive").is_none());
    assert_eq!(normalize("codex", &json!({"total_tokens": 10}), &json!({"time": "2026-10-01T00:00:00Z", "model": "email@example.com", "id": "id"}), "s", "inclusive").unwrap()["model"], json!("unknown"));
    assert_eq!(normalize("codex", &json!({"total_tokens": 10}), &json!({"time": "2026-10-01T00:00:00Z", "model": "C:/Users/private", "id": "id"}), "s", "inclusive").unwrap()["model"], json!("unknown"));
    assert!(price(&record, &json!({})).unwrap() > 0.0);
    let mut unknown = record.clone();
    unknown.as_object_mut().unwrap().insert("model".into(), json!("unknown"));
    assert_eq!(price(&unknown, &json!({})), None);
}

#[test]
fn opencode_reasoning_disjoint_and_invalid_cache() {
    let record = normalize(
        "opencode",
        &json!({"input": 100, "output": 10, "reasoning": 5, "cache": {"read": 20, "write": 0}}),
        &json!({"model": "gpt-4.1", "time": "2026-10-01", "id": "a"}),
        "s",
        "exclusive",
    )
    .unwrap();
    assert_eq!(record["output"], json!(15));
    assert_eq!(record["totalTokens"], json!(135));
    assert_eq!(record["reasoning"], json!(5));
    assert_eq!(
        normalize("codex", &json!({"input_tokens": 10, "output_tokens": 1, "cached_input_tokens": 20}), &json!({"time": "2026-10-01"}), "s", "inclusive").unwrap()["quality"],
        json!("invalid-cache")
    );
}

#[test]
fn free_zero_dollar_models_price_cache_and_antigravity_aliases_disambiguate() {
    let rates = json!({"inputUncached": 0.0, "output": 0.0, "cacheRead": null, "cacheWrite": null});
    let record = json!({"agent": "opencode", "provider": "opencode", "model": "free-plus", "quality": "measured", "totalTokens": 100, "inputUncached": 40, "output": 10, "cacheRead": 40, "cacheWrite": 10, "reasoning": 0});
    let ev = evaluate(&record, &json!({}), Some(&rates)).to_value();
    assert_eq!(ev["lower"], json!(0.0));
    assert_eq!(ev["reason"], json!("exact"));

    assert_eq!(
        usage_engine::model_aliases::signature("antigravity-gemini-3.8-flash"),
        usage_engine::model_aliases::signature("gemini-3.8-flash")
    );

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::new(dir.path().to_str().unwrap(), &json!({})).unwrap();
    store.model_catalog.as_object_mut().unwrap().insert(
        "openai/shared-sol".into(),
        json!({"inputUncached": 2e-6, "output": 8e-6, "cacheRead": 2e-7, "cacheWrite": 0.0, "provenance": "models-dev"}),
    );
    store.model_catalog.as_object_mut().unwrap().insert(
        "thirdparty/shared-sol".into(),
        json!({"inputUncached": 5e-6, "output": 1.5e-5, "cacheRead": 5e-7, "cacheWrite": 0.0, "provenance": "models-dev"}),
    );
    let r = normalize("codex", &json!({"total_tokens": 100, "input_tokens": 80, "output_tokens": 20, "cached_input_tokens": 0, "cache_creation_input_tokens": 0, "reasoning_output_tokens": 0}), &json!({"time": "2026-11-20T01:00:00Z", "model": "shared-sol", "id": "r1", "session": "s1"}), "salt", "inclusive").unwrap();
    store.replace_state_for_test(&json!({"records": {"id1": r}})).unwrap();
    let plan = store.price_plan(&json!({"auto": true})).unwrap();
    assert_eq!(plan["matched"][0]["target"], json!("openai/shared-sol"));
}

#[test]
fn legacy_import_migrates_read_only_and_rejects_overlap_and_links() {
    use usage_engine::store::import_legacy_usage_dir;
    use usage_engine::store_io::atomic;
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("legacy");
    let tgt = dir.path().join("tauri");
    std::fs::create_dir_all(&src).unwrap();
    let rec = normalize("codex", &json!({"total_tokens": 50}), &json!({"time": "2026-11-20T00:00:00Z", "id": "leg-1", "session": "s"}), "electron-salt", "inclusive").unwrap();
    let id = rec["id"].as_str().unwrap().to_owned();
    let stats = json!({
        "version": 1, "deviceId": "dev", "salt": "electron-salt", "sequence": 4,
        "records": { id.clone(): rec }, "duplicateIds": {}, "sessions": {}, "statuses": {}
    });
    atomic(&src.join("statistics.json"), &stats, true).unwrap();
    let src_hash_before = std::fs::read(src.join("statistics.json")).unwrap();

    let report = import_legacy_usage_dir(&tgt, &src).unwrap();
    assert_eq!(report.imported_records, 1);
    assert_eq!(std::fs::read(src.join("statistics.json")).unwrap(), src_hash_before);

    let err = import_legacy_usage_dir(&src, &src).unwrap_err();
    assert_eq!(err, "SOURCE_PRODUCT_OVERLAP");

    let store = Store::new(tgt.to_str().unwrap(), &json!({})).unwrap();
    assert_eq!(store.state["salt"], json!("electron-salt"));
    assert_eq!(store.record_count(), 1);
}

#[test]
fn keyword_resolution_prices_antigravity_codenames_suffixes_and_hy4free() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::new(dir.path().to_str().unwrap(), &json!({})).unwrap();
    let cat = store.model_catalog.as_object_mut().unwrap();
    cat.insert("google/gemini-4-argon".into(), json!({"inputUncached": 2e-6, "output": 1e-5, "cacheRead": 1e-7, "cacheWrite": null, "provenance": "models-dev"}));
    cat.insert("google/gemini-4-hydrogen".into(), json!({"inputUncached": 1.5e-6, "output": 7.5e-6, "cacheRead": 7.5e-8, "cacheWrite": null, "provenance": "models-dev"}));
    cat.insert("google/gemini-4-neon".into(), json!({"inputUncached": 3e-6, "output": 1.5e-5, "cacheRead": 1.5e-7, "cacheWrite": null, "provenance": "models-dev"}));
    cat.insert("google/gemini-3.8-flash".into(), json!({"inputUncached": 7.5e-7, "output": 3.75e-6, "cacheRead": 7.5e-8, "cacheWrite": null, "provenance": "models-dev"}));
    cat.insert("kilo/google/gemini-3.8-flash".into(), json!({"inputUncached": 7.5e-7, "output": 3.75e-6, "cacheRead": 7.5e-8, "cacheWrite": 4.1e-8, "provenance": "models-dev"}));
    cat.insert("opencode-go/hy4-flash-free".into(), json!({"inputUncached": 0.0, "output": 0.0, "cacheRead": 0.0, "cacheWrite": null, "provenance": "models-dev"}));
    let mut p = usage_engine::valuation::Pricing::new(
        store.overrides.clone(),
        store.model_catalog.clone(),
        store.billing.clone(),
    );
    for (provider, model, cw) in [
        ("google", "gemini-4-argon-medium", 0),
        ("google", "gemini-4-hydrogen-medium", 0),
        ("google", "gemini-pro-orchestrator-neon", 0),
        ("google", "gemini-flash-worker-agy", 0),
        ("google", "gemini-3.8-flash-k", 10),
        ("unknown", "hy4free", 0),
    ] {
        let rec = json!({"agent": "antigravity", "provider": provider, "model": model, "quality": "measured", "inputUncached": 100, "output": 50, "cacheRead": 20, "cacheWrite": cw, "reasoning": 0, "totalTokens": 170 + cw});
        let est = p.estimate(&rec);
        assert_eq!(est["reason"], json!("exact"), "failed keyword pricing for {model}: {est}");
    }
    // When cacheWrite is null and cw_rate < in_rate, reason stays exact and lower is never reduced.
    let rec_null_cw = json!({"agent": "antigravity", "provider": "google", "model": "gemini-3.8-flash-k", "quality": "measured", "inputUncached": 1000, "output": 200, "cacheRead": 500, "cacheWrite": null, "reasoning": 0, "totalTokens": 1700});
    let est_null_cw = p.estimate(&rec_null_cw);
    assert_eq!(est_null_cw["reason"], json!("exact"));
    assert_eq!(est_null_cw["lower"], est_null_cw["upper"]);
}

#[test]
fn deepseek_standard_pricing_and_net_cache_savings_match_js() {
    let ds = json!({"agent": "deepseek", "provider": "deepseek", "model": "deepseek-v4.1-flash", "quality": "measured", "inputUncached": 1000, "output": 200, "cacheRead": 10000, "cacheWrite": 0, "reasoning": 0, "totalTokens": 11200});
    let res = evaluate(&ds, &json!({}), None);
    assert_eq!(res.reason, "exact");
    assert_eq!(res.lower, res.upper);

    let mut pricing = usage_engine::valuation::Pricing::new(
        json!({}),
        json!({
            "anthropic/claude-tiered": {
                "inputUncached": 3e-6, "output": 1.5e-5, "cacheRead": 3e-7, "cacheWrite": 3.75e-6,
                "provenance": "official-current-standard",
                "contextTiers": [{"threshold": 200000, "rates": {"inputUncached": 6e-6, "output": 2.25e-5, "cacheRead": 6e-7, "cacheWrite": 7.5e-6}}]
            }
        }),
        json!({"defaults": {}, "mappings": {}, "fallback": null}),
    );
    let rec = json!({
        "agent": "claude", "provider": "anthropic", "model": "claude-tiered", "quality": "measured",
        "inputUncached": 1000, "output": 100, "cacheRead": 250000, "cacheWrite": 10000, "requestInputTokens": 261000, "totalTokens": 261100
    });
    let est = pricing.estimate(&rec);
    assert_eq!(est["reason"], json!("long-context"));
    let expected_savings = 250000.0 * (6e-6 - 6e-7) - 10000.0 * (7.5e-6 - 6e-6);
    assert!((est["savings"].as_f64().unwrap() - expected_savings).abs() < 1e-12);
}

#[test]
fn cache_write_1h_and_service_tier_multiplier_match_js() {
    let rec = json!({
        "agent": "claude",
        "provider": "anthropic",
        "model": "claude-sonnet-4-6",
        "quality": "measured",
        "inputUncached": 100,
        "output": 50,
        "cacheRead": 200,
        "cacheWrite": 100,
        "cacheWrite1h": 40,
        "totalTokens": 450
    });
    let rates = json!({
        "inputUncached": 3e-6,
        "output": 1.5e-5,
        "cacheRead": 3e-7,
        "cacheWrite": 3.75e-6,
        "provenance": "official-current-standard"
    });
    assert_eq!(cache_write_1h_rate(&rec, &rates, false), Some(6e-6));
    let res = evaluate(&rec, &json!({}), Some(&rates));
    let expected = 100.0 * 3e-6 + 50.0 * 1.5e-5 + 200.0 * 3e-7 + 60.0 * 3.75e-6 + 40.0 * 6e-6;
    assert!((res.lower.unwrap() - expected).abs() < 1e-12);

    let codex_fast = json!({
        "agent": "codex",
        "provider": "openai",
        "model": "gpt-5.5-2026-01-01",
        "serviceTier": "fast",
        "quality": "measured",
        "inputUncached": 100,
        "output": 10,
        "cacheRead": 0,
        "cacheWrite": 0,
        "reasoning": 0,
        "totalTokens": 110
    });
    let oai_rates = json!({
        "inputUncached": 2e-6,
        "output": 8e-6,
        "cacheRead": 5e-7,
        "cacheWrite": 0.0,
        "provenance": "official-current-standard"
    });
    assert_eq!(service_tier_multiplier(&codex_fast, Some(&oai_rates), false), 2.5);
    let eval_fast = evaluate(&codex_fast, &json!({}), Some(&oai_rates));
    let lb_fast = lower_bound(&codex_fast, &oai_rates).unwrap();
    let expected_fast = (100.0 * 2e-6 + 10.0 * 8e-6) * 2.5;
    assert!((eval_fast.lower.unwrap() - expected_fast).abs() < 1e-12);
    assert!((lb_fast - expected_fast).abs() < 1e-12);

    // Valuation parts/savings must apply 1h cache rate and serviceTierMultiplier while manual bypasses both.
    let mut valuation = usage_engine::valuation::Pricing::new(
        json!({}),
        json!({}),
        json!({"defaults": {}, "mappings": {}, "fallback": null}),
    );
    let mut claude_with_override = rec.clone();
    claude_with_override["cacheWrite1h"] = json!(40);
    let mut manual_rates = rates.clone();
    manual_rates["provenance"] = json!("manual");
    assert_eq!(cache_write_1h_rate(&claude_with_override, &manual_rates, true), Some(3.75e-6));
    assert_eq!(service_tier_multiplier(&codex_fast, Some(&oai_rates), true), 1.0);
    let mut perf = serde_json::Map::new();
    usage_engine::aggregate::add_perf(
        &mut perf,
        &json!({"durationMs": 4000, "firstTokenMs": 1000, "output": 50}),
    );
    assert!(perf.get("decodeMs").is_none());
    assert!(perf.get("e2eMs").is_none());
    usage_engine::aggregate::add_perf(
        &mut perf,
        &json!({"durationMs": 1800, "firstTokenMs": 900, "output": 120}),
    );
    assert!(perf.get("decodeMs").is_none(), "sub-second decode span (<1000ms) must be excluded");
    assert_eq!(perf["e2eMs"], json!(1800.0));
    let mut perf_full = serde_json::Map::new();
    usage_engine::aggregate::add_perf(
        &mut perf_full,
        &json!({"durationMs": 4000, "firstTokenMs": 1000, "output": 120}),
    );
    assert_eq!(perf_full["decodeMs"], json!(3000.0));
    assert_eq!(perf_full["e2eMs"], json!(4000.0));
    let mut tier_pricing = usage_engine::valuation::Pricing::new(
        json!({}),
        json!({
            "anthropic/claude-tiered-1h": {
                "inputUncached": 3e-6, "output": 1.5e-5, "cacheRead": 3e-7, "cacheWrite": 3.75e-6,
                "provenance": "official-current-standard",
                "contextTiers": [{"threshold": 200000, "rates": {"inputUncached": 6e-6, "output": 2.25e-5, "cacheRead": 6e-7, "cacheWrite": 7.5e-6}}]
            }
        }),
        json!({"defaults": {}, "mappings": {}, "fallback": null}),
    );
    let tiered_rec = json!({
        "agent": "claude", "provider": "anthropic", "model": "claude-tiered-1h", "quality": "measured",
        "inputUncached": 1000, "output": 100, "cacheRead": 250000, "cacheWrite": 10000, "cacheWrite1h": 4000,
        "requestInputTokens": 261000, "totalTokens": 261100
    });
    let tiered_est = tier_pricing.estimate(&tiered_rec);
    assert_eq!(tiered_est["reason"], json!("long-context"));
    let expected_cw = 6000.0 * 7.5e-6 + 4000.0 * 1.2e-5;
    let expected_tiered_savings = 250000.0 * (6e-6 - 6e-7) - (expected_cw - 10000.0 * 6e-6);
    assert!((tiered_est["parts"]["cacheWrite"].as_f64().unwrap() - expected_cw).abs() < 1e-12);
    assert!((tiered_est["savings"].as_f64().unwrap() - expected_tiered_savings).abs() < 1e-12);

    let _ = valuation.estimate(&json!({"agent":"codex","provider":"openai","model":"unknown","quality":"measured"}));
}
