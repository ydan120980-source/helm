#![cfg(windows)]

use quota_engine::{
    account_service::{AccountService, ManualConnect},
    provider_passive::{observation, receive},
};
use serde_json::json;
use std::io;
use usage_engine::time::now_ms;

#[test]
fn passive_report_is_whitelisted_and_identical_reports_keep_original_time(
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let accounts = AccountService::open(root.path())?;
    accounts.add_passive(&serde_json::from_value::<ManualConnect>(json!({
        "adapter":"claude-statusline","alias":"Fixture","credential":null
    }))?)?;
    let state = accounts.provider_state(now_ms())?;
    let id = state["accounts"][0]["id"]
        .as_str()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    let payload =
        br#"{"rate_limits":{"five_hour":{"used_percentage":15}},"private":"SYNTHETIC_PRIVATE"}"#;
    receive(root.path(), id, &payload[..])?;
    let quota = observation(root.path(), id, "claude")?
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
    assert_eq!(quota["pools"][0]["windows"][0]["usedPercent"], 15.0);
    assert!(!quota.to_string().contains("SYNTHETIC_PRIVATE"));
    receive(root.path(), id, &payload[..])?;
    assert_eq!(observation(root.path(), id, "claude")?, Some(quota));
    assert!(receive(
        root.path(),
        "00000000-0000-4000-8000-000000000000",
        &payload[..]
    )
    .is_err());
    assert!(accounts.refresh_passive(root.path(), id)?);
    assert_eq!(
        accounts.provider_state(now_ms())?["accounts"][0]["status"],
        "ready"
    );
    Ok(())
}
