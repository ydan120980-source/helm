#![cfg(windows)]

use quota_engine::{
    account_service::{AccountError, AccountService, ManualConnect, ReadResult},
    provider_adapters::{from_provider, AdapterOptions},
    provider_http::ProviderHttpError,
    provider_observation::{Observation, ObservationError},
};
use serde_json::{json, Value};
use std::{fs, future::pending, sync::Arc, time::Duration};
use tokio::sync::oneshot;
use usage_engine::time::{iso_from_ms, now_ms};

fn manual(remember: bool) -> ManualConnect {
    serde_json::from_value(
        json!({"adapter":"deepseek-api","alias":"Synthetic","credential":"synthetic-key",
        "remember":remember}),
    )
    .expect("synthetic request")
}

fn observation() -> Result<ReadResult, ObservationError> {
    let resources = from_provider(
        "deepseek-api",
        &json!({"is_available":true,"balance_infos":[
        {"currency":"USD","total_balance":"9007199254740993.125"}]}),
        &json!(iso_from_ms(now_ms())),
        AdapterOptions::default(),
    )?;
    Ok(ReadResult {
        observation: Observation {
            resources,
            identity_context: None,
        },
        renewed: None,
    })
}

#[tokio::test]
async fn persisted_credentials_and_cached_observations_survive_restart_without_a_read(
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let service = AccountService::open(root.path())?;
    service
        .connect(manual(true), |_| async { observation() })
        .await?;
    service
        .connect(manual(false), |_| async { observation() })
        .await?;
    let state = service.provider_state(now_ms())?;
    assert_eq!(state["accounts"][0]["status"], "ready");
    assert_eq!(state["accounts"][0]["duplicateKnown"], true);
    assert_eq!(state["accounts"][1]["remembered"], false);
    assert!(!state.to_string().contains("synthetic-key"));
    let bytes = fs::read(root.path().join("quota-accounts.json"))?;
    assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-key"));
    service.close().await?;
    let service = AccountService::open(root.path())?;
    let state = service.provider_state(now_ms())?;
    assert_eq!(state["accounts"][0]["status"], "cached");
    assert_eq!(state["accounts"][0]["credentialReady"], true);
    assert_eq!(state["accounts"][0]["duplicateKnown"], false);
    assert_eq!(state["accounts"][1]["credentialReady"], false);
    assert_eq!(
        state["accounts"][0]["quota"]["pools"][0]["balances"][0]["remaining"],
        "9007199254740993.125"
    );
    assert_eq!(service.refreshable()?.len(), 1);
    Ok(())
}

#[tokio::test]
async fn failed_and_late_observations_cannot_overwrite_persisted_state(
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let service = Arc::new(AccountService::open(root.path())?);
    assert!(service
        .connect(manual(true), |_| async {
            Err(ProviderHttpError::RequestFailed.into())
        })
        .await
        .is_err());
    assert_eq!(service.provider_state(now_ms())?["accounts"], json!([]));
    service
        .connect(manual(true), |_| async { observation() })
        .await?;
    let initial = service.provider_state(now_ms())?;
    let id = initial["accounts"][0]["id"]
        .as_str()
        .expect("account ID")
        .to_owned();
    service
        .refresh(&id, |_| async {
            Err(ProviderHttpError::RateLimited.into())
        })
        .await?;
    let rate_limited = service.provider_state(now_ms())?;
    assert_eq!(
        rate_limited["accounts"][0]["errorCode"],
        "PROVIDER_RATE_LIMITED"
    );
    assert_eq!(
        rate_limited["accounts"][0]["quota"]["fetchedAt"],
        initial["accounts"][0]["quota"]["fetchedAt"]
    );
    service
        .supply(&id, manual(true), |_| async { observation() })
        .await?;
    let (started, active) = oneshot::channel();
    let worker = tokio::spawn({
        let service = Arc::clone(&service);
        let id = id.clone();
        async move {
            service
                .refresh(&id, |_| async {
                    let _ = started.send(());
                    pending().await
                })
                .await
        }
    });
    active.await?;
    service.remove(&id)?;
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), worker).await??,
        Err(AccountError::Canceled)
    ));
    assert_eq!(service.provider_state(now_ms())?["accounts"], json!([]));
    service.close().await?;
    assert_eq!(
        AccountService::open(root.path())?.provider_state(now_ms())?["accounts"],
        json!([])
    );
    Ok(())
}

#[test]
fn import_deduplicates_by_id_and_preserves_the_old_bytes() -> Result<(), Box<dyn std::error::Error>>
{
    let old = tempfile::tempdir()?;
    let destination = tempfile::tempdir()?;
    let account_dir = old.path().join("provider-quotas");
    fs::create_dir(&account_dir)?;
    let input = json!({"schemaVersion":"ProviderQuotaCacheV1","connections":[
        {"id":"11111111-2222-4333-8444-555555555555","adapter":"deepseek-api","alias":"Legacy","quota":null}]});
    let original = serde_json::to_vec(&input)?;
    fs::write(account_dir.join("connections.json"), &original)?;
    let service = AccountService::open(destination.path())?;
    let result = service.import(old.path(), now_ms())?;
    assert_eq!(
        (
            result.imported,
            result.credentials_restored,
            result.login_required
        ),
        (1, 0, 1)
    );
    let next = service.import(old.path(), now_ms())?;
    assert_eq!((next.imported, next.skipped), (0, 1));
    assert_eq!(fs::read(account_dir.join("connections.json"))?, original);
    let state: Value = service.provider_state(now_ms())?;
    assert_eq!(state["accounts"][0]["status"], "login-required");
    assert_eq!(state["accounts"][0]["quota"], Value::Null);
    Ok(())
}

#[tokio::test]
async fn codex_refresh_keeps_its_cached_quota_and_restores_backoff_after_restart(
) -> Result<(), Box<dyn std::error::Error>> {
    use quota_engine::codex_resources;
    let root = tempfile::tempdir()?;
    let now = now_ms();
    let id = "12345678-1234-1234-1234-123456789abc";
    let resources = codex_resources::from_codex(
        &json!({"rateLimits":{"primary":{"usedPercent":20,"windowDurationMins":300}}}),
        &json!(usage_engine::time::iso_from_ms(now)),
        &json!("plus"),
    )?;
    let service = AccountService::open(root.path())?;
    service.publish_codex(id, Some("Synthetic Codex"), resources)?;
    assert_eq!(service.codex_refreshable(now)?, [id]);

    let cached = service.quota_state(false, now)?["accounts"][0]["quota"].clone();
    let permit = service.acquire_codex_refresh(id).await?;
    assert_eq!(
        service.quota_state(false, now)?["refreshConcurrency"]["active"],
        1
    );
    drop(permit);

    service.record_codex_failure(id, "RATE_LIMITED", now)?;
    assert!(!service.codex_refresh_due(id, now + 899_999)?);
    assert!(service.codex_refresh_due(id, now + 900_000)?);
    service.close().await?;

    let service = AccountService::open(root.path())?;
    assert!(service.codex_refreshable(now + 899_999)?.is_empty());
    assert_eq!(
        service.quota_state(false, now)?["accounts"][0]["quota"],
        cached
    );
    service.record_codex_failure(id, "LOGIN_REQUIRED", now + 900_000)?;
    service.close().await?;
    let service = AccountService::open(root.path())?;
    assert!(service.codex_refreshable(now + 1_000_000)?.is_empty());
    let state = service.quota_state(false, now)?;
    assert_eq!(state["accounts"][0]["status"], "login-required");
    assert_eq!(state["accounts"][0]["quota"], cached);
    Ok(())
}

#[tokio::test]
async fn debounced_refresh_persists_on_close_and_delta_view_matches_contract(
) -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let service = AccountService::open(root.path())?;
    service
        .connect(manual(true), |_| async { observation() })
        .await?;
    let id = service.provider_state(now_ms())?["accounts"][0]["id"]
        .as_str()
        .expect("account id")
        .to_owned();

    // Refresh updates in-memory immediately and schedules debounced disk flush.
    let updated_obs = || {
        let resources = from_provider(
            "deepseek-api",
            &json!({"is_available":true,"balance_infos":[{"currency":"USD","total_balance":"77.5"}]}),
            &json!(iso_from_ms(now_ms())),
            AdapterOptions::default(),
        )?;
        Ok(ReadResult {
            observation: Observation {
                resources,
                identity_context: None,
            },
            renewed: None,
        })
    };
    service.refresh(&id, |_| async { updated_obs() }).await?;
    let delta = service
        .account_delta_view(&id, now_ms())?
        .expect("delta view for provider");
    assert_eq!(delta["delta"], json!(true));
    assert_eq!(delta["kind"], json!("provider"));
    assert_eq!(delta["account"]["id"], json!(id));
    assert_eq!(
        delta["account"]["quota"]["pools"][0]["balances"][0]["remaining"],
        json!("77.5")
    );

    // close() flushes any pending debounced refresh before shutdown.
    service.close().await?;
    let reopened = AccountService::open(root.path())?;
    assert_eq!(
        reopened.provider_state(now_ms())?["accounts"][0]["quota"]["pools"][0]["balances"][0]
            ["remaining"],
        json!("77.5")
    );
    Ok(())
}

#[tokio::test]
async fn client_account_change_retains_credential_manual_bypasses_cooldown_and_zero_deepseek_is_exhausted(
) -> Result<(), Box<dyn std::error::Error>> {
    let at = json!(iso_from_ms(now_ms()));
    let zero_ds = from_provider(
        "deepseek-api",
        &json!({
            "is_available": false,
            "balance_infos": [{
                "currency": "CNY",
                "total_balance": "0.00",
                "granted_balance": "0.00",
                "topped_up_balance": "0.00"
            }]
        }),
        &at,
        AdapterOptions::default(),
    )?;
    assert_eq!(
        zero_ds["pools"][0]["balances"][0]["availability"],
        json!("unknown"),
        "zero DeepSeek balance must not force unavailable in adapter"
    );
    let projected_ds = quota_engine::resource_state::resource_view(zero_ds, &json!({}), now_ms());
    assert_eq!(
        projected_ds["pools"][0]["balances"][0]["state"],
        json!("exhausted"),
        "zero DeepSeek balance must classify as exhausted, not unavailable"
    );

    let root = tempfile::tempdir()?;
    let service = AccountService::open(root.path())?;
    let initial = from_provider(
        "deepseek-api",
        &json!({
            "is_available": true,
            "balance_infos": [{"currency":"USD","total_balance":"12.00","granted_balance":"0.00","topped_up_balance":"12.00"}]
        }),
        &at,
        AdapterOptions::default(),
    )?;
    service
        .connect(manual(true), |_| async {
            Ok(ReadResult {
                observation: Observation {
                    resources: initial,
                    identity_context: None,
                },
                renewed: None,
            })
        })
        .await?;
    let id = service.provider_state(now_ms())?["accounts"][0]["id"]
        .as_str()
        .expect("account ID")
        .to_owned();

    // PROVIDER_CLIENT_ACCOUNT_CHANGED must preserve stored credential for auto self-heal.
    let _outcome = service
        .refresh(&id, |_| async {
            Err(ProviderHttpError::ClientAccountChanged.into())
        })
        .await?;
    let state = service.provider_state(now_ms())?;
    assert_eq!(state["accounts"][0]["credentialReady"], json!(true));
    assert_eq!(state["accounts"][0]["errorCode"], json!("PROVIDER_CLIENT_ACCOUNT_CHANGED"));
    assert_eq!(state["accounts"][0]["identityStatus"], json!("unknown"));

    // Manual refresh (bypass_cooldown = true) must immediately bypass the 60s failure cooldown.
    let recovered = from_provider(
        "deepseek-api",
        &json!({
            "is_available": true,
            "balance_infos": [{"currency":"USD","total_balance":"11.00","granted_balance":"0.00","topped_up_balance":"11.00"}]
        }),
        &at,
        AdapterOptions::default(),
    )?;
    service
        .refresh_with_options(&id, true, |_| async {
            Ok(ReadResult {
                observation: Observation {
                    resources: recovered,
                    identity_context: None,
                },
                renewed: None,
            })
        })
        .await?;
    let after = service.provider_state(now_ms())?;
    assert_eq!(after["accounts"][0]["errorCode"], Value::Null);
    assert_eq!(
        after["accounts"][0]["quota"]["pools"][0]["balances"][0]["remaining"],
        json!("11")
    );
    assert!(service.is_healthy_for_quiet(&id));
    service.close().await?;
    Ok(())
}
