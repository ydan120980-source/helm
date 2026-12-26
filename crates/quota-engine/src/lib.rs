pub mod account_cache;
#[cfg(windows)]
pub mod account_service;
#[cfg(windows)]
mod account_types;
pub mod agent_runtime;
pub mod agent_setup;
#[cfg(windows)]
pub mod agent_install_archive;
#[cfg(windows)]
pub mod agent_install_engine;
#[cfg(windows)]
mod agent_install_http;
pub mod agent_install_plans;
#[cfg(windows)]
mod agent_install_windows;
pub mod antigravity_daemon;
pub mod antigravity_resources;
pub mod codex_resources;
#[cfg(windows)]
pub mod codex_rpc;
#[cfg(windows)]
pub mod config_manager;
pub mod connection_identities;
pub mod connection_state;
#[cfg(windows)]
pub mod cursor_client;
#[cfg(windows)]
pub mod dpapi;
#[cfg(windows)]
pub mod github_api;
pub mod provider_adapters;
#[cfg(windows)]
pub mod provider_antigravity_cli;
pub mod provider_catalog;
#[cfg(windows)]
pub mod provider_cli_login;
mod provider_context;
pub mod provider_credentials;
pub mod provider_device_login;
pub mod provider_http;
#[cfg(windows)]
pub mod provider_local_auth;
pub mod protocol_defaults;
pub mod public_catalog;
pub mod release_repo;
#[cfg(windows)]
pub mod provider_oauth;
pub mod provider_passive;
pub mod provider_observation;
#[cfg(windows)]
pub mod provider_vault;
pub mod quota_json;
pub mod quota_watch;
pub mod readonly_snapshot;
pub mod refresh_scheduler;
pub mod resource_connections;
pub mod resource_contract;
pub mod resource_state;
#[cfg(windows)]
pub mod windows_job;
#[cfg(windows)]
pub mod windows_startup;
#[cfg(windows)]
pub mod workbuddy_client;
