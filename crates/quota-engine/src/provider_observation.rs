use crate::{
    provider_adapters::{from_provider, AdapterError, AdapterOptions},
    provider_context as context,
    provider_http::{ProviderHttp, ProviderHttpError, ReadOptions},
};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::watch;
use usage_engine::{
    js_json::stringify,
    normalize::truthy,
    time::{iso_from_ms, now_ms},
};

const MAX_PACKAGE_PAGES: u8 = 10;
const MAX_PAGE_PACKAGES: usize = 100;
const MAX_PACKAGE_BYTES: usize = 2 * 1024 * 1024;
const VERIFIED_SCOPE_TTL: Duration = Duration::from_secs(30 * 60);
const VERIFIED_SCOPE_MAX_ENTRIES: usize = 64;

fn verified_scope_cache() -> &'static Mutex<HashMap<[u8; 32], (String, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<[u8; 32], (String, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn scope_cache_key(adapter: &str, credential: &str, requested: Option<&Value>) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(adapter.as_bytes());
    hasher.update(b"\0");
    hasher.update(credential.as_bytes());
    hasher.update(b"\0");
    if let Some(req) = requested {
        hasher.update(stringify(req).as_bytes());
    }
    hasher.finalize().into()
}

fn cached_verified_scope(key: &[u8; 32]) -> Option<String> {
    let guard = verified_scope_cache().lock().ok()?;
    guard
        .get(key)
        .filter(|(_, at)| at.elapsed() < VERIFIED_SCOPE_TTL)
        .map(|(scope, _)| scope.clone())
}

fn store_verified_scope(key: [u8; 32], scope: String) {
    if let Ok(mut guard) = verified_scope_cache().lock() {
        if guard.len() >= VERIFIED_SCOPE_MAX_ENTRIES {
            let now = Instant::now();
            guard.retain(|_, (_, at)| now.saturating_duration_since(*at) < VERIFIED_SCOPE_TTL);
            if guard.len() >= VERIFIED_SCOPE_MAX_ENTRIES {
                guard.clear();
            }
        }
        guard.insert(key, (scope, Instant::now()));
    }
}

fn evict_verified_scope(key: &[u8; 32]) {
    if let Ok(mut guard) = verified_scope_cache().lock() {
        guard.remove(key);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationError {
    Http(ProviderHttpError),
    Adapter(AdapterError),
    OrganizationRequired,
    ClientUnsupported,
    ClientAccountChanged,
}

impl fmt::Display for ObservationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(error) => error.fmt(formatter),
            Self::Adapter(error) => error.fmt(formatter),
            Self::OrganizationRequired => formatter.write_str("PROVIDER_ORGANIZATION_REQUIRED"),
            Self::ClientUnsupported => formatter.write_str("PROVIDER_CLIENT_UNSUPPORTED"),
            Self::ClientAccountChanged => formatter.write_str("PROVIDER_CLIENT_ACCOUNT_CHANGED"),
        }
    }
}

impl std::error::Error for ObservationError {}
impl From<ProviderHttpError> for ObservationError {
    fn from(error: ProviderHttpError) -> Self {
        Self::Http(error)
    }
}
impl From<AdapterError> for ObservationError {
    fn from(error: AdapterError) -> Self {
        Self::Adapter(error)
    }
}

/// Internal outcome. Only the resources belong in IPC or the quota cache.
pub struct Observation {
    pub resources: Value,
    pub identity_context: Option<Value>,
}

trait Transport {
    async fn read(
        &self,
        adapter: &str,
        credential: &str,
        options: ReadOptions<'_>,
        cancellation: &mut watch::Receiver<bool>,
    ) -> Result<Value, ProviderHttpError>;
}

impl Transport for ProviderHttp {
    async fn read(
        &self,
        adapter: &str,
        credential: &str,
        options: ReadOptions<'_>,
        cancellation: &mut watch::Receiver<bool>,
    ) -> Result<Value, ProviderHttpError> {
        self.read(adapter, credential, options, cancellation).await
    }
}

pub async fn observe_provider(
    http: &ProviderHttp,
    adapter: &str,
    credential: &str,
    project: Option<&Value>,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<Observation, ObservationError> {
    observe_with_cache(http, adapter, credential, project, cancellation, now_ms, true).await
}

#[cfg(test)]
async fn observe(
    transport: &impl Transport,
    adapter: &str,
    credential: &str,
    project: Option<&Value>,
    cancellation: &mut watch::Receiver<bool>,
    clock: impl Fn() -> i64,
) -> Result<Observation, ObservationError> {
    observe_with_cache(transport, adapter, credential, project, cancellation, clock, false).await
}

async fn observe_with_cache(
    transport: &impl Transport,
    adapter: &str,
    credential: &str,
    project: Option<&Value>,
    cancellation: &mut watch::Receiver<bool>,
    clock: impl Fn() -> i64,
    use_scope_cache: bool,
) -> Result<Observation, ObservationError> {
    let mut identity_context = None;
    let mut complete_packages = false;
    let raw = match adapter {
        "claude-web" | "opencode-web" => {
            let option = if adapter == "claude-web" {
                "organization"
            } else {
                "workspace"
            };
            let requested = project.and_then(|project| project.get(option));
            let cache_key = use_scope_cache.then(|| scope_cache_key(adapter, credential, requested));
            let mut fast_raw = None;
            if let Some(key) = cache_key {
                if let Some(cached_id) = cached_verified_scope(&key) {
                    let scope = if adapter == "claude-web" {
                        json!({"organization": cached_id})
                    } else {
                        json!({"workspace": cached_id})
                    };
                    let options = if adapter == "claude-web" {
                        ReadOptions {
                            organization: Some(cached_id.as_str()),
                            ..Default::default()
                        }
                    } else {
                        ReadOptions {
                            part: Some("usage"),
                            project: Some(&scope),
                            ..Default::default()
                        }
                    };
                    match transport
                        .read(adapter, credential, options, cancellation)
                        .await
                    {
                        Ok(raw) => {
                            identity_context = Some(scope);
                            fast_raw = Some(raw);
                        }
                        Err(
                            err @ (ProviderHttpError::Canceled
                            | ProviderHttpError::RateLimited
                            | ProviderHttpError::RedirectRejected
                            | ProviderHttpError::Timeout
                            | ProviderHttpError::OutputLimit),
                        ) => {
                            return Err(if canceled(cancellation) {
                                ProviderHttpError::Canceled.into()
                            } else {
                                err.into()
                            });
                        }
                        Err(_) => {
                            evict_verified_scope(&key);
                        }
                    }
                }
            }
            if let Some(raw) = fast_raw {
                raw
            } else {
                let choices = transport
                    .read(
                        adapter,
                        credential,
                        ReadOptions {
                            project,
                            ..Default::default()
                        },
                        cancellation,
                    )
                    .await?;
                let selected = select_scope(adapter, &choices, requested)?;
                let scope = if adapter == "claude-web" {
                    json!({"organization": selected})
                } else {
                    json!({"workspace": selected})
                };
                let options = if adapter == "claude-web" {
                    ReadOptions {
                        organization: Some(selected),
                        ..Default::default()
                    }
                } else {
                    ReadOptions {
                        part: Some("usage"),
                        project: Some(&scope),
                        ..Default::default()
                    }
                };
                let raw = transport
                    .read(adapter, credential, options, cancellation)
                    .await?;
                if let Some(key) = cache_key {
                    store_verified_scope(key, selected.to_owned());
                }
                identity_context = Some(scope);
                raw
            }
        }
        "gemini-code-assist" => {
            let needs_discovery = project.is_some_and(|project| project["discover"] == true);
            let bootstrap = if needs_discovery {
                transport
                    .read(
                        adapter,
                        credential,
                        ReadOptions {
                            part: Some("bootstrap"),
                            ..Default::default()
                        },
                        cancellation,
                    )
                    .await?
            } else {
                Value::Null
            };
            if bootstrap["isClientUnsupported"] == true {
                return Err(ObservationError::ClientUnsupported);
            }
            let selected = &bootstrap["cloudaicompanionProject"];
            let resolved = if selected.is_string() {
                Some(selected)
            } else {
                selected.get("id").filter(|id| id.is_string())
            };
            let project = resolved.or(project);
            let raw = transport
                .read(
                    adapter,
                    credential,
                    ReadOptions {
                        project,
                        ..Default::default()
                    },
                    cancellation,
                )
                .await?;
            identity_context = project.filter(|project| project.is_string()).cloned();
            raw
        }
        "mimo-web" => {
            let mut c_bal = cancellation.clone();
            let mut c_plan = cancellation.clone();
            let mut c_usage = cancellation.clone();
            let (bal_res, plan_res, usage_res) = tokio::join!(
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        project,
                        ..Default::default()
                    },
                    &mut c_bal,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("plan"),
                        ..Default::default()
                    },
                    &mut c_plan,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("usage"),
                        ..Default::default()
                    },
                    &mut c_usage,
                ),
            );
            let balance = bal_res?;
            let mut raw = json!({"balance": balance, "plan": null, "usage": null});
            for (part, outcome) in [("plan", plan_res), ("usage", usage_res)] {
                match outcome {
                    Ok(value) => raw[part] = value,
                    Err(error)
                        if canceled(cancellation)
                            || matches!(
                                error,
                                ProviderHttpError::Canceled
                                    | ProviderHttpError::AuthRequired
                                    | ProviderHttpError::AccessDenied
                                    | ProviderHttpError::RateLimited
                                    | ProviderHttpError::RedirectRejected
                            ) =>
                    {
                        return Err(error.into());
                    }
                    Err(_) => {}
                }
            }
            raw
        }
        "cursor-web" => {
            let mut c_sum = cancellation.clone();
            let mut c_plan = cancellation.clone();
            let mut c_period = cancellation.clone();
            let mut c_prepaid = cancellation.clone();
            let mut c_xai = cancellation.clone();
            let (sum_res, plan_res, period_res, prepaid_res, xai_res) = tokio::join!(
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        project,
                        ..Default::default()
                    },
                    &mut c_sum,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("planInfo"),
                        ..Default::default()
                    },
                    &mut c_plan,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("periodUsage"),
                        ..Default::default()
                    },
                    &mut c_period,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("prepaid"),
                        ..Default::default()
                    },
                    &mut c_prepaid,
                ),
                transport.read(
                    adapter,
                    credential,
                    ReadOptions {
                        part: Some("xaiToken"),
                        ..Default::default()
                    },
                    &mut c_xai,
                ),
            );
            // Do not let a WAF 403 or transient error on `cursor.com/api/usage-summary` discard
            // valid `api2.cursor.sh` Connect-RPC quota responses (`planInfo`/`periodUsage`/`prepaid`).
            let (mut summary, sum_err) = match sum_res {
                Ok(val) => (val, None),
                Err(ProviderHttpError::Canceled) => return Err(ProviderHttpError::Canceled.into()),
                Err(err) => (json!({}), Some(err)),
            };
            let mut rpc_hits = 0usize;
            if let Some(map) = summary.as_object_mut() {
                let mut xai_cred: Option<(String, String)> = None;
                for (part, key, outcome) in [
                    ("planInfo", "_planInfo", plan_res),
                    ("periodUsage", "_periodUsage", period_res),
                    ("prepaid", "_prepaid", prepaid_res),
                    ("xaiToken", "_xaiToken", xai_res),
                ] {
                    match outcome {
                        Ok(value) => {
                            if part == "xaiToken" {
                                if let (Some(tok), Some(edge)) = (
                                    value["credential"]["token"].as_str(),
                                    value["credential"]["edgeBaseUrl"].as_str(),
                                ) {
                                    xai_cred = Some((tok.to_owned(), edge.to_owned()));
                                }
                            } else if value.is_object() {
                                map.insert(key.to_owned(), value);
                                // Only quota-bearing fallback RPCs establish valid fallback coverage;
                                // metadata-only `_planInfo` must not mask a usage-summary error with empty pools.
                                if part != "planInfo" {
                                    rpc_hits += 1;
                                }
                            }
                        }
                        Err(ProviderHttpError::Canceled) => {
                            return Err(ProviderHttpError::Canceled.into());
                        }
                        Err(_) => {
                            if canceled(cancellation) {
                                return Err(ProviderHttpError::Canceled.into());
                            }
                        }
                    }
                }
                if let Some((tok, edge)) = xai_cred {
                    let grok_project = json!({"xaiToken": tok, "edgeBaseUrl": edge});
                    match transport
                        .read(
                            adapter,
                            credential,
                            ReadOptions {
                                part: Some("grokCredits"),
                                project: Some(&grok_project),
                                ..Default::default()
                            },
                            cancellation,
                        )
                        .await
                    {
                        Ok(value) if value.is_object() => {
                            map.insert("_grokCredits".to_owned(), value);
                            rpc_hits += 1;
                        }
                        Err(ProviderHttpError::Canceled) => {
                            return Err(ProviderHttpError::Canceled.into());
                        }
                        _ => {
                            if canceled(cancellation) {
                                return Err(ProviderHttpError::Canceled.into());
                            }
                        }
                    }
                }
            }
            if let Some(err) = sum_err {
                if rpc_hits == 0 {
                    return Err(err.into());
                }
            }
            summary
        }
        "workbuddy-desktop" => {
            let (raw, complete) =
                read_packages(transport, credential, project, cancellation, clock()).await?;
            complete_packages = complete;
            raw
        }
        _ => {
            transport
                .read(
                    adapter,
                    credential,
                    ReadOptions {
                        project,
                        ..Default::default()
                    },
                    cancellation,
                )
                .await?
        }
    };
    let resources = from_provider(
        adapter,
        &raw,
        &json!(iso_from_ms(clock())),
        AdapterOptions { complete_packages },
    )?;
    Ok(Observation {
        resources,
        identity_context,
    })
}

fn select_scope<'a>(
    adapter: &str,
    choices: &'a Value,
    requested: Option<&Value>,
) -> Result<&'a str, ObservationError> {
    let rows = choices
        .as_array()
        .filter(|rows| rows.len() <= 100)
        .ok_or(AdapterError::InvalidResponse)?;
    let mut valid = rows.iter().filter_map(|row| {
        if adapter == "claude-web" {
            context::organization(&row["uuid"])
        } else {
            context::workspace(&row["id"])
        }
    });
    let selected = match requested.filter(|value| truthy(value)) {
        Some(requested) => valid.find(|candidate| requested.as_str() == Some(*candidate)),
        None => valid.next().filter(|_| valid.next().is_none()),
    };
    selected.ok_or(ObservationError::OrganizationRequired)
}

fn canceled(cancellation: &watch::Receiver<bool>) -> bool {
    *cancellation.borrow() || cancellation.has_changed().is_err()
}

async fn read_packages(
    transport: &impl Transport,
    credential: &str,
    project: Option<&Value>,
    cancellation: &mut watch::Receiver<bool>,
    at: i64,
) -> Result<(Value, bool), ObservationError> {
    let mut first = None;
    let mut accounts = Vec::new();
    let mut seen = HashSet::new();
    let mut bytes = 0;
    let mut total = None;
    let mut complete = false;
    for page in 1..=MAX_PACKAGE_PAGES {
        if canceled(cancellation) {
            return Err(ProviderHttpError::Canceled.into());
        }
        let raw = transport
            .read(
                "workbuddy-desktop",
                credential,
                ReadOptions {
                    project,
                    page_number: Some(page),
                    workbuddy_at: Some(at),
                    ..Default::default()
                },
                cancellation,
            )
            .await?;
        if canceled(cancellation) {
            return Err(ProviderHttpError::Canceled.into());
        }
        let response = &raw["data"]["Response"];
        let err_code = response["Error"]["Code"]
            .as_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let raw_msg = raw["msg"]
            .as_str()
            .or_else(|| raw["message"].as_str())
            .or_else(|| response["Error"]["Message"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let auth_error = matches!(
            raw["code"].as_f64(),
            Some(401.0 | 10001.0 | 10002.0 | 40100.0 | 40101.0)
        ) || err_code.contains("auth")
            || err_code.contains("token")
            || err_code.contains("unauthoriz")
            || err_code.contains("login")
            || err_code.contains("session")
            || err_code.contains("expired")
            || raw_msg.contains("token")
            || raw_msg.contains("unauthoriz")
            || raw_msg.contains("login");
        match raw["code"].as_f64() {
            Some(0.0) if !truthy(&response["Error"]) => {}
            _ if auth_error => return Err(AdapterError::AuthRequired.into()),
            Some(403.0) => return Err(AdapterError::AccessDenied.into()),
            _ => return Err(AdapterError::InvalidResponse.into()),
        }
        bytes += stringify(&raw).len();
        if bytes > MAX_PACKAGE_BYTES {
            return Err(ProviderHttpError::OutputLimit.into());
        }
        let data = &response["Data"];
        let items = data["Accounts"]
            .as_array()
            .filter(|items| items.len() <= MAX_PAGE_PACKAGES)
            .ok_or(AdapterError::InvalidResponse)?;
        let hashes = items
            .iter()
            .map(package_key)
            .collect::<Result<Vec<_>, _>>()?;
        if page > 1 && hashes.iter().any(|hash| seen.contains(hash)) {
            break;
        }
        seen.extend(hashes);
        let remaining = accounts.len() + items.len();
        if let Some(count) = data.get("TotalCount") {
            let count = count
                .as_f64()
                .filter(|count| {
                    *count >= 0.0 && count.fract() == 0.0 && *count <= 9_007_199_254_740_991.0
                })
                .ok_or(AdapterError::InvalidResponse)? as u64;
            if total.is_some_and(|total| total != count) {
                return Err(AdapterError::InvalidResponse.into());
            }
            total = Some(count);
        }
        if total.is_some_and(|total| {
            remaining as u64 > total || (items.is_empty() && remaining as u64 != total)
        }) {
            return Err(AdapterError::InvalidResponse.into());
        }
        // Stop immediately when the server reports TotalCount reached (or an empty page),
        // eliminating the redundant trailing empty page HTTP round-trip on every WorkBuddy refresh.
        complete = items.is_empty() || total.is_some_and(|t| remaining as u64 >= t);
        let mut raw = raw;
        let items = raw["data"]["Response"]["Data"]["Accounts"].take();
        if let Value::Array(items) = items {
            accounts.extend(items);
        }
        if first.is_none() {
            first = Some(raw);
        }
        if complete {
            break;
        }
    }
    let mut raw = first.ok_or(AdapterError::InvalidResponse)?;
    raw["data"]["Response"]["Data"]["Accounts"] = Value::Array(accounts);
    Ok((raw, complete))
}

fn sort_entries(object: &Map<String, Value>) -> Vec<(&str, &Value)> {
    let mut entries: Vec<_> = object
        .iter()
        .map(|(key, value)| (key.as_str(), value))
        .collect();
    entries.sort_unstable_by(|(left, _), (right, _)| left.encode_utf16().cmp(right.encode_utf16()));
    entries
}

fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(object) => Value::Object(
            sort_entries(object)
                .into_iter()
                .map(|(key, value)| (key.to_owned(), canonical(value)))
                .collect(),
        ),
        Value::Array(array) => Value::Array(array.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

fn package_key(value: &Value) -> Result<[u8; 32], AdapterError> {
    let object = value.as_object().ok_or(AdapterError::InvalidResponse)?;
    let stable = Value::Object(
        sort_entries(object)
            .into_iter()
            .filter(|(key, _)| {
                let key = key.to_ascii_lowercase();
                !["remain", "used", "frozen", "balance"]
                    .iter()
                    .any(|part| key.contains(part))
            })
            .map(|(key, value)| (key.to_owned(), canonical(value)))
            .collect(),
    );
    Ok(Sha256::digest(stringify(&stable)).into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};

    const AT: i64 = 1_792_380_000_000;
    const ID: &str = "11111111-2222-4333-8444-555555555555";

    type MockCall = (
        Option<String>,
        Option<Value>,
        Option<String>,
        Option<u8>,
        Option<i64>,
    );
    struct Fake {
        calls: RefCell<Vec<MockCall>>,
        replies: RefCell<VecDeque<Result<Value, ProviderHttpError>>>,
    }

    impl Fake {
        fn new(replies: impl IntoIterator<Item = Result<Value, ProviderHttpError>>) -> Self {
            Self {
                calls: RefCell::new(vec![]),
                replies: RefCell::new(replies.into_iter().collect()),
            }
        }
    }

    impl Transport for Fake {
        async fn read(
            &self,
            _adapter: &str,
            _credential: &str,
            options: ReadOptions<'_>,
            _cancellation: &mut watch::Receiver<bool>,
        ) -> Result<Value, ProviderHttpError> {
            self.calls.borrow_mut().push((
                options.part.map(str::to_owned),
                options.project.cloned(),
                options.organization.map(str::to_owned),
                options.page_number,
                options.workbuddy_at,
            ));
            self.replies
                .borrow_mut()
                .pop_front()
                .expect("fixture provides one response per read")
        }
    }

    #[tokio::test]
    async fn organization_and_project_are_selected_before_the_quota_request(
    ) -> Result<(), ObservationError> {
        let (_owner, mut cancel) = watch::channel(false);
        let choices = json!([{"uuid":ID},{"uuid":"aaaaaaaa-2222-4333-8444-555555555555"}]);
        let ambiguous = Fake::new([Ok(choices.clone())]);
        assert!(matches!(
            observe(
                &ambiguous,
                "claude-web",
                "synthetic",
                None,
                &mut cancel,
                || AT
            )
            .await,
            Err(ObservationError::OrganizationRequired)
        ));
        assert_eq!(ambiguous.calls.borrow().len(), 1);
        let web = Fake::new([Ok(choices), Ok(json!({"five_hour":{"utilization":25}}))]);
        let result = observe(
            &web,
            "claude-web",
            "synthetic",
            Some(&json!({"organization":ID})),
            &mut cancel,
            || AT,
        )
        .await?;
        assert_eq!(web.calls.borrow()[1].2.as_deref(), Some(ID));
        assert_eq!(result.identity_context, Some(json!({"organization":ID})));
        assert!(!stringify(&result.resources).contains(ID));

        let go = Fake::new([
            Ok(json!([{"id":"wrk_sample"}])),
            Ok(json!({
                "access":{"meters":{"week":{"usedMicroCents":"100","limitMicroCents":"500"}}}
            })),
        ]);
        let result = observe(&go, "opencode-web", "synthetic", None, &mut cancel, || AT).await?;
        assert_eq!(go.calls.borrow()[1].0.as_deref(), Some("usage"));
        assert_eq!(
            result.identity_context,
            Some(json!({"workspace":"wrk_sample"}))
        );

        let assisted = Fake::new([
            Ok(json!({"cloudaicompanionProject":{"id":"synthetic-project"}})),
            Ok(
                json!({"buckets":[{"modelId":"synthetic","tokenType":"REQUESTS","remainingFraction":0.5}]}),
            ),
        ]);
        let result = observe(
            &assisted,
            "gemini-code-assist",
            "synthetic",
            Some(&json!({"discover":true})),
            &mut cancel,
            || AT,
        )
        .await?;
        assert_eq!(assisted.calls.borrow()[0].0.as_deref(), Some("bootstrap"));
        assert_eq!(
            assisted.calls.borrow()[1].1,
            Some(json!("synthetic-project"))
        );
        assert_eq!(result.identity_context, Some(json!("synthetic-project")));
        Ok(())
    }

    #[tokio::test]
    async fn pages_require_a_nonconflicting_empty_page_and_optional_mimo_parts_keep_auth_errors(
    ) -> Result<(), ObservationError> {
        let (_owner, mut cancel) = watch::channel(false);
        let page = |items: Vec<Value>, count: i64| json!({"code":0,"data":{"Response":{"Data":{"Accounts":items,"TotalCount":count}}}});
        let account =
            |name, left| json!({"CapacityType":1,"PackageName":name,"CapacityRemain":left});
        let complete = Fake::new([
            Ok(page(vec![account("one", "42")], 2)),
            Ok(page(vec![account("two", "27")], 2)),
            Ok(page(vec![], 2)),
        ]);
        let result = observe(
            &complete,
            "workbuddy-desktop",
            "synthetic",
            None,
            &mut cancel,
            || AT,
        )
        .await?;
        assert_eq!(result.resources["incomplete"], false);
        assert_eq!(
            result.resources["pools"]
                .as_array()
                .expect("resource pools")
                .len(),
            2
        );
        assert_eq!(complete.calls.borrow().len(), 2);
        assert_eq!(complete.calls.borrow()[1].3, Some(2));
        assert!(complete
            .calls
            .borrow()
            .iter()
            .all(|call| call.4 == Some(AT)));

        let overlap = Fake::new([
            Ok(page(vec![account("one", "42")], 2)),
            Ok(page(vec![account("one", "25")], 2)),
        ]);
        let result = observe(
            &overlap,
            "workbuddy-desktop",
            "synthetic",
            None,
            &mut cancel,
            || AT,
        )
        .await?;
        assert_eq!(result.resources["incomplete"], true);
        assert_eq!(
            result.resources["pools"][0]["balances"][0]["remaining"],
            "42"
        );
        let conflict = Fake::new([Ok(page(vec![account("one", "42")], 2)), Ok(page(vec![], 2))]);
        assert!(matches!(
            observe(
                &conflict,
                "workbuddy-desktop",
                "synthetic",
                None,
                &mut cancel,
                || AT
            )
            .await,
            Err(ObservationError::Adapter(AdapterError::InvalidResponse))
        ));

        let mimo = || json!({"code":0,"data":{"currency":"CNY","balance":"1.25"}});
        let unavailable = Fake::new([
            Ok(mimo()),
            Err(ProviderHttpError::Timeout),
            Err(ProviderHttpError::RequestFailed),
        ]);
        let result = observe(
            &unavailable,
            "mimo-web",
            "synthetic",
            None,
            &mut cancel,
            || AT,
        )
        .await?;
        assert_eq!(result.resources["incomplete"], true);
        assert_eq!(
            result.resources["pools"][0]["balances"][0]["remaining"],
            "1.25"
        );
        let unauthorized = Fake::new([
            Ok(mimo()),
            Err(ProviderHttpError::AuthRequired),
            Ok(json!({})),
        ]);
        assert!(matches!(
            observe(
                &unauthorized,
                "mimo-web",
                "synthetic",
                None,
                &mut cancel,
                || AT
            )
            .await,
            Err(ObservationError::Http(ProviderHttpError::AuthRequired))
        ));
        Ok(())
    }

    #[tokio::test]
    async fn verified_scope_cache_uses_single_request_and_falls_back_on_rejection(
    ) -> Result<(), ObservationError> {
        let (_owner, mut cancel) = watch::channel(false);
        let cred = "sessionKey=scope-cache-test-unique-key";
        let choices = json!([{"uuid": ID}]);
        let usage = json!({"five_hour":{"utilization":30}});

        // First call populates verified scope cache (2 requests: discovery + usage).
        let first = Fake::new([Ok(choices.clone()), Ok(usage.clone())]);
        let r1 = observe_with_cache(&first, "claude-web", cred, None, &mut cancel, || AT, true)
            .await?;
        assert_eq!(first.calls.borrow().len(), 2);
        assert_eq!(r1.identity_context, Some(json!({"organization": ID})));

        // Second call uses cached scope directly (1 request: usage only).
        let second = Fake::new([Ok(usage.clone())]);
        let r2 = observe_with_cache(&second, "claude-web", cred, None, &mut cancel, || AT, true)
            .await?;
        assert_eq!(second.calls.borrow().len(), 1);
        assert_eq!(second.calls.borrow()[0].2.as_deref(), Some(ID));
        assert_eq!(r2.identity_context, Some(json!({"organization": ID})));

        // If direct call returns AccessDenied, evict cache and fall back to full 2-step discovery.
        let new_id = "aaaaaaaa-2222-4333-8444-555555555555";
        let fallback = Fake::new([
            Err(ProviderHttpError::AccessDenied),
            Ok(json!([{"uuid": new_id}])),
            Ok(usage),
        ]);
        let r3 = observe_with_cache(&fallback, "claude-web", cred, None, &mut cancel, || AT, true)
            .await?;
        assert_eq!(fallback.calls.borrow().len(), 3);
        assert_eq!(r3.identity_context, Some(json!({"organization": new_id})));
        Ok(())
    }

    #[tokio::test]
    async fn cursor_web_parallel_observation_merges_rpc_parts_and_grok_credits(
    ) -> Result<(), ObservationError> {
        let (_owner, mut cancel) = watch::channel(false);
        let fake = Fake::new([
            Ok(json!({
                "membershipType": "pro",
                "billingCycleEnd": "2026-12-31T00:00:00.000Z",
                "individualUsage": {
                    "plan": { "enabled": true, "used": 100, "limit": 2000, "remaining": 1900, "totalPercentUsed": 5.0 },
                    "onDemand": { "enabled": false, "used": 0, "limit": 0, "remaining": 0 }
                }
            })),
            Ok(json!({ "planInfo": { "planName": "Pro" } })),
            Ok(json!({ "billingCycleEnd": "1798675200000" })),
            Ok(json!({ "remainingBalanceCents": "500" })),
            Ok(json!({ "credential": { "token": "synthetic_xai_tok", "edgeBaseUrl": "https://commerce.grok.com" } })),
            Ok(json!({ "config": { "creditUsagePercent": 25.0 } })),
        ]);
        let res = observe(&fake, "cursor-web", "WorkosCursorSessionToken=u%3A%3Aa.b.c", None, &mut cancel, || AT).await?;
        assert_eq!(fake.calls.borrow().len(), 6);
        assert_eq!(fake.calls.borrow()[5].0.as_deref(), Some("grokCredits"));
        assert_eq!(res.resources["provider"], "cursor");
        Ok(())
    }

    #[tokio::test]
    async fn cursor_web_falls_back_to_connect_rpc_when_usage_summary_returns_403(
    ) -> Result<(), ObservationError> {
        let (_owner, mut cancel) = watch::channel(false);
        let fake = Fake::new([
            Err(ProviderHttpError::AccessDenied),
            Ok(json!({ "planInfo": { "planName": "Pro" } })),
            Ok(json!({
                "billingCycleEnd": "1798675200000",
                "planUsage": { "totalSpend": 500, "limit": 2000, "remaining": 1500, "totalPercentUsed": 25.0 }
            })),
            Ok(json!({ "remainingBalanceCents": "500" })),
            Err(ProviderHttpError::RequestFailed),
        ]);
        let res = observe(&fake, "cursor-web", "WorkosCursorSessionToken=u%3A%3Aa.b.c", None, &mut cancel, || AT).await?;
        assert_eq!(res.resources["provider"], "cursor");
        assert!(!res.resources["pools"].as_array().expect("pools").is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn cursor_web_403_with_plan_info_only_does_not_publish_empty_pools() {
        let (_owner, mut cancel) = watch::channel(false);
        let fake = Fake::new([
            Err(ProviderHttpError::AccessDenied),
            Ok(json!({ "planInfo": { "planName": "Pro" } })),
            Err(ProviderHttpError::AccessDenied),
            Err(ProviderHttpError::AccessDenied),
            Err(ProviderHttpError::AccessDenied),
        ]);
        let err = match observe(&fake, "cursor-web", "WorkosCursorSessionToken=u%3A%3Aa.b.c", None, &mut cancel, || AT).await {
            Err(err) => err,
            Ok(_) => panic!("metadata-only planInfo must not mask 403 as empty pools"),
        };
        assert_eq!(err.to_string(), "PROVIDER_ACCESS_DENIED");
    }
}
