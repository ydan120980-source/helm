//! A03: a full date-time without a zone suffix is local wall time, exactly like
//! Electron's `new Date(value)`. Date-only stays UTC midnight; explicit offsets
//! are untouched. Golden values below were generated with Node `new Date(...)`
//! under the listed TZ (synthetic inputs, fixed zones).

use serde_json::json;
use usage_engine::normalize;
use usage_engine::time::{iso_from_ms, parse_iso, parse_iso_in, system_timezone};

fn golden(zone: &str, input: &str, expected_iso: &str) {
    let ms = parse_iso_in(input, zone).unwrap_or_else(|| panic!("{zone} {input} must parse"));
    assert_eq!(iso_from_ms(ms), expected_iso, "{zone} {input}");
}

#[test]
fn shanghai_cross_day_matches_electron() {
    golden("Asia/Shanghai", "2026-01-01T23:30:00", "2026-01-01T15:30:00.000Z");
    golden("Asia/Shanghai", "2026-01-01T23:30:00.123", "2026-01-01T15:30:00.123Z");
}

#[test]
fn date_only_stays_utc_midnight_in_every_zone() {
    for zone in ["Asia/Shanghai", "America/New_York", "UTC"] {
        golden(zone, "2026-01-01", "2026-01-01T00:00:00.000Z");
    }
}

#[test]
fn explicit_offsets_ignore_the_process_zone() {
    for zone in ["Asia/Shanghai", "America/New_York", "UTC"] {
        golden(zone, "2026-01-01T23:30:00+08:00", "2026-01-01T15:30:00.000Z");
        golden(zone, "2026-01-01T23:30:00Z", "2026-01-01T23:30:00.000Z");
        golden(zone, "2026-01-01T23:30:00-05:00", "2026-01-02T04:30:00.000Z");
    }
}

#[test]
fn negative_offset_zone_matches_electron() {
    golden("America/New_York", "2026-01-01T12:00:00", "2026-01-01T17:00:00.000Z");
    golden("America/New_York", "2026-07-01T12:00:00", "2026-07-01T16:00:00.000Z");
}

#[test]
fn dst_gap_and_overlap_match_v8() {
    // Spring forward: 02:30 does not exist; V8 applies the pre-transition
    // offset, landing at 03:30 EDT.
    golden("America/New_York", "2026-03-08T02:30:00", "2026-03-08T07:30:00.000Z");
    golden("America/New_York", "2026-03-08T01:59:59", "2026-03-08T06:59:59.000Z");
    golden("America/New_York", "2026-03-08T03:00:00", "2026-03-08T07:00:00.000Z");
    // Fall back: 01:30 happens twice; V8 keeps the first (DST) occurrence.
    golden("America/New_York", "2026-11-01T01:30:00", "2026-11-01T05:30:00.000Z");
}

#[test]
fn utc_zone_keeps_the_literal_wall_time() {
    golden("UTC", "2026-01-01T23:30:00", "2026-01-01T23:30:00.000Z");
}

#[test]
fn parse_iso_and_normalize_use_the_system_zone() {
    let zone = system_timezone();
    let input = "2026-01-01T23:30:00";
    let expected = iso_from_ms(parse_iso_in(input, &zone).unwrap());
    assert_eq!(iso_from_ms(parse_iso(input).unwrap()), expected);
    assert_eq!(normalize::timestamp(Some(&json!(input))).as_deref(), Some(expected.as_str()));
    // Epoch numbers and date-only strings keep their existing semantics.
    assert_eq!(normalize::timestamp(Some(&json!(1_767_225_600_000_i64))).as_deref(), Some("2026-01-01T00:00:00.000Z"));
    assert_eq!(normalize::timestamp(Some(&json!("2026-01-01"))).as_deref(), Some("2026-01-01T00:00:00.000Z"));
}

#[test]
fn zoneless_local_time_buckets_into_expected_day_hour_and_preserves_dedup_key() {
    use usage_engine::pricing::Eval;
    use usage_engine::usage_math::{hour_of, local_day};
    use usage_engine::usage_projection::{project_usage, FullEstimate, ProjectionOptions};

    let shanghai_ms = parse_iso_in("2026-01-01T23:30:00", "Asia/Shanghai").unwrap();
    let shanghai_iso = iso_from_ms(shanghai_ms);
    assert_eq!(shanghai_iso, "2026-01-01T15:30:00.000Z");
    assert_eq!(local_day("Asia/Shanghai", shanghai_ms), "2026-01-01");
    assert_eq!(hour_of("Asia/Shanghai", shanghai_ms), 23);

    let zone = system_timezone();
    let usage = json!({"input_tokens": 10, "output_tokens": 5});
    let explicit_id_a = normalize::normalize(
        "codex",
        &usage,
        &json!({"time": "2026-01-01T23:30:00", "model": "gpt-4.1", "id": "rec-1", "session": "s-1"}),
        "salt",
        "inclusive",
    )
    .unwrap();
    let explicit_id_b = normalize::normalize(
        "codex",
        &usage,
        &json!({"time": "2026-01-01T23:30:00Z", "model": "gpt-4.1", "id": "rec-1", "session": "s-1"}),
        "salt",
        "inclusive",
    )
    .unwrap();
    assert_eq!(explicit_id_a["id"], explicit_id_b["id"], "explicit record id hash is independent of timezone offset");

    let no_id_a = normalize::normalize(
        "codex",
        &usage,
        &json!({"time": "2026-01-01T23:30:00", "model": "gpt-4.1", "session": "s-1"}),
        "salt",
        "inclusive",
    )
    .unwrap();
    let no_id_b = normalize::normalize(
        "codex",
        &usage,
        &json!({"time": "2026-01-01T23:30:00", "model": "gpt-4.1", "session": "s-1"}),
        "salt",
        "inclusive",
    )
    .unwrap();
    assert_eq!(no_id_a["id"], no_id_b["id"], "fallback id hashes raw input time deterministically");
    assert_eq!(
        no_id_a["timestamp"].as_str(),
        Some(iso_from_ms(parse_iso_in("2026-01-01T23:30:00", &zone).unwrap()).as_str())
    );

    // Project a normalized record whose timestamp came from Asia/Shanghai wall time 23:30.
    let mut shanghai_record = explicit_id_a.clone();
    shanghai_record["timestamp"] = json!(shanghai_iso);
    let estimate = |_: &serde_json::Value| FullEstimate {
        eval: Eval { reason: "model-unpriced".to_string(), lower: None, upper: None, cause: None },
        parts: [0.0; 4],
        savings: 0.0,
        lower_bound: false,
    };
    let options = ProjectionOptions {
        records: &[shanghai_record],
        estimate: &estimate,
        sequence: 1,
        updated_at: None,
        device_id: "device",
        source_catalog: &json!({}),
        price_catalog: &json!({}),
        statuses: &json!({}),
        recovered: &[],
        timezone: "Asia/Shanghai",
        now_ms: shanghai_ms,
    };
    let projected = project_usage(&options);
    assert_eq!(projected["daily"][0]["date"], json!("2026-01-01"));
    assert_eq!(projected["hourly"][0]["date"], json!("2026-01-01"));
    assert_eq!(projected["hourly"][0]["hour"], json!(23));
}