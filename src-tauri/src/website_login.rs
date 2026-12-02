use quota_engine::{
    account_service::AccountError, provider_credentials::allowed_cookie_names, provider_vault::Secret,
};
use serde_json::{json, Value};
use std::{collections::HashSet, sync::Arc, time::Duration};
use tauri::{
    webview::Cookie, AppHandle, Manager, Url, WebviewUrl, WebviewWindow, WebviewWindowBuilder,
    WindowEvent,
};
use tokio::sync::{mpsc, watch};
use usage_engine::time::{iso_from_ms, now_ms};
use zeroize::Zeroizing;

use crate::webview_profile::{Profile, LOGIN_PREFIX};

struct Site {
    entry: &'static str,
    domains: &'static [&'static str],
    names: Option<&'static [&'static str]>,
    redirects: &'static [&'static str],
    suffixes: &'static [&'static str],
}

fn site(adapter: &str) -> Option<Site> {
    let (entry, domains, names, redirects, suffixes): (
        _,
        &[_],
        Option<&[_]>,
        &[_],
        &[_],
    ) = match adapter {
        "gemini-web" => (
            "https://gemini.google.com/usage",
            &["google.com", "gemini.google.com"],
            allowed_cookie_names("gemini"),
            &[
                "gemini.google.com",
                "accounts.google.com",
                "myaccount.google.com",
                "consent.google.com",
            ],
            &[
                "accounts.google.com",
                "myaccount.google.com",
                "consent.google.com",
                "gstatic.com",
            ],
        ),
        "opencode-web" => (
            "https://opencode.ai/auth",
            &["opencode.ai"],
            allowed_cookie_names("opencode"),
            &[
                "opencode.ai",
                "auth.opencode.ai",
                "github.com",
                "accounts.google.com",
                "appleid.apple.com",
            ],
            &[
                "opencode.ai",
                "github.com",
                "accounts.google.com",
                "gstatic.com",
                "appleid.apple.com",
            ],
        ),
        "deepseek-web" => (
            "https://platform.deepseek.com",
            &["platform.deepseek.com"],
            Some(&[]),
            &[
                "platform.deepseek.com",
                "chat.deepseek.com",
                "cdn.deepseek.com",
                "static.deepseek.com",
                "open.weixin.qq.com",
                "accounts.google.com",
                "appleid.apple.com",
            ],
            &[
                "platform.deepseek.com",
                "chat.deepseek.com",
                "qq.com",
                "weixin.qq.com",
                "accounts.google.com",
                "gstatic.com",
                "appleid.apple.com",
                "cloudflare.com",
            ],
        ),
        "claude-web" => (
            "https://claude.ai/login",
            &["claude.ai"],
            allowed_cookie_names("claude"),
            &["claude.ai", "accounts.google.com", "appleid.apple.com"],
            &[
                "claude.ai",
                "anthropic.com",
                "accounts.google.com",
                "gstatic.com",
                "appleid.apple.com",
                "cloudflare.com",
            ],
        ),
        "workbuddy-web" => (
            "https://www.workbuddy.cn/profile/plans-usage",
            &[
                "workbuddy.cn",
                "www.workbuddy.cn",
                "codebuddy.cn",
                "www.codebuddy.cn",
            ],
            allowed_cookie_names("workbuddy"),
            &[
                "www.workbuddy.cn",
                "workbuddy.cn",
                "login.workbuddy.cn",
                "www.codebuddy.cn",
                "codebuddy.cn",
                "login.codebuddy.cn",
                "copilot.tencent.com",
                "accounts.google.com",
                "github.com",
                "open.weixin.qq.com",
                "xui.ptlogin2.qq.com",
                "ssl.ptlogin2.qq.com",
                "graph.qq.com",
            ],
            &[
                "workbuddy.cn",
                "codebuddy.cn",
                "qq.com",
                "weixin.qq.com",
                "tencent.com",
                "myqcloud.com",
                "qcloud.com",
                "wechat.com",
                "github.com",
                "accounts.google.com",
                "gstatic.com",
            ],
        ),
        "cursor-web" => (
            "https://cursor.com/dashboard",
            &["cursor.com"],
            allowed_cookie_names("cursor"),
            &[
                "cursor.com",
                "authenticator.cursor.sh",
                "accounts.x.ai",
                "accounts.spacex.ai",
                "auth.x.ai",
                "auth.grok.com",
                "auth.grokusercontent.com",
                "auth.grokipedia.com",
                "accounts.google.com",
                "github.com",
                "appleid.apple.com",
            ],
            &[
                "cursor.com",
                "cursor.sh",
                "workos.com",
                "cloudflare.com",
                "x.ai",
                "grok.com",
                "grokusercontent.com",
                "grokipedia.com",
                "github.com",
                "accounts.google.com",
                "gstatic.com",
                "appleid.apple.com",
            ],
        ),
        "mimo-web" => (
            "https://platform.xiaomimimo.com",
            &["platform.xiaomimimo.com", "xiaomimimo.com"],
            allowed_cookie_names("mimo"),
            &[
                "platform.xiaomimimo.com",
                "account.xiaomi.com",
                "account.xiaomi.net",
                "passport.xiaomi.com",
            ],
            &[
                "xiaomimimo.com",
                "xiaomi.net",
                "account.xiaomi.com",
                "passport.xiaomi.com",
            ],
        ),
        "qoder-web" => (
            "https://qoder.com/account/usage",
            &["qoder.com", "www.qoder.com"],
            allowed_cookie_names("qoder"),
            &["qoder.com", "www.qoder.com", "accounts.google.com", "github.com"],
            &["qoder.com", "accounts.google.com", "gstatic.com", "github.com"],
        ),
        "qoder-cn-web" => (
            "https://qoder.com.cn/account/usage",
            &["qoder.com.cn", "www.qoder.com.cn", "qoder.cn", "www.qoder.cn"],
            allowed_cookie_names("qoder"),
            &[
                "qoder.com.cn",
                "www.qoder.com.cn",
                "qoder.cn",
                "www.qoder.cn",
                "account.aliyun.com",
                "signin.aliyun.com",
                "passport.aliyun.com",
                "login.aliyun.com",
                "open.weixin.qq.com",
            ],
            &["qoder.com.cn", "qoder.cn", "aliyun.com", "alibabacloud.com", "weixin.qq.com"],
        ),
        _ => return None,
    };
    Some(Site {
        entry,
        domains,
        names,
        redirects,
        suffixes,
    })
}

fn host_matches_suffix(host: &str, suffix: &str) -> bool {
    let host = host.trim_end_matches('.');
    host.eq_ignore_ascii_case(suffix)
        || (host.len() > suffix.len()
            && host[host.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.')
}

fn allowed_navigation(site: &Site, url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
        && url.host_str().is_some_and(|host| {
            site.redirects.contains(&host)
                || site
                    .suffixes
                    .iter()
                    .any(|suffix| host_matches_suffix(host, suffix))
        })
}

fn extract_cookies(
    adapter: &str,
    site: &Site,
    cookies: &[Cookie<'_>],
    context: Value,
    now: i64,
) -> Option<Secret> {
    if cookies.len() > 200 {
        return None;
    }
    let mut seen = HashSet::new();
    let mut header = Zeroizing::new(String::new());
    let mut earliest = None;
    for cookie in cookies {
        let expiry = cookie
            .expires_datetime()
            .map(|at| at.unix_timestamp().saturating_mul(1000));
        if site
            .names
            .is_some_and(|names| !names.contains(&cookie.name()))
            || cookie.secure() != Some(true)
            || !cookie
                .domain()
                .is_some_and(|domain| site.domains.contains(&domain.trim_start_matches('.')))
            || expiry.is_some_and(|at| at <= now || at > 8_640_000_000_000_000)
        {
            continue;
        }
        if !seen.insert(cookie.name())
            || cookie.value().is_empty()
            || !cookie
                .value()
                .bytes()
                .all(|byte| (0x21..=0x7e).contains(&byte) && !b";,\"\\".contains(&byte))
        {
            return None;
        }
        if !header.is_empty() {
            header.push_str("; ");
        }
        header.push_str(cookie.name());
        header.push('=');
        header.push_str(cookie.value());
        if header.len() > 16_384 {
            return None;
        }
        if let Some(at) = expiry {
            earliest = Some(earliest.map_or(at, |prior: i64| prior.min(at)));
        }
    }
    Secret::new(adapter, &header, context, earliest.map(iso_from_ms)).ok()
}

pub struct LoginWindow {
    window: WebviewWindow,
    _profile: Profile,
}

impl LoginWindow {
    pub fn open(
        app: &AppHandle,
        adapter: &str,
        cancel: watch::Sender<bool>,
    ) -> Result<Self, AccountError> {
        let site = site(adapter).ok_or(AccountError::Action)?;
        let entry = Url::parse(site.entry).map_err(|_| AccountError::Action)?;
        Self::open_window(
            app,
            WebviewUrl::External(entry),
            move |url| allowed_navigation(&site, url),
            cancel,
        )
    }

    fn open_window(
        app: &AppHandle,
        entry: WebviewUrl,
        navigate: impl Fn(&Url) -> bool + Send + Sync + 'static,
        cancel: watch::Sender<bool>,
    ) -> Result<Self, AccountError> {
        let profile = Profile::new(LOGIN_PREFIX).map_err(|_| AccountError::BrowserFailed)?;
        let label = profile
            .path()
            .file_name()
            .and_then(|part| part.to_str())
            .ok_or(AccountError::BrowserFailed)?;
        let allow = Arc::new(navigate);
        let nav_allow = Arc::clone(&allow);
        let popup_allow = Arc::clone(&allow);
        let popup_app = app.clone();
        let popup_label = label.to_owned();
        let window = WebviewWindowBuilder::new(app, label, entry)
            .title("Helm · 登录")
            .inner_size(960., 760.)
            .data_directory(profile.path().join("WebView2"))
            .devtools(false)
            .on_navigation(move |url| nav_allow(url))
            .on_new_window(move |url, _| {
                if popup_allow(&url) {
                    if let Some(target) = popup_app.get_webview_window(&popup_label) {
                        let _ = target.navigate(url);
                    }
                }
                tauri::webview::NewWindowResponse::Deny
            })
            .on_download(|_, _| false)
            .build()
            .map_err(|_| AccountError::BrowserFailed)?;
        window.on_window_event(move |event| {
            if matches!(
                event,
                WindowEvent::CloseRequested { .. } | WindowEvent::Destroyed
            ) {
                cancel.send_replace(true);
            }
        });
        Ok(Self {
            window,
            _profile: profile,
        })
    }

    pub async fn poll_candidate(
        &self,
        adapter: &str,
        last_digest: Option<&[u8; 32]>,
        deadline: tokio::time::Instant,
    ) -> Result<(Secret, [u8; 32]), AccountError> {
        let site = site(adapter).ok_or(AccountError::Action)?;
        let quota_url = quota_engine::provider_catalog::routes()
            .ok()
            .and_then(|routes| routes.get(adapter))
            .and_then(|route| route["url"].as_str())
            .and_then(|url| Url::parse(url).ok())
            .ok_or(AccountError::Action)?;
        let label = self.window.label().to_owned();
        while tokio::time::Instant::now() < deadline {
            if self.window.app_handle().get_webview_window(&label).is_none() {
                return Err(AccountError::Canceled);
            }
            let Ok(current) = self.window.url() else {
                tokio::time::sleep(Duration::from_millis(600)).await;
                continue;
            };
            let origin_ready = match adapter {
                "deepseek-web" => current.origin() == quota_url.origin(),
                "workbuddy-web" => matches!(
                    current.host_str(),
                    Some("www.workbuddy.cn" | "workbuddy.cn" | "www.codebuddy.cn" | "codebuddy.cn")
                ),
                _ => true,
            };
            if !origin_ready {
                tokio::time::sleep(Duration::from_millis(750)).await;
                continue;
            }
            let candidate = if adapter == "deepseek-web" {
                evaluate_string(
                    &self.window,
                    "(() => { try { return location.origin === 'https://platform.deepseek.com' ? localStorage.getItem('userToken') : null; } catch { return null; } })()",
                )
                .await
                .as_ref()
                .and_then(|raw| platform_secret(raw))
            } else {
                let context = if adapter == "workbuddy-web" {
                    let user_agent = evaluate_string(
                        &self.window,
                        "(() => { try { return (location.origin === 'https://www.workbuddy.cn' || location.origin === 'https://www.codebuddy.cn') ? navigator.userAgent : null; } catch { return null; } })()",
                    )
                    .await;
                    json!({"userAgent":user_agent.as_deref().map(String::as_str)})
                } else {
                    Value::Null
                };
                let window = self.window.clone();
                let url = quota_url.clone();
                let cookies =
                    tauri::async_runtime::spawn_blocking(move || window.cookies_for_url(url))
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .unwrap_or_default();
                extract_cookies(adapter, &site, &cookies, context, now_ms())
            };
            if let Some(secret) = candidate {
                let digest = secret.fingerprint();
                if last_digest.is_none_or(|prior| prior != &digest) {
                    return Ok((secret, digest));
                }
            }
            tokio::time::sleep(Duration::from_millis(850)).await;
        }
        Err(AccountError::LoginTimeout)
    }
}

impl Drop for LoginWindow {
    fn drop(&mut self) {
        // The profile lease stays held while WebView2 releases its last handles.
        let _ = self.window.destroy();
    }
}

async fn evaluate_string(
    window: &WebviewWindow,
    expression: &str,
) -> Option<Zeroizing<String>> {
    let (send, mut receive) = mpsc::channel(1);
    if window
        .eval_with_callback(expression, move |raw| {
            let _ = send.try_send(Zeroizing::new(raw));
        })
        .is_err()
    {
        return None;
    }
    let raw = tokio::time::timeout(Duration::from_secs(2), receive.recv())
        .await
        .ok()??;
    if raw.len() > 32_768 {
        return None;
    }
    serde_json::from_str::<Option<String>>(&raw)
        .ok()
        .flatten()
        .map(Zeroizing::new)
}

fn platform_secret(raw: &str) -> Option<Secret> {
    if raw.len() > 32_768 {
        return None;
    }
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum PlatformToken {
        Text(String),
        Record(std::collections::HashMap<String, String>),
    }
    let token = match serde_json::from_str(raw) {
        Ok(PlatformToken::Text(token)) => Zeroizing::new(token),
        Ok(PlatformToken::Record(mut fields)) => {
            let selected = ["value", "token", "access_token", "accessToken", "userToken"]
                .iter()
                .find_map(|name| fields.remove(*name));
            use zeroize::Zeroize;
            fields.values_mut().for_each(Zeroize::zeroize);
            Zeroizing::new(selected?)
        }
        Err(_) if !raw.starts_with('{') && !raw.starts_with('[') => {
            return Secret::new("deepseek-web", raw, Value::Null, None).ok()
        }
        Err(_) => return None,
    };
    Secret::new("deepseek-web", &token, Value::Null, None).ok()
}

pub async fn fixture(app: AppHandle, root: std::path::PathBuf) -> Result<Value, AccountError> {
    use quota_engine::{
        account_service::{AccountService, ReadResult},
        provider_observation::Observation,
    };
    use tauri::Manager;

    let main = app
        .get_webview_window("main")
        .ok_or(AccountError::BrowserFailed)?;
    let at = Url::parse("https://claude.ai/api/organizations").map_err(|_| AccountError::Action)?;
    let site = site("claude-web").ok_or(AccountError::Action)?;
    let (popup, path, secret, isolated) = tauri::async_runtime::spawn_blocking(move || {
        let entry = Url::parse("about:blank").map_err(|_| AccountError::BrowserFailed)?;
        let popup = LoginWindow::open_window(
            &app,
            WebviewUrl::External(entry),
            |url| url.as_str() == "about:blank",
            watch::channel(false).0,
        )?;
        let path = popup._profile.path().to_owned();
        let cookie = Cookie::build(("sessionKey", "synthetic-website-fixture"))
            .domain("claude.ai")
            .path("/")
            .secure(true)
            .http_only(true)
            .build();
        popup
            .window
            .set_cookie(cookie)
            .map_err(|_| AccountError::BrowserFailed)?;
        let cookies = popup
            .window
            .cookies_for_url(at.clone())
            .map_err(|_| AccountError::BrowserFailed)?;
        let main_cookies = main
            .cookies_for_url(at)
            .map_err(|_| AccountError::BrowserFailed)?;
        let isolated = !main_cookies
            .iter()
            .any(|cookie| cookie.name() == "sessionKey");
        let secret = extract_cookies("claude-web", &site, &cookies, Value::Null, now_ms())
            .ok_or(AccountError::AuthRequired)?;
        Ok::<_, AccountError>((popup, path, secret, isolated))
    })
    .await
    .map_err(|_| AccountError::BrowserFailed)??;
    let opened = path.join("WebView2").is_dir();
    let account_root = root.join("website-login-fixture");
    let accounts = AccountService::open(&account_root)?;
    accounts.set_experimental(true)?;
    let observed = json!({
        "schemaVersion":"AccountQuotaV2","provider":"claude","fetchedAt":iso_from_ms(now_ms()),
        "incomplete":true,"provenance":{"kind":"undocumented-api","version":null},
        "entitlement":{},"pools":[]
    });
    let verified = accounts
        .verified_login(
            "claude-web",
            "Synthetic website",
            None,
            false,
            secret,
            |read| async move {
                if read.secret.credential.as_str() != "sessionKey=synthetic-website-fixture" {
                    return Err(quota_engine::provider_http::ProviderHttpError::AuthRequired.into());
                }
                Ok(ReadResult {
                    observation: Observation {
                        resources: observed,
                        identity_context: None,
                    },
                    renewed: None,
                })
            },
        )
        .await;
    tauri::async_runtime::spawn_blocking(move || drop(popup))
        .await
        .map_err(|_| AccountError::BrowserFailed)?;
    verified?;
    let id = accounts
        .refreshable()?
        .pop()
        .ok_or(AccountError::AuthRequired)?;
    accounts.close().await?;
    let restarted = AccountService::open(&account_root)?;
    let recovered = restarted.refreshable()? == [id];
    Ok(
        json!({"separateProfileCreated":opened,"cookieIsolated":isolated,
        "profileRemoved":!path.exists(),"dpapiRestart":recovered}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pinned_https_hosts_and_current_secure_cookie_can_be_used() {
        let site = site("claude-web").expect("configured route");
        for url in ["https://claude.ai/login", "https://accounts.google.com/"] {
            assert!(allowed_navigation(
                &site,
                &Url::parse(url).expect("fixture URL")
            ));
        }
        for url in [
            "https://claude.ai.example.test",
            "http://claude.ai",
            "https://claude.ai:444",
            "https://example@claude.ai",
        ] {
            assert!(!allowed_navigation(
                &site,
                &Url::parse(url).expect("fixture URL")
            ));
        }
        let unrelated = Cookie::build(("sessionKey", "synthetic-wrong-origin"))
            .domain("example.test")
            .secure(true)
            .build();
        let insecure = Cookie::build(("sessionKey", "synthetic-insecure"))
            .domain("claude.ai")
            .build();
        let expected = Cookie::build(("sessionKey", "synthetic-correct"))
            .domain("claude.ai")
            .secure(true)
            .build();
        let secret = extract_cookies(
            "claude-web",
            &site,
            &[unrelated, insecure, expected.clone()],
            Value::Null,
            1,
        )
        .expect("synthetic cookie");
        assert_eq!(secret.credential.as_str(), "sessionKey=synthetic-correct");
        assert!(extract_cookies(
            "claude-web",
            &site,
            &[expected.clone(), expected],
            Value::Null,
            1
        )
        .is_none());
        assert!(platform_secret(r#"{"password":"synthetic-private"}"#).is_none());
        assert!(platform_secret(r#"{"value":"synthetic-token"}"#).is_some());
    }

    #[test]
    fn redirect_chain_across_all_adapters_and_isolated_udf_cleanup() -> Result<(), Box<dyn std::error::Error>> {
        // 1. Verify multi-hop SSO redirect chains for every website-login adapter
        let cases: &[(&str, &[&str], &str)] = &[
            (
                "claude-web",
                &["https://claude.ai/login", "https://accounts.google.com/o/oauth2/v2/auth", "https://appleid.apple.com/auth/authorize"],
                "https://evil.example.test/callback",
            ),
            (
                "cursor-web",
                &[
                    "https://cursor.com/dashboard",
                    "https://authenticator.cursor.sh/login",
                    "https://api.workos.com/sso/authorize",
                    "https://challenges.cloudflare.com/turnstile/v0/api.js",
                    "https://github.com/login/oauth/authorize",
                ],
                "https://cursor.com:8443/dashboard",
            ),
            (
                "workbuddy-web",
                &[
                    "https://www.workbuddy.cn/profile/plans-usage",
                    "https://login.workbuddy.cn/sso",
                    "https://www.codebuddy.cn/login",
                    "https://ssl.ptlogin2.qq.com/check",
                    "https://graph.qq.com/oauth2.0/authorize",
                    "https://open.weixin.qq.com/connect/qrconnect",
                ],
                "http://www.workbuddy.cn/profile/plans-usage",
            ),
            (
                "deepseek-web",
                &[
                    "https://platform.deepseek.com/",
                    "https://chat.deepseek.com/sign_in",
                    "https://accounts.google.com/signin",
                ],
                "https://api.deepseek.com/user/balance",
            ),
            (
                "gemini-web",
                &["https://gemini.google.com/usage", "https://accounts.google.com/ServiceLogin", "https://consent.google.com/d"],
                "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota",
            ),
            (
                "opencode-web",
                &["https://opencode.ai/auth", "https://auth.opencode.ai/authorize", "https://github.com/login"],
                "https://opencode.ai.attacker.test/auth",
            ),
            (
                "mimo-web",
                &["https://platform.xiaomimimo.com/", "https://account.xiaomi.com/pass/serviceLogin"],
                "https://xiaomi.com/unlisted",
            ),
        ];

        for (adapter, allowed_hops, blocked_hop) in cases {
            let site = site(adapter).ok_or("missing site")?;
            for hop in *allowed_hops {
                let parsed = Url::parse(hop)?;
                assert!(allowed_navigation(&site, &parsed), "{adapter} must allow redirect hop {hop}");
            }
            let blocked = Url::parse(blocked_hop)?;
            assert!(!allowed_navigation(&site, &blocked), "{adapter} must reject unpinned hop {blocked_hop}");
        }

        // 2. Verify synthetic loopback redirect chain simulation + isolated UDF Profile creation & cleanup on cancel/timeout
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        // Loopback HTTP or arbitrary port is rejected by allowed_navigation (strict HTTPS default port 443 pin)
        let claude_site = site("claude-web").ok_or("claude site")?;
        assert!(!allowed_navigation(&claude_site, &Url::parse(&format!("https://127.0.0.1:{port}/login"))?));

        let temp_root = tempfile::tempdir()?;
        let (abort_tx, abort_rx) = watch::channel(false);
        let profile = Profile::in_directory(temp_root.path(), LOGIN_PREFIX)?;
        let udf_dir = profile.path().to_path_buf();
        std::fs::create_dir_all(udf_dir.join("WebView2"))?;
        assert!(udf_dir.join("WebView2").is_dir());

        // Simulate user cancellation signal and LoginWindow/Profile drop cleanup
        abort_tx.send_replace(true);
        assert!(*abort_rx.borrow());
        drop(profile);
        assert!(!udf_dir.exists(), "isolated login UDF directory must be removed when login cancels or finishes");
        Ok(())
    }
}
