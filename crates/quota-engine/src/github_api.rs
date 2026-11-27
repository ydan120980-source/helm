use crate::{provider_http::ProviderHttp, provider_vault::wipe};
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, Method, RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use usage_engine::time::now_ms;
use zeroize::{Zeroize, Zeroizing};

const API: &str = "https://api.github.com";
const GITHUB: &str = "https://github.com";
pub const DEVICE_PAGE: &str = "https://github.com/login/device";
pub const TOKEN_CREATE_PAGE: &str = "https://github.com/settings/tokens/new?description=Helm&scopes=repo,read:user";
pub const FINE_GRAINED_TOKEN_PAGE: &str = "https://github.com/settings/personal-access-tokens/new";
const MAX_BODY: usize = 4 * 1024 * 1024;
const FAILED: &str = "GITHUB_REQUEST_FAILED";
pub const AUTH_REQUIRED: &str = "GITHUB_AUTH_REQUIRED";
pub const REPOSITORY_INVALID: &str = "GITHUB_REPOSITORY_INVALID";
pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub token: String,
    pub refresh_token: Option<String>,
    pub expires_at: Option<i64>,
}

impl Drop for Token {
    fn drop(&mut self) {
        self.token.zeroize();
        self.refresh_token.zeroize();
    }
}

pub struct Device {
    pub code: Zeroizing<String>,
    pub user_code: String,
    pub expires_in: u64,
    pub interval: u64,
}

pub enum Poll {
    Pending,
    SlowDown,
    Authorized(Token),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub login: String,
    pub name: Option<String>,
    pub avatar: Option<String>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub html_url: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RepoSummary {
    pub full_name: String,
    pub private: bool,
    pub default_branch: Option<String>,
    pub description: Option<String>,
    pub html_url: Option<String>,
    pub pushed_at: Option<String>,
    pub open_issues_count: u64,
    pub can_push: bool,
    pub owner_matches: bool,
}

pub struct GithubApi {
    client_id: Option<String>,
    http: ProviderHttp,
}

fn ascii(value: &str, min: usize, max: usize, extra: &[u8]) -> bool {
    (min..=max).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
}

fn token(value: &str) -> bool {
    ascii(value, 8, 1024, b"_-")
}

pub fn owned_repository(repository: &str, login: &str) -> bool {
    repository.split_once('/').is_some_and(|(owner, name)| {
        ascii(owner, 1, 39, b"-")
            && owner.eq_ignore_ascii_case(login)
            && !name.starts_with('.')
            && ascii(name, 1, 100, b"_.-")
    })
}

pub fn install_url(slug: &str) -> Option<String> {
    ((1..=100).contains(&slug.len())
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    .then(|| format!("{GITHUB}/apps/{slug}/installations/new"))
}

pub fn valid_repo_slug(repository: &str) -> bool {
    repository.split_once('/').is_some_and(|(owner, name)| {
        ascii(owner, 1, 39, b"-")
            && !name.starts_with('.')
            && !matches!(name, "." | "..")
            && ascii(name, 1, 100, b"_.-")
    })
}

pub fn openable(value: &str, install: Option<&str>) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    let canonical = url.as_str();
    let repo_page = url
        .path()
        .strip_prefix('/')
        .is_some_and(|rest| {
            !rest.contains("..")
                && rest.split('/').count() == 2
                && valid_repo_slug(rest)
                && url.query().is_none()
        });
    url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.username().is_empty()
        && url.password().is_none()
        && (matches!(
            canonical,
            DEVICE_PAGE
                | TOKEN_CREATE_PAGE
                | FINE_GRAINED_TOKEN_PAGE
                | "https://github.com/settings/installations"
                | "https://github.com/settings/tokens"
        ) || install == Some(canonical)
            || canonical.starts_with(crate::release_repo::current().releases_base.as_str())
            || repo_page)
}

struct Body {
    status: u16,
    headers: header::HeaderMap,
    bytes: Zeroizing<Vec<u8>>,
}

impl Body {
    fn json(&self) -> Result<Value> {
        serde_json::from_slice(&self.bytes).map_err(|_| FAILED)
    }
}

async fn send(request: RequestBuilder, allowed: &[u16], limit: usize) -> Result<Body> {
    let mut response = request
        .timeout(Duration::from_secs(15))
        .header(header::USER_AGENT, "Agent-Usage-Quota")
        .send()
        .await
        .map_err(|_| "GITHUB_OFFLINE")?;
    let status = response.status().as_u16();
    let headers = response.headers().clone();
    if !response.status().is_success() && !allowed.contains(&status) {
        return Err(match status {
            401 => AUTH_REQUIRED,
            429 => "GITHUB_RATE_LIMITED",
            403 if headers.contains_key("retry-after")
                || headers
                    .get("x-ratelimit-remaining")
                    .is_some_and(|h| h == "0") =>
            {
                "GITHUB_RATE_LIMITED"
            }
            403 | 404 => "GITHUB_FORBIDDEN",
            409 => "GITHUB_SYNC_CONFLICT",
            _ => FAILED,
        });
    }
    let mut bytes = Zeroizing::new(Vec::new());
    if status != 404 {
        if response
            .content_length()
            .is_some_and(|size| size > limit as u64)
        {
            return Err(FAILED);
        }
        while let Some(chunk) = response.chunk().await.map_err(|_| FAILED)? {
            if chunk.len() > limit - bytes.len() {
                return Err(FAILED);
            }
            bytes.extend_from_slice(&chunk);
        }
    }
    Ok(Body {
        status,
        headers,
        bytes,
    })
}

fn parse_token(value: &Value) -> Result<Token> {
    let access = value["access_token"]
        .as_str()
        .filter(|value| token(value))
        .ok_or(FAILED)?;
    let (expires_at, refresh_token) = if value["expires_in"].is_null() {
        (None, None)
    } else {
        let lifetime = value["expires_in"]
            .as_i64()
            .filter(|v| (1..=86_400).contains(v))
            .ok_or(FAILED)?;
        let refresh = value["refresh_token"]
            .as_str()
            .filter(|value| token(value))
            .ok_or(FAILED)?;
        (Some(now_ms() + lifetime * 1000), Some(refresh.to_owned()))
    };
    Ok(Token {
        token: access.to_owned(),
        refresh_token,
        expires_at,
    })
}

impl GithubApi {
    pub fn new(client_id: String) -> Result<Self> {
        if !ascii(&client_id, 8, 128, b"_.-") {
            return Err("GITHUB_NOT_CONFIGURED");
        }
        let http = ProviderHttp::new().map_err(|_| FAILED)?;
        Ok(Self {
            client_id: Some(client_id),
            http,
        })
    }

    pub fn new_direct() -> Result<Self> {
        let http = ProviderHttp::new().map_err(|_| FAILED)?;
        Ok(Self {
            client_id: None,
            http,
        })
    }

    pub fn has_device_flow(&self) -> bool {
        self.client_id.is_some()
    }

    fn api_optional(
        &self,
        method: Method,
        url: Url,
        credential: Option<&str>,
        accept: &str,
    ) -> Result<RequestBuilder> {
        let mut req = self
            .http
            .client
            .request(method, url)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header(header::ACCEPT, accept);
        if let Some(cred) = credential {
            if !token(cred) {
                return Err(AUTH_REQUIRED);
            }
            req = req.bearer_auth(cred);
        }
        Ok(req)
    }

    async fn get_optional(&self, path: &str, credential: Option<&str>, accept: &str) -> Result<Body> {
        let url = Url::parse(&format!("{API}{path}")).map_err(|_| FAILED)?;
        send(self.api_optional(Method::GET, url, credential, accept)?, &[], MAX_BODY).await
    }

    fn api(
        &self,
        method: Method,
        path: &str,
        credential: &str,
        accept: &str,
    ) -> Result<RequestBuilder> {
        if !token(credential) {
            return Err(AUTH_REQUIRED);
        }
        Ok(self
            .http
            .client
            .request(method, format!("{API}{path}"))
            .bearer_auth(credential)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header(header::ACCEPT, accept))
    }

    async fn get(&self, path: &str, credential: &str) -> Result<Body> {
        send(
            self.api(Method::GET, path, credential, "application/json")?,
            &[],
            MAX_BODY,
        )
        .await
    }

    async fn oauth<T>(
        &self,
        path: &str,
        extra: &[(&str, &str)],
        parse: impl FnOnce(&Value) -> Result<T>,
    ) -> Result<T> {
        let client_id = self.client_id.as_deref().ok_or("GITHUB_NOT_CONFIGURED")?;
        let mut fields = vec![("client_id", client_id)];
        fields.extend_from_slice(extra);
        let response = send(
            self.http
                .client
                .post(format!("{GITHUB}{path}"))
                .header(header::ACCEPT, "application/json")
                .form(&fields),
            &[400],
            64 * 1024,
        )
        .await?;
        let mut json = response.json()?;
        let result = parse(&json);
        wipe(&mut json);
        result
    }

    pub async fn start_device(&self) -> Result<Device> {
        self.oauth(
            "/login/device/code",
            &[("scope", "offline_access")],
            |row| {
                let code = row["device_code"]
                    .as_str()
                    .filter(|value| token(value))
                    .ok_or(FAILED)?;
                let user_code = row["user_code"]
                    .as_str()
                    .filter(|code| {
                        code.len() == 9
                            && code.bytes().enumerate().all(|(i, b)| {
                                if i == 4 {
                                    b == b'-'
                                } else {
                                    b.is_ascii_uppercase() || b.is_ascii_digit()
                                }
                            })
                    })
                    .ok_or(FAILED)?;
                if row["verification_uri"] != DEVICE_PAGE {
                    return Err(FAILED);
                }
                Ok(Device {
                    code: Zeroizing::new(code.to_owned()),
                    user_code: user_code.to_owned(),
                    expires_in: row["expires_in"]
                        .as_u64()
                        .filter(|n| (1..=3600).contains(n))
                        .ok_or(FAILED)?,
                    interval: row["interval"]
                        .as_u64()
                        .filter(|n| (1..=60).contains(n))
                        .ok_or(FAILED)?,
                })
            },
        )
        .await
    }

    pub async fn poll_device(&self, device: &Device) -> Result<Poll> {
        self.oauth(
            "/login/oauth/access_token",
            &[
                ("device_code", device.code.as_str()),
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ],
            |row| match row["error"].as_str() {
                Some("authorization_pending") => Ok(Poll::Pending),
                Some("slow_down") => Ok(Poll::SlowDown),
                Some("access_denied") => Err("GITHUB_DENIED"),
                Some("expired_token") => Err("GITHUB_CODE_EXPIRED"),
                _ => parse_token(row).map(Poll::Authorized),
            },
        )
        .await
    }

    pub async fn refresh(&self, credential: &str) -> Result<Token> {
        if !token(credential) {
            return Err(AUTH_REQUIRED);
        }
        self.oauth(
            "/login/oauth/access_token",
            &[
                ("refresh_token", credential),
                ("grant_type", "refresh_token"),
            ],
            |row| match row["error"].as_str() {
                Some(
                    "bad_refresh_token"
                    | "invalid_grant"
                    | "expired_token"
                    | "invalid_refresh_token",
                ) => Err(AUTH_REQUIRED),
                _ => parse_token(row),
            },
        )
        .await
    }

    pub async fn user(&self, credential: &str) -> Result<User> {
        let value = self.get("/user", credential).await?.json()?;
        let login = value["login"]
            .as_str()
            .filter(|name| ascii(name, 1, 39, b"-"))
            .ok_or(FAILED)?;
        let html_url = value["html_url"]
            .as_str()
            .filter(|u| u.starts_with("https://github.com/"))
            .map(str::to_owned);
        Ok(User {
            login: login.to_owned(),
            name: value["name"]
                .as_str()
                .map(|name| name.chars().take(120).collect()),
            avatar: self.avatar(&value["avatar_url"]).await,
            bio: value["bio"]
                .as_str()
                .map(|b| b.trim().chars().take(160).collect::<String>())
                .filter(|b| !b.is_empty()),
            html_url,
        })
    }

    async fn avatar(&self, value: &Value) -> Option<String> {
        let mut url = Url::parse(value.as_str()?).ok()?;
        let id = url.path().strip_prefix("/u/")?;
        if url.scheme() != "https"
            || url.host_str() != Some("avatars.githubusercontent.com")
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
            || !ascii(id, 1, 24, b"")
            || !id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        url.set_query(Some("s=96"));
        let response = send(
            self.http
                .client
                .get(url)
                .header(header::ACCEPT, "image/png,image/jpeg,image/webp"),
            &[],
            192 * 1024,
        )
        .await
        .ok()?;
        let mime = response.headers.get(header::CONTENT_TYPE)?.to_str().ok()?;
        (!response.bytes.is_empty() && matches!(mime, "image/png" | "image/jpeg" | "image/webp"))
            .then(|| format!("data:{mime};base64,{}", STANDARD.encode(&response.bytes)))
    }

    async fn page(
        &self,
        path: &str,
        key: &str,
        page: u16,
        credential: &str,
    ) -> Result<(Vec<Value>, bool)> {
        let response = self
            .get(&format!("{path}?per_page=100&page={page}"), credential)
            .await?;
        let next = response
            .headers
            .get(header::LINK)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(',')
                    .any(|item| item.trim_end().ends_with("rel=\"next\""))
            });
        let mut value = response.json()?;
        match value[key].take() {
            Value::Array(rows) if rows.len() <= 100 => Ok((rows, next)),
            _ => Err(FAILED),
        }
    }

    pub async fn catalog_repositories(
        &self,
        credential: &str,
        login: &str,
    ) -> Result<(Vec<String>, Vec<RepoSummary>)> {
        // First try /user/repos (works for PAT, fine-grained PAT, gh CLI OAuth, and OAuth apps).
        // Fall back to /user/installations if /user/repos returns empty for a GitHub App token.
        let mut private_sync = Vec::new();
        let mut catalog = Vec::new();
        for page in 1..=5 {
            let response = self
                .get(
                    &format!(
                        "/user/repos?affiliation=owner,collaborator&sort=pushed&direction=desc&per_page=100&page={page}"
                    ),
                    credential,
                )
                .await;
            let Ok(body) = response else {
                if page == 1 {
                    let fallback = self.repositories(credential, login).await?;
                    let summaries = fallback
                        .iter()
                        .map(|name| RepoSummary {
                            full_name: name.clone(),
                            private: true,
                            default_branch: None,
                            description: None,
                            html_url: Some(format!("{GITHUB}/{name}")),
                            pushed_at: None,
                            open_issues_count: 0,
                            can_push: true,
                            owner_matches: true,
                        })
                        .collect();
                    return Ok((fallback, summaries));
                }
                break;
            };
            let next = body
                .headers
                .get(header::LINK)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(',')
                        .any(|item| item.trim_end().ends_with("rel=\"next\""))
                });
            let Ok(Value::Array(rows)) = body.json() else {
                break;
            };
            for repo in rows {
                let Some(full_name) = repo["full_name"].as_str().filter(|n| valid_repo_slug(n))
                else {
                    continue;
                };
                if catalog
                    .iter()
                    .any(|item: &RepoSummary| item.full_name.eq_ignore_ascii_case(full_name))
                {
                    continue;
                }
                let is_private = repo["private"] == true;
                let can_push = repo["permissions"]["push"] == true
                    && repo["archived"] != true
                    && repo["disabled"] != true;
                let owner_matches = owned_repository(full_name, login);
                if is_private && can_push && owner_matches {
                    private_sync.push(full_name.to_owned());
                }
                catalog.push(RepoSummary {
                    full_name: full_name.to_owned(),
                    private: is_private,
                    default_branch: repo["default_branch"].as_str().map(str::to_owned),
                    description: repo["description"]
                        .as_str()
                        .map(|d| d.trim().chars().take(160).collect::<String>())
                        .filter(|d| !d.is_empty()),
                    html_url: Some(format!("{GITHUB}/{full_name}")),
                    pushed_at: repo["pushed_at"].as_str().map(str::to_owned),
                    open_issues_count: repo["open_issues_count"].as_u64().unwrap_or(0),
                    can_push,
                    owner_matches,
                });
                if catalog.len() >= 200 {
                    return Ok((private_sync, catalog));
                }
            }
            if !next {
                break;
            }
        }
        if private_sync.is_empty() && catalog.is_empty() {
            if let Ok(fallback) = self.repositories(credential, login).await {
                let summaries = fallback
                    .iter()
                    .map(|name| RepoSummary {
                        full_name: name.clone(),
                        private: true,
                        default_branch: None,
                        description: None,
                        html_url: Some(format!("{GITHUB}/{name}")),
                        pushed_at: None,
                        open_issues_count: 0,
                        can_push: true,
                        owner_matches: true,
                    })
                    .collect();
                return Ok((fallback, summaries));
            }
        }
        Ok((private_sync, catalog))
    }

    pub async fn create_private_repository(
        &self,
        credential: &str,
        login: &str,
        name: &str,
    ) -> Result<String> {
        let clean = name.trim();
        if !ascii(clean, 1, 100, b"_.-") || clean.starts_with('.') || matches!(clean, "." | "..") {
            return Err(REPOSITORY_INVALID);
        }
        let body = json!({
            "name": clean,
            "description": "Helm private usage sync repository",
            "private": true,
            "auto_init": true,
        });
        let response = send(
            self.api(Method::POST, "/user/repos", credential, "application/vnd.github+json")?
                .header(header::CONTENT_TYPE, "application/json")
                .body(usage_engine::js_json::stringify(&body)),
            &[],
            MAX_BODY,
        )
        .await?;
        let created = response.json()?;
        let full_name = created["full_name"]
            .as_str()
            .filter(|n| owned_repository(n, login))
            .ok_or(FAILED)?;
        Ok(full_name.to_owned())
    }

    pub async fn repo_overview(&self, credential: &str, repository: &str) -> Result<Value> {
        if !valid_repo_slug(repository) {
            return Err(REPOSITORY_INVALID);
        }
        let repo = self.get(&format!("/repos/{repository}"), credential).await?.json()?;
        let branches: Vec<String> = self
            .get(&format!("/repos/{repository}/branches?per_page=15"), credential)
            .await
            .ok()
            .and_then(|b| b.json().ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|b| b["name"].as_str().map(str::to_owned))
            .collect();
        let commits: Vec<Value> = self
            .get(&format!("/repos/{repository}/commits?per_page=8"), credential)
            .await
            .ok()
            .and_then(|b| b.json().ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|c| {
                let sha = c["sha"].as_str()?;
                let short = &sha[..sha.len().min(7)];
                let msg = c["commit"]["message"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(100)
                    .collect::<String>();
                let date = c["commit"]["committer"]["date"].as_str().map(str::to_owned);
                let author = c["commit"]["author"]["name"].as_str().map(str::to_owned);
                Some(json!({ "sha": short, "message": msg, "date": date, "author": author }))
            })
            .collect();
        let releases: Vec<Value> = self
            .get(&format!("/repos/{repository}/releases?per_page=5"), credential)
            .await
            .ok()
            .and_then(|b| b.json().ok())
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter_map(|r| {
                let tag = r["tag_name"].as_str()?;
                Some(json!({
                    "tag": tag,
                    "name": r["name"].as_str(),
                    "prerelease": r["prerelease"] == true,
                    "draft": r["draft"] == true,
                    "publishedAt": r["published_at"].as_str(),
                }))
            })
            .collect();
        Ok(json!({
            "fullName": repo["full_name"].as_str().unwrap_or(repository),
            "private": repo["private"] == true,
            "defaultBranch": repo["default_branch"].as_str(),
            "description": repo["description"].as_str(),
            "htmlUrl": format!("{GITHUB}/{repository}"),
            "pushedAt": repo["pushed_at"].as_str(),
            "openIssuesCount": repo["open_issues_count"].as_u64().unwrap_or(0),
            "stargazersCount": repo["stargazers_count"].as_u64().unwrap_or(0),
            "canPush": repo["permissions"]["push"] == true,
            "branches": branches,
            "commits": commits,
            "releases": releases,
        }))
    }

    pub async fn search_repositories(
        &self,
        credential: Option<&str>,
        query: &str,
        sort: Option<&str>,
        page: u32,
    ) -> Result<Value> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.len() > 256 {
            return Err(REPOSITORY_INVALID);
        }
        // Accept direct GitHub URL or owner/repo slug for instant exact lookup.
        let direct_slug = parse_direct_repo_slug(trimmed);
        if let Some(slug) = direct_slug {
            if let Ok(body) = self
                .get_optional(&format!("/repos/{slug}"), credential, "application/vnd.github+json")
                .await
            {
                if let Ok(repo) = body.json() {
                    if let Some(item) = map_search_repo(&repo) {
                        return Ok(json!({
                            "totalCount": 1,
                            "items": [item],
                        }));
                    }
                }
            }
        }
        let mut params = vec![
            ("q", trimmed.to_owned()),
            ("per_page", "20".to_owned()),
            ("page", page.clamp(1, 20).to_string()),
        ];
        if let Some(s) = sort.filter(|s| matches!(*s, "stars" | "updated" | "forks")) {
            params.push(("sort", s.to_owned()));
        }
        let url = Url::parse_with_params(&format!("{API}/search/repositories"), &params)
            .map_err(|_| FAILED)?;
        let body = send(
            self.api_optional(Method::GET, url, credential, "application/vnd.github+json")?,
            &[],
            MAX_BODY,
        )
        .await?;
        let data = body.json()?;
        let total = data["total_count"].as_u64().unwrap_or(0);
        let items: Vec<Value> = data["items"]
            .as_array()
            .map(|rows| rows.iter().filter_map(map_search_repo).collect())
            .unwrap_or_default();
        Ok(json!({
            "totalCount": total,
            "items": items,
        }))
    }

    pub async fn inspect_remote_repo(
        &self,
        credential: Option<&str>,
        repository: &str,
    ) -> Result<Value> {
        if !valid_repo_slug(repository) {
            return Err(REPOSITORY_INVALID);
        }
        let repo_path = format!("/repos/{repository}");
        let lang_path = format!("/repos/{repository}/languages");
        let head_tree_path = format!("/repos/{repository}/git/trees/HEAD?recursive=1");
        let readme_path = format!("/repos/{repository}/readme");

        // Fire all 4 independent GitHub API requests in parallel (single RTT, minimal API quota).
        let (repo_res, lang_res, tree_res, readme_res) = tokio::join!(
            self.get_optional(&repo_path, credential, "application/vnd.github+json"),
            self.get_optional(&lang_path, credential, "application/vnd.github+json"),
            self.get_optional(&head_tree_path, credential, "application/vnd.github+json"),
            self.get_optional(&readme_path, credential, "application/vnd.github.raw+json"),
        );

        let repo = repo_res?.json()?;
        let default_branch = repo["default_branch"]
            .as_str()
            .filter(|b| !b.is_empty())
            .unwrap_or("main");

        let lang_val = lang_res
            .ok()
            .and_then(|b| b.json().ok())
            .unwrap_or(Value::Null);
        let languages = map_languages(&lang_val);

        let mut tree_val = tree_res
            .ok()
            .and_then(|b| b.json().ok())
            .unwrap_or(Value::Null);
        if tree_val["tree"].as_array().is_none() {
            tree_val = self
                .get_optional(
                    &format!("/repos/{repository}/git/trees/{default_branch}?recursive=1"),
                    credential,
                    "application/vnd.github+json",
                )
                .await
                .ok()
                .and_then(|b| b.json().ok())
                .unwrap_or(Value::Null);
        }
        let (tree, stack_hints, total_entries, truncated_tree) = build_remote_tree(&tree_val);

        let readme = match readme_res {
            Ok(body) => {
                let text = String::from_utf8_lossy(&body.bytes);
                let limited: String = text.chars().take(131_072).collect();
                Some(limited)
            }
            Err(_) => None,
        };

        let topics: Vec<String> = repo["topics"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .take(12)
                    .collect()
            })
            .unwrap_or_default();

        Ok(json!({
            "fullName": repo["full_name"].as_str().unwrap_or(repository),
            "description": repo["description"].as_str(),
            "homepage": repo["homepage"].as_str().filter(|s| !s.trim().is_empty()),
            "htmlUrl": format!("{GITHUB}/{repository}"),
            "defaultBranch": default_branch,
            "private": repo["private"] == true,
            "archived": repo["archived"] == true,
            "stargazersCount": repo["stargazers_count"].as_u64().unwrap_or(0),
            "forksCount": repo["forks_count"].as_u64().unwrap_or(0),
            "openIssuesCount": repo["open_issues_count"].as_u64().unwrap_or(0),
            "license": repo["license"]["spdx_id"].as_str().filter(|s| *s != "NOASSERTION"),
            "topics": topics,
            "pushedAt": repo["pushed_at"].as_str(),
            "createdAt": repo["created_at"].as_str(),
            "languages": languages,
            "stackHints": stack_hints,
            "tree": tree,
            "totalTreeEntries": total_entries,
            "truncatedTree": truncated_tree,
            "readme": readme,
        }))
    }

    pub async fn remote_file(
        &self,
        credential: Option<&str>,
        repository: &str,
        file_path: &str,
    ) -> Result<Value> {
        if !valid_repo_slug(repository) {
            return Err(REPOSITORY_INVALID);
        }
        let clean = file_path.trim().trim_start_matches('/');
        if clean.is_empty()
            || clean.len() > 260
            || clean.contains("..")
            || clean.contains('\\')
            || clean.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(REPOSITORY_INVALID);
        }
        let mut url = Url::parse(&format!("{API}/repos/{repository}/contents")).map_err(|_| FAILED)?;
        if let Ok(mut segs) = url.path_segments_mut() {
            for seg in clean.split('/') {
                if !seg.is_empty() {
                    segs.push(seg);
                }
            }
        }
        let body = send(
            self.api_optional(Method::GET, url, credential, "application/vnd.github.raw+json")?,
            &[],
            256 * 1024,
        )
        .await?;
        let text = String::from_utf8_lossy(&body.bytes);
        let truncated = text.chars().count() > 65_536;
        let content: String = text.chars().take(65_536).collect();
        Ok(json!({
            "path": clean,
            "content": content,
            "truncated": truncated,
        }))
    }

    pub async fn repositories(&self, credential: &str, login: &str) -> Result<Vec<String>> {
        let mut matches = Vec::new();
        for page in 1..=100 {
            let (installs, next) = self
                .page("/user/installations", "installations", page, credential)
                .await?;
            for install in installs {
                let Some(id) = install["id"].as_u64().filter(|id| *id > 0) else {
                    continue;
                };
                if !install["suspended_at"].is_null()
                    || !same(&install["account"]["login"], login)
                    || install["permissions"]["contents"] != "write"
                {
                    continue;
                }
                for repo_page in 1..=100 {
                    let (rows, next) = self
                        .page(
                            &format!("/user/installations/{id}/repositories"),
                            "repositories",
                            repo_page,
                            credential,
                        )
                        .await?;
                    for repo in rows {
                        if !private_writable(&repo) {
                            continue;
                        }
                        if let Some(name) = repo["full_name"]
                            .as_str()
                            .filter(|name| owned_repository(name, login))
                        {
                            if !matches
                                .iter()
                                .any(|held: &String| held.eq_ignore_ascii_case(name))
                            {
                                matches.push(name.to_owned());
                                if matches.len() == 500 {
                                    return Ok(matches);
                                }
                            }
                        }
                    }
                    if !next {
                        break;
                    }
                }
            }
            if !next {
                break;
            }
        }
        Ok(matches)
    }

    pub async fn put(
        &self,
        credential: &str,
        login: &str,
        repository: &str,
        id: uuid::Uuid,
        payload: &str,
    ) -> Result<()> {
        if !owned_repository(repository, login) {
            return Err(REPOSITORY_INVALID);
        }
        let base = format!("/repos/{repository}");
        let repo = self.get(&base, credential).await?.json()?;
        if !private_writable(&repo)
            || !same(&repo["owner"]["login"], login)
            || !same(&repo["full_name"], repository)
        {
            return Err(REPOSITORY_INVALID);
        }
        let path = format!("agent-usage/{id}.json");
        let route = format!("{base}/contents/{path}");
        let previous = send(
            self.api(
                Method::GET,
                &route,
                credential,
                "application/vnd.github.object+json",
            )?,
            &[404],
            MAX_BODY,
        )
        .await?;
        let mut payload = json!({"message": "Sync Agent Usage daily totals", "content": STANDARD.encode(payload)});
        if previous.status != 404 {
            let file = previous.json()?;
            let sha = file["sha"].as_str().filter(|sha| {
                sha.len() == 40
                    && sha
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            });
            if file["type"] != "file" || file["path"] != path || sha.is_none() {
                return Err("GITHUB_SYNC_CONFLICT");
            }
            payload["sha"] = json!(sha);
        }
        send(
            self.api(Method::PUT, &route, credential, "application/json")?
                .header(header::CONTENT_TYPE, "application/json")
                .body(usage_engine::js_json::stringify(&payload)),
            &[],
            MAX_BODY,
        )
        .await?;
        Ok(())
    }
}

fn same(field: &Value, value: &str) -> bool {
    field
        .as_str()
        .is_some_and(|field| field.eq_ignore_ascii_case(value))
}

fn private_writable(row: &Value) -> bool {
    row["private"] == true
        && row["archived"] != true
        && row["disabled"] != true
        && row["permissions"]["push"] == true
}

fn parse_direct_repo_slug(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_end_matches('/');
    if valid_repo_slug(trimmed) {
        return Some(trimmed.to_owned());
    }
    let url = Url::parse(trimmed).ok()?;
    if url.scheme() != "https" || url.host_str() != Some("github.com") {
        return None;
    }
    let segs: Vec<&str> = url.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 2 {
        return None;
    }
    let repo_name = segs[1].strip_suffix(".git").unwrap_or(segs[1]);
    let slug = format!("{}/{repo_name}", segs[0]);
    valid_repo_slug(&slug).then_some(slug)
}

fn map_search_repo(repo: &Value) -> Option<Value> {
    let full_name = repo["full_name"].as_str().filter(|n| valid_repo_slug(n))?;
    let topics: Vec<String> = repo["topics"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .take(6)
                .collect()
        })
        .unwrap_or_default();
    Some(json!({
        "fullName": full_name,
        "description": repo["description"]
            .as_str()
            .map(|d| d.trim().chars().take(200).collect::<String>())
            .filter(|d| !d.is_empty()),
        "htmlUrl": format!("{GITHUB}/{full_name}"),
        "defaultBranch": repo["default_branch"].as_str(),
        "language": repo["language"].as_str(),
        "stargazersCount": repo["stargazers_count"].as_u64().unwrap_or(0),
        "forksCount": repo["forks_count"].as_u64().unwrap_or(0),
        "openIssuesCount": repo["open_issues_count"].as_u64().unwrap_or(0),
        "topics": topics,
        "license": repo["license"]["spdx_id"].as_str().filter(|s| *s != "NOASSERTION"),
        "private": repo["private"] == true,
        "pushedAt": repo["pushed_at"].as_str(),
        "ownerLogin": repo["owner"]["login"].as_str(),
    }))
}

fn map_languages(value: &Value) -> Vec<Value> {
    let Some(map) = value.as_object() else {
        return Vec::new();
    };
    let mut pairs: Vec<(&str, u64)> = map
        .iter()
        .filter_map(|(k, v)| v.as_u64().filter(|&n| n > 0).map(|n| (k.as_str(), n)))
        .collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1));
    let total: u64 = pairs.iter().map(|(_, n)| *n).sum();
    if total == 0 {
        return Vec::new();
    }
    pairs
        .into_iter()
        .take(8)
        .map(|(name, bytes)| {
            json!({
                "name": name,
                "bytes": bytes,
                "share": (bytes as f64) / (total as f64),
            })
        })
        .collect()
}

fn build_remote_tree(value: &Value) -> (Vec<Value>, Vec<String>, usize, bool) {
    let Some(entries) = value["tree"].as_array() else {
        return (Vec::new(), Vec::new(), 0, false);
    };
    let total = entries.len();
    let truncated = value["truncated"] == true || total > 500;
    let mut hints = Vec::<String>::new();
    let mut add_hint = |label: &str| {
        if !hints.iter().any(|h| h == label) {
            hints.push(label.to_owned());
        }
    };

    #[derive(Default)]
    struct Node {
        is_dir: bool,
        file_count: usize,
        children: std::collections::BTreeMap<String, Node>,
    }

    let mut root = Node { is_dir: true, ..Default::default() };
    for entry in entries.iter().take(500) {
        let Some(path) = entry["path"].as_str() else {
            continue;
        };
        let is_dir = entry["type"].as_str() == Some("tree");
        let lower = path.to_ascii_lowercase();
        if lower == "cargo.toml" || lower.ends_with("/cargo.toml") {
            add_hint("Rust / Cargo");
        } else if lower == "package.json" {
            add_hint("Node.js / npm");
        } else if lower == "pyproject.toml" || lower == "requirements.txt" {
            add_hint("Python");
        } else if lower == "go.mod" {
            add_hint("Go");
        } else if lower.contains("tauri.conf.json") {
            add_hint("Tauri");
        } else if lower.starts_with("next.config.") {
            add_hint("Next.js");
        } else if lower.starts_with("vite.config.") {
            add_hint("Vite");
        } else if lower == "dockerfile" || lower == "docker-compose.yml" {
            add_hint("Docker");
        } else if lower.starts_with(".github/workflows/") {
            add_hint("GitHub Actions");
        }
        let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if segs.is_empty() || segs.len() > 3 {
            // Still increment top-level directory counts for deeper files.
            if !is_dir && !segs.is_empty() {
                let top = root.children.entry(segs[0].to_owned()).or_insert_with(|| Node { is_dir: true, ..Default::default() });
                top.is_dir = true;
                top.file_count += 1;
            }
            continue;
        }
        let mut cursor = &mut root;
        for (idx, seg) in segs.iter().enumerate() {
            let last = idx + 1 == segs.len();
            let entry_node = cursor.children.entry((*seg).to_owned()).or_default();
            if !last || is_dir {
                entry_node.is_dir = true;
            }
            if !is_dir {
                entry_node.file_count += 1;
            }
            cursor = entry_node;
        }
    }

    fn to_json(node: &Node, prefix: &str) -> Vec<Value> {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for (name, child) in &node.children {
            let full = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if child.is_dir {
                dirs.push(json!({
                    "name": name,
                    "path": full,
                    "kind": "dir",
                    "fileCount": child.file_count,
                    "children": to_json(child, &full),
                }));
            } else {
                files.push(json!({
                    "name": name,
                    "path": full,
                    "kind": "file",
                }));
            }
        }
        dirs.extend(files);
        dirs
    }

    (to_json(&root, ""), hints, total, truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_sync_targets_and_external_links_are_fixed() {
        assert!(owned_repository("Example-user/usage.data", "example-user"));
        for invalid in [
            "example-user/..",
            "example-user/a/b",
            "another-user/usage",
            "example-user/a%2fb",
        ] {
            assert!(!owned_repository(invalid, "example-user"));
        }
        assert!(openable(DEVICE_PAGE, None));
        assert!(openable(
            "https://github.com/ydan120980-source/helm/releases/tag/v1",
            None
        ));
        for invalid in [
            "https://github.com/login/device/x",
            "https://login@github.com/login/device",
            "https://github.com/other/project/releases/tag/v1",
            "https://github.com.evil.invalid/login/device",
        ] {
            assert!(!openable(invalid, None));
        }
        assert!(private_writable(
            &json!({"private": true, "permissions": {"push": true}})
        ));
        assert!(!private_writable(
            &json!({"private": true, "archived": true, "permissions": {"push": true}})
        ));
        assert!(!private_writable(
            &json!({"private": false, "permissions": {"push": true}})
        ));
    }

    #[test]
    fn device_access_tokens_require_the_matching_renewal_fields() -> Result<()> {
        assert!(parse_token(&json!({"access_token":"invalid header\r\n"})).is_err());
        assert!(parse_token(&json!({"access_token":"fake-token", "expires_in": 3600})).is_err());
        let token = parse_token(
            &json!({"access_token":"fake-token", "refresh_token":"fake-refresh", "expires_in": 3600}),
        )?;
        assert!(token.expires_at.is_some_and(|expires| expires > now_ms()));
        assert_eq!(token.refresh_token.as_deref(), Some("fake-refresh"));
        Ok(())
    }
}
