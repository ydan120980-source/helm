use crate::{app_bus, desktop_io};
use quota_engine::{
    dpapi,
    github_api::{
        self, Device, GithubApi, Poll, RepoSummary, Result, Token, User, AUTH_REQUIRED,
        REPOSITORY_INVALID,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    env,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};
use tokio::{
    sync::{watch, Notify},
    time::Instant,
};
use usage_engine::{
    store_io::atomic,
    time::{iso_from_ms, now_ms},
};
use uuid::Uuid;
use zeroize::Zeroizing;

const EVENT: &str = "github:update";
const FAILED: &str = "GITHUB_REQUEST_FAILED";
const STORAGE: &str = "GITHUB_SECURE_STORAGE_REQUIRED";
const BUSY: &str = "GITHUB_BUSY";
const NOT_CONFIGURED: &str = "GITHUB_NOT_CONFIGURED";
const NOT_CONNECTED: &str = "GITHUB_NOT_CONNECTED";
const CANCELED: &str = "GITHUB_CANCELED";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    user: User,
    connected_at: String,
    expired: bool,
    cipher: Vec<u8>,
    #[serde(default)]
    auth_mode: Option<String>,
}

#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SyncPreferences {
    enabled: bool,
    repository: Option<String>,
    last_success: Option<String>,
    days: Option<usize>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    account: Option<Account>,
    sync: SyncPreferences,
    device: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SyncRequest {
    pub enabled: bool,
    pub repository: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PublicDevice {
    pub user_code: String,
    pub verification_uri: &'static str,
    pub expires_at: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Job {
    Connect,
    List,
    Sync,
}

struct Active {
    job: Job,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
struct State {
    saved: Saved,
    active: Option<Active>,
    device: Option<PublicDevice>,
    connect_error: Option<&'static str>,
    sync_error: Option<&'static str>,
    sync_stage: Option<&'static str>,
    repositories_error: Option<&'static str>,
    repositories: Option<Vec<String>>,
    repo_catalog: Option<Vec<RepoSummary>>,
    closed: bool,
}

fn find_gh_executable() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(pf) = env::var_os("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("GitHub CLI").join("gh.exe"));
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Microsoft")
                .join("WinGet")
                .join("Links")
                .join("gh.exe"),
        );
    }
    if let Some(path_var) = env::var_os("PATH") {
        for dir in env::split_paths(&path_var) {
            candidates.push(dir.join("gh.exe"));
        }
    }
    candidates.into_iter().find(|candidate| candidate.is_file())
}

#[cfg(windows)]
pub(crate) fn read_gh_cli_token() -> Result<Zeroizing<String>> {
    use std::io::Read;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const GH_TOKEN_TIMEOUT: Duration = Duration::from_secs(10);
    let gh = find_gh_executable().ok_or("GITHUB_GH_NOT_INSTALLED")?;
    let mut child = std::process::Command::new(gh)
        .args(["auth", "token"])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "GITHUB_GH_NOT_LOGGED_IN")?;
    let mut stdout = child.stdout.take().ok_or("GITHUB_GH_NOT_LOGGED_IN")?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.by_ref().take(4096).read_to_end(&mut buf);
        buf
    });
    let deadline = std::time::Instant::now() + GH_TOKEN_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                let _ = child.kill();
                break None;
            }
        }
    };
    let raw_bytes = reader.join().unwrap_or_default();
    let Some(st) = status else {
        return Err("GITHUB_GH_NOT_LOGGED_IN");
    };
    if !st.success() {
        return Err("GITHUB_GH_NOT_LOGGED_IN");
    }
    let raw = String::from_utf8(raw_bytes).map_err(|_| "GITHUB_GH_NOT_LOGGED_IN")?;
    let trimmed = raw.trim().to_owned();
    if trimmed.len() < 8 {
        return Err("GITHUB_GH_NOT_LOGGED_IN");
    }
    Ok(Zeroizing::new(trimmed))
}

struct Inner {
    file: PathBuf,
    api: Option<GithubApi>,
    install_url: Option<String>,
    state: Mutex<State>,
    idle: Notify,
}

#[derive(Clone)]
pub(crate) struct GithubHost(Arc<Inner>);

struct Work {
    host: GithubHost,
    app: AppHandle,
    stop: watch::Receiver<bool>,
}

impl Drop for Work {
    fn drop(&mut self) {
        if let Ok(mut state) = self.host.state() {
            state.active = None;
            state.device = None;
        }
        self.host.0.idle.notify_one();
        changed(&self.app);
    }
}

fn changed(app: &AppHandle) {
    let _ = app.emit_to("main", EVENT, ());
}

async fn cancellable<T>(
    mut stop: watch::Receiver<bool>,
    action: impl Future<Output = Result<T>>,
) -> Result<T> {
    tokio::select! {
        biased;
        _ = stop.wait_for(|stop| *stop) => Err(CANCELED),
        result = action => result,
    }
}

fn entropy(login: &str) -> Vec<u8> {
    [b"QuotaDock/GitHub device grant/v1/", login.as_bytes()].concat()
}

fn seal(login: &str, entry: &Token) -> Result<Vec<u8>> {
    let bytes = Zeroizing::new(serde_json::to_vec(entry).map_err(|_| STORAGE)?);
    dpapi::protect(&bytes, &entropy(login)).map_err(|_| STORAGE)
}

fn unseal(login: &str, cipher: &[u8]) -> Result<Token> {
    let bytes = dpapi::unprotect(cipher, &entropy(login)).map_err(|_| AUTH_REQUIRED)?;
    serde_json::from_slice(bytes.as_ref()).map_err(|_| AUTH_REQUIRED)
}

fn read_saved(file: &Path) -> Option<Saved> {
    usage_engine::fs_safe::read_bounded_json(file, 1024 * 1024)
}

impl GithubHost {
    pub(crate) fn open(dir: &Path, fixture: bool) -> Self {
        let api = (!fixture)
            .then(|| {
                env::var("AGENT_USAGE_GITHUB_CLIENT_ID")
                    .ok()
                    .or_else(|| option_env!("AGENT_USAGE_GITHUB_CLIENT_ID").map(str::to_owned))
                    .and_then(|client| GithubApi::new(client).ok())
                    .or_else(|| GithubApi::new_direct().ok())
            })
            .flatten();
        let install_url = api
            .as_ref()
            .filter(|api| api.has_device_flow())
            .and_then(|_| {
                env::var("AGENT_USAGE_GITHUB_APP_SLUG")
                    .ok()
                    .or_else(|| option_env!("AGENT_USAGE_GITHUB_APP_SLUG").map(str::to_owned))
            })
            .and_then(|slug| github_api::install_url(&slug));
        let file = dir.join("github.json");
        let saved = read_saved(&file).unwrap_or_default();
        Self(Arc::new(Inner {
            file,
            api,
            install_url,
            state: Mutex::new(State {
                saved,
                ..State::default()
            }),
            idle: Notify::new(),
        }))
    }

    fn state(&self) -> Result<MutexGuard<'_, State>> {
        self.0.state.lock().map_err(|_| FAILED)
    }

    fn api(&self) -> Result<&GithubApi> {
        self.0.api.as_ref().ok_or(NOT_CONFIGURED)
    }

    fn save(&self, saved: &Saved) -> Result<()> {
        let value = serde_json::to_value(saved).map_err(|_| FAILED)?;
        atomic(&self.0.file, &value, false).map_err(|_| STORAGE)
    }

    fn view(&self) -> Result<Value> {
        let state = self.state()?;
        let account = state.saved.account.as_ref();
        let sync = &state.saved.sync;
        let job = state.active.as_ref().map(|task| task.job);
        let device_flow = self.0.api.as_ref().is_some_and(GithubApi::has_device_flow);
        Ok(json!({
            "schemaVersion": "GithubStateV1",
            "configured": self.0.api.is_some(),
            "deviceFlowConfigured": device_flow,
            "ghCliAvailable": find_gh_executable().is_some(),
            "connection": {
                "status": if state.device.is_some() { "pending" } else if account.is_some_and(|a| a.expired) { "expired" } else if account.is_some() { "connected" } else { "none" },
                "login": account.map(|a| &a.user.login),
                "name": account.and_then(|a| a.user.name.as_ref()),
                "avatar": account.and_then(|a| a.user.avatar.as_ref()),
                "bio": account.and_then(|a| a.user.bio.as_ref()),
                "htmlUrl": account.and_then(|a| a.user.html_url.as_ref()),
                "authMode": account.and_then(|a| a.auth_mode.as_ref()),
                "connectedAt": account.map(|a| &a.connected_at),
                "device": state.device,
                "error": state.connect_error,
            },
            "sync": {
                "enabled": sync.enabled, "repository": sync.repository,
                "status": if job == Some(Job::Sync) { "syncing" } else if state.sync_error.is_some() { "error" } else if sync.last_success.is_some() { "ok" } else { "idle" },
                "stage": state.sync_stage,
                "lastSuccess": sync.last_success, "days": sync.days, "error": state.sync_error,
                "device": state.saved.device,
            },
            "repositories": state.repositories,
            "repoCatalog": state.repo_catalog,
            "repositoriesError": state.repositories_error,
            "repositoriesLoading": job == Some(Job::List),
            "installUrl": self.0.install_url,
            "tokenCreateUrl": github_api::TOKEN_CREATE_PAGE,
        }))
    }

    fn begin(&self, app: &AppHandle, job: Job) -> Result<Work> {
        let mut state = self.state()?;
        if state.closed {
            return Err(NOT_CONFIGURED);
        }
        if state.active.is_some() {
            return Err(BUSY);
        }
        let (stop, receiver) = watch::channel(false);
        state.active = Some(Active { job, stop });
        drop(state);
        changed(app);
        Ok(Work {
            host: self.clone(),
            app: app.clone(),
            stop: receiver,
        })
    }

    fn auth(&self) -> Result<(String, Token)> {
        let state = self.state()?;
        let account = state.saved.account.as_ref().ok_or(NOT_CONNECTED)?;
        if account.expired {
            return Err(AUTH_REQUIRED);
        }
        Ok((
            account.user.login.clone(),
            unseal(&account.user.login, &account.cipher)?,
        ))
    }

    async fn credential(&self) -> Result<(String, Token)> {
        let (login, token) = self.auth()?;
        let now = now_ms();
        if token
            .expires_at
            .is_some_and(|expires| expires <= now + 60_000)
        {
            if let Some(refresh) = token.refresh_token.as_deref() {
                let next = self.api()?.refresh(refresh).await?;
                let cipher = seal(&login, &next)?;
                let mut state = self.state()?;
                if state.closed {
                    return Err(CANCELED);
                }
                let account = state.saved.account.as_mut().ok_or(NOT_CONNECTED)?;
                let previous = std::mem::replace(&mut account.cipher, cipher);
                if let Err(error) = self.save(&state.saved) {
                    if let Some(account) = state.saved.account.as_mut() {
                        account.cipher = previous;
                    }
                    return Err(error);
                }
                return Ok((login, next));
            }
            if token.expires_at.is_some_and(|expires| expires <= now) {
                return Err(AUTH_REQUIRED);
            }
        }
        Ok((login, token))
    }

    fn record_error(&self, state: &mut State, error: &'static str) {
        if error == CANCELED {
            return;
        }
        if error == AUTH_REQUIRED {
            if let Some(account) = state.saved.account.as_mut() {
                account.expired = true;
            }
            let _ = self.save(&state.saved);
        }
        state.sync_error = Some(error);
    }

    pub(crate) async fn close(&self) {
        loop {
            {
                let Ok(mut state) = self.state() else { return };
                state.closed = true;
                let Some(task) = &state.active else { return };
                let _ = task.stop.send(true);
            }
            self.0.idle.notified().await;
        }
    }
}

fn guard(window: &WebviewWindow) -> std::result::Result<AppHandle, String> {
    app_bus::require_main_window(window)
}

fn reply(result: Result<Value>) -> Value {
    match result {
        Ok(state) => json!({"ok": true, "state": state}),
        Err(error) => json!({"ok": false, "error": error}),
    }
}

impl Work {
    fn store_device(&self, device: &Device) -> Result<()> {
        let mut state = self.host.state()?;
        if state.closed || *self.stop.borrow() {
            return Err(CANCELED);
        }
        state.device = Some(PublicDevice {
            user_code: device.user_code.clone(),
            verification_uri: github_api::DEVICE_PAGE,
            expires_at: iso_from_ms(now_ms() + device.expires_in as i64 * 1000),
        });
        drop(state);
        changed(&self.app);
        Ok(())
    }

    fn commit_account(&self, user: User, token: &Token, auth_mode: &str) -> Result<()> {
        let cipher = seal(&user.login, token)?;
        let mut state = self.host.state()?;
        if state.closed || *self.stop.borrow() {
            return Err(CANCELED);
        }
        let different = state
            .saved
            .account
            .as_ref()
            .is_none_or(|account| !account.user.login.eq_ignore_ascii_case(&user.login));
        let previous_sync = different.then(|| std::mem::take(&mut state.saved.sync));
        let previous = state.saved.account.replace(Account {
            user,
            cipher,
            connected_at: iso_from_ms(now_ms()),
            expired: false,
            auth_mode: Some(auth_mode.to_owned()),
        });
        if let Err(error) = self.host.save(&state.saved) {
            state.saved.account = previous;
            if let Some(previous) = previous_sync {
                state.saved.sync = previous;
            }
            return Err(error);
        }
        if different {
            state.repositories = None;
            state.repo_catalog = None;
            state.sync_error = None;
        }
        state.connect_error = None;
        Ok(())
    }

    async fn poll(self, device: Device) {
        let result = self.authorize(&device).await;
        if let Err(error) = result {
            if error != CANCELED {
                if let Ok(mut state) = self.host.state() {
                    if !state.closed && !*self.stop.borrow() {
                        state.connect_error = Some(error);
                    }
                }
            }
        }
    }

    async fn authorize(&self, device: &Device) -> Result<()> {
        let api = self.host.api()?;
        let deadline = Instant::now() + Duration::from_secs(device.expires_in);
        let flow = async {
            let mut interval = device.interval;
            loop {
                tokio::time::sleep(Duration::from_secs(interval)).await;
                match api.poll_device(device).await? {
                    Poll::Pending => {}
                    Poll::SlowDown => interval += 5,
                    Poll::Authorized(token) => {
                        let user = api.user(&token.token).await?;
                        return Ok((user, token));
                    }
                }
            }
        };
        let (user, token) = cancellable(self.stop.clone(), async {
            tokio::time::timeout_at(deadline, flow)
                .await
                .map_err(|_| "GITHUB_CODE_EXPIRED")?
        })
        .await?;
        self.commit_account(user, &token, "device")
    }
}

async fn connect_direct(app: &AppHandle, raw_token: Zeroizing<String>, auth_mode: &'static str) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let work = host.begin(app, Job::Connect)?;
    host.state()?.connect_error = None;
    let trimmed = raw_token.trim().to_owned();
    let token = Token {
        token: trimmed,
        refresh_token: None,
        expires_at: None,
    };
    let result = cancellable(work.stop.clone(), async {
        let user = api.user(&token.token).await?;
        let catalog = api.catalog_repositories(&token.token, &user.login).await.ok();
        Ok((user, catalog))
    })
    .await;
    match result {
        Ok((user, catalog)) => {
            work.commit_account(user, &token, auth_mode)?;
            if let Some((repos, summaries)) = catalog {
                if let Ok(mut state) = host.state() {
                    state.repositories = Some(repos);
                    state.repo_catalog = Some(summaries);
                }
            }
            drop(work);
            host.view()
        }
        Err(error) => {
            if error != CANCELED {
                if let Ok(mut state) = host.state() {
                    state.connect_error = Some(error);
                }
            }
            drop(work);
            Err(error)
        }
    }
}

async fn create_repo(app: &AppHandle, name: String) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let work = host.begin(app, Job::List)?;
    let result = cancellable(work.stop.clone(), async {
        let api = host.api()?;
        let (login, token) = host.credential().await?;
        let full_name = api.create_private_repository(&token.token, &login, &name).await?;
        let (repos, catalog) = api.catalog_repositories(&token.token, &login).await?;
        Ok((full_name, repos, catalog))
    })
    .await;
    let outcome = match result {
        Ok((full_name, mut repos, catalog)) => {
            if !repos.iter().any(|r| r.eq_ignore_ascii_case(&full_name)) {
                repos.insert(0, full_name.clone());
            }
            let mut state = host.state()?;
            state.repositories = Some(repos);
            state.repo_catalog = Some(catalog);
            state.saved.sync.enabled = true;
            state.saved.sync.repository = Some(full_name);
            state.sync_error = None;
            let _ = host.save(&state.saved);
            Ok(())
        }
        Err(error) => {
            if let Ok(mut state) = host.state() {
                host.record_error(&mut state, error);
            }
            Err(error)
        }
    };
    drop(work);
    outcome?;
    host.view()
}

async fn repo_overview(app: &AppHandle, repository: String) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let (_login, token) = host.credential().await?;
    api.repo_overview(&token.token, &repository).await
}

async fn optional_token(host: &GithubHost) -> Option<Zeroizing<String>> {
    let (_login, tok) = host.credential().await.ok()?;
    Some(Zeroizing::new(tok.token.clone()))
}

pub(crate) async fn optional_token_from(app: &AppHandle) -> Option<Zeroizing<String>> {
    let host = app.try_state::<GithubHost>()?;
    optional_token(&host).await
}

async fn search_repos(
    app: &AppHandle,
    query: String,
    sort: Option<String>,
    page: Option<u32>,
) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let tok = optional_token(&host).await;
    api.search_repositories(tok.as_deref().map(String::as_str), &query, sort.as_deref(), page.unwrap_or(1))
        .await
}

async fn inspect_remote_repo(app: &AppHandle, repository: String) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let tok = optional_token(&host).await;
    api.inspect_remote_repo(tok.as_deref().map(String::as_str), &repository)
        .await
}

async fn remote_file(app: &AppHandle, repository: String, path: String) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let tok = optional_token(&host).await;
    api.remote_file(tok.as_deref().map(String::as_str), &repository, &path)
        .await
}

async fn connect(app: &AppHandle) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let api = host.api()?;
    let work = host.begin(app, Job::Connect)?;
    host.state()?.connect_error = None;
    let device = match cancellable(work.stop.clone(), api.start_device()).await {
        Err(CANCELED) => {
            drop(work);
            return host.view();
        }
        result => result?,
    };
    work.store_device(&device)?;
    let view = host.view()?;
    tauri::async_runtime::spawn(work.poll(device));
    Ok(view)
}

fn cancel(host: &GithubHost) -> Result<Value> {
    let mut state = host.state()?;
    if let Some(task) = state
        .active
        .as_ref()
        .filter(|task| task.job == Job::Connect)
    {
        let _ = task.stop.send(true);
    }
    state.device = None;
    state.connect_error = None;
    drop(state);
    host.view()
}

fn disconnect(host: &GithubHost) -> Result<Value> {
    let mut state = host.state()?;
    if state.closed {
        return Err(NOT_CONFIGURED);
    }
    if let Some(task) = &state.active {
        if task.job != Job::Connect || state.device.is_none() {
            return Err(BUSY);
        }
        let _ = task.stop.send(true);
    }
    let next = Saved {
        device: state.saved.device.clone(),
        ..Saved::default()
    };
    host.save(&next)?;
    state.saved = next;
    state.device = None;
    state.connect_error = None;
    state.sync_error = None;
    state.repositories = None;
    state.repo_catalog = None;
    drop(state);
    host.view()
}

fn set_sync(host: &GithubHost, request: SyncRequest) -> Result<Value> {
    let mut state = host.state()?;
    if state.closed {
        return Err(NOT_CONFIGURED);
    }
    if state.active.is_some() {
        return Err(BUSY);
    }
    let account = state
        .saved
        .account
        .as_ref()
        .filter(|account| !account.expired)
        .ok_or(NOT_CONNECTED)?;
    if request
        .repository
        .as_ref()
        .is_some_and(|name| !github_api::owned_repository(name, &account.user.login))
        || request.enabled
            && request.repository.as_ref().is_none_or(|name| {
                state
                    .repositories
                    .as_ref()
                    .is_some_and(|repos| !repos.contains(name))
            })
    {
        return Err(REPOSITORY_INVALID);
    }
    let preserve = state.saved.sync.repository == request.repository;
    let mut next = if preserve {
        state.saved.sync.clone()
    } else {
        SyncPreferences::default()
    };
    next.enabled = request.enabled;
    next.repository = request.repository;
    let previous = std::mem::replace(&mut state.saved.sync, next);
    if let Err(error) = host.save(&state.saved) {
        state.saved.sync = previous;
        return Err(error);
    }
    state.sync_error = None;
    drop(state);
    host.view()
}

async fn list(app: &AppHandle) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let work = host.begin(app, Job::List)?;
    let result = cancellable(work.stop.clone(), async {
        let api = host.api()?;
        let (login, token) = host.credential().await?;
        api.catalog_repositories(&token.token, &login).await
    })
    .await;
    {
        let mut state = host.state()?;
        match result {
            Ok((repos, catalog)) => {
                state.repositories = Some(repos);
                state.repo_catalog = Some(catalog);
                state.repositories_error = None;
            }
            Err(error) => {
                state.repositories = None;
                state.repo_catalog = None;
                if error == AUTH_REQUIRED {
                    if let Some(account) = state.saved.account.as_mut() {
                        account.expired = true;
                    }
                    let _ = host.save(&state.saved);
                }
                if error != CANCELED {
                    state.repositories_error = Some(error);
                }
            }
        }
    }
    drop(work);
    host.view()
}

async fn sync(app: &AppHandle) -> Result<Value> {
    let host = app.state::<GithubHost>();
    let work = host.begin(app, Job::Sync)?;
    let (repository, device) = {
        let mut state = host.state()?;
        if state.closed {
            return Err(NOT_CONFIGURED);
        }
        let sync = &state.saved.sync;
        let repository = sync
            .repository
            .as_ref()
            .filter(|_| sync.enabled)
            .ok_or(REPOSITORY_INVALID)?
            .clone();
        let device = match state
            .saved
            .device
            .as_deref()
            .and_then(|saved| Uuid::parse_str(saved).ok())
        {
            Some(value) => value,
            None => {
                let device = Uuid::new_v4();
                let previous = state.saved.device.replace(device.to_string());
                if let Err(error) = host.save(&state.saved) {
                    state.saved.device = previous;
                    return Err(error);
                }
                device
            }
        };
        (repository, device)
    };
    {
        let mut state = host.state()?;
        state.sync_error = None;
        state.sync_stage = Some("auth");
    }
    changed(app);
    let at = iso_from_ms(now_ms());
    let result = cancellable(work.stop.clone(), async {
        let api = host.api()?;
        let (login, token) = host.credential().await?;
        if let Ok(mut st) = host.state() {
            st.sync_stage = Some("aggregate");
        }
        changed(app);
        let (payload, days) = app_bus::github_sync_body(app.clone(), device.to_string(), at.clone())
            .await
            .map_err(|_| FAILED)?;
        if let Ok(mut st) = host.state() {
            st.sync_stage = Some("push");
        }
        changed(app);
        api.put(&token.token, &login, &repository, device, &payload)
            .await?;
        Ok(days)
    })
    .await;
    {
        let mut state = host.state()?;
        match result {
            Ok(days) => {
                let previous = state.saved.sync.clone();
                state.saved.sync.last_success = Some(at);
                state.saved.sync.days = Some(days);
                state.sync_stage = Some("done");
                if let Err(error) = host.save(&state.saved) {
                    state.saved.sync = previous;
                    host.record_error(&mut state, error);
                }
            }
            Err(error) => host.record_error(&mut state, error),
        }
    }
    drop(work);
    host.view()
}

#[tauri::command]
pub(crate) fn github_get(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(app.state::<GithubHost>().view()))
}

#[tauri::command]
pub(crate) async fn github_connect(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(connect(&app).await))
}

#[tauri::command]
pub(crate) async fn github_connect_token(
    window: WebviewWindow,
    token: String,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(connect_direct(&app, Zeroizing::new(token), "pat").await))
}

#[tauri::command]
pub(crate) async fn github_connect_gh(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    let token = tauri::async_runtime::spawn_blocking(read_gh_cli_token)
        .await
        .map_err(|_| FAILED.to_owned())?;
    match token {
        Ok(value) => Ok(reply(connect_direct(&app, value, "gh").await)),
        Err(error) => Ok(reply(Err(error))),
    }
}

#[tauri::command]
pub(crate) async fn github_create_repo(
    window: WebviewWindow,
    name: String,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(create_repo(&app, name).await))
}

#[tauri::command]
pub(crate) async fn github_repo_overview(
    window: WebviewWindow,
    repository: String,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(match repo_overview(&app, repository).await {
        Ok(overview) => json!({ "ok": true, "overview": overview }),
        Err(error) => json!({ "ok": false, "error": error }),
    })
}

#[tauri::command]
pub(crate) async fn github_search_repos(
    window: WebviewWindow,
    query: String,
    sort: Option<String>,
    page: Option<u32>,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(match search_repos(&app, query, sort, page).await {
        Ok(result) => json!({ "ok": true, "result": result }),
        Err(error) => json!({ "ok": false, "error": error }),
    })
}

#[tauri::command]
pub(crate) async fn github_inspect_remote_repo(
    window: WebviewWindow,
    repository: String,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(match inspect_remote_repo(&app, repository).await {
        Ok(repo) => json!({ "ok": true, "repo": repo }),
        Err(error) => json!({ "ok": false, "error": error }),
    })
}

#[tauri::command]
pub(crate) async fn github_remote_file(
    window: WebviewWindow,
    repository: String,
    path: String,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(match remote_file(&app, repository, path).await {
        Ok(file) => json!({ "ok": true, "file": file }),
        Err(error) => json!({ "ok": false, "error": error }),
    })
}

#[tauri::command]
pub(crate) fn github_cancel(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    let result = cancel(&app.state::<GithubHost>());
    changed(&app);
    Ok(reply(result))
}

#[tauri::command]
pub(crate) fn github_disconnect(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    let result = disconnect(&app.state::<GithubHost>());
    changed(&app);
    Ok(reply(result))
}

#[tauri::command]
pub(crate) async fn github_repositories(
    window: WebviewWindow,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(list(&app).await))
}

#[tauri::command]
pub(crate) fn github_set_sync(
    window: WebviewWindow,
    request: SyncRequest,
) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    let result = set_sync(&app.state::<GithubHost>(), request);
    changed(&app);
    Ok(reply(result))
}

#[tauri::command]
pub(crate) async fn github_sync_now(window: WebviewWindow) -> std::result::Result<Value, String> {
    let app = guard(&window)?;
    Ok(reply(sync(&app).await))
}

#[tauri::command]
pub(crate) async fn github_copy_code(window: WebviewWindow) -> std::result::Result<bool, String> {
    let app = guard(&window)?;
    let code = app
        .state::<GithubHost>()
        .state()
        .map_err(str::to_owned)?
        .device
        .as_ref()
        .map(|device| device.user_code.clone());
    let Some(code) = code else { return Ok(false) };
    desktop_io::clipboard(app, code).await.map(|_| true)
}

#[tauri::command]
pub(crate) fn github_open(window: WebviewWindow, url: String) -> std::result::Result<bool, String> {
    let app = guard(&window)?;
    if app_bus::is_probe(&app)
        || !github_api::openable(&url, app.state::<GithubHost>().0.install_url.as_deref())
    {
        return Ok(false);
    }
    tauri_plugin_opener::open_url(url, None::<&str>)
        .map(|_| true)
        .map_err(|_| FAILED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn connection_settings_and_dpapi_credential_survive_restart_without_leaking(
    ) -> std::result::Result<(), Box<dyn std::error::Error>> {
        let root = tempfile::tempdir()?;
        let host = GithubHost::open(root.path(), true);
        let grant = Token {
            token: "synthetic-github-grant".to_owned(),
            refresh_token: Some("synthetic-github-refresh".to_owned()),
            expires_at: Some(now_ms() + 60_000),
        };
        let account = Account {
            user: User {
                login: "fixture-user".to_owned(),
                name: None,
                avatar: None,
                bio: None,
                html_url: None,
            },
            connected_at: iso_from_ms(now_ms()),
            expired: false,
            cipher: seal("fixture-user", &grant)?,
            auth_mode: Some("device".to_owned()),
        };
        assert!(unseal("other-user", &account.cipher).is_err());
        host.state()?.saved.account = Some(account);
        assert_eq!(
            set_sync(
                &host,
                SyncRequest {
                    enabled: true,
                    repository: Some("other-user/test".into())
                }
            ),
            Err(REPOSITORY_INVALID)
        );
        set_sync(
            &host,
            SyncRequest {
                enabled: true,
                repository: Some("fixture-user/synthetic".into()),
            },
        )?;
        let bytes = fs::read(root.path().join("github.json"))?;
        assert!(!String::from_utf8_lossy(&bytes).contains(&grant.token));
        let reopened = GithubHost::open(root.path(), true);
        assert_eq!(reopened.auth()?.1.token, grant.token);
        let view = reopened.view()?;
        assert_eq!(view["connection"]["status"], "connected");
        assert_eq!(view["sync"]["repository"], "fixture-user/synthetic");
        assert!(!view.to_string().contains(&grant.token));
        assert!(view["connection"].get("cipher").is_none());
        assert_eq!(disconnect(&reopened)?["connection"]["status"], "none");
        assert!(matches!(
            GithubHost::open(root.path(), true).auth(),
            Err(NOT_CONNECTED)
        ));
        Ok(())
    }
}
