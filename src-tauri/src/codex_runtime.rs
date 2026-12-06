//! Codex CLI runtime state, pin verification, and single-operation ticket lease.
//!
//! Separated from `codex_host` Tauri commands so `quota_host` can own `CodexHost`
//! cleanly without forming a circular dependency with `codex_host`.

use crate::desktop_shell::notify_quota_changed;
use quota_engine::{
    codex_rpc::{CodexRpc, Error},
    windows_job::ExecutablePin,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use tokio::sync::watch;

pub(crate) const REQUIRED: &str = "CODEX_EXECUTABLE_REQUIRED";
const WARM_SESSION_TTL: Duration = Duration::from_secs(300);
const WARM_SESSION_MAX_USES: u32 = 64;

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Runtime {
    pub executable: PathBuf,
    pub sha256: String,
}

pub(crate) struct WarmCodexSession {
    pub(crate) rpc: CodexRpc,
    pub(crate) pin_sha256: String,
    pub(crate) last_used: Instant,
    pub(crate) uses: u32,
}

pub struct CodexHost {
    pub(crate) root: PathBuf,
    pub(crate) state: Mutex<Inner>,
    warm_sessions: Mutex<HashMap<String, WarmCodexSession>>,
}

pub(crate) struct Inner {
    pub(crate) runtime: Option<Runtime>,
    pub(crate) exclusive: Option<Operation>,
    pub(crate) refreshes: HashMap<String, Operation>,
    pub(crate) identities: HashMap<String, String>,
    pub(crate) closed: bool,
}

pub(crate) struct Operation {
    pub(crate) id: Option<String>,
    pub(crate) alias: Option<String>,
    pub(crate) canceled: watch::Sender<bool>,
    pub(crate) done: watch::Sender<bool>,
}

pub(crate) struct Ticket<'a> {
    host: &'a CodexHost,
    app: &'a AppHandle,
    refresh_id: Option<String>,
    delta_emitted: bool,
}

impl Ticket<'_> {
    pub(crate) fn mark_delta_emitted(&mut self) {
        self.delta_emitted = true;
    }
}

impl CodexHost {
    pub fn open(root: &Path, probe: bool) -> Self {
        let runtime = if probe {
            None
        } else {
            read_runtime(&root.join("codex-runtime.json"))
        };
        Self {
            root: root.to_path_buf(),
            state: Mutex::new(Inner {
                runtime,
                exclusive: None,
                refreshes: HashMap::new(),
                identities: HashMap::new(),
                closed: false,
            }),
            warm_sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn enrich(&self, state: &mut Value) -> Result<(), String> {
        let inner = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        state["executableAvailable"] = json!(inner.runtime.is_some());
        state["operationBusy"] = json!(
            inner.exclusive.is_some()
                || !inner.refreshes.is_empty()
                || state["operationBusy"] == true
        );
        if let Some(rows) = state["accounts"].as_array_mut() {
            for id in inner.refreshes.keys() {
                if let Some(row) = rows.iter_mut().find(|row| row["id"] == *id) {
                    row["busy"] = json!(true);
                }
            }
        }
        if let Some(operation) = &inner.exclusive {
            if let Some(id) = &operation.id {
                let rows = state["accounts"]
                    .as_array_mut()
                    .ok_or("CODEX_PROTOCOL_INVALID")?;
                if let Some(alias) = &operation.alias {
                    state["pendingLogin"] = json!({"accountId":id});
                    state["accounts"]
                        .as_array_mut()
                        .ok_or("CODEX_PROTOCOL_INVALID")?
                        .push(json!({
                            "id":id,"alias":alias,"provider":"codex","status":"connecting","busy":true,
                            "quota":null,"plan":null,"lastAttempt":null,"errorCode":null,"nextRefreshAt":null
                        }));
                } else if let Some(row) = rows.iter_mut().find(|row| row["id"] == *id) {
                    row["busy"] = json!(true);
                }
            }
        }
        Ok(())
    }

    pub(crate) fn begin<'a>(
        &'a self,
        app: &'a AppHandle,
        id: Option<&str>,
        alias: Option<&str>,
        needs_runtime: bool,
    ) -> Result<(Ticket<'a>, Option<ExecutablePin>, watch::Receiver<bool>), String> {
        let mut inner = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        if inner.closed || inner.exclusive.is_some() || !inner.refreshes.is_empty() {
            return Err("RUNTIME_BUSY".to_owned());
        }
        let pin = if needs_runtime {
            let runtime = inner.runtime.as_ref().ok_or(REQUIRED)?;
            Some(
                ExecutablePin::from_sha256(&runtime.executable, &runtime.sha256)
                    .map_err(|_| REQUIRED)?,
            )
        } else {
            None
        };
        let (canceled, receiver) = watch::channel(false);
        inner.exclusive = Some(Operation {
            id: id.map(str::to_owned),
            alias: alias.map(str::to_owned),
            canceled,
            done: watch::channel(false).0,
        });
        drop(inner);
        notify_quota_changed(app);
        Ok((
            Ticket {
                host: self,
                app,
                refresh_id: None,
                delta_emitted: false,
            },
            pin,
            receiver,
        ))
    }

    pub(crate) fn begin_refresh<'a>(
        &'a self,
        app: &'a AppHandle,
        id: &str,
    ) -> Result<(Ticket<'a>, ExecutablePin, watch::Receiver<bool>), String> {
        let mut inner = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        if inner.closed || inner.exclusive.is_some() || inner.refreshes.contains_key(id) {
            return Err("RUNTIME_BUSY".to_owned());
        }
        let runtime = inner.runtime.as_ref().ok_or(REQUIRED)?;
        let pin = ExecutablePin::from_sha256(&runtime.executable, &runtime.sha256)
            .map_err(|_| REQUIRED)?;
        let (canceled, receiver) = watch::channel(false);
        inner.refreshes.insert(
            id.to_owned(),
            Operation {
                id: Some(id.to_owned()),
                alias: None,
                canceled,
                done: watch::channel(false).0,
            },
        );
        drop(inner);
        Ok((
            Ticket {
                host: self,
                app,
                refresh_id: Some(id.to_owned()),
                delta_emitted: false,
            },
            pin,
            receiver,
        ))
    }

    pub(crate) fn take_warm(&self, id: &str, pin_sha256: &str) -> Option<(CodexRpc, u32)> {
        let mut sessions = self.warm_sessions.lock().ok()?;
        let session = sessions.remove(id)?;
        if session.pin_sha256 == pin_sha256
            && session.last_used.elapsed() < WARM_SESSION_TTL
            && session.uses < WARM_SESSION_MAX_USES
            && session.rpc.is_alive()
        {
            Some((session.rpc, session.uses))
        } else {
            drop(session);
            None
        }
    }

    pub(crate) fn put_warm(&self, id: String, pin_sha256: String, rpc: CodexRpc, uses: u32) {
        if uses >= WARM_SESSION_MAX_USES {
            return;
        }
        let closed = self
            .state
            .lock()
            .is_ok_and(|inner| {
                inner.closed
                    || inner
                        .runtime
                        .as_ref()
                        .is_none_or(|rt| rt.sha256 != pin_sha256)
            });
        if closed {
            return;
        }
        if let Ok(mut sessions) = self.warm_sessions.lock() {
            sessions.retain(|_, s| s.last_used.elapsed() < WARM_SESSION_TTL);
            sessions.insert(
                id,
                WarmCodexSession {
                    rpc,
                    pin_sha256,
                    last_used: Instant::now(),
                    uses,
                },
            );
        }
    }

    pub(crate) fn evict_warm(&self, id: &str) {
        if let Ok(mut sessions) = self.warm_sessions.lock() {
            sessions.remove(id);
        }
    }

    pub(crate) fn clear_warm(&self) {
        if let Ok(mut sessions) = self.warm_sessions.lock() {
            sessions.clear();
        }
    }

    pub async fn close(&self) -> Result<(), String> {
        let pending: Vec<watch::Receiver<bool>> = {
            let mut state = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
            state.closed = true;
            let mut list = Vec::new();
            if let Some(operation) = state.exclusive.as_ref() {
                operation.canceled.send_replace(true);
                list.push(operation.done.subscribe());
            }
            for operation in state.refreshes.values() {
                operation.canceled.send_replace(true);
                list.push(operation.done.subscribe());
            }
            list
        };
        for mut done in pending {
            let _ = done.wait_for(|finished| *finished).await;
        }
        self.clear_warm();
        Ok(())
    }

    pub(crate) fn home(&self, id: &str) -> Result<PathBuf, String> {
        if uuid::Uuid::parse_str(id).is_err() {
            return Err("ACCOUNT_NOT_FOUND".to_owned());
        }
        let home = self.root.join("codex-homes").join(id);
        usage_engine::fs_safe::check_ancestors_no_reparse(&home)
            .map_err(|_| "PROVIDER_STORAGE_FAILED".to_owned())?;
        Ok(home)
    }

    pub(crate) fn verify_identity(&self, id: &str, identity: Option<String>) -> Result<(), Error> {
        if let Some(identity) = identity {
            let mut state = self.state.lock().map_err(|_| Error::Unavailable)?;
            match state.identities.get(id) {
                Some(expected) if expected != &identity => return Err(Error::AuthRequired),
                Some(_) => {}
                None => {
                    state.identities.insert(id.to_owned(), identity);
                }
            }
        }
        Ok(())
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.host.state.lock() {
            if let Some(id) = self.refresh_id.as_deref() {
                if let Some(active) = state.refreshes.remove(id) {
                    active.done.send_replace(true);
                }
            } else if let Some(active) = state.exclusive.take() {
                active.done.send_replace(true);
            }
        }
        if !self.delta_emitted {
            notify_quota_changed(self.app);
        }
    }
}

pub(crate) fn desktop_runtime(base: &Path) -> Option<Runtime> {
    desktop_runtime_with(base, quota_engine::codex_rpc::verify_desktop_cli)
}

fn desktop_runtime_with<F>(base: &Path, mut verify: F) -> Option<Runtime>
where
    F: FnMut(&Path) -> Result<ExecutablePin, &'static str>,
{
    let mut versions: Vec<_> = fs::read_dir(base).ok()?.filter_map(Result::ok).collect();
    versions.sort_unstable_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    versions.into_iter().find_map(|version| {
        let executable = version.path().join("codex.exe");
        let pin = verify(&executable).ok()?;
        Some(Runtime {
            executable,
            sha256: pin.sha256(),
        })
    })
}

fn read_runtime(file: &Path) -> Option<Runtime> {
    let selected: Runtime = usage_engine::fs_safe::read_bounded_json(file, 32768)?;
    let _ = ExecutablePin::from_sha256(&selected.executable, &selected.sha256).ok()?;
    selected.executable.is_file().then_some(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_runtime_rejects_an_unsigned_impostor() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let version = dir.path().join("0.118.0-alpha.3");
        fs::create_dir_all(&version)?;
        fs::write(version.join("codex.exe"), b"unsigned-impostor")?;
        assert!(desktop_runtime(dir.path()).is_none());
        Ok(())
    }

    #[test]
    fn desktop_runtime_with_selects_latest_verified_version_and_skips_unverified(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let older = dir.path().join("0.117.0");
        let mid = dir.path().join("0.118.0");
        let newer_bad = dir.path().join("0.119.0");
        for d in [&older, &mid, &newer_bad] {
            fs::create_dir_all(d)?;
            fs::write(d.join("codex.exe"), d.to_string_lossy().as_bytes())?;
        }
        let chosen = desktop_runtime_with(dir.path(), |path| {
            if path.starts_with(&newer_bad) {
                return Err("CODEX_EXECUTABLE_UNTRUSTED");
            }
            ExecutablePin::new(path).map_err(|_| "CODEX_EXECUTABLE_REQUIRED")
        })
        .expect("should fall back to latest verified version");
        assert_eq!(chosen.executable, mid.join("codex.exe"));
        Ok(())
    }

    #[test]
    fn a_different_observed_account_does_not_replace_the_original(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let host = CodexHost::open(dir.path(), true);
        let id = "11111111-1111-4111-8111-111111111111";
        host.verify_identity(id, Some("acct-a".to_owned()))?;
        host.verify_identity(id, Some("acct-a".to_owned()))?;
        assert!(matches!(
            host.verify_identity(id, Some("acct-b".to_owned())),
            Err(Error::AuthRequired)
        ));
        Ok(())
    }
}
