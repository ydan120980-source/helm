use reqwest::{header::CONTENT_ENCODING, redirect::Policy, Client, Proxy};
use std::{env, time::Duration};
use usage_engine::runtime_catalog;

const LIMIT: usize = 16 * 1024 * 1024;
#[cfg(test)]
const TARGET_HOST: &str = "models.dev";

fn host_matches_pattern(host: &str, pattern: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    let pat = pattern.trim().to_ascii_lowercase();
    if pat.is_empty() {
        return false;
    }
    if pat == "<local>" {
        return !host.contains('.') || is_loopback_host(&host);
    }
    if pat == "*" {
        return true;
    }
    if let Some(suffix) = pat.strip_prefix('*') {
        let suffix = suffix.strip_prefix('.').unwrap_or(suffix);
        return !suffix.is_empty() && (host == suffix || host.ends_with(&format!(".{suffix}")));
    }
    if let Some(suffix) = pat.strip_prefix('.') {
        return host == suffix || host.ends_with(&format!(".{suffix}"));
    }
    host == pat
}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim().trim_matches(['[', ']']);
    trimmed.eq_ignore_ascii_case("localhost")
        || trimmed == "::1"
        || trimmed.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback())
}

fn no_proxy_bypasses(list: &str, host: &str) -> bool {
    list.split([',', ';'])
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| host_matches_pattern(host, entry))
}

fn normalize_http_proxy(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_owned()
    } else {
        format!("http://{trimmed}")
    };
    let lower = with_scheme.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(with_scheme)
    } else {
        None
    }
}

pub fn resolve_proxy_from_registry_values(
    enabled: u32,
    server: &str,
    override_list: &str,
    host: &str,
) -> Option<String> {
    if enabled == 0 || server.trim().is_empty() {
        return None;
    }
    if no_proxy_bypasses(override_list, host) {
        return None;
    }
    if server.contains('=') {
        let mut https_val = None;
        let mut http_val = None;
        for part in server.split(';') {
            let Some((scheme, addr)) = part.split_once('=') else {
                continue;
            };
            match scheme.trim().to_ascii_lowercase().as_str() {
                "https" if https_val.is_none() => https_val = normalize_http_proxy(addr),
                "http" if http_val.is_none() => http_val = normalize_http_proxy(addr),
                _ => {}
            }
        }
        return https_val.or(http_val);
    }
    normalize_http_proxy(server)
}

#[cfg(windows)]
fn read_hkcu_internet_settings(host: &str) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::ERROR_SUCCESS,
            System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ},
        },
    };
    const INTERNET_SETTINGS: PCWSTR =
        w!("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings");
    const PROXY_CACHE_TTL: Duration = Duration::from_secs(20);
    static PROXY_CACHE: OnceLock<Mutex<Option<(Instant, u32, String, String)>>> = OnceLock::new();

    let cache = PROXY_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some((at, enabled, ref server, ref overrides)) = *guard {
            if at.elapsed() < PROXY_CACHE_TTL {
                return resolve_proxy_from_registry_values(enabled, server, overrides, host);
            }
        }
    }

    fn reg_dword(name: PCWSTR) -> Option<u32> {
        let mut value = 0u32;
        let mut bytes = std::mem::size_of::<u32>() as u32;
        // SAFETY: `INTERNET_SETTINGS` and `name` are static null-terminated UTF-16 constants,
        // and `value` is a stack u32 matching `bytes`.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                INTERNET_SETTINGS,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut bytes),
            )
        };
        (status == ERROR_SUCCESS).then_some(value)
    }
    fn reg_sz(name: PCWSTR) -> Option<String> {
        let mut bytes = 0u32;
        // SAFETY: First query gets the byte length of the REG_SZ value.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                INTERNET_SETTINGS,
                name,
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut bytes),
            )
        };
        if status != ERROR_SUCCESS || bytes < 2 || bytes > 16 * 1024 {
            return None;
        }
        let mut buf = vec![0u16; (bytes as usize / 2) + 1];
        let mut out_bytes = (buf.len() * 2) as u32;
        // SAFETY: `buf` is allocated to hold `out_bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                INTERNET_SETTINGS,
                name,
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut out_bytes),
            )
        };
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }

    let enabled = reg_dword(w!("ProxyEnable")).unwrap_or(0);
    let server = reg_sz(w!("ProxyServer")).unwrap_or_default();
    let overrides = reg_sz(w!("ProxyOverride")).unwrap_or_default();
    let resolved = resolve_proxy_from_registry_values(enabled, &server, &overrides, host);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), enabled, server, overrides));
    }
    resolved
}

/// Resolve the configured HTTP/HTTPS proxy URL for a target host using
/// standard proxy env vars and Windows HKCU Internet Settings.
pub fn resolve_proxy_for_host(host: &str) -> Option<String> {
    let host = host.trim();
    if host.is_empty() || is_loopback_host(host) {
        return None;
    }
    for key in ["NO_PROXY", "no_proxy"] {
        if let Ok(list) = env::var(key) {
            if no_proxy_bypasses(&list, host) {
                return None;
            }
        }
    }
    for key in [
        "HTTPS_PROXY",
        "https_proxy",
        "ALL_PROXY",
        "all_proxy",
        "HTTP_PROXY",
        "http_proxy",
    ] {
        if let Ok(raw) = env::var(key) {
            if let Some(url) = normalize_http_proxy(&raw) {
                return Some(url);
            }
        }
    }
    #[cfg(windows)]
    {
        return read_hkcu_internet_settings(host);
    }
    #[cfg(not(windows))]
    None
}

/// Attach per-host system proxy resolution to a `reqwest` builder while
/// bypassing loopback hosts cleanly.
pub fn apply_system_proxy(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    builder.no_proxy().proxy(Proxy::custom(|url| {
        url.host_str()
            .and_then(resolve_proxy_for_host)
            .and_then(|proxy| reqwest::Url::parse(&proxy).ok())
    }))
}

pub fn decode_catalog_body(bytes: &[u8], content_encoding: Option<&str>) -> Result<Vec<u8>, String> {
    if bytes.len() > LIMIT {
        return Err("PRICE_DOWNLOAD_FAILED".to_owned());
    }
    let is_gzip = content_encoding
        .is_some_and(|enc| enc.to_ascii_lowercase().contains("gzip"))
        || bytes.starts_with(&[0x1f, 0x8b]);
    if !is_gzip {
        return Ok(bytes.to_vec());
    }
    #[cfg(windows)]
    {
        use std::io::Read;
        let mut decoder = flate2::read::GzDecoder::new(bytes).take((LIMIT + 1) as u64);
        let mut out = Vec::new();
        decoder
            .read_to_end(&mut out)
            .map_err(|_| "PRICE_DOWNLOAD_FAILED".to_owned())?;
        if out.len() > LIMIT {
            return Err("PRICE_DOWNLOAD_FAILED".to_owned());
        }
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        Err("PRICE_DOWNLOAD_FAILED".to_owned())
    }
}

fn build_price_catalog_client(use_system_proxy: bool) -> Result<Client, String> {
    let builder = Client::builder()
        .redirect(Policy::custom(|attempt| {
            if attempt.previous().len() >= 3 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https" {
                attempt.error("non-https redirect")
            } else {
                attempt.follow()
            }
        }))
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(30));
    let builder = if use_system_proxy {
        apply_system_proxy(builder)
    } else {
        builder.no_proxy()
    };
    builder
        .build()
        .map_err(|_| "PRICE_DOWNLOAD_FAILED".to_owned())
}

async fn fetch_price_catalog_once(use_system_proxy: bool) -> Result<Vec<u8>, String> {
    let client = build_price_catalog_client(use_system_proxy)?;
    let mut response = client
        .get(runtime_catalog::URL)
        .header("Accept", "application/json")
        .header("Accept-Encoding", "gzip")
        .header("User-Agent", "AgentUsage-prices/1")
        .send()
        .await
        .map_err(|_| "PRICE_DOWNLOAD_FAILED".to_owned())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err("PRICE_DOWNLOAD_FAILED".to_owned());
    }
    let encoding = response
        .headers()
        .get(CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let mut body = Vec::new();
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|_| "PRICE_DOWNLOAD_FAILED".to_owned())?
    {
        if body.len() + bytes.len() > LIMIT {
            return Err("PRICE_DOWNLOAD_FAILED".to_owned());
        }
        body.extend_from_slice(&bytes);
    }
    decode_catalog_body(&body, encoding.as_deref())
}

/// A fixed public request. It accepts no paths, credentials, or caller URL.
/// Retries once on transient failures and falls back to direct connection if a stale Windows proxy fails.
pub async fn price_catalog_bytes() -> Result<Vec<u8>, String> {
    if let Ok(bytes) = fetch_price_catalog_once(true).await {
        return Ok(bytes);
    }
    let has_proxy = resolve_proxy_for_host("models.dev").is_some();
    if has_proxy {
        if let Ok(bytes) = fetch_price_catalog_once(false).await {
            return Ok(bytes);
        }
    }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    if let Ok(bytes) = fetch_price_catalog_once(true).await {
        return Ok(bytes);
    }
    if has_proxy {
        return fetch_price_catalog_once(false).await;
    }
    Err("PRICE_DOWNLOAD_FAILED".to_owned())
}

const UPDATE_METADATA_LIMIT: usize = 512 * 1024;
const UPDATER_USER_AGENT: &str = "Helm-updater/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseCachePolicy {
    UseCache,
    BypassCache,
}

/// Parses a GitHub release asset digest (`"sha256:<64 hex>"` or bare 64-char hex)
/// into normalized lowercase 64-character hex.
pub fn parse_sha256_digest(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed)
        .trim();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

/// Verifies `bytes` against an expected 64-character SHA-256 hex digest.
pub fn verify_sha256(bytes: &[u8], expected_hex: &str) -> bool {
    use sha2::{Digest, Sha256};
    let Some(expected) = parse_sha256_digest(expected_hex) else {
        return false;
    };
    let actual = format!("{:x}", Sha256::digest(bytes));
    actual.as_bytes().len() == expected.as_bytes().len()
        && actual
            .as_bytes()
            .iter()
            .zip(expected.as_bytes())
            .fold(0u8, |diff, (a, b)| diff | (a ^ b))
            == 0
}

fn valid_release_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn github_release_client(timeout: Duration) -> Result<Client, &'static str> {
    apply_system_proxy(
        Client::builder()
            .https_only(true)
            .redirect(Policy::custom(|attempt| {
                let url = attempt.url();
                let repo = crate::release_repo::current();
                let valid = valid_release_url(url)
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
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(12))
            .timeout(timeout),
    )
    .build()
    .map_err(|_| "UPDATE_REQUEST_FAILED")
}

async fn fetch_release_json(
    url: &str,
    token: Option<&str>,
) -> Result<Option<serde_json::Value>, &'static str> {
    let client = github_release_client(Duration::from_secs(20))?;
    let mut req = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .header(reqwest::header::USER_AGENT, UPDATER_USER_AGENT);
    if let Some(tok) = token.map(str::trim).filter(|t| t.len() >= 8) {
        req = req.header(reqwest::header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let response = req.send().await.map_err(|_| "UPDATE_OFFLINE")?;
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED && token.is_some() {
        // Retry once anonymously if the user's connected GitHub token expired.
        return Box::pin(fetch_release_json(url, None)).await;
    }
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS
        || (status == reqwest::StatusCode::FORBIDDEN
            && response
                .headers()
                .get("x-ratelimit-remaining")
                .is_some_and(|v| v == "0"))
    {
        return Err("UPDATE_RATE_LIMITED");
    }
    let mut response = response
        .error_for_status()
        .map_err(|_| "UPDATE_REQUEST_FAILED")?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "UPDATE_OFFLINE")? {
        if bytes.len() + chunk.len() > UPDATE_METADATA_LIMIT {
            return Err("UPDATE_VERIFY_FAILED");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| "UPDATE_REQUEST_FAILED")
}

async fn fetch_release_text(url: &str, accept: &str) -> Result<Option<String>, &'static str> {
    let client = github_release_client(Duration::from_secs(20))?;
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, accept)
        .header(reqwest::header::USER_AGENT, UPDATER_USER_AGENT)
        .send()
        .await
        .map_err(|_| "UPDATE_OFFLINE")?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let mut response = response
        .error_for_status()
        .map_err(|_| "UPDATE_REQUEST_FAILED")?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "UPDATE_OFFLINE")? {
        if bytes.len() + chunk.len() > UPDATE_METADATA_LIMIT {
            return Err("UPDATE_VERIFY_FAILED");
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn xml_between<'a>(haystack: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = haystack.find(open)? + open.len();
    let rest = &haystack[start..];
    let end = rest.find(close)?;
    Some(&rest[..end])
}

fn decode_xml_text(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn strip_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn parse_releases_atom(xml: &str, repo: &crate::release_repo::ReleaseRepo) -> Vec<serde_json::Value> {
    let tag_marker = format!("/{}/releases/tag/", repo.slug);
    let mut out = Vec::new();
    for entry in xml.split("<entry>").skip(1).take(10) {
        let Some(entry_body) = entry.split("</entry>").next() else {
            continue;
        };
        let tag_from_href = entry_body.find(&tag_marker).and_then(|idx| {
            let after = &entry_body[idx + tag_marker.len()..];
            let end = after.find(['"', '\'', '<', ' ', '?'])?;
            let raw = &after[..end];
            (!raw.is_empty()).then(|| raw.to_owned())
        });
        let tag_from_id = xml_between(entry_body, "<id>", "</id>").and_then(|id| {
            let candidate = id.rsplit('/').next()?.trim();
            (!candidate.is_empty()).then(|| candidate.to_owned())
        });
        let Some(tag_name) = tag_from_href.or(tag_from_id) else {
            continue;
        };
        let published_at = xml_between(entry_body, "<updated>", "</updated>").map(str::trim);
        let body_text = entry_body
            .find("<content")
            .and_then(|start| {
                let after = &entry_body[start..];
                let gt = after.find('>')?;
                let inner = &after[gt + 1..];
                let end = inner.find("</content>")?;
                let decoded = decode_xml_text(&inner[..end]);
                let plain = decode_xml_text(&strip_html_tags(&decoded));
                (!plain.is_empty()).then_some(plain)
            });
        out.push(serde_json::json!({
            "tag_name": tag_name,
            "draft": false,
            "prerelease": tag_name.contains('-'),
            "published_at": published_at,
            "body": body_text,
            "assets": [],
        }));
    }
    out
}

fn extract_expanded_assets_urls(html: &str, repo: &crate::release_repo::ReleaseRepo) -> Vec<serde_json::Value> {
    let mut assets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let prefix = repo.asset_path.as_str();
    let mut rest = html;
    while let Some(idx) = rest.find(prefix) {
        let candidate_rest = &rest[idx..];
        let end = candidate_rest
            .find(['"', '\'', '<', '>', ' '])
            .unwrap_or(candidate_rest.len());
        let path = &candidate_rest[..end];
        if path.ends_with("-setup.exe") && seen.insert(path.to_owned()) {
            assets.push(serde_json::json!({
                "browser_download_url": format!("https://github.com{path}")
            }));
        }
        rest = &candidate_rest[end.max(1)..];
    }
    assets
}

/// Zero-API-rate-limit fallback via `github.com/{owner}/{repo}/releases.atom`
/// plus `expanded_assets/{tag}` for the newest releases.
async fn fetch_releases_web_fallback(
    repo: &crate::release_repo::ReleaseRepo,
) -> Result<Vec<serde_json::Value>, &'static str> {
    let Some(xml) = fetch_release_text(&repo.releases_atom_url, "application/atom+xml, application/xml").await? else {
        return Ok(Vec::new());
    };
    let mut items = parse_releases_atom(&xml, repo);
    for item in items.iter_mut().take(2) {
        if let Some(tag) = item["tag_name"].as_str().map(str::to_owned) {
            let expanded_url = format!("{}{tag}", repo.releases_expanded_assets_base);
            if let Ok(Some(html)) = fetch_release_text(&expanded_url, "text/html").await {
                let assets = extract_expanded_assets_urls(&html, repo);
                if !assets.is_empty() {
                    item["assets"] = serde_json::Value::Array(assets);
                }
            }
        }
    }
    Ok(items)
}

/// Fetch published releases from GitHub (`/releases?per_page=10`), using the connected
/// GitHub token when available (5,000 req/hr) and automatically falling back to the
/// non-rate-limited `releases.atom` web feed if the REST API hits rate limits.
pub async fn github_releases_json_with_policy(
    token: Option<&str>,
    policy: ReleaseCachePolicy,
) -> Result<Vec<serde_json::Value>, &'static str> {
    use std::sync::{Mutex, OnceLock};
    use std::time::Instant;
    static CACHE: OnceLock<Mutex<Option<(Instant, Vec<serde_json::Value>)>>> = OnceLock::new();
    const TTL: Duration = Duration::from_secs(300);

    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if policy == ReleaseCachePolicy::UseCache {
        if let Ok(guard) = cache.lock() {
            if let Some((at, items)) = guard.as_ref() {
                if at.elapsed() < TTL {
                    return Ok(items.clone());
                }
            }
        }
    }

    let repo = crate::release_repo::current();
    let list_url = format!("https://api.github.com{}?per_page=10", repo.api_releases_prefix);
    let items = match fetch_release_json(&list_url, token).await {
        Ok(Some(serde_json::Value::Array(items))) => items
            .into_iter()
            .filter(|item| item["draft"] != true)
            .collect(),
        Ok(_) => Vec::new(),
        Err("UPDATE_RATE_LIMITED") => fetch_releases_web_fallback(repo).await?,
        Err(err) => return Err(err),
    };

    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), items.clone()));
    }
    Ok(items)
}

/// Fetch published releases from GitHub using the short in-process TTL cache.
pub async fn github_releases_json_with_token(
    token: Option<&str>,
) -> Result<Vec<serde_json::Value>, &'static str> {
    github_releases_json_with_policy(token, ReleaseCachePolicy::UseCache).await
}

/// Fetch published releases from GitHub without an OAuth token (falls back to `releases.atom` on 429/403).
pub async fn github_releases_json() -> Result<Vec<serde_json::Value>, &'static str> {
    github_releases_json_with_token(None).await
}

/// Fetch latest release JSON from GitHub using `quota-engine`'s preconfigured
/// `reqwest` (`rustls-tls-native-roots`) client and system proxy resolver.
pub async fn github_latest_release_json() -> Result<serde_json::Value, &'static str> {
    match fetch_release_json(&crate::release_repo::current().latest_api_url, None).await {
        Ok(Some(latest)) => return Ok(latest),
        Ok(None) | Err("UPDATE_RATE_LIMITED") => {}
        Err(err) => return Err(err),
    }
    github_releases_json()
        .await?
        .into_iter()
        .next()
        .ok_or("UPDATE_NOT_PUBLISHED")
}

/// Download a verified GitHub release asset to an anonymous temporary file.
pub async fn download_github_installer(
    url: &str,
    max_bytes: u64,
    mut on_progress: impl FnMut(u64, u64),
) -> Result<std::fs::File, &'static str> {
    use tokio::io::AsyncWriteExt;

    let parsed = reqwest::Url::parse(url).map_err(|_| "UPDATE_REQUEST_FAILED")?;
    if !valid_release_url(&parsed) {
        return Err("UPDATE_VERIFY_FAILED");
    }
    let client = github_release_client(Duration::from_secs(180))?;
    let mut response = client
        .get(parsed)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .header(reqwest::header::USER_AGENT, UPDATER_USER_AGENT)
        .send()
        .await
        .map_err(|_| "UPDATE_OFFLINE")?
        .error_for_status()
        .map_err(|_| "UPDATE_REQUEST_FAILED")?;
    let total = response.content_length().unwrap_or(0);
    if total > max_bytes || !valid_release_url(response.url()) {
        return Err("UPDATE_VERIFY_FAILED");
    }
    let file = tempfile::tempfile().map_err(|_| "UPDATE_REQUEST_FAILED")?;
    let mut file = tokio::fs::File::from_std(file);
    let mut changed_at = std::time::Instant::now();
    let mut transferred = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(|_| "UPDATE_OFFLINE")? {
        transferred += chunk.len() as u64;
        if transferred > max_bytes {
            return Err("UPDATE_VERIFY_FAILED");
        }
        file.write_all(&chunk)
            .await
            .map_err(|_| "UPDATE_REQUEST_FAILED")?;
        if changed_at.elapsed() >= Duration::from_millis(150) {
            on_progress(transferred, total);
            changed_at = std::time::Instant::now();
        }
    }
    file.flush().await.map_err(|_| "UPDATE_REQUEST_FAILED")?;
    Ok(file.into_std().await)
}

#[cfg(test)]
mod tests {
    use super::{
        decode_catalog_body, resolve_proxy_for_host, resolve_proxy_from_registry_values, TARGET_HOST,
    };

    #[test]
    fn registry_proxy_handles_enabled_per_scheme_bypass_and_socks() {
        assert_eq!(TARGET_HOST, "models.dev");
        assert_eq!(
            resolve_proxy_from_registry_values(0, "127.0.0.1:7897", "", "models.dev"),
            None
        );
        assert_eq!(
            resolve_proxy_from_registry_values(1, "127.0.0.1:7897", "", "models.dev"),
            Some("http://127.0.0.1:7897".to_owned())
        );
        assert_eq!(
            resolve_proxy_from_registry_values(
                1,
                "http=127.0.0.1:8080;https=127.0.0.1:7897;socks=127.0.0.1:1080",
                "localhost;127.*",
                "models.dev"
            ),
            Some("http://127.0.0.1:7897".to_owned())
        );
        assert_eq!(
            resolve_proxy_from_registry_values(1, "127.0.0.1:7897", "*.dev", "models.dev"),
            None
        );
        assert_eq!(
            resolve_proxy_from_registry_values(1, "127.0.0.1:7897", "<local>", "intranet"),
            None
        );
        assert_eq!(
            resolve_proxy_from_registry_values(1, "socks5://127.0.0.1:1080", "", "models.dev"),
            None
        );
        assert_eq!(resolve_proxy_for_host("127.0.0.1"), None);
        assert_eq!(resolve_proxy_for_host("localhost"), None);
        assert_eq!(resolve_proxy_for_host("[::1]"), None);
    }

    #[test]
    fn github_release_client_builds_cleanly_with_rustls_and_system_proxy() {
        assert!(super::github_release_client(std::time::Duration::from_secs(20)).is_ok());
    }

    #[test]
    fn catalog_decoder_handles_plain_gzip_and_oversized_payloads() {
        assert_eq!(decode_catalog_body(b"{\"a\":1}", None).unwrap(), b"{\"a\":1}".to_vec());
        assert!(decode_catalog_body(&vec![b'x'; super::LIMIT + 1], None).is_err());

        #[cfg(windows)]
        {
            use flate2::{write::GzEncoder, Compression};
            use std::io::Write;
            let mut enc = GzEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(b"{\"ok\":true}").unwrap();
            let gz = enc.finish().unwrap();
            assert_eq!(decode_catalog_body(&gz, Some("gzip")).unwrap(), b"{\"ok\":true}".to_vec());
        }
    }

    #[test]
    fn releases_atom_and_expanded_assets_parse_without_api_rate_limit() {
        let repo = crate::release_repo::from_override(Some("acme/demo"));
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <entry>
    <id>tag:github.com,2008:Repository/1/v0.2.0-preview.1</id>
    <updated>2026-11-25T10:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/acme/demo/releases/tag/v0.2.0-preview.1"/>
    <content type="html">&lt;p&gt;Fix updater &amp;amp; UI&lt;/p&gt;</content>
  </entry>
  <entry>
    <id>tag:github.com,2008:Repository/1/v0.1.9</id>
    <updated>2026-11-20T08:00:00Z</updated>
    <link rel="alternate" type="text/html" href="https://github.com/acme/demo/releases/tag/v0.1.9"/>
    <content type="html">Stable</content>
  </entry>
</feed>"#;
        let releases = super::parse_releases_atom(xml, &repo);
        assert_eq!(releases.len(), 2);
        assert_eq!(releases[0]["tag_name"], "v0.2.0-preview.1");
        assert_eq!(releases[0]["prerelease"], true);
        assert_eq!(releases[0]["published_at"], "2026-11-25T10:00:00Z");
        assert_eq!(releases[0]["body"], "Fix updater & UI");
        assert_eq!(releases[1]["tag_name"], "v0.1.9");
        assert_eq!(releases[1]["prerelease"], false);

        let html = r#"<a href="/acme/demo/releases/download/v0.2.0-preview.1/QuotaDock_0.2.0-preview.1_x64-setup.exe">setup</a>
<a href="/other/repo/releases/download/v0.2.0-preview.1/evil-setup.exe">other</a>"#;
        let assets = super::extract_expanded_assets_urls(html, &repo);
        assert_eq!(assets.len(), 1);
        assert_eq!(
            assets[0]["browser_download_url"],
            "https://github.com/acme/demo/releases/download/v0.2.0-preview.1/QuotaDock_0.2.0-preview.1_x64-setup.exe"
        );
    }

    #[test]
    fn sha256_digest_parsing_and_verification_reject_tampered_bytes() {
        let payload = b"MZhelm-installer-fixture";
        let expected = "sha256:6b21fb15308c973e9e4a1ec1692784d7dc15763f8c21d1a383a512a212e6e18b";
        let _ = expected;
        let digest = {
            use sha2::{Digest, Sha256};
            format!("sha256:{:X}", Sha256::digest(payload))
        };
        let parsed = super::parse_sha256_digest(&digest).expect("valid sha256 digest");
        assert_eq!(parsed.len(), 64);
        assert!(super::verify_sha256(payload, &digest));
        assert!(super::verify_sha256(payload, &parsed));
        assert!(!super::verify_sha256(b"MZhelm-tampered", &digest));
        assert_eq!(super::parse_sha256_digest("sha256:short"), None);
        assert_eq!(super::parse_sha256_digest("md5:0123456789abcdef0123456789abcdef"), None);
    }
}
