use crate::{
    provider_catalog::routes, provider_context as context,
    provider_credentials::normalize_credential, quota_json::decode_body,
};
use chrono::{Datelike, Local, TimeZone};
use reqwest::{
    header::{self, HeaderMap, HeaderName, HeaderValue},
    Client, Method, Request, Url,
};
use serde_json::{json, Value};
use std::{fmt, time::Duration};
use tokio::sync::watch;
use usage_engine::{js_json::stringify, time::now_ms};
use zeroize::Zeroizing;

const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const MAX_BODY: usize = 512 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderHttpError {
    CredentialRequired,
    ActionInvalid,
    Canceled,
    AuthRequired,
    AccessDenied,
    RateLimited,
    RedirectRejected,
    RequestFailed,
    Timeout,
    OutputLimit,
    ResponseInvalid,
    ClientAccountChanged,
}

impl fmt::Display for ProviderHttpError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::CredentialRequired => "PROVIDER_CREDENTIAL_REQUIRED",
            Self::ActionInvalid => "PROVIDER_ACTION_INVALID",
            Self::Canceled => "PROVIDER_CANCELED",
            Self::AuthRequired => "PROVIDER_AUTH_REQUIRED",
            Self::AccessDenied => "PROVIDER_ACCESS_DENIED",
            Self::RateLimited => "PROVIDER_RATE_LIMITED",
            Self::RedirectRejected => "PROVIDER_REDIRECT_REJECTED",
            Self::RequestFailed => "PROVIDER_REQUEST_FAILED",
            Self::Timeout => "PROVIDER_TIMEOUT",
            Self::OutputLimit => "PROVIDER_OUTPUT_LIMIT",
            Self::ResponseInvalid => "PROVIDER_RESPONSE_INVALID",
            Self::ClientAccountChanged => "PROVIDER_CLIENT_ACCOUNT_CHANGED",
        })
    }
}

impl std::error::Error for ProviderHttpError {}
use ProviderHttpError::*;

#[derive(Clone, Copy, Default)]
pub struct ReadOptions<'a> {
    pub project: Option<&'a Value>,
    pub part: Option<&'a str>,
    pub organization: Option<&'a str>,
    pub page_number: Option<u8>,
    pub workbuddy_at: Option<i64>,
}

#[derive(Clone)]
pub struct ProviderHttp {
    pub(crate) client: Client,
}

impl ProviderHttp {
    pub fn new() -> Result<Self, ProviderHttpError> {
        Ok(Self {
            client: crate::public_catalog::apply_system_proxy(Client::builder())
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .https_only(true)
                .connect_timeout(CONNECT_TIMEOUT)
                .tcp_keepalive(Duration::from_secs(30))
                .pool_idle_timeout(Duration::from_secs(120))
                .pool_max_idle_per_host(8)
                .timeout(HTTP_TIMEOUT)
                .build()
                .map_err(request_failure)?,
        })
    }

    /// A true cancellation value or a dropped cancellation owner stops the read.
    /// Automatically retries transient network/5xx/408/timeout errors up to 2 times with jittered backoff.
    /// Deterministic 4xx client errors fail fast without retrying.
    pub async fn read(
        &self,
        adapter: &str,
        credential: &str,
        options: ReadOptions<'_>,
        cancellation: &mut watch::Receiver<bool>,
    ) -> Result<Value, ProviderHttpError> {
        const RETRY_DELAYS_MS: [u64; 2] = [250, 750];
        let mut last_err = RequestFailed;
        for attempt in 0..=RETRY_DELAYS_MS.len() {
            let request = prepare(adapter, credential, options)?;
            if *cancellation.borrow() {
                return Err(Canceled);
            }
            let outcome = tokio::select! {
                biased;
                _ = cancellation.wait_for(|canceled| *canceled) => Err((Canceled, false)),
                result = execute(&self.client, adapter, request) => result,
            };
            match outcome {
                Ok(value) => return Ok(value),
                Err((err, true)) if attempt < RETRY_DELAYS_MS.len() => {
                    last_err = err;
                    let jitter = now_ms().unsigned_abs() % 150;
                    let delay = Duration::from_millis(RETRY_DELAYS_MS[attempt] + jitter);
                    tokio::select! {
                        biased;
                        _ = cancellation.wait_for(|canceled| *canceled) => return Err(Canceled),
                        _ = tokio::time::sleep(delay) => {}
                    }
                }
                Err((err, _)) => return Err(err),
            }
        }
        Err(last_err)
    }
}

fn extract_cursor_jwt(cookie: &str) -> Option<&str> {
    for part in cookie.split(';') {
        let trimmed = part.trim();
        if let Some(raw) = trimmed.strip_prefix("WorkosCursorSessionToken=") {
            let jwt = if let Some((_, tail)) = raw.split_once("%3A%3A") {
                tail
            } else if let Some((_, tail)) = raw.split_once("::") {
                tail
            } else {
                raw
            };
            let mut segs = jwt.split('.');
            let ok = segs.next().is_some_and(valid_b64url)
                && segs.next().is_some_and(valid_b64url)
                && segs.next().is_some_and(valid_b64url)
                && segs.next().is_none();
            if ok {
                return Some(jwt);
            }
        }
    }
    None
}

fn valid_b64url(seg: &str) -> bool {
    !seg.is_empty()
        && seg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn valid_xai_edge_origin(value: &str) -> Option<String> {
    let parsed = Url::parse(value).ok()?;
    if parsed.scheme() != "https"
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let allowed = [".x.ai", ".grok.com", ".cursor.sh", ".cursor.com"]
        .iter()
        .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len())
        || matches!(host.as_str(), "x.ai" | "grok.com" | "cursor.sh" | "cursor.com");
    allowed.then(|| format!("https://{host}"))
}

fn prepare(
    adapter: &str,
    credential: &str,
    options: ReadOptions<'_>,
) -> Result<Request, ProviderHttpError> {
    let route = routes()
        .ok()
        .and_then(|routes| routes.get(adapter))
        .ok_or(CredentialRequired)?;
    let endpoint = route["url"].as_str().ok_or(CredentialRequired)?;
    let token =
        Zeroizing::new(normalize_credential(adapter, credential).ok_or(CredentialRequired)?);
    let url = match options.part {
        Some(part) => route["extra"][part].as_str().ok_or(ActionInvalid)?,
        None => endpoint,
    };
    let organization_url = if let Some(organization) = options.organization {
        if adapter != "claude-web" || !context::valid_organization(organization) {
            return Err(ActionInvalid);
        }
        Some(format!(
            "https://claude.ai/api/organizations/{organization}/usage"
        ))
    } else {
        None
    };
    if options
        .page_number
        .is_some_and(|page| adapter != "workbuddy-desktop" || !(1..=10).contains(&page))
    {
        return Err(ActionInvalid);
    }
    let project = options.project.unwrap_or(&Value::Null);
    let cursor_events = adapter == "cursor-web" && options.part == Some("usageEvents");
    let cursor_grok_grpc = adapter == "cursor-web" && options.part == Some("grokCredits");
    let cursor_rpc = adapter == "cursor-web" && options.part.is_some() && !cursor_events;
    let cursor_rpc_url = if cursor_grok_grpc {
        let edge = project["edgeBaseUrl"]
            .as_str()
            .and_then(valid_xai_edge_origin)
            .ok_or(ActionInvalid)?;
        Some(format!(
            "{edge}/grok_api_v2.GrokBuildBilling/GetGrokCreditsConfig"
        ))
    } else {
        None
    };
    let mut headers = HeaderMap::new();
    if cursor_grok_grpc {
        let xai_token = project["xaiToken"]
            .as_str()
            .filter(|v| {
                (8..=16384).contains(&v.len())
                    && v.bytes().all(|b| (0x21..=0x7e).contains(&b))
            })
            .ok_or(ActionInvalid)?;
        let bearer = Zeroizing::new(format!("Bearer {xai_token}"));
        credential_header(&mut headers, header::AUTHORIZATION, bearer.as_str())?;
        insert(&mut headers, "x-grpc-web", "1")?;
        insert(&mut headers, "x-user-agent", "connect-es/2.2.0")?;
    } else if cursor_rpc {
        let jwt = extract_cursor_jwt(token.as_str()).ok_or(ActionInvalid)?;
        let bearer = Zeroizing::new(format!("Bearer {jwt}"));
        credential_header(&mut headers, header::AUTHORIZATION, bearer.as_str())?;
        insert(&mut headers, "connect-protocol-version", "1")?;
    } else if route["kind"] == "cookie" {
        credential_header(&mut headers, header::COOKIE, token.as_str())?;
    } else {
        let auth_value = if adapter == "zai-global" {
            Zeroizing::new(token.as_str().to_owned())
        } else {
            Zeroizing::new(format!("Bearer {token}", token = token.as_str()))
        };
        credential_header(&mut headers, header::AUTHORIZATION, auth_value.as_str())?;
    }
    headers.insert(
        header::ACCEPT,
        HeaderValue::from_static(if cursor_grok_grpc {
            "application/grpc-web+proto"
        } else {
            "application/json"
        }),
    );
    let dynamic_ua: String;
    let user_agent = match adapter {
        "workbuddy-web" => project["userAgent"]
            .as_str()
            .filter(|value| {
                (1..=512).contains(&value.len())
                    && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte))
            })
            .ok_or(ActionInvalid)?,
        "zcode-device" => {
            dynamic_ua = crate::protocol_defaults::zcode_user_agent();
            dynamic_ua.as_str()
        }
        "claude-oauth" => {
            dynamic_ua = crate::protocol_defaults::claude_oauth_user_agent();
            dynamic_ua.as_str()
        }
        "cursor-web" if !cursor_rpc => crate::protocol_defaults::defaults().cursor_web_user_agent.as_str(),
        _ => crate::protocol_defaults::defaults().quota_user_agent.as_str(),
    };
    headers.insert(
        header::USER_AGENT,
        HeaderValue::from_str(user_agent).map_err(|_| ActionInvalid)?,
    );
    let mut desktop_body = None;
    match adapter {
        "workbuddy-desktop" => {
            let (uid, domain, enterprise) =
                context::workbuddy_account(&project["desktop"]).ok_or(ActionInvalid)?;
            credential_header(&mut headers, HeaderName::from_static("x-user-id"), uid)?;
            if !domain.is_empty() {
                insert(&mut headers, "x-domain", domain)?;
            }
            if let Some(enterprise) = enterprise {
                credential_header(
                    &mut headers,
                    HeaderName::from_static("x-enterprise-id"),
                    enterprise,
                )?;
                credential_header(
                    &mut headers,
                    HeaderName::from_static("x-tenant-id"),
                    enterprise,
                )?;
            }
            let at = options.workbuddy_at.unwrap_or_else(now_ms);
            if !(0..=8_000_000_000_000_000).contains(&at) {
                return Err(ActionInvalid);
            }
            desktop_body = Some(json!({
                "PageNumber":options.page_number.unwrap_or(1), "PageSize":100, "ProductCode":"p_tcaca",
                "Status":[0,3], "PackageEndTimeRangeBegin":local_timestamp(at)?,
                "PackageEndTimeRangeEnd":local_timestamp(at + 365 * 101 * 86_400_000)?,
            }));
        }
        "workbuddy-web" => {
            insert(&mut headers, "origin", "https://www.workbuddy.cn")?;
            insert(
                &mut headers,
                "referer",
                "https://www.workbuddy.cn/profile/plans-usage",
            )?;
        }
        "opencode-zen" => insert(
            &mut headers,
            "x-org-id",
            context::console_organization(&project["console"]).ok_or(ActionInvalid)?,
        )?,
        "opencode-web" if options.part.is_some() => insert(
            &mut headers,
            "x-org-id",
            context::workspace(&project["workspace"]).ok_or(ActionInvalid)?,
        )?,
        "zcode-device" => {
            let (_, device) = context::zcode_account(&project["zcode"]).ok_or(ActionInvalid)?;
            credential_header(
                &mut headers,
                HeaderName::from_static("x-device-mid"),
                device,
            )?;
            let zcode_ver = crate::protocol_defaults::detect_zcode_version();
            insert(&mut headers, "x-zcode-app-version", &zcode_ver)?;
            insert(&mut headers, "http-referer", "https://zcode.z.ai")?;
            insert(&mut headers, "x-platform", "win32")?;
            insert(&mut headers, "x-os-category", "windows")?;
        }
        "claude-oauth" => insert(
            &mut headers,
            "anthropic-beta",
            &crate::protocol_defaults::defaults().claude_oauth_beta_header,
        )?,
        "deepseek-web" => insert(&mut headers, "x-client-platform", "web")?,
        "cursor-web" if !cursor_rpc => {
            insert(&mut headers, "origin", "https://cursor.com")?;
            insert(&mut headers, "referer", "https://cursor.com/dashboard")?;
            insert(&mut headers, "sec-fetch-site", "same-origin")?;
            insert(&mut headers, "sec-fetch-mode", "cors")?;
            insert(&mut headers, "sec-fetch-dest", "empty")?;
        }
        "gemini-web" => insert(&mut headers, "referer", "https://gemini.google.com/usage")?,
        "qoder-web" => insert(&mut headers, "referer", "https://qoder.com/account/usage")?,
        "qoder-cn-web" => insert(&mut headers, "referer", "https://qoder.com.cn/account/usage")?,
        "gemini-code-assist"
            if context::google_project(project).is_none()
                && project["discover"] != true
                && options.part != Some("bootstrap") =>
        {
            return Err(ActionInvalid)
        }
        _ => {}
    }
    let gemini_url = if adapter == "gemini-web" && options.part.is_none() {
        let sig = crate::protocol_defaults::gemini_web_query_signature();
        if sig != crate::protocol_defaults::defaults().gemini_web_query_signature {
            let mut parsed = Url::parse(url).map_err(|_| ActionInvalid)?;
            let pairs: Vec<(String, String)> = parsed
                .query_pairs()
                .map(|(k, v)| {
                    if k == "query_signature" {
                        (k.into_owned(), sig.clone())
                    } else {
                        (k.into_owned(), v.into_owned())
                    }
                })
                .collect();
            parsed.query_pairs_mut().clear().extend_pairs(pairs);
            Some(parsed.to_string())
        } else {
            None
        }
    } else {
        None
    };
    let mut request = Request::new(
        if route["method"] == "POST" || cursor_rpc || cursor_events {
            Method::POST
        } else {
            Method::GET
        },
        Url::parse(
            organization_url
                .as_deref()
                .or(cursor_rpc_url.as_deref())
                .or(gemini_url.as_deref())
                .unwrap_or(url),
        )
        .map_err(|_| ActionInvalid)?,
    );
    if request.method() == Method::POST {
        if cursor_grok_grpc {
            // gRPC-Web framed GetGrokCreditsConfigRequest { exclude_legacy_monthly_usage(1): true }
            const FRAME: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x02, 0x08, 0x01];
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/grpc-web+proto"),
            );
            insert(&mut headers, "content-length", &FRAME.len().to_string())?;
            *request.body_mut() = Some(FRAME.to_vec().into());
        } else {
            let payload = if cursor_events {
                let page = project["page"].as_u64().filter(|&p| (1..=20).contains(&p)).unwrap_or(1);
                let page_size = project["pageSize"].as_u64().filter(|&n| (1..=200).contains(&n)).unwrap_or(100);
                json!({"teamId": 0, "page": page, "pageSize": page_size})
            } else if cursor_rpc {
                match options.part {
                    Some("prepaid") => json!({"limit": 1}),
                    Some("xaiToken") => json!({"purpose": "XAI_COMMERCE_BEARER_PURPOSE_PREPAID_TOP_UP"}),
                    _ => json!({}),
                }
            } else if let Some(body) = desktop_body {
                body
            } else if options.part == Some("bootstrap") {
                json!({"metadata":{"ideType":"GEMINI_CLI","pluginType":"GEMINI"}})
            } else if adapter != "workbuddy-web" && project.is_string() {
                json!({"project":project})
            } else {
                json!({})
            };
            let body = stringify(&payload);
            headers.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static("application/json"),
            );
            insert(&mut headers, "content-length", &body.len().to_string())?;
            *request.body_mut() = Some(body.into());
        }
    }
    *request.headers_mut() = headers;
    Ok(request)
}

fn local_timestamp(at: i64) -> Result<String, ProviderHttpError> {
    let date = Local
        .timestamp_millis_opt(at)
        .single()
        .ok_or(ActionInvalid)?;
    Ok(format!("{}{}", date.year(), date.format("-%m-%d %H:%M:%S")))
}

fn credential_header(
    headers: &mut HeaderMap,
    name: HeaderName,
    value: &str,
) -> Result<(), ProviderHttpError> {
    let mut value = HeaderValue::from_str(value).map_err(|_| ActionInvalid)?;
    value.set_sensitive(true);
    headers.insert(name, value);
    Ok(())
}

fn insert(
    headers: &mut HeaderMap,
    name: &'static str,
    value: &str,
) -> Result<(), ProviderHttpError> {
    headers.insert(
        HeaderName::from_static(name),
        HeaderValue::from_str(value).map_err(|_| ActionInvalid)?,
    );
    Ok(())
}

pub(crate) fn request_failure(error: reqwest::Error) -> ProviderHttpError {
    if error.is_timeout() {
        Timeout
    } else {
        RequestFailed
    }
}

async fn execute(
    client: &Client,
    adapter: &str,
    mut request: Request,
) -> Result<Value, (ProviderHttpError, bool)> {
    #[cfg(windows)]
    {
        let wants_grpc = request
            .headers()
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/grpc-web"));
        if !wants_grpc && !request.headers().contains_key(header::ACCEPT_ENCODING) {
            request
                .headers_mut()
                .insert(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        }
    }
    let mut response = client
        .execute(request)
        .await
        .map_err(|err| (request_failure(err), true))?;
    match response.status().as_u16() {
        200 => {}
        401 => return Err((AuthRequired, false)),
        403 => return Err((AccessDenied, false)),
        408 => return Err((Timeout, true)),
        429 => return Err((RateLimited, false)),
        300..=399 => return Err((RedirectRejected, false)),
        500..=599 => return Err((RequestFailed, true)),
        _ => return Err((RequestFailed, false)),
    }
    let is_grpc_web = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().starts_with("application/grpc-web"));
    let content_encoding = response
        .headers()
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let grpc_status_header = response
        .headers()
        .get("grpc-status")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if response
        .content_length()
        .is_some_and(|length| length > MAX_BODY as u64)
    {
        return Err((OutputLimit, false));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| (request_failure(err), true))?
    {
        if chunk.len() > MAX_BODY - body.len() {
            return Err((OutputLimit, false));
        }
        body.extend_from_slice(&chunk);
    }
    if is_grpc_web {
        return decode_grok_credits_grpc_web(&body, grpc_status_header.as_deref())
            .map_err(|err| (err, false));
    }
    #[cfg(windows)]
    let body = {
        let is_gzip = content_encoding
            .as_deref()
            .is_some_and(|enc| enc.to_ascii_lowercase().contains("gzip"))
            || body.starts_with(&[0x1f, 0x8b]);
        if is_gzip {
            use std::io::Read;
            let mut decoder =
                flate2::read::GzDecoder::new(body.as_slice()).take((MAX_BODY + 1) as u64);
            let mut out = Vec::new();
            decoder
                .read_to_end(&mut out)
                .map_err(|_| (ResponseInvalid, false))?;
            if out.len() > MAX_BODY {
                return Err((OutputLimit, false));
            }
            out
        } else {
            body
        }
    };
    #[cfg(not(windows))]
    let _ = content_encoding;
    decode_body(adapter, &body).map_err(|_| (ResponseInvalid, false))
}

fn read_proto_varint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut val = 0u64;
    let mut shift = 0u32;
    for _ in 0..10 {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        val |= ((b & 0x7f) as u64).checked_shl(shift)?;
        if (b & 0x80) == 0 {
            return Some(val);
        }
        shift += 7;
    }
    None
}

fn skip_proto_field(bytes: &[u8], pos: &mut usize, wire: u64) -> Option<()> {
    match wire {
        0 => {
            read_proto_varint(bytes, pos)?;
            Some(())
        }
        1 => {
            *pos = pos.checked_add(8)?;
            (*pos <= bytes.len()).then_some(())
        }
        2 => {
            let len = usize::try_from(read_proto_varint(bytes, pos)?).ok()?;
            *pos = pos.checked_add(len)?;
            (*pos <= bytes.len()).then_some(())
        }
        5 => {
            *pos = pos.checked_add(4)?;
            (*pos <= bytes.len()).then_some(())
        }
        _ => None,
    }
}

fn decode_proto_timestamp(bytes: &[u8]) -> Option<Value> {
    let mut pos = 0;
    let mut seconds: Option<i64> = None;
    let mut nanos: i64 = 0;
    while pos < bytes.len() {
        let key = read_proto_varint(bytes, &mut pos)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 0) => seconds = Some(read_proto_varint(bytes, &mut pos)? as i64),
            (2, 0) => nanos = read_proto_varint(bytes, &mut pos)? as i64,
            _ => skip_proto_field(bytes, &mut pos, wire)?,
        }
    }
    seconds.map(|s| json!({"seconds": s, "nanos": nanos}))
}

fn decode_proto_cent(bytes: &[u8]) -> Option<i64> {
    let mut pos = 0;
    let mut val: Option<i64> = None;
    while pos < bytes.len() {
        let key = read_proto_varint(bytes, &mut pos)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 0) => val = Some(read_proto_varint(bytes, &mut pos)? as i64),
            _ => skip_proto_field(bytes, &mut pos, wire)?,
        }
    }
    val
}

fn decode_proto_usage_period(bytes: &[u8]) -> Option<Value> {
    let mut pos = 0;
    let mut period_type: Option<&str> = None;
    let mut start: Option<Value> = None;
    let mut end: Option<Value> = None;
    while pos < bytes.len() {
        let key = read_proto_varint(bytes, &mut pos)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 0) => {
                period_type = match read_proto_varint(bytes, &mut pos)? {
                    1 => Some("USAGE_PERIOD_TYPE_MONTHLY"),
                    2 => Some("USAGE_PERIOD_TYPE_WEEKLY"),
                    _ => Some("USAGE_PERIOD_TYPE_UNSPECIFIED"),
                };
            }
            (2, 2) => {
                let len = usize::try_from(read_proto_varint(bytes, &mut pos)?).ok()?;
                let end_pos = pos.checked_add(len)?;
                start = decode_proto_timestamp(bytes.get(pos..end_pos)?);
                pos = end_pos;
            }
            (3, 2) => {
                let len = usize::try_from(read_proto_varint(bytes, &mut pos)?).ok()?;
                let end_pos = pos.checked_add(len)?;
                end = decode_proto_timestamp(bytes.get(pos..end_pos)?);
                pos = end_pos;
            }
            _ => skip_proto_field(bytes, &mut pos, wire)?,
        }
    }
    let mut obj = serde_json::Map::new();
    if let Some(t) = period_type {
        obj.insert("type".into(), json!(t));
    }
    if let Some(s) = start {
        obj.insert("start".into(), s);
    }
    if let Some(e) = end {
        obj.insert("end".into(), e);
    }
    Some(Value::Object(obj))
}

fn decode_grok_credits_config_msg(bytes: &[u8]) -> Option<Value> {
    let mut pos = 0;
    let mut config = serde_json::Map::new();
    while pos < bytes.len() {
        let key = read_proto_varint(bytes, &mut pos)?;
        let field = key >> 3;
        let wire = key & 7;
        match (field, wire) {
            (1, 5) => {
                let raw: [u8; 4] = bytes.get(pos..pos + 4)?.try_into().ok()?;
                pos += 4;
                let pct = f32::from_le_bytes(raw) as f64;
                if pct.is_finite() {
                    config.insert("creditUsagePercent".into(), json!((pct * 100.0).round() / 100.0));
                }
            }
            (8, 2) => {
                let len = usize::try_from(read_proto_varint(bytes, &mut pos)?).ok()?;
                let end_pos = pos.checked_add(len)?;
                if let Some(period) = decode_proto_usage_period(bytes.get(pos..end_pos)?) {
                    config.insert("currentPeriod".into(), period);
                }
                pos = end_pos;
            }
            (11, 0) => {
                let unified = read_proto_varint(bytes, &mut pos)? != 0;
                config.insert("isUnifiedBillingUser".into(), json!(unified));
            }
            (12, 2) => {
                let len = usize::try_from(read_proto_varint(bytes, &mut pos)?).ok()?;
                let end_pos = pos.checked_add(len)?;
                if let Some(val) = decode_proto_cent(bytes.get(pos..end_pos)?) {
                    config.insert("prepaidBalance".into(), json!({"val": val.to_string()}));
                }
                pos = end_pos;
            }
            (13, 0) => {
                let method = read_proto_varint(bytes, &mut pos)?;
                config.insert("topUpMethod".into(), json!(method));
            }
            _ => skip_proto_field(bytes, &mut pos, wire)?,
        }
    }
    Some(Value::Object(config))
}

fn map_grpc_status(code: &str) -> Result<(), ProviderHttpError> {
    match code.trim() {
        "" | "0" => Ok(()),
        "16" => Err(AuthRequired),
        "7" => Err(AccessDenied),
        "8" => Err(RateLimited),
        _ => Err(RequestFailed),
    }
}

fn decode_grok_credits_grpc_web(
    body: &[u8],
    header_status: Option<&str>,
) -> Result<Value, ProviderHttpError> {
    if let Some(status) = header_status {
        map_grpc_status(status)?;
    }
    let mut pos = 0usize;
    let mut data_frame: Option<&[u8]> = None;
    while pos < body.len() {
        if body.len() - pos < 5 {
            return Err(ResponseInvalid);
        }
        let flags = body[pos];
        let len = u32::from_be_bytes([body[pos + 1], body[pos + 2], body[pos + 3], body[pos + 4]])
            as usize;
        pos += 5;
        let end = pos.checked_add(len).ok_or(ResponseInvalid)?;
        let slice = body.get(pos..end).ok_or(ResponseInvalid)?;
        pos = end;
        if flags & 0x80 != 0 {
            if let Ok(trailers) = std::str::from_utf8(slice) {
                for line in trailers.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        if k.trim().eq_ignore_ascii_case("grpc-status") {
                            map_grpc_status(v)?;
                        }
                    }
                }
            }
        } else if flags == 0x00 && data_frame.is_none() {
            data_frame = Some(slice);
        }
    }
    let msg = data_frame.ok_or(ResponseInvalid)?;
    let mut mpos = 0usize;
    let mut config = None;
    while mpos < msg.len() {
        let key = read_proto_varint(msg, &mut mpos).ok_or(ResponseInvalid)?;
        let field = key >> 3;
        let wire = key & 7;
        if field == 1 && wire == 2 {
            let len = usize::try_from(read_proto_varint(msg, &mut mpos).ok_or(ResponseInvalid)?)
                .map_err(|_| ResponseInvalid)?;
            let end_pos = mpos.checked_add(len).ok_or(ResponseInvalid)?;
            config = decode_grok_credits_config_msg(msg.get(mpos..end_pos).ok_or(ResponseInvalid)?);
            mpos = end_pos;
        } else {
            skip_proto_field(msg, &mut mpos, wire).ok_or(ResponseInvalid)?;
        }
    }
    Ok(json!({"config": config.unwrap_or(Value::Null)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        path::Path,
        process::Command,
        thread,
    };

    #[test]
    fn request_urls_headers_and_payloads_match_electron_without_sending(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let reference = r#"
          const {EventEmitter} = require('node:events');
          const {readProvider} = require('./src/quota/provider-http');
          const {routes} = require('./src/quota/provider-catalog');
          const id = '11111111-2222-4333-8444-555555555555';
          const desktops = {
            'workbuddy-desktop': {desktop:{uid:'synthetic',domain:'workbuddy.cn',enterpriseId:'example'}},
            'zcode-device': {zcode:{userId:'synthetic',deviceMid:id}},
            'opencode-zen': {console:{orgId:'org_sample'}},
            'workbuddy-web': {userAgent:'Synthetic Client/1'},
            'opencode-web': {workspace:'wrk_sample'},
            'gemini-code-assist': 'synthetic-project',
            'cursor-web': {edgeBaseUrl:'https://commerce.grok.com',xaiToken:'synthetic_xai_token'},
          };
          const cookies = {'cursor-web':'WorkosCursorSessionToken=user_synthetic%3A%3Aaaa.bbb.ccc','claude-web':'sessionKey=synthetic_key','mimo-web':'api-platform_serviceToken=synthetic_key; userId=test_user'};
          function capture(call) {
            let observed;
            const mock = (url, {method, headers}, consume) => {
              const request = new EventEmitter();
              request.destroy = () => {};
              observed = {url, method, headers:Object.fromEntries(Object.entries(headers).map(([k,v])=>[k.toLowerCase(), String(v)])), body:null};
              request.end = body => { observed.body = Buffer.isBuffer(body) ? { base64: body.toString('base64') } : body; };
              setImmediate(() => {
                const response = new EventEmitter();
                response.statusCode = 200;
                response.destroy = () => {};
                consume(response);
                response.emit('data', Buffer.from('{}'));
                response.emit('end');
              });
              return request;
            };
            return readProvider(call.adapter,call.credential,{...call.options,get:mock,post:mock}).then(() => ({...call,observed}));
          }
          const calls = [];
          for (const [adapter, route] of Object.entries(routes)) {
            if (!route.url) continue;
            const credential = route.kind === 'cookie' ? cookies[adapter] || 'auth=synthetic_key' : 'synthetic_key';
            const options = {project:desktops[adapter], workbuddyAt:1760938800000};
            calls.push({adapter,credential,options});
            for (const part of Object.keys(route.extra || {})) {
              calls.push({adapter,credential,options:{...options,part}});
            }
          }
          calls.push({adapter:'claude-web',credential:cookies['claude-web'],options:{organization:id}});
          calls.push({adapter:'workbuddy-desktop',credential:'synthetic_key',options:{project:desktops['workbuddy-desktop'],pageNumber:10,workbuddyAt:1760938800000}});
          Promise.all(calls.map(capture)).then(rows => process.stdout.write(JSON.stringify(rows))).catch(error => { console.error(error.message); process.exitCode=1; });
        "#;
        let js = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .args(["-e", reference])
            .output()?;
        assert!(
            js.status.success(),
            "{}",
            String::from_utf8_lossy(&js.stderr)
        );
        let rows: Vec<Value> = serde_json::from_slice(&js.stdout)?;
        assert!(rows.len() >= 20);
        for row in rows {
            let adapter = row["adapter"].as_str().expect("catalog route");
            let options = &row["options"];
            let request = prepare(
                adapter,
                row["credential"].as_str().expect("synthetic credential"),
                ReadOptions {
                    project: options.get("project"),
                    part: options["part"].as_str(),
                    organization: options["organization"].as_str(),
                    page_number: options["pageNumber"]
                        .as_u64()
                        .and_then(|page| u8::try_from(page).ok()),
                    workbuddy_at: options["workbuddyAt"].as_i64(),
                },
            )?;
            let expected = &row["observed"];
            assert_eq!(request.url().as_str(), expected["url"], "{adapter}");
            assert_eq!(request.method().as_str(), expected["method"], "{adapter}");
            assert_eq!(
                request.headers().len(),
                expected["headers"].as_object().expect("header map").len(),
                "{adapter}"
            );
            for (name, value) in request.headers() {
                assert_eq!(
                    value.to_str()?,
                    expected["headers"][name.as_str()],
                    "{adapter} {name}"
                );
                if name == header::AUTHORIZATION || name == header::COOKIE {
                    assert!(value.is_sensitive());
                }
            }
            let actual_bytes = request.body().and_then(reqwest::Body::as_bytes);
            if let Some(b64) = expected["body"].get("base64").and_then(Value::as_str) {
                use base64::Engine as _;
                let expected_bytes = base64::engine::general_purpose::STANDARD.decode(b64)?;
                assert_eq!(actual_bytes, Some(expected_bytes.as_slice()), "{adapter}");
            } else {
                let body = actual_bytes.map(std::str::from_utf8).transpose()?;
                assert_eq!(body, expected["body"].as_str(), "{adapter}");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn rejects_bad_status_redirects_and_large_bodies_and_preserves_exact_json(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()?;
        for (wire, expected) in [
            ("HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:9/no-follow\r\nContent-Length: 0\r\n\r\n", Err(RedirectRejected)),
            ("HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n", Err(AuthRequired)),
            ("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n", Err(AccessDenied)),
            ("HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\n\r\n", Err(RateLimited)),
            ("HTTP/1.1 200 OK\r\nContent-Length: 524289\r\n\r\n", Err(OutputLimit)),
            ("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nxxx", Err(ResponseInvalid)),
            ("HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\n{\"balance\":0.29}", Ok(json!({"balance":"0.29"}))),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let url = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
            let server = thread::spawn(move || -> std::io::Result<()> {
                let (mut socket, _) = listener.accept()?;
                socket.set_read_timeout(Some(Duration::from_secs(3)))?;
                let mut bytes = BufReader::new(&mut socket);
                let mut line = String::new();
                while bytes.read_line(&mut line)? > 0 && line != "\r\n" {
                    line.clear();
                }
                socket.write_all(wire.as_bytes())
            });
            let actual = execute(&client, "deepseek-api", Request::new(Method::GET, url))
                .await
                .map_err(|(err, _)| err);
            server.join().expect("loopback server completed")?;
            assert_eq!(actual, expected, "{}", wire.lines().next().unwrap_or_default());
        }
        let http = ProviderHttp::new()?;
        let (_owner, mut canceled) = watch::channel(true);
        assert_eq!(
            http.read(
                "deepseek-api",
                "synthetic_key",
                ReadOptions::default(),
                &mut canceled
            )
            .await,
            Err(Canceled)
        );
        let scope = json!({"workspace":"../../wrong"});
        assert_eq!(
            http.read(
                "opencode-web",
                "auth=synthetic_key",
                ReadOptions {
                    part: Some("usage"),
                    project: Some(&scope),
                    ..Default::default()
                },
                &mut canceled
            )
            .await,
            Err(ActionInvalid)
        );
        // Verify gRPC-Web binary protobuf decoding for GetGrokCreditsConfigResponse:
        // GrokCreditsConfig { credit_usage_percent(1)=60.0f32, current_period(8)={type(1)=2(WEEKLY), end(3)={seconds(1)=1795668273}}, is_unified_billing_user(11)=true, prepaid_balance(12)={val(1)=1250} }
        let mut period_msg = Vec::new();
        period_msg.extend_from_slice(&[0x08, 0x02]); // field 1 = WEEKLY (2)
        // field 3 = Timestamp { seconds(1) = 1795668273 }
        let mut ts_msg = vec![0x08];
        let mut secs: u64 = 1_795_668_273;
        while secs >= 0x80 {
            ts_msg.push((secs as u8 & 0x7f) | 0x80);
            secs >>= 7;
        }
        ts_msg.push(secs as u8);
        period_msg.push(0x1a);
        period_msg.push(ts_msg.len() as u8);
        period_msg.extend_from_slice(&ts_msg);

        let mut cfg_msg = Vec::new();
        cfg_msg.push(0x0d); // field 1, wire 5 (f32)
        cfg_msg.extend_from_slice(&60.0f32.to_le_bytes());
        cfg_msg.push(0x42); // field 8, wire 2 (current_period)
        cfg_msg.push(period_msg.len() as u8);
        cfg_msg.extend_from_slice(&period_msg);
        cfg_msg.extend_from_slice(&[0x58, 0x01]); // field 11 = true
        cfg_msg.extend_from_slice(&[0x62, 0x03, 0x08, 0xe2, 0x09]); // field 12 = Cent{val(1)=1250}

        let mut resp_msg = vec![0x0a, cfg_msg.len() as u8];
        resp_msg.extend_from_slice(&cfg_msg);

        let mut framed = Vec::new();
        framed.push(0x00);
        framed.extend_from_slice(&(resp_msg.len() as u32).to_be_bytes());
        framed.extend_from_slice(&resp_msg);
        let trailer = b"grpc-status: 0\r\n";
        framed.push(0x80);
        framed.extend_from_slice(&(trailer.len() as u32).to_be_bytes());
        framed.extend_from_slice(trailer);

        let decoded = decode_grok_credits_grpc_web(&framed, None)?;
        assert_eq!(decoded["config"]["creditUsagePercent"], json!(60.0));
        assert_eq!(decoded["config"]["isUnifiedBillingUser"], json!(true));
        assert_eq!(decoded["config"]["currentPeriod"]["type"], json!("USAGE_PERIOD_TYPE_WEEKLY"));
        assert_eq!(decoded["config"]["currentPeriod"]["end"]["seconds"], json!(1_795_668_273));
        assert_eq!(decoded["config"]["prepaidBalance"]["val"], json!("1250"));
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn decodes_gzip_response_and_rejects_oversized_gzip_bomb(
    ) -> Result<(), Box<dyn std::error::Error>> {
        use flate2::{write::GzEncoder, Compression};
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(3))
            .build()?;

        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(br#"{"balance":12.345}"#)?;
        let gz_ok = enc.finish()?;

        let mut bomb_enc = GzEncoder::new(Vec::new(), Compression::best());
        bomb_enc.write_all(&vec![b'a'; MAX_BODY + 64])?;
        let gz_bomb = bomb_enc.finish()?;

        for (payload, expected) in [
            (gz_ok, Ok(json!({"balance": "12.345"}))),
            (gz_bomb, Err(OutputLimit)),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0))?;
            let url = Url::parse(&format!("http://{}/", listener.local_addr()?))?;
            let server = thread::spawn(move || -> std::io::Result<()> {
                let (mut socket, _) = listener.accept()?;
                socket.set_read_timeout(Some(Duration::from_secs(3)))?;
                let mut reader = BufReader::new(&mut socket);
                let mut line = String::new();
                while reader.read_line(&mut line)? > 0 && line != "\r\n" {
                    line.clear();
                }
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\n\r\n",
                    payload.len()
                );
                socket.write_all(header.as_bytes())?;
                socket.write_all(&payload)
            });
            let actual = execute(&client, "deepseek-api", Request::new(Method::GET, url))
                .await
                .map_err(|(err, _)| err);
            server.join().expect("gzip loopback server completed")?;
            assert_eq!(actual, expected);
        }
        Ok(())
    }
}
