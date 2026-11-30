//! Leaf account error and read-result types shared by `account_service` and provider login/CLI adapters.
//!
//! Placing these types below `account_service` breaks the cycle between `account_service`,
//! `provider_antigravity_cli`, and `provider_cli_login`.

use crate::{
    account_cache::CacheError,
    provider_observation::{Observation, ObservationError},
    provider_vault::{Secret, VaultError},
};
use std::fmt;

#[derive(Debug)]
pub enum AccountError {
    Cache(CacheError),
    Vault(VaultError),
    Observation(ObservationError),
    Action,
    NotFound,
    ExperimentalOff,
    ClientUnavailable,
    ClientCredentialMissing,
    CredentialUnsupported,
    ClientEncrypted,
    ClientRegionUnsupported,
    LoginFailed,
    LoginTimeout,
    LoginBusy,
    BrowserFailed,
    FixtureBlocked,
    Canceled,
    AuthRequired,
    Unavailable,
    Response,
}

impl fmt::Display for AccountError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cache(error) => error.fmt(formatter),
            Self::Vault(error) => error.fmt(formatter),
            Self::Observation(error) => error.fmt(formatter),
            Self::Action => formatter.write_str("PROVIDER_ACTION_INVALID"),
            Self::NotFound => formatter.write_str("ACCOUNT_NOT_FOUND"),
            Self::ExperimentalOff => formatter.write_str("PROVIDER_EXPERIMENTAL_OFF"),
            Self::ClientUnavailable => formatter.write_str("PROVIDER_CLIENT_MISSING"),
            Self::ClientCredentialMissing => {
                formatter.write_str("PROVIDER_CLIENT_CREDENTIAL_MISSING")
            }
            Self::CredentialUnsupported => {
                formatter.write_str("PROVIDER_CREDENTIAL_UNSUPPORTED")
            }
            Self::ClientEncrypted => formatter.write_str("PROVIDER_CLIENT_ENCRYPTED"),
            Self::ClientRegionUnsupported => {
                formatter.write_str("PROVIDER_CLIENT_REGION_UNSUPPORTED")
            }
            Self::LoginFailed => formatter.write_str("PROVIDER_LOGIN_FAILED"),
            Self::LoginTimeout => formatter.write_str("PROVIDER_LOGIN_TIMEOUT"),
            Self::LoginBusy => formatter.write_str("PROVIDER_LOGIN_BUSY"),
            Self::BrowserFailed => formatter.write_str("PROVIDER_BROWSER_FAILED"),
            Self::FixtureBlocked => formatter.write_str("PROVIDER_FIXTURE_BLOCKED"),
            Self::Canceled => formatter.write_str("PROVIDER_CANCELED"),
            Self::AuthRequired => formatter.write_str("PROVIDER_AUTH_REQUIRED"),
            Self::Unavailable => formatter.write_str("PROVIDER_STORAGE_FAILED"),
            Self::Response => formatter.write_str("PROVIDER_RESPONSE_INVALID"),
        }
    }
}

impl std::error::Error for AccountError {}

impl From<CacheError> for AccountError {
    fn from(error: CacheError) -> Self {
        Self::Cache(error)
    }
}

impl From<VaultError> for AccountError {
    fn from(error: VaultError) -> Self {
        Self::Vault(error)
    }
}

pub struct ReadResult {
    pub observation: Observation,
    pub renewed: Option<Secret>,
}
