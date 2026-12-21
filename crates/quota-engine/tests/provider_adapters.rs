use quota_engine::provider_adapters::{from_provider, AdapterError, AdapterOptions};
use serde_json::{json, Value};
use usage_engine::js_json::stringify;

#[test]
fn all_twenty_provider_routes_match_the_electron_wire_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../tests/m1/fixtures/provider-adapter-parity.json"
    ))
    .expect("Electron parity fixture");
    assert_eq!(fixture["syntheticOnly"], true);
    let rows = fixture["rows"].as_array().expect("parity rows");
    assert_eq!(rows.len(), 23);
    for row in rows {
        let adapter = row["adapter"].as_str().expect("adapter id");
        let actual = from_provider(
            adapter,
            &row["raw"],
            &row["fetchedAt"],
            serde_json::from_value(row["options"].clone()).expect("adapter options"),
        )
        .unwrap_or_else(|error| panic!("{adapter}: {error}"));
        assert_eq!(stringify(&actual), stringify(&row["expected"]), "{adapter}");
    }
}

#[test]
fn empty_and_failed_observations_preserve_the_electron_error_contract() {
    let fetched_at = json!("2026-11-19T12:00:00Z");
    let parse = |adapter, raw| from_provider(adapter, &raw, &fetched_at, AdapterOptions::default());
    for (adapter, raw, expected) in [
        ("claude-web", json!({}), AdapterError::QuotaUnavailable),
        (
            "gemini-web",
            json!([{"data":{"viewer":null}}]),
            AdapterError::AuthRequired,
        ),
        (
            "zcode-device",
            json!({"code":403}),
            AdapterError::AccessDenied,
        ),
        (
            "workbuddy-desktop",
            json!({"code":401}),
            AdapterError::AuthRequired,
        ),
        (
            "deepseek-api",
            json!({"is_available":true,"balance_infos":[
            {"currency":"USD","total_balance":"0","granted_balance":null}]}),
            AdapterError::InvalidResponse,
        ),
        (
            "opencode-go",
            json!({"usage":{"weekly":{"status":"ok", "percent":"0"}}}),
            AdapterError::InvalidResponse,
        ),
        ("unknown-adapter", json!({}), AdapterError::InvalidResponse),
    ] {
        assert_eq!(parse(adapter, raw), Err(expected), "{adapter}");
    }
    let empty = parse("zcode-device", json!({"code":0.0,"data":{"balances":[]}}))
        .expect("empty observation is supported");
    assert_eq!(empty["pools"], json!([]));
    assert_eq!(empty["incomplete"], true);
    let packages = parse("workbuddy-desktop", json!({"code":0,"data":{"Response":{"Data":{"Accounts":[
        {"CapacityType":4,"CycleCapacitySize":"200","CycleCapacityRemain":"0","CycleEndTime":"2026-11-20 12:00:00"}
    ]}}}})).expect("partial WorkBuddy package response");
    assert_eq!(packages["incomplete"], true);
    assert_eq!(packages["pools"][0]["windows"][0]["remaining"], "0");
    assert_eq!(
        packages["pools"][0]["windows"][0]["resetsAt"],
        "2026-11-20T04:00:00.000Z"
    );

    assert_eq!(
        parse("zai-cn", json!({"code":401,"data":{"limits":[]}})),
        Err(AdapterError::AuthRequired)
    );
    assert_eq!(
        parse("zai-cn", json!({"code":403,"data":{"limits":[]}})),
        Err(AdapterError::AccessDenied)
    );
    let kimi_ms = parse(
        "kimi-cli",
        json!({
            "membership": { "level": "LEVEL_INTERMEDIATE" },
            "usage": { "limit": "100", "remaining": "25", "resetTime": "1792731600000" }
        }),
    )
    .expect("kimi millisecond timestamp");
    assert_eq!(kimi_ms["entitlement"]["plan"], "Intermediate");
    assert_eq!(
        kimi_ms["pools"][0]["windows"][0]["resetsAt"],
        "2026-10-23T05:00:00.000Z"
    );

    // Round-2 parity assertions: Claude multi-key routines + extra_usage, Cursor teamUsage.onDemand, Kilo edge cases.
    let claude_extra = parse(
        "claude-oauth",
        json!({
            "five_hour": { "utilization": 25, "resets_at": "2026-11-24T13:00:00Z" },
            "seven_day_cowork": { "utilization": 40, "resets_at": "2026-11-30T00:00:00Z" },
            "extra_usage": { "is_enabled": true, "used_credits": 1250, "monthly_limit": 5000, "currency": "USD" }
        }),
    )
    .expect("claude cowork routines + extra_usage");
    let pools = claude_extra["pools"].as_array().unwrap();
    assert!(pools.iter().any(|p| p["id"] == "seven_day_routines" && p["windows"][0]["usedPercent"] == 40.0));
    let extra = pools.iter().find(|p| p["id"] == "extra-usage").expect("extra-usage pool");
    assert_eq!(extra["windows"][0]["used"], "12.5");
    assert_eq!(extra["windows"][0]["total"], "50");

    let cursor_team = parse(
        "cursor-web",
        json!({
            "membershipType": "enterprise",
            "billingCycleEnd": "2026-12-01T00:00:00Z",
            "teamUsage": { "onDemand": { "enabled": true, "used": 4200, "limit": 10000 } }
        }),
    )
    .expect("cursor team onDemand");
    assert_eq!(cursor_team["pools"][0]["id"], "team-on-demand");
    assert_eq!(cursor_team["pools"][0]["windows"][0]["used"], "42");
    assert_eq!(cursor_team["pools"][0]["windows"][0]["total"], "100");

    assert_eq!(parse("kilo-api", json!({ "balance": -5 })), Err(AdapterError::InvalidResponse));
    let kilo_zero = parse("kilo-api", json!({ "balance": 0, "organizationId": "org-1" }))
        .expect("kilo zero balance workspace");
    assert_eq!(kilo_zero["pools"][0]["scope"], "workspace");
    assert_eq!(kilo_zero["pools"][0]["balances"][0]["remaining"], "0");
    assert_eq!(kilo_zero["pools"][0]["balances"][0]["availability"], "unavailable");
    let kilo_overflow = parse(
        "kilo-api",
        json!({
            "balance": 10,
            "windows": [{ "id": "huge", "remainingPercent": 50, "period": { "unit": "week", "value": u64::MAX } }]
        }),
    )
    .expect("kilo huge period value must not overflow");
    assert!(kilo_overflow["pools"][1]["windows"][0]["durationMins"].is_null());

    // Qoder personal (userQuota) + add-on resource pack (addOnQuota) and resource_packages array parity
    let qoder_addon = parse(
        "qoder-web",
        json!({
            "code": 0,
            "data": {
                "plan": "Pro",
                "next_reset_at": "2026-12-18T00:00:00Z",
                "userQuota": { "total": 2000, "used": 2000, "remaining": 0, "percentage": 100 },
                "addOnQuota": { "total": 1300, "used": 794, "remaining": 506, "percentage": 62 }
            }
        }),
    )
    .expect("qoder userQuota + addOnQuota");
    assert_eq!(qoder_addon["pools"].as_array().unwrap().len(), 2);
    assert_eq!(qoder_addon["pools"][0]["id"], "personal");
    assert_eq!(qoder_addon["pools"][0]["windows"][0]["remainingPercent"], 0.0);
    assert_eq!(qoder_addon["pools"][1]["id"], "addon");
    assert_eq!(qoder_addon["pools"][1]["label"], "资源包");
    assert_eq!(qoder_addon["pools"][1]["windows"], json!([]));
    assert_eq!(qoder_addon["pools"][1]["balances"][0]["kind"], "purchased");
    assert_eq!(qoder_addon["pools"][1]["balances"][0]["total"], "1300");
    assert_eq!(qoder_addon["pools"][1]["balances"][0]["used"], "794");
    assert_eq!(qoder_addon["pools"][1]["balances"][0]["remaining"], "506");
    assert!(qoder_addon["pools"][1]["balances"][0]["expiresAt"].is_null());

    let qoder_three = parse(
        "qoder-cn-web",
        json!({
            "code": 0,
            "data": {
                "plan_name": "Teams",
                "next_reset_at": "2026-12-18T00:00:00Z",
                "personal_quota": { "limit_value": 2000, "used_value": 680, "usage_percentage": 34 },
                "orgResourcePackage": { "total": 5000, "used": 900, "percentage": 18 },
                "resource_packages": [
                    { "name": "历史补充包", "total": 100, "remaining": 0, "status": "expired", "expires_at": "2026-11-01T00:00:00Z" },
                    { "name": "1300 积分包", "total": 1300, "used": 794, "status": "active", "expires_at": "2027-01-15T00:00:00Z" }
                ]
            }
        }),
    )
    .expect("qoder three pools with resource_packages");
    let q_pools = qoder_three["pools"].as_array().unwrap();
    assert_eq!(q_pools.len(), 3);
    assert_eq!(q_pools[0]["id"], "personal");
    assert_eq!(q_pools[1]["id"], "shared");
    assert_eq!(q_pools[2]["id"], "addon");
    assert_eq!(q_pools[2]["balances"][0]["availability"], "unavailable");
    assert_eq!(q_pools[2]["balances"][1]["remaining"], "506");
    assert_eq!(q_pools[2]["balances"][1]["expiresAt"], "2027-01-15T00:00:00.000Z");

    let qoder_pct_only = parse("qoder-web", json!({ "code": 0, "data": { "add_on_quota": { "usage_percentage": 62 } } }))
        .expect("qoder pct-only addon fallback");
    assert_eq!(qoder_pct_only["pools"][0]["id"], "addon");
    assert_eq!(qoder_pct_only["pools"][0]["windows"][0]["remainingPercent"], 38.0);

    let too_many_packs: Vec<Value> = (0..65).map(|_| json!({ "total": 10, "remaining": 5 })).collect();
    assert_eq!(
        parse("qoder-web", json!({ "code": 0, "data": { "resource_packages": too_many_packs } })),
        Err(AdapterError::InvalidResponse)
    );

    // Live Qoder CN/Global nested quota_summary + quota_detail + unlimited (-1) shared pool parity
    let qoder_live = parse(
        "qoder-cn-web",
        json!({
            "plan_quota": {
                "quota_summary": { "used_value": 120, "limit_value": 2000, "remaining_value": 1880, "usage_percentage": 6, "unit": "credits" },
                "quota_detail": []
            },
            "resource_package_quota": {
                "quota_summary": { "used_value": 0, "limit_value": 500, "remaining_value": 500, "usage_percentage": 0 },
                "quota_detail": [
                    { "id": "rp-1", "source": "RESOURCE_PACKAGE_SOURCE_BONUS", "status": "ACTIVE", "limit_value": 500, "used_value": 0, "remaining_value": 500, "expires_at": "2027-01-15T00:00:00Z" },
                    { "id": "rp-2", "source": "RESOURCE_PACKAGE_SOURCE_PURCHASED", "status": "SUSPENDED", "limit_value": 200, "used_value": 50, "remaining_value": 150 }
                ]
            },
            "dedicated_resource_package_quota": {
                "quota_summary": { "used_value": 50, "limit_value": 300, "remaining_value": 250, "usage_percentage": 17 },
                "quota_detail": [
                    { "id": "drp-1", "name": "专属积分包", "status": "ACTIVE", "limit_value": 300, "used_value": 50, "remaining_value": 250, "expires_at": "2027-02-01T00:00:00Z" }
                ]
            },
            "shared_quota": {
                "quota_summary": { "used_value": 42, "limit_value": -1, "remaining_value": 0, "usage_percentage": 0 },
                "quota_detail": []
            }
        }),
    )
    .expect("qoder live nested payload");
    let live_pools = qoder_live["pools"].as_array().unwrap();
    assert_eq!(live_pools.len(), 3);
    assert_eq!(live_pools[0]["id"], "personal");
    assert_eq!(live_pools[0]["balances"][0]["remaining"], "1880");
    assert_eq!(live_pools[0]["windows"][0]["remainingPercent"], 94.0);
    assert_eq!(live_pools[1]["id"], "shared");
    assert_eq!(live_pools[1]["balances"][0]["availability"], "unlimited");
    assert!(live_pools[1]["balances"][0]["total"].is_null());
    assert_eq!(live_pools[1]["balances"][0]["used"], "42");
    assert_eq!(live_pools[2]["id"], "addon");
    assert_eq!(live_pools[2]["balances"].as_array().unwrap().len(), 3);
    assert_eq!(live_pools[2]["balances"][0]["label"], "赠送资源包");
    assert_eq!(live_pools[2]["balances"][1]["label"], "购买资源包");
    assert_eq!(live_pools[2]["balances"][1]["availability"], "unavailable");
    assert_eq!(live_pools[2]["balances"][2]["label"], "专属积分包");

    let qoder_minimal = parse(
        "qoder-cn-web",
        json!({
            "plan_quota": { "quota_summary": { "used_value": 10, "limit_value": 1000, "remaining_value": 990, "usage_percentage": 1 }, "quota_detail": [] },
            "resource_package_quota": { "quota_summary": { "used_value": 0, "limit_value": 0, "remaining_value": 0, "usage_percentage": 0 }, "quota_detail": [] },
            "dedicated_resource_package_quota": { "quota_summary": { "used_value": 0, "limit_value": 0, "remaining_value": 0, "usage_percentage": 0 }, "quota_detail": [] },
            "shared_quota": { "quota_summary": { "used_value": 0, "limit_value": -1, "remaining_value": 0, "usage_percentage": 0 }, "quota_detail": [] }
        }),
    )
    .expect("qoder minimal live nested payload");
    assert_eq!(qoder_minimal["pools"].as_array().unwrap().len(), 1);
    assert_eq!(qoder_minimal["pools"][0]["id"], "personal");

    let qoder_expired = parse(
        "qoder-cn-web",
        json!({
            "plan_quota": { "quota_summary": { "used_value": 0, "limit_value": 0, "remaining_value": 0, "usage_percentage": 0 }, "quota_detail": [] },
            "resource_package_quota": {
                "quota_detail": [
                    { "id": "daily", "name": "每日资源包", "status": "ACTIVE", "limit_value": 100, "used_value": 65, "remaining_value": 35 },
                    { "id": "pack-a", "name": "累计资源包", "status": "ACTIVE", "limit_value": 1000, "used_value": 200, "remaining_value": 800 }
                ]
            }
        }),
    )
    .expect("qoder expired membership with active resource packs");
    assert_eq!(qoder_expired["pools"].as_array().unwrap().len(), 2);
    assert_eq!(qoder_expired["pools"][0]["id"], "personal");
    assert_eq!(qoder_expired["pools"][0]["windows"], json!([]));
    assert_eq!(qoder_expired["pools"][0]["balances"][0]["availability"], "unavailable");
    assert_eq!(qoder_expired["pools"][1]["balances"].as_array().unwrap().len(), 2);
}
