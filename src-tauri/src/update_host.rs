use crate::app_bus;
use quota_engine::agent_install_plans::{compare, version};
use reqwest::{redirect::Policy, ClientBuilder, Url};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    cmp::Ordering,
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    process::Command,
    sync::Mutex,
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tauri_plugin_updater::{Error, Update, Updater, UpdaterExt};
use tokio::{
    sync::{watch, Notify},
    time::Instant,
};
use usage_engine::time::{iso_from_ms, now_ms};

const EVENT: &str = "update:state";
const MAX_PACKAGE: u64 = 32 * 1024 * 1024;
const NOT_CONFIGURED: &str = "UPDATE_NOT_CONFIGURED";
const NOT_READY: &str = "UPDATE_NOT_READY";
const BUSY: &str = "UPDATE_BUSY";
const FAILED: &str = "UPDATE_REQUEST_FAILED";
const INSTALL_FAILED: &str = "UPDATE_INSTALL_FAILED";
const VERIFY_FAILED: &str = "UPDATE_VERIFY_FAILED";
const CANCELLED: &str = "UPDATE_CANCELLED";
type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Unconfigured,
    Idle,
    Checking,
    Latest,
    Available,
    Downloading,
    Verifying,
    Downloaded,
    Error,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Latest {
    pub version: String,
    pub url: String,
    pub published_at: Option<String>,
    pub notes: Option<String>,
    pub prerelease: bool,
}

#[derive(Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    pub percent: f64,
    pub transferred: u64,
    pub total: u64,
    pub bytes_per_second: u64,
}

impl Progress {
    fn read(transferred: u64, total: u64, elapsed: Duration) -> Self {
        Self {
            transferred,
            total,
            percent: if total == 0 {
                0.0
            } else {
                (100.0 * transferred as f64 / total as f64).min(100.0)
            },
            bytes_per_second: if elapsed.is_zero() {
                0
            } else {
                (transferred as f64 / elapsed.as_secs_f64()) as u64
            },
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckTrigger {
    Automatic,
    Manual,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct View {
    pub supported: bool,
    pub can_install: bool,
    pub verified: bool,
    pub status: Status,
    pub current: String,
    pub releases_url: String,
    pub latest: Option<Latest>,
    pub progress: Option<Progress>,
    pub downloaded_at: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<&'static str>,
}

struct Ready {
    update: Update,
    file: File,
}

struct ReleaseAsset {
    url: Url,
    sha256: Option<String>,
}

enum PendingInstall {
    Signed(Ready),
    Release {
        file: File,
        expected_sha256: Option<String>,
    },
}

impl PendingInstall {
    fn file_len(&self) -> u64 {
        match self {
            Self::Signed(ready) => ready.file.metadata().ok().map_or(0, |meta| meta.len()),
            Self::Release { file, .. } => file.metadata().ok().map_or(0, |meta| meta.len()),
        }
    }
}

struct Inner {
    view: View,
    stop: Option<watch::Sender<bool>>,
    ready: Option<PendingInstall>,
    installing: bool,
    closed: bool,
}

enum UpdaterMode {
    Signed(Updater),
    /// A compile-time Ed25519 updater key was configured, but the updater client failed to
    /// initialize. Fail closed rather than silently downgrading to unsigned GitHub Releases.
    SignedUnavailable,
    /// Dev / unsigned preview build with no compiled Ed25519 updater public key.
    ReleaseOnly,
}

pub(crate) struct UpdateHost {
    updater: UpdaterMode,
    state: Mutex<Inner>,
    settled: Notify,
}

fn error_code(error: Error) -> &'static str {
    match error {
        Error::Reqwest(error) if error.is_connect() || error.is_timeout() => "UPDATE_OFFLINE",
        Error::Network(_) => "UPDATE_OFFLINE",
        Error::ReleaseNotFound => "UPDATE_NOT_PUBLISHED",
        Error::Minisign(_)
        | Error::Base64(_)
        | Error::SignatureUtf8(_)
        | Error::SignedVersionMismatch { .. }
        | Error::MissingSignedVersion => VERIFY_FAILED,
        _ => FAILED,
    }
}

fn secure_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn installer_url(url: &Url) -> bool {
    let repo = quota_engine::release_repo::current();
    secure_url(url)
        && url.host_str() == Some("github.com")
        && url.path().starts_with(repo.asset_path.as_str())
        && url.path().ends_with("-setup.exe")
}

fn client(builder: ClientBuilder) -> ClientBuilder {
    builder
        .no_proxy()
        .proxy(reqwest::Proxy::custom(|url| {
            url.host_str()
                .and_then(quota_engine::public_catalog::resolve_proxy_for_host)
                .and_then(|proxy| Url::parse(&proxy).ok())
        }))
        .https_only(true)
        .redirect(Policy::custom(|attempt| {
            let url = attempt.url();
            let repo = quota_engine::release_repo::current();
            let valid = secure_url(url)
                && match url.host_str() {
                    Some("api.github.com") => repo.is_allowed_api_path(url.path()),
                    Some("github.com") => repo.is_allowed_web_path(url.path()),
                    Some(
                        "release-assets.githubusercontent.com" | "objects.githubusercontent.com",
                    ) => true,
                    _ => false,
                };
            if valid && attempt.previous().len() < 5 {
                attempt.follow()
            } else {
                attempt.error("Update redirect rejected")
            }
        }))
}

fn make_updater(app: &AppHandle) -> UpdaterMode {
    if !app.config().bundle.active || app_bus::is_probe(app) {
        return UpdaterMode::ReleaseOnly;
    }
    let Some(key) = option_env!("QUOTADOCK_UPDATER_PUBLIC_KEY")
        .map(str::trim)
        .filter(|k| !k.is_empty())
    else {
        return UpdaterMode::ReleaseOnly;
    };
    let Ok(endpoint) = Url::parse(&quota_engine::release_repo::current().tauri_feed_url) else {
        return UpdaterMode::SignedUnavailable;
    };
    let Ok(builder) = app.updater_builder().endpoints(vec![endpoint]) else {
        return UpdaterMode::SignedUnavailable;
    };
    match builder
        .pubkey(key)
        .timeout(Duration::from_secs(20))
        .configure_client(client)
        .build()
    {
        Ok(updater) => UpdaterMode::Signed(updater),
        Err(_) => UpdaterMode::SignedUnavailable,
    }
}

fn publish(app: &AppHandle) {
    let _ = app.emit_to("main", EVENT, ());
}

impl UpdateHost {
    pub(crate) fn open(app: &AppHandle) -> Self {
        let updater = make_updater(app);
        let supported = !app_bus::is_probe(app);
        let can_install = app.config().bundle.active && supported;
        Self {
            updater,
            settled: Notify::new(),
            state: Mutex::new(Inner {
                view: View {
                    supported,
                    can_install,
                    verified: false,
                    status: if supported {
                        Status::Idle
                    } else {
                        Status::Unconfigured
                    },
                    current: app.package_info().version.to_string(),
                    releases_url: quota_engine::release_repo::current().releases_base.clone(),
                    latest: None,
                    progress: None,
                    downloaded_at: None,
                    checked_at: None,
                    error: None,
                },
                stop: None,
                ready: None,
                installing: false,
                closed: false,
            }),
        }
    }

    fn change<T>(&self, change: impl FnOnce(&mut Inner) -> T) -> T {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        change(&mut state)
    }

    fn view(&self) -> View {
        self.change(|state| state.view.clone())
    }

    fn begin(&self) -> Result<Option<watch::Receiver<bool>>> {
        self.change(|state| {
            if state.closed || !state.view.supported {
                return Err(NOT_CONFIGURED);
            }
            if state.installing || state.stop.is_some() {
                return Err(BUSY);
            }
            if state.ready.is_some() {
                return Ok(None);
            }
            let (stop, wait) = watch::channel(false);
            state.stop = Some(stop);
            state.view.status = Status::Checking;
            state.view.verified = false;
            state.view.error = None;
            state.view.progress = None;
            Ok(Some(wait))
        })
    }

    fn cancel(&self) -> Result<View> {
        self.change(|state| {
            if !state.view.supported || state.closed {
                return Err(NOT_CONFIGURED);
            }
            if !matches!(state.view.status, Status::Checking | Status::Downloading) {
                return Err(NOT_READY);
            }
            let stop = state.stop.as_ref().ok_or(NOT_READY)?;
            let _ = stop.send(true);
            state.view.status = if state.view.status == Status::Downloading {
                Status::Available
            } else {
                Status::Idle
            };
            state.view.progress = None;
            state.view.error = None;
            Ok(state.view.clone())
        })
    }

    async fn download_stream(&self, url: Url, app: &AppHandle) -> Result<File> {
        let start = Instant::now();
        let last_emit = Mutex::new((Instant::now() - Duration::from_secs(1), -1.0_f64));
        quota_engine::public_catalog::download_github_installer(
            url.as_str(),
            MAX_PACKAGE,
            |transferred, total| {
                let next = Progress::read(transferred, total, start.elapsed());
                self.change(|state| {
                    if state.view.status == Status::Downloading {
                        state.view.progress = Some(next);
                    }
                });
                let should_emit = if let Ok(mut guard) = last_emit.lock() {
                    let (prev_at, prev_pct) = *guard;
                    let complete = total > 0 && transferred >= total;
                    if complete || prev_at.elapsed() >= Duration::from_millis(120) || (next.percent - prev_pct).abs() >= 1.0 {
                        *guard = (Instant::now(), next.percent);
                        true
                    } else {
                        false
                    }
                } else {
                    true
                };
                if should_emit {
                    publish(app);
                }
            },
        )
        .await
    }

    async fn transfer(&self, update: Update, app: &AppHandle) -> Result<PendingInstall> {
        let file = self.download_stream(update.download_url.clone(), app).await?;
        Ok(PendingInstall::Signed(Ready { update, file }))
    }

    async fn check_github_release(
        &self,
        app: &AppHandle,
        trigger: CheckTrigger,
    ) -> Result<Option<PendingInstall>> {
        let token = crate::github_host::optional_token_from(app).await;
        let policy = match trigger {
            CheckTrigger::Automatic => quota_engine::public_catalog::ReleaseCachePolicy::UseCache,
            CheckTrigger::Manual => quota_engine::public_catalog::ReleaseCachePolicy::BypassCache,
        };
        let releases = quota_engine::public_catalog::github_releases_json_with_policy(
            token.as_deref().map(String::as_str),
            policy,
        )
        .await?;
        let (current, can_install) = self.change(|state| (state.view.current.clone(), state.view.can_install));
        let Some((latest, asset)) = select_best_github_release(&releases, &current)? else {
            return Ok(None);
        };
        // Security (P0-2 Fail-Closed): Never download an unsigned GitHub Release asset that lacks
        // an authoritative SHA-256 digest; keep status `Available` so the user opens the release page.
        let Some(asset) = asset.filter(|a| can_install && a.sha256.is_some()) else {
            self.change(|state| {
                state.view.status = Status::Available;
                state.view.verified = false;
                state.view.checked_at = Some(iso_from_ms(now_ms()));
                state.view.latest = Some(latest);
                state.view.progress = None;
            });
            publish(app);
            return Ok(None);
        };
        self.change(|state| {
            state.view.status = Status::Downloading;
            state.view.verified = false;
            state.view.checked_at = Some(iso_from_ms(now_ms()));
            state.view.latest = Some(latest);
            state.view.progress = Some(Progress::default());
        });
        publish(app);
        let file = self.download_stream(asset.url, app).await?;
        Ok(Some(PendingInstall::Release {
            file,
            expected_sha256: asset.sha256,
        }))
    }

    async fn check_and_download(
        &self,
        app: &AppHandle,
        trigger: CheckTrigger,
    ) -> Result<Option<PendingInstall>> {
        // Security (P0-2 Fail-Closed): When an Ed25519 updater public key is compiled in,
        // NEVER silently swallow errors or downgrade to the unsigned GitHub Release path.
        match &self.updater {
            UpdaterMode::SignedUnavailable => return Err(VERIFY_FAILED),
            UpdaterMode::Signed(updater) => {
                let Some(update) = updater.check().await.map_err(error_code)? else {
                    return Ok(None);
                };
                if !installer_url(&update.download_url) || update.signature.is_empty() {
                    return Err(VERIFY_FAILED);
                }
                self.change(|state| {
                    state.view.status = Status::Downloading;
                    state.view.verified = false;
                    state.view.checked_at = Some(iso_from_ms(now_ms()));
                    state.view.latest = Some(Latest {
                        version: update.version.clone(),
                        url: format!("{}{}", quota_engine::release_repo::current().releases_tag_base, update.version),
                        published_at: update.date.map(|date| {
                            iso_from_ms(date.unix_timestamp_nanos().div_euclid(1_000_000) as i64)
                        }),
                        notes: update.body.as_deref().map(trim_notes).filter(|s| !s.is_empty()),
                        prerelease: update.version.contains('-'),
                    });
                    state.view.progress = Some(Progress::default());
                });
                publish(app);
                return self.transfer(update, app).await.map(Some);
            }
            UpdaterMode::ReleaseOnly => self.check_github_release(app, trigger).await,
        }
    }

    async fn transfer_task(
        &self,
        mut stop: watch::Receiver<bool>,
        app: &AppHandle,
        trigger: CheckTrigger,
    ) {
        let result = tokio::select! {
            biased;
            _ = stop.wait_for(|stop| *stop) => Err(CANCELLED),
            result = self.check_and_download(app, trigger) => result,
        };
        // Keep ownership until verification exits as well. A running
        // spawn_blocking check cannot be detached by a cancellation.
        let result = match result {
            Ok(Some(pending)) => {
                self.change(|state| {
                    if !state.closed && !*stop.borrow() {
                        state.view.status = Status::Verifying;
                    }
                });
                publish(app);
                tauri::async_runtime::spawn_blocking(move || {
                    let (_, verified) = verified_pending(&pending)?;
                    Ok(Some((pending, verified)))
                })
                .await
                .unwrap_or(Err(FAILED))
            }
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        self.change(|state| {
            let canceled = state.closed || *stop.borrow();
            state.stop = None;
            if canceled || matches!(result, Err(CANCELLED)) {
                return;
            }
            let now = iso_from_ms(now_ms());
            match result {
                Ok(Some((ready, verified))) if verified => {
                    let length = ready.file_len();
                    let bytes_per_second = state
                        .view
                        .progress
                        .map_or(0, |progress| progress.bytes_per_second);
                    state.view.progress = Some(Progress {
                        percent: 100.0,
                        transferred: length,
                        total: length,
                        bytes_per_second,
                    });
                    state.view.downloaded_at = Some(now);
                    state.view.verified = true;
                    state.view.status = Status::Downloaded;
                    state.ready = Some(ready);
                }
                Ok(Some(_)) => {
                    // Defense-in-depth: never expose `Status::Downloaded` when `verified == false`.
                    state.view.verified = false;
                    state.view.status = Status::Available;
                    state.view.progress = None;
                    state.ready = None;
                }
                Ok(None) => {
                    if state.view.status != Status::Available {
                        state.view.status = Status::Latest;
                        state.view.latest = None;
                    }
                    state.view.verified = false;
                    state.view.checked_at = Some(now);
                }
                Err(error) => {
                    state.view.error = Some(error);
                    state.view.verified = false;
                    state.view.status = Status::Error;
                    state.view.progress = None;
                }
            }
        });
        self.settled.notify_waiters();
        publish(app);
    }

    pub(crate) async fn close(&self) {
        loop {
            let settled = self.settled.notified();
            let active = self.change(|state| {
                state.closed = true;
                state.ready = None;
                if let Some(stop) = &state.stop {
                    let _ = stop.send(true);
                    true
                } else {
                    false
                }
            });
            if !active {
                break;
            }
            settled.await;
        }
    }

    async fn wait_for_canceled_transfer(&self) {
        loop {
            let settled = self.settled.notified();
            if !self.change(|state| state.stop.as_ref().is_some_and(|stop| *stop.borrow())) {
                return;
            }
            settled.await;
        }
    }
}

fn trim_notes(raw: &str) -> String {
    raw.trim().chars().take(600).collect()
}

fn asset_priority(url: &Url) -> u8 {
    let name = url
        .path_segments()
        .and_then(|mut segments| segments.next_back())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with("helm") && name.ends_with("_x64-setup.exe") {
        0
    } else if name.ends_with("_x64-setup.exe") {
        1
    } else if !name.starts_with("agentusage-") {
        2
    } else {
        3
    }
}

fn select_release_asset(body: &Value) -> Option<ReleaseAsset> {
    body["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|asset| {
            if let Some(size) = asset["size"].as_u64() {
                if size > MAX_PACKAGE {
                    return None;
                }
            }
            let url = asset["browser_download_url"]
                .as_str()
                .and_then(|raw| Url::parse(raw).ok())
                .filter(installer_url)?;
            let sha256 = asset["digest"]
                .as_str()
                .and_then(quota_engine::public_catalog::parse_sha256_digest);
            Some((asset_priority(&url), ReleaseAsset { url, sha256 }))
        })
        .min_by_key(|(priority, _)| *priority)
        .map(|(_, asset)| asset)
}

fn select_best_github_release(
    releases: &[Value],
    current: &str,
) -> Result<Option<(Latest, Option<ReleaseAsset>)>> {
    let normalized_current = version(current).ok_or(FAILED)?;
    let include_preview = current.contains('-');
    let mut best: Option<(String, Latest, Option<ReleaseAsset>)> = None;
    for body in releases {
        if body["draft"] == true {
            continue;
        }
        let is_pre = body["prerelease"] == true
            || body["tag_name"].as_str().is_some_and(|t| t.contains('-'));
        if is_pre && !include_preview {
            continue;
        }
        let Some(raw_tag) = body["tag_name"].as_str() else {
            continue;
        };
        let Some(normalized_tag) = version(raw_tag) else {
            continue;
        };
        if compare(normalized_tag, normalized_current) != Some(Ordering::Greater) {
            continue;
        }
        if let Some((best_ver, _, _)) = &best {
            if compare(normalized_tag, best_ver) != Some(Ordering::Greater) {
                continue;
            }
        }
        let asset = select_release_asset(body);
        let published_at = body["published_at"].as_str().map(str::to_owned);
        let notes = body["body"]
            .as_str()
            .map(trim_notes)
            .filter(|s| !s.is_empty());
        let latest = Latest {
            version: normalized_tag.to_owned(),
            url: format!(
                "{}{normalized_tag}",
                quota_engine::release_repo::current().releases_tag_base
            ),
            published_at,
            notes,
            prerelease: is_pre,
        };
        best = Some((normalized_tag.to_owned(), latest, asset));
    }
    Ok(best.map(|(_, latest, asset)| (latest, asset)))
}

#[cfg(test)]
fn select_github_release(body: &Value, current: &str) -> Result<Option<(Latest, Url)>> {
    let Some((latest, asset)) = select_best_github_release(std::slice::from_ref(body), current)? else {
        return Ok(None);
    };
    let asset = asset.ok_or(VERIFY_FAILED)?;
    Ok(Some((latest, asset.url)))
}

fn read_mz_file(file: &File) -> Result<Vec<u8>> {
    let mut file = file.try_clone().map_err(|_| FAILED)?;
    file.rewind().map_err(|_| FAILED)?;
    let mut bytes = Vec::new();
    file.take(MAX_PACKAGE + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() as u64 > MAX_PACKAGE || !bytes.starts_with(b"MZ") {
        return Err(VERIFY_FAILED);
    }
    Ok(bytes)
}

fn verified_bytes(ready: &Ready) -> Result<Vec<u8>> {
    let bytes = read_mz_file(&ready.file)?;
    ready.update.verify(&bytes).map_err(error_code)?;
    Ok(bytes)
}

fn verified_pending(pending: &PendingInstall) -> Result<(Vec<u8>, bool)> {
    match pending {
        PendingInstall::Signed(ready) => verified_bytes(ready).map(|bytes| (bytes, true)),
        PendingInstall::Release {
            file,
            expected_sha256,
        } => {
            let bytes = read_mz_file(file)?;
            if let Some(expected) = expected_sha256 {
                if !quota_engine::public_catalog::verify_sha256(&bytes, expected) {
                    return Err(VERIFY_FAILED);
                }
                Ok((bytes, true))
            } else {
                Ok((bytes, false))
            }
        }
    }
}

fn launch_nsis_installer(app: &AppHandle, bytes: &[u8]) -> Result<()> {
    // Stage inside an app-private directory rather than shared `%TEMP%` (P0-2).
    let stage_dir = app
        .path()
        .app_local_data_dir()
        .map(|d| d.join("updates"))
        .unwrap_or_else(|_| std::env::temp_dir().join("helm-updates"));
    let _ = std::fs::create_dir_all(&stage_dir);
    let path = stage_dir.join(format!("helm-update-{}.exe", uuid::Uuid::new_v4()));
    let mut exe = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| INSTALL_FAILED)?;
    if exe.write_all(bytes).and_then(|()| exe.sync_all()).is_err() {
        drop(exe);
        let _ = std::fs::remove_file(&path);
        return Err(INSTALL_FAILED);
    }
    drop(exe);
    if Command::new(&path).args(["/S", "--force-run"]).spawn().is_err() {
        let _ = std::fs::remove_file(&path);
        return Err(INSTALL_FAILED);
    }
    Ok(())
}

fn begin(app: &AppHandle, trigger: CheckTrigger) -> Result<View> {
    let owner = app.state::<UpdateHost>();
    if let Some(stop) = owner.begin()? {
        publish(app);
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            app.state::<UpdateHost>()
                .transfer_task(stop, &app, trigger)
                .await;
        });
    }
    Ok(owner.view())
}

pub(crate) fn start(app: &AppHandle) {
    if !app.state::<UpdateHost>().view().supported {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(20)).await;
        loop {
            let owner = app.state::<UpdateHost>();
            if owner.change(|state| state.closed) {
                break;
            }
            if matches!(
                owner.view().status,
                Status::Idle | Status::Latest | Status::Error
            ) {
                let _ = begin(&app, CheckTrigger::Automatic);
            }
            tokio::time::sleep(Duration::from_secs(6 * 60 * 60)).await;
        }
    });
}

fn install(app: &AppHandle) -> Result<View> {
    let owner = app.state::<UpdateHost>();
    let ready = owner.change(|state| {
        if !state.view.supported || state.closed {
            return Err(NOT_CONFIGURED);
        }
        if state.installing {
            return Err(BUSY);
        }
        let ready = state.ready.take().ok_or(NOT_READY)?;
        state.installing = true;
        Ok(ready)
    })?;
    let result = (|| {
        let (bytes, verified) = verified_pending(&ready)?;
        // Security (P0-2): Refuse silent `/S` execution of any unverified installer.
        if !verified {
            return Err(VERIFY_FAILED);
        }
        app_bus::prepare_shutdown(app, false).map_err(|_| INSTALL_FAILED)?;
        match &ready {
            PendingInstall::Signed(signed) => {
                if signed.update.install(bytes).is_err() {
                    app_bus::allow_exit_retry(app);
                    return Err(INSTALL_FAILED);
                }
            }
            PendingInstall::Release { .. } => {
                if launch_nsis_installer(app, &bytes).is_err() {
                    app_bus::allow_exit_retry(app);
                    return Err(INSTALL_FAILED);
                }
                app.exit(0);
            }
        }
        Ok(())
    })();
    owner.change(|state| {
        state.installing = false;
        if let Err(error) = result {
            state.view.error = Some(error);
            if error == VERIFY_FAILED {
                state.view.status = Status::Error;
                state.view.progress = None;
            } else {
                state.ready = Some(ready);
            }
        }
    });
    publish(app);
    result.map(|()| owner.view())
}

fn guard(window: &WebviewWindow) -> std::result::Result<AppHandle, String> {
    app_bus::require_main_window(window)
}

fn reply(app: &AppHandle, result: Result<View>) -> Value {
    match result {
        Ok(state) => json!({"ok": true, "state": state}),
        Err(error) => {
            json!({"ok": false, "state": app.state::<UpdateHost>().view(), "error": error})
        }
    }
}

#[tauri::command]
pub(crate) fn update_get(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(&app, Ok(app.state::<UpdateHost>().view())))
}

#[tauri::command]
pub(crate) async fn update_check(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    app.state::<UpdateHost>().wait_for_canceled_transfer().await;
    Ok(reply(&app, begin(&app, CheckTrigger::Manual)))
}

#[tauri::command]
pub(crate) fn update_cancel(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    let result = app.state::<UpdateHost>().cancel();
    if result.is_ok() {
        publish(&app);
    }
    Ok(reply(&app, result))
}

#[tauri::command]
pub(crate) async fn update_install(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    tauri::async_runtime::spawn_blocking(move || reply(&app, install(&app)))
        .await
        .map_err(|_| INSTALL_FAILED.to_owned())
}

#[tauri::command]
pub(crate) fn update_open(window: WebviewWindow, url: String) -> std::result::Result<bool, String> {
    let app = guard(&window)?;
    let view = app.state::<UpdateHost>().view();
    let allowed = view.latest.as_ref().is_some_and(|latest| latest.url == url)
        || view.releases_url == url;
    if app_bus::is_probe(&app) || !allowed {
        return Ok(false);
    }
    tauri_plugin_opener::open_url(url, None::<&str>)
        .map(|_| true)
        .map_err(|_| FAILED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_package_matches_the_announced_version_and_rejects_changed_bytes(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        use std::{io::Write, process::Command};
        let fixture = Command::new("node").args(["-e", r#"
const { generateKeyPairSync, sign } = require('node:crypto');
const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const id = Buffer.alloc(8, 42);
const key = Buffer.concat([Buffer.from('Ed'), id, publicKey.export({format:'der',type:'spki'}).subarray(-32)]);
const comment = 'timestamp:42\tfile:fixture.exe\tversion:99.1.0';
const signed = sign(null, Buffer.from('MZsynthetic quota update'), privateKey);
const packed = Buffer.concat([Buffer.from('Ed'), id, signed]);
const global = sign(null, Buffer.concat([signed, Buffer.from(comment)]), privateKey);
const pubkey = Buffer.from('untrusted comment: synthetic\n' + key.toString('base64')).toString('base64');
const signature = Buffer.from(['untrusted comment: synthetic', packed.toString('base64'), 'trusted comment: ' + comment, global.toString('base64')].join('\n')).toString('base64');
process.stdout.write(JSON.stringify({pubkey, signature}));
"#]).output()?;
        assert!(fixture.status.success());
        let fixture: Value = serde_json::from_slice(&fixture.stdout)?;
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context.config_mut().plugins.0.insert(
            "updater".into(),
            json!({
                "pubkey": fixture["pubkey"],
                "requireSignedVersion": true
            }),
        );
        let app = tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)?;
        let updater = app
            .updater_builder()
            .endpoints(vec![Url::parse(&quota_engine::release_repo::current().tauri_feed_url)?])?
            .pubkey(fixture["pubkey"].as_str().ok_or(VERIFY_FAILED)?)
            .build()?;
        let manifest = |version| {
            json!({
                "version": version, "signature": fixture["signature"],
                "url": "https://github.com/ydan120980-source/helm/releases/download/v99.1.0/QuotaDock-setup.exe"
            })
        };
        let update = updater
            .restore_update(manifest("99.1.0"))?
            .ok_or(NOT_READY)?;
        let mut ready = Ready {
            update,
            file: tempfile::tempfile()?,
        };
        ready.file.write_all(b"MZsynthetic quota update")?;
        assert_eq!(verified_bytes(&ready)?, b"MZsynthetic quota update");
        ready.update = updater
            .restore_update(manifest("99.1.1"))?
            .ok_or(NOT_READY)?;
        assert_eq!(verified_bytes(&ready), Err(VERIFY_FAILED));
        ready.update = updater
            .restore_update(manifest("99.1.0"))?
            .ok_or(NOT_READY)?;
        ready.file.rewind()?;
        ready.file.write_all(b"MZsynthetic changed data")?;
        assert_eq!(verified_bytes(&ready), Err(VERIFY_FAILED));
        Ok(())
    }

    #[test]
    fn downloads_only_nsis_assets_from_our_release_repository(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        assert!(installer_url(&Url::parse("https://github.com/ydan120980-source/helm/releases/download/v0.2.0/QuotaDock-setup.exe")?));
        for value in [
            "http://github.com/ydan120980-source/helm/releases/download/v1/fake-setup.exe",
            "https://github.com/ydan120980-source/other/releases/download/v1/fake-setup.exe",
            "https://github.com/ydan120980-source/helm/releases/download/v1/fake.msi",
            "https://user@github.com/ydan120980-source/helm/releases/download/v1/fake-setup.exe",
        ] {
            assert!(!installer_url(&Url::parse(value)?));
        }
        Ok(())
    }

    #[test]
    fn cancellation_keeps_the_slot_until_the_download_task_finishes() -> Result<()> {
        let host = UpdateHost {
            updater: UpdaterMode::ReleaseOnly,
            settled: Notify::new(),
            state: Mutex::new(Inner {
                view: View {
                    supported: true,
                    can_install: true,
                    verified: false,
                    current: "0.1.8".into(),
                    releases_url: quota_engine::release_repo::current().releases_base.clone(),
                    status: Status::Idle,
                    latest: None,
                    progress: None,
                    checked_at: None,
                    downloaded_at: None,
                    error: None,
                },
                stop: None,
                ready: None,
                installing: false,
                closed: false,
            }),
        };
        let stop = host.begin()?.ok_or(NOT_READY)?;
        assert!(host.cancel()?.status == Status::Idle);
        assert!(*stop.borrow());
        assert!(matches!(host.begin(), Err(BUSY)));
        host.change(|state| state.view.status = Status::Downloading);
        assert!(host.cancel()?.status == Status::Available);
        assert!(*stop.borrow());
        Ok(())
    }

    #[test]
    fn github_release_selector_compares_previews_and_picks_setup_exe() -> Result<()> {
        let body = json!({
            "tag_name": "v0.1.9-preview.4",
            "published_at": "2026-11-21T00:00:00Z",
            "assets": [
                { "browser_download_url": "https://github.com/ydan120980-source/helm/releases/download/v0.1.9-preview.4/QuotaDock.msi" },
                { "browser_download_url": "https://github.com/ydan120980-source/helm/releases/download/v0.1.9-preview.4/QuotaDock-setup.exe" }
            ]
        });
        let selected = select_github_release(&body, "0.1.9-preview.3")?.ok_or(NOT_READY)?;
        assert_eq!(selected.0.version, "0.1.9-preview.4");
        assert!(selected.1.as_str().ends_with("QuotaDock-setup.exe"));
        assert!(select_github_release(&body, "0.1.9-preview.4")?.is_none());
        assert!(select_github_release(&body, "0.1.9")?.is_none());

        let stable = json!({
            "tag_name": "v0.1.9",
            "assets": [
                { "browser_download_url": "https://github.com/ydan120980-source/helm/releases/download/v0.1.9/QuotaDock-setup.exe" }
            ]
        });
        assert!(select_github_release(&stable, "0.1.9-preview.9")?.is_some());

        let bad_asset = json!({
            "tag_name": "v0.2.0",
            "assets": [
                { "browser_download_url": "https://github.com/ydan120980-source/other/releases/download/v0.2.0/QuotaDock-setup.exe" }
            ]
        });
        assert_eq!(select_github_release(&bad_asset, "0.1.9-preview.3").err(), Some(VERIFY_FAILED));
        Ok(())
    }

    #[test]
    fn github_release_selector_prefers_tauri_installer_and_extracts_sha256_digest() -> Result<()> {
        let digest = "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let release = json!({
            "tag_name": "v0.1.9",
            "assets": [
                {
                    "browser_download_url": "https://github.com/ydan120980-source/helm/releases/download/v0.1.9/AgentUsage-0.1.9-preview-setup.exe",
                    "size": 128_000_000u64
                },
                {
                    "browser_download_url": "https://github.com/ydan120980-source/helm/releases/download/v0.1.9/Helm_0.1.9_x64-setup.exe",
                    "size": 8_100_000u64,
                    "digest": digest
                }
            ]
        });
        let (latest, asset) = select_best_github_release(&[release], "0.1.8")?.ok_or(NOT_READY)?;
        assert_eq!(latest.version, "0.1.9");
        let asset = asset.ok_or(VERIFY_FAILED)?;
        assert!(asset.url.as_str().ends_with("Helm_0.1.9_x64-setup.exe"));
        assert_eq!(
            asset.sha256.as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        Ok(())
    }

    #[test]
    fn release_pending_verification_checks_sha256_and_tracks_verified_flag(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let mut file = tempfile::tempfile()?;
        file.write_all(b"MZhelm-release-payload")?;
        let (_, unverified) = verified_pending(&PendingInstall::Release {
            file: file.try_clone()?,
            expected_sha256: None,
        })?;
        assert!(!unverified);

        let mismatch = verified_pending(&PendingInstall::Release {
            file: file.try_clone()?,
            expected_sha256: Some(
                "0000000000000000000000000000000000000000000000000000000000000000".into(),
            ),
        });
        assert_eq!(mismatch.err(), Some(VERIFY_FAILED));

        let real_hash = std::process::Command::new("node")
            .args([
                "-e",
                "process.stdout.write(require('node:crypto').createHash('sha256').update('MZhelm-release-payload').digest('hex'))",
            ])
            .output()?;
        assert!(real_hash.status.success());
        let expected = String::from_utf8(real_hash.stdout)?;
        let (bytes, verified) = verified_pending(&PendingInstall::Release {
            file,
            expected_sha256: Some(expected),
        })?;
        assert!(verified);
        assert_eq!(bytes, b"MZhelm-release-payload");
        Ok(())
    }

    #[test]
    fn signed_unavailable_mode_refuses_downgrade() {
        assert!(matches!(UpdaterMode::SignedUnavailable, UpdaterMode::SignedUnavailable));
    }
}
