//! Codex CLI runtime state, pin verification, and single-operation ticket lease.
//!
//! Separated from `codex_host` Tauri commands so `quota_host` can own `CodexHost`
//! cleanly without forming a circular dependency with `codex_host`.

use crate::desktop_shell::notify_quota_changed;
use quota_engine::{codex_rpc::Error, windows_job::ExecutablePin};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::AppHandle;
use tokio::sync::watch;

pub(crate) const REQUIRED: &str = "CODEX_EXECUTABLE_REQUIRED";

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Runtime {
    pub executable: PathBuf,
    pub sha256: String,
}

pub struct CodexHost {
    pub(crate) root: PathBuf,
    pub(crate) state: Mutex<Inner>,
}

pub(crate) struct Inner {
    pub(crate) runtime: Option<Runtime>,
    pub(crate) active: Option<Operation>,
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
                active: None,
                identities: HashMap::new(),
                closed: false,
            }),
        }
    }

    pub fn enrich(&self, state: &mut Value) -> Result<(), String> {
        let inner = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
        state["executableAvailable"] = json!(inner.runtime.is_some());
        state["operationBusy"] = json!(inner.active.is_some() || state["operationBusy"] == true);
        if let Some(operation) = &inner.active {
            if let Some(id) = &operation.id {
                let rows = state["accounts"]
                    .as_array_mut()
                    .ok_or("CODEX_PROTOCOL_INVALID")?;
                if let Some(alias) = &operation.alias {
                    state["pendingLogin"] = json!({"accountId":id});
                    state["accounts"].as_array_mut().ok_or("CODEX_PROTOCOL_INVALID")?.push(json!({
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
        if inner.closed || inner.active.is_some() {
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
        inner.active = Some(Operation {
            id: id.map(str::to_owned),
            alias: alias.map(str::to_owned),
            canceled,
            done: watch::channel(false).0,
        });
        drop(inner);
        notify_quota_changed(app);
        Ok((Ticket { host: self, app }, pin, receiver))
    }

    pub async fn close(&self) -> Result<(), String> {
        let pending = {
            let mut state = self.state.lock().map_err(|_| "PROVIDER_STORAGE_FAILED")?;
            state.closed = true;
            state.active.as_ref().map(|operation| {
                operation.canceled.send_replace(true);
                operation.done.subscribe()
            })
        };
        if let Some(mut pending) = pending {
            let _ = pending.wait_for(|done| *done).await;
        }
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
            if let Some(active) = state.active.take() {
                active.done.send_replace(true);
            }
        }
        notify_quota_changed(self.app);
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
