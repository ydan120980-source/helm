use super::board_state::count_pr_checks;
use super::paths::{first_remote_url, now_iso, parse_git_remote_repo, run_cli};
use super::state_db::{
    NewWorkspaceEvent, PrCheckRecord, PrFactRecord, PrReviewThreadRecord, WorkspaceStateDb,
};
use chrono::DateTime;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

const GITHUB_COOLDOWN_SECS: i64 = 60;
const GH_AUTH_OK_TTL: Duration = Duration::from_secs(60);
const GH_AUTH_FAIL_TTL: Duration = Duration::from_secs(10);

#[derive(Clone)]
struct CachedGhAuth {
    checked_at: Instant,
    login: Option<String>,
    missing_cli: bool,
}

static GH_AUTH_CACHE: LazyLock<Mutex<Option<CachedGhAuth>>> = LazyLock::new(|| Mutex::new(None));

fn resolve_gh_auth(root: &Path, force: bool) -> (Option<String>, bool) {
    if !force {
        if let Ok(guard) = GH_AUTH_CACHE.lock() {
            if let Some(ref cached) = *guard {
                let ttl = if cached.login.is_some() {
                    GH_AUTH_OK_TTL
                } else {
                    GH_AUTH_FAIL_TTL
                };
                if cached.checked_at.elapsed() < ttl {
                    return (cached.login.clone(), cached.missing_cli);
                }
            }
        }
    }
    let auth = run_cli("gh", &["auth", "status"], Some(root));
    let combined = format!("{}\n{}", auth.stdout, auth.stderr);
    let login = auth.ok.then(|| extract_gh_login(&combined)).flatten();
    let missing_cli = !auth.ok && auth.stdout.trim().is_empty() && auth.stderr.trim().is_empty();
    if let Ok(mut guard) = GH_AUTH_CACHE.lock() {
        *guard = Some(CachedGhAuth {
            checked_at: Instant::now(),
            login: login.clone(),
            missing_cli,
        });
    }
    (login, missing_cli)
}

#[derive(Clone)]
struct CachedGithubAux {
    synced_at: String,
    repo_info: Option<Value>,
    issues: Vec<Value>,
    my_commits: Vec<Value>,
}

static GITHUB_AUX_CACHE: LazyLock<Mutex<HashMap<String, CachedGithubAux>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

const GRAPHQL_PR_LIST_QUERY: &str = r#"
query($owner: String!, $name: String!) {
  repository(owner: $owner, name: $name) {
    nameWithOwner
    pullRequests(first: 25, orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes {
        number
        title
        state
        isDraft
        author { login }
        headRefName
        baseRefName
        headRefOid
        createdAt
        updatedAt
        url
        additions
        deletions
        reviewDecision
        mergeable
        mergeStateStatus
        body
        commits(last: 1) {
          nodes {
            commit {
              oid
              statusCheckRollup {
                contexts(first: 40) {
                  nodes {
                    __typename
                    ... on CheckRun {
                      name
                      status
                      conclusion
                      detailsUrl
                      title
                      summary
                      startedAt
                      completedAt
                    }
                    ... on StatusContext {
                      context
                      state
                      targetUrl
                      description
                      createdAt
                    }
                  }
                }
              }
            }
          }
        }
        reviewThreads(first: 20) {
          nodes {
            id
            isResolved
            isOutdated
            path
            line
            comments(first: 1) {
              nodes {
                author { login }
                body
                url
                createdAt
                updatedAt
              }
            }
          }
        }
      }
    }
  }
}
"#;

const GRAPHQL_PR_SINGLE_QUERY: &str = r#"
query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    nameWithOwner
    pullRequest(number: $number) {
      number
      title
      state
      isDraft
      author { login }
      headRefName
      baseRefName
      headRefOid
      createdAt
      updatedAt
      url
      additions
      deletions
      reviewDecision
      mergeable
      mergeStateStatus
      body
      commits(last: 1) {
        nodes {
          commit {
            oid
            statusCheckRollup {
              contexts(first: 50) {
                nodes {
                  __typename
                  ... on CheckRun {
                    name
                    status
                    conclusion
                    detailsUrl
                    title
                    summary
                    startedAt
                    completedAt
                  }
                  ... on StatusContext {
                    context
                    state
                    targetUrl
                    description
                    createdAt
                  }
                }
              }
            }
          }
        }
      }
      reviewThreads(first: 50) {
        nodes {
          id
          isResolved
          isOutdated
          path
          line
          comments(first: 1) {
            nodes {
              author { login }
              body
              url
              createdAt
              updatedAt
            }
          }
        }
      }
    }
  }
}
"#;

#[derive(Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct GithubInspectOptions {
    pub branch: Option<String>,
    pub pr_state: Option<String>,
    pub issue_state: Option<String>,
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EtagProbeOutcome {
    pub not_modified: bool,
    pub ok: bool,
    pub etag: Option<String>,
    pub status_code: Option<u16>,
}

fn extract_gh_login(output: &str) -> Option<String> {
    for line in output.lines() {
        if let Some(pos) = line.to_ascii_lowercase().find("account ") {
            let after = line[pos + "account ".len()..].trim();
            if let Some(login) = after.split_whitespace().next() {
                let clean = login.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '-');
                if !clean.is_empty() {
                    return Some(clean.to_owned());
                }
            }
        }
    }
    None
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn parse_http_etag_probe(stdout: &str, stderr: &str, cli_ok: bool) -> EtagProbeOutcome {
    let mut status_code: Option<u16> = None;
    let mut etag: Option<String> = None;
    let mut in_headers = false;
    for raw in stdout.lines().chain(stderr.lines()) {
        let line = raw.trim();
        if line.starts_with("HTTP/") {
            // Support redirect chains (e.g., 301 repo rename followed by 200 final response)
            // by advancing to the last HTTP header block before the JSON body.
            in_headers = true;
            status_code = line.split_whitespace().nth(1).and_then(|s| s.parse::<u16>().ok());
            etag = None;
            continue;
        }
        if line.is_empty() {
            in_headers = false;
            continue;
        }
        if !in_headers {
            if line.starts_with('{') || line.starts_with('[') {
                break;
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("etag") {
                let cleaned = v.trim();
                if !cleaned.is_empty() {
                    etag = Some(cleaned.to_owned());
                }
            }
        }
    }
    let not_modified = status_code == Some(304)
        || (status_code.is_none()
            && (stdout.contains("304 Not Modified") || stderr.contains("304 Not Modified")));
    let ok = not_modified || (cli_ok && matches!(status_code, Some(200..=299) | None));
    EtagProbeOutcome {
        not_modified,
        ok,
        etag,
        status_code,
    }
}

fn within_cooldown(last_sync_at: &str, now_iso_str: &str) -> bool {
    let Ok(last) = DateTime::parse_from_rfc3339(last_sync_at) else {
        return false;
    };
    let Ok(now) = DateTime::parse_from_rfc3339(now_iso_str) else {
        return false;
    };
    let diff = now.signed_duration_since(last).num_seconds();
    (0..GITHUB_COOLDOWN_SECS).contains(&diff)
}

fn compute_pr_semantic_hash(
    pr: &PrFactRecord,
    checks: &[PrCheckRecord],
    threads: &[PrReviewThreadRecord],
) -> String {
    let mut check_sigs: Vec<String> = checks
        .iter()
        .map(|c| format!("{}:{}:{}", c.name, c.status, c.conclusion))
        .collect();
    check_sigs.sort();
    let mut thread_sigs: Vec<String> = threads
        .iter()
        .map(|t| format!("{}:{}:{}", t.thread_id, t.is_resolved, t.is_outdated))
        .collect();
    thread_sigs.sort();
    let payload = json!({
        "state": pr.state,
        "isDraft": pr.is_draft,
        "headSha": pr.head_sha,
        "reviewDecision": pr.review_decision,
        "mergeable": pr.mergeable,
        "mergeStateStatus": pr.merge_state_status,
        "checks": check_sigs,
        "threads": thread_sigs,
    });
    let mut h = Sha256::new();
    h.update(payload.to_string().as_bytes());
    format!("{:x}", h.finalize())[..24].to_owned()
}

pub fn parse_graphql_pr_node(
    project_id: &str,
    repo_full_name: &str,
    synced_at: &str,
    node: &Value,
) -> Option<(PrFactRecord, Vec<PrCheckRecord>, Vec<PrReviewThreadRecord>)> {
    let num = node["number"].as_u64()?;
    let head_sha = node["headRefOid"]
        .as_str()
        .or_else(|| node["commits"]["nodes"][0]["commit"]["oid"].as_str())
        .unwrap_or("")
        .to_owned();

    let mut checks = Vec::new();
    if let Some(contexts) = node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["contexts"]
        ["nodes"]
        .as_array()
    {
        for ctx in contexts {
            let typename = ctx["__typename"].as_str().unwrap_or("");
            if typename == "StatusContext" || ctx.get("context").is_some() {
                let Some(name) = ctx["context"].as_str().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let state = ctx["state"].as_str().unwrap_or("PENDING").to_ascii_uppercase();
                let (status, conclusion) = match state.as_str() {
                    "SUCCESS" => ("COMPLETED", "SUCCESS"),
                    "FAILURE" | "ERROR" => ("COMPLETED", "FAILURE"),
                    _ => ("IN_PROGRESS", ""),
                };
                checks.push(PrCheckRecord {
                    repo_full_name: repo_full_name.to_owned(),
                    pr_number: num,
                    name: name.to_owned(),
                    head_sha: head_sha.clone(),
                    status: status.to_owned(),
                    conclusion: conclusion.to_owned(),
                    details_url: ctx["targetUrl"].as_str().unwrap_or("").to_owned(),
                    summary: ctx["description"]
                        .as_str()
                        .unwrap_or("")
                        .chars()
                        .take(500)
                        .collect(),
                    started_at: ctx["createdAt"].as_str().unwrap_or("").to_owned(),
                    completed_at: String::new(),
                });
            } else if let Some(name) = ctx["name"].as_str().filter(|s| !s.is_empty()) {
                let title = ctx["title"].as_str().unwrap_or("").trim();
                let summary_raw = ctx["summary"].as_str().unwrap_or("").trim();
                let combined_summary = if !title.is_empty() && !summary_raw.is_empty() && summary_raw != title {
                    format!("{title} — {summary_raw}")
                } else if !summary_raw.is_empty() {
                    summary_raw.to_owned()
                } else {
                    title.to_owned()
                };
                checks.push(PrCheckRecord {
                    repo_full_name: repo_full_name.to_owned(),
                    pr_number: num,
                    name: name.to_owned(),
                    head_sha: head_sha.clone(),
                    status: ctx["status"]
                        .as_str()
                        .unwrap_or("COMPLETED")
                        .to_ascii_uppercase(),
                    conclusion: ctx["conclusion"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_uppercase(),
                    details_url: ctx["detailsUrl"].as_str().unwrap_or("").to_owned(),
                    summary: combined_summary.chars().take(600).collect(),
                    started_at: ctx["startedAt"].as_str().unwrap_or("").to_owned(),
                    completed_at: ctx["completedAt"].as_str().unwrap_or("").to_owned(),
                });
            }
        }
    }

    let mut threads = Vec::new();
    if let Some(raw_threads) = node["reviewThreads"]["nodes"].as_array() {
        for th in raw_threads {
            let Some(thread_id) = th["id"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let first_comment = &th["comments"]["nodes"][0];
            threads.push(PrReviewThreadRecord {
                repo_full_name: repo_full_name.to_owned(),
                pr_number: num,
                thread_id: thread_id.to_owned(),
                path: th["path"].as_str().unwrap_or("").to_owned(),
                line: th["line"].as_u64().and_then(|v| u32::try_from(v).ok()),
                author: first_comment["author"]["login"]
                    .as_str()
                    .unwrap_or("reviewer")
                    .to_owned(),
                body: first_comment["body"]
                    .as_str()
                    .unwrap_or("")
                    .chars()
                    .take(2000)
                    .collect(),
                is_resolved: th["isResolved"].as_bool().unwrap_or(false),
                is_outdated: th["isOutdated"].as_bool().unwrap_or(false),
                url: first_comment["url"].as_str().unwrap_or("").to_owned(),
                created_at: first_comment["createdAt"].as_str().unwrap_or("").to_owned(),
                updated_at: first_comment["updatedAt"]
                    .as_str()
                    .or_else(|| first_comment["createdAt"].as_str())
                    .unwrap_or("")
                    .to_owned(),
            });
        }
    }

    let mut pr = PrFactRecord {
        repo_full_name: repo_full_name.to_owned(),
        number: num,
        project_id: project_id.to_owned(),
        title: node["title"].as_str().unwrap_or("").to_owned(),
        state: node["state"].as_str().unwrap_or("OPEN").to_ascii_uppercase(),
        is_draft: node["isDraft"].as_bool().unwrap_or(false),
        author: node["author"]["login"].as_str().unwrap_or("").to_owned(),
        head_ref: node["headRefName"].as_str().unwrap_or("").to_owned(),
        base_ref: node["baseRefName"].as_str().unwrap_or("").to_owned(),
        head_sha,
        review_decision: node["reviewDecision"]
            .as_str()
            .unwrap_or("NONE")
            .to_ascii_uppercase(),
        mergeable: node["mergeable"]
            .as_str()
            .unwrap_or("UNKNOWN")
            .to_ascii_uppercase(),
        merge_state_status: node["mergeStateStatus"]
            .as_str()
            .unwrap_or("UNKNOWN")
            .to_ascii_uppercase(),
        additions: node["additions"].as_u64().unwrap_or(0),
        deletions: node["deletions"].as_u64().unwrap_or(0),
        url: node["url"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://github.com/{repo_full_name}/pull/{num}")),
        body: node["body"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(16_000)
            .collect(),
        semantic_hash: String::new(),
        created_at: node["createdAt"].as_str().unwrap_or("").to_owned(),
        updated_at: node["updatedAt"].as_str().unwrap_or("").to_owned(),
        synced_at: synced_at.to_owned(),
    };
    pr.semantic_hash = compute_pr_semantic_hash(&pr, &checks, &threads);
    Some((pr, checks, threads))
}

/// Computes idempotent closed-loop workspace events when PR facts change semantically.
pub fn diff_pr_events(
    prev_pr: Option<&PrFactRecord>,
    next_pr: &PrFactRecord,
    checks: &[PrCheckRecord],
    threads: &[PrReviewThreadRecord],
) -> Vec<NewWorkspaceEvent> {
    if prev_pr.is_some_and(|p| !p.semantic_hash.is_empty() && p.semantic_hash == next_pr.semantic_hash)
    {
        return Vec::new();
    }
    let mut events = Vec::new();
    let short_sha: String = next_pr.head_sha.chars().take(7).collect();
    let (failed, pending, passed) = count_pr_checks(checks);

    // 1. PR merged transition
    if next_pr.state.eq_ignore_ascii_case("MERGED")
        && prev_pr.is_none_or(|p| !p.state.eq_ignore_ascii_case("MERGED"))
    {
        events.push(NewWorkspaceEvent {
            project_id: next_pr.project_id.clone(),
            worktree_id: String::new(),
            branch: next_pr.head_ref.clone(),
            pr_number: Some(next_pr.number),
            kind: "pr_merged".to_owned(),
            severity: "good".to_owned(),
            actor: "GitHub".to_owned(),
            title: format!("PR #{} 已合并至 {}", next_pr.number, next_pr.base_ref),
            detail: next_pr.title.clone(),
            ref_sha: short_sha.clone(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: format!("pr:{}:merged:{}", next_pr.number, next_pr.head_sha),
            created_at: next_pr.updated_at.clone(),
        });
    }

    // 2. Failing CI checks
    if failed > 0 {
        let failed_names: Vec<&str> = checks
            .iter()
            .filter(|c| {
                matches!(
                    c.conclusion.to_ascii_uppercase().as_str(),
                    "FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE"
                )
            })
            .map(|c| c.name.as_str())
            .take(3)
            .collect();
        events.push(NewWorkspaceEvent {
            project_id: next_pr.project_id.clone(),
            worktree_id: String::new(),
            branch: next_pr.head_ref.clone(),
            pr_number: Some(next_pr.number),
            kind: "ci_failed".to_owned(),
            severity: "error".to_owned(),
            actor: "GitHub CI".to_owned(),
            title: format!("CI 检查失败（{} 项）", failed),
            detail: failed_names.join("、"),
            ref_sha: short_sha.clone(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: format!(
                "pr:{}:ci_failed:{}:{}",
                next_pr.number,
                next_pr.head_sha,
                failed_names.join(",")
            ),
            created_at: next_pr.synced_at.clone(),
        });
    } else if pending == 0 && passed > 0 {
        events.push(NewWorkspaceEvent {
            project_id: next_pr.project_id.clone(),
            worktree_id: String::new(),
            branch: next_pr.head_ref.clone(),
            pr_number: Some(next_pr.number),
            kind: "ci_passed".to_owned(),
            severity: "good".to_owned(),
            actor: "GitHub CI".to_owned(),
            title: format!("全部 {} 项 CI 检查通过", passed),
            detail: format!("PR #{} · {}", next_pr.number, next_pr.title),
            ref_sha: short_sha.clone(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: format!("pr:{}:ci_passed:{}:{}", next_pr.number, next_pr.head_sha, passed),
            created_at: next_pr.synced_at.clone(),
        });
    }

    // 3. Unresolved review threads
    for th in threads.iter().filter(|t| !t.is_resolved && !t.is_outdated) {
        let loc = match th.line {
            Some(line) if !th.path.is_empty() => format!("{}:{line}", th.path),
            _ => th.path.clone(),
        };
        let snippet: String = th.body.lines().next().unwrap_or("").chars().take(120).collect();
        events.push(NewWorkspaceEvent {
            project_id: next_pr.project_id.clone(),
            worktree_id: String::new(),
            branch: next_pr.head_ref.clone(),
            pr_number: Some(next_pr.number),
            kind: "review_comment".to_owned(),
            severity: "warn".to_owned(),
            actor: th.author.clone(),
            title: if loc.is_empty() {
                format!("PR #{} 收到审查意见", next_pr.number)
            } else {
                format!("审查意见 · {loc}")
            },
            detail: snippet,
            ref_sha: short_sha.clone(),
            tokens: 0,
            cost_usd: 0.0,
            dedupe_key: format!("pr:{}:thread:{}", next_pr.number, th.thread_id),
            created_at: if !th.created_at.is_empty() {
                th.created_at.clone()
            } else {
                next_pr.synced_at.clone()
            },
        });
    }

    events
}

fn pr_to_wire_json(
    pr: &PrFactRecord,
    checks: &[PrCheckRecord],
    threads: &[PrReviewThreadRecord],
) -> Value {
    let (failed, pending, passed) = count_pr_checks(checks);
    let unresolved = threads
        .iter()
        .filter(|t| !t.is_resolved && !t.is_outdated)
        .count();
    let checks_summary = if checks.is_empty() {
        Value::Null
    } else if failed > 0 {
        Value::String(format!("{failed} 项检查失败"))
    } else if pending > 0 {
        Value::String(format!("{pending} 项进行中"))
    } else {
        Value::String(format!("{passed} 项检查通过"))
    };
    json!({
        "number": pr.number,
        "title": pr.title,
        "state": pr.state,
        "isDraft": pr.is_draft,
        "author": pr.author,
        "headRef": pr.head_ref,
        "baseRef": pr.base_ref,
        "headSha": pr.head_sha,
        "createdAt": pr.created_at,
        "updatedAt": pr.updated_at,
        "syncedAt": pr.synced_at,
        "url": pr.url,
        "additions": pr.additions,
        "deletions": pr.deletions,
        "reviewDecision": if pr.review_decision == "NONE" || pr.review_decision.is_empty() {
            Value::Null
        } else {
            Value::String(pr.review_decision.clone())
        },
        "mergeable": pr.mergeable,
        "mergeStateStatus": pr.merge_state_status,
        "checksSummary": checks_summary,
        "ciFailedCount": failed,
        "ciPendingCount": pending,
        "ciPassedCount": passed,
        "unresolvedThreadCount": unresolved,
        "checks": checks,
        "reviewThreads": threads,
        "body": pr.body,
    })
}

fn build_prs_from_db(db: &WorkspaceStateDb, repo: &str, pr_state_filter: &str) -> Vec<Value> {
    let prs = db
        .list_pr_facts(None, Some(repo), None)
        .unwrap_or_default();
    let all_checks = db.list_pr_checks_for_repo(repo).unwrap_or_default();
    let all_threads = db.list_pr_review_threads_for_repo(repo).unwrap_or_default();

    let mut checks_by_pr: HashMap<u64, Vec<PrCheckRecord>> = HashMap::new();
    for ck in all_checks {
        checks_by_pr.entry(ck.pr_number).or_default().push(ck);
    }
    let mut threads_by_pr: HashMap<u64, Vec<PrReviewThreadRecord>> = HashMap::new();
    for th in all_threads {
        threads_by_pr.entry(th.pr_number).or_default().push(th);
    }

    prs.iter()
        .filter(|pr| match pr_state_filter {
            "open" => pr.state.eq_ignore_ascii_case("OPEN"),
            "closed" => !pr.state.eq_ignore_ascii_case("OPEN"),
            _ => true,
        })
        .map(|pr| {
            let cks = checks_by_pr.get(&pr.number).map(Vec::as_slice).unwrap_or(&[]);
            let ths = threads_by_pr.get(&pr.number).map(Vec::as_slice).unwrap_or(&[]);
            pr_to_wire_json(pr, cks, ths)
        })
        .collect()
}

/// Cache-first, ETag-304-aware GitHub inspection with full per-check CI items,
/// unresolved PR review threads, merge readiness metadata, and strict failure isolation.
pub fn inspect_project_github_with_cache(
    root: &Path,
    project_id: &str,
    opts: &GithubInspectOptions,
    db: &mut WorkspaceStateDb,
) -> Value {
    let now = now_iso();
    let raw_repo = first_remote_url(root)
        .as_deref()
        .and_then(parse_git_remote_repo);
    let resolved_repo = raw_repo
        .as_deref()
        .map(|r| db.resolve_repo_alias(r).unwrap_or_else(|_| r.to_owned()));

    let pr_state = match opts.pr_state.as_deref() {
        Some("open") => "open",
        Some("closed") => "closed",
        _ => "all",
    };
    let issue_state = match opts.issue_state.as_deref() {
        Some("closed") => "closed",
        Some("all") => "all",
        _ => "open",
    };

    // Check cooldown + cached login before spawning `gh auth status`.
    let sync_state = resolved_repo
        .as_deref()
        .and_then(|r| db.get_scm_sync_state(r).ok().flatten());
    let in_cooldown = !opts.force
        && sync_state.as_ref().is_some_and(|s| {
            s.last_error.is_none() && within_cooldown(&s.last_sync_at, &now)
        });

    let (login, missing_cli) = resolve_gh_auth(root, opts.force && !in_cooldown);

    if login.is_none() {
        let cached_prs = resolved_repo
            .as_deref()
            .map(|r| build_prs_from_db(db, r, pr_state))
            .unwrap_or_default();
        let err_text = if missing_cli {
            "未检测到 GitHub CLI（gh），请先安装 GitHub CLI 并执行 gh auth login。"
        } else {
            "未检测到可用的 GitHub CLI 登录态，请先执行 gh auth login 或在设置页连接账号。"
        };
        return json!({
            "available": false,
            "authSource": "none",
            "login": null,
            "remoteRepo": resolved_repo,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": cached_prs,
            "issues": [],
            "syncMeta": {
                "fromCache": true,
                "notModified304": false,
                "stale": true,
                "lastSyncAt": null,
                "syncError": if missing_cli { "GH_CLI_MISSING" } else { "AUTH_REQUIRED" }
            },
            "error": err_text,
            "fetchedAt": now,
        });
    }
    let login = login.unwrap_or_default();
    let Some(mut repo) = resolved_repo else {
        return json!({
            "available": false,
            "authSource": "gh-cli",
            "login": login,
            "remoteRepo": null,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "syncMeta": {
                "fromCache": false,
                "notModified304": false,
                "stale": false,
                "lastSyncAt": null,
                "syncError": null
            },
            "error": "当前仓库未配置 GitHub 远程地址（origin）。",
            "fetchedAt": now,
        });
    };

    let existing_prs_vec = db.list_pr_facts(None, Some(&repo), None).unwrap_or_default();
    let existing_pr_map: HashMap<u64, PrFactRecord> = existing_prs_vec
        .iter()
        .cloned()
        .map(|p| (p.number, p))
        .collect();

    let mut from_cache = false;
    let mut not_modified_304 = false;
    let mut stale = false;
    let mut sync_error: Option<String> = None;

    if in_cooldown {
        from_cache = true;
    } else {
        let probe_endpoint =
            format!("repos/{repo}/pulls?state=all&per_page=25&sort=updated&direction=desc");
        let mut probe_args: Vec<String> = vec!["api".to_owned(), "-i".to_owned(), probe_endpoint];
        // Manual forced refresh must bypass If-None-Match because CheckRun/CI completions do not
        // always bump the REST /pulls ETag, ensuring fresh GraphQL check results are fetched.
        if !opts.force {
            if let Some(etag) = sync_state.as_ref().and_then(|s| s.etag.as_deref()) {
                probe_args.push("-H".to_owned());
                probe_args.push(format!("If-None-Match: {etag}"));
            }
        }
        let arg_refs: Vec<&str> = probe_args.iter().map(String::as_str).collect();
        let probe_cli = run_cli("gh", &arg_refs, Some(root));
        let probe = parse_http_etag_probe(&probe_cli.stdout, &probe_cli.stderr, probe_cli.ok);

        if probe.not_modified {
            let _ = db.touch_scm_sync_304(&repo, probe.etag.as_deref(), &now);
            from_cache = true;
            not_modified_304 = true;
        } else if probe.ok {
            if let Some((owner, name)) = repo.split_once('/') {
                let gql = run_cli(
                    "gh",
                    &[
                        "api",
                        "graphql",
                        "-f",
                        &format!("query={GRAPHQL_PR_LIST_QUERY}"),
                        "-f",
                        &format!("owner={owner}"),
                        "-f",
                        &format!("name={name}"),
                    ],
                    Some(root),
                );
                if gql.ok {
                    if let Ok(parsed) = serde_json::from_str::<Value>(&gql.stdout) {
                        let canonical_repo = parsed["data"]["repository"]["nameWithOwner"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| repo.clone());
                        if !canonical_repo.eq_ignore_ascii_case(&repo) {
                            let _ = db.record_repo_rename(&repo, &canonical_repo, &now);
                            repo = canonical_repo;
                        }
                        if let Some(nodes) =
                            parsed["data"]["repository"]["pullRequests"]["nodes"].as_array()
                        {
                            let mut new_prs = Vec::new();
                            let mut new_checks = Vec::new();
                            let mut new_threads = Vec::new();
                            for node in nodes {
                                if let Some((pr, cks, ths)) =
                                    parse_graphql_pr_node(project_id, &repo, &now, node)
                                {
                                    let events =
                                        diff_pr_events(existing_pr_map.get(&pr.number), &pr, &cks, &ths);
                                    for ev in &events {
                                        let _ = db.append_event(ev);
                                    }
                                    new_prs.push(pr);
                                    new_checks.extend(cks);
                                    new_threads.extend(ths);
                                }
                            }
                            if db
                                .upsert_pr_snapshot(&new_prs, &new_checks, &new_threads)
                                .is_ok()
                            {
                                let _ = db.upsert_scm_sync_state(
                                    &repo,
                                    probe.etag.as_deref(),
                                    &now,
                                    None,
                                );
                            }
                        } else {
                            stale = true;
                            sync_error = Some("GITHUB_GRAPHQL_EMPTY".to_owned());
                            let _ = db.record_scm_sync_error(&repo, "GITHUB_GRAPHQL_EMPTY", &now);
                        }
                    } else {
                        stale = true;
                        sync_error = Some("GITHUB_GRAPHQL_PARSE_FAILED".to_owned());
                        let _ = db.record_scm_sync_error(&repo, "GITHUB_GRAPHQL_PARSE_FAILED", &now);
                    }
                } else {
                    stale = true;
                    let err_msg = gql
                        .stderr
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("GITHUB_GRAPHQL_FAILED")
                        .trim()
                        .chars()
                        .take(160)
                        .collect::<String>();
                    let _ = db.record_scm_sync_error(&repo, &err_msg, &now);
                    sync_error = Some(err_msg);
                }
            }
        } else {
            stale = true;
            let err_msg = probe_cli
                .stderr
                .lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("GITHUB_PROBE_FAILED")
                .trim()
                .chars()
                .take(160)
                .collect::<String>();
            let _ = db.record_scm_sync_error(&repo, &err_msg, &now);
            sync_error = Some(err_msg);
        }
    }

    let pull_requests = build_prs_from_db(db, &repo, pr_state);
    let branch_param = opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .map(|b| format!("&sha={}", pct_encode(b)))
        .unwrap_or_default();

    let aux_key = format!("{repo}|{issue_state}|{branch_param}");
    let cached_aux = if !opts.force && (in_cooldown || not_modified_304) {
        GITHUB_AUX_CACHE
            .lock()
            .ok()
            .and_then(|g| g.get(&aux_key).cloned())
            .filter(|c| not_modified_304 || within_cooldown(&c.synced_at, &now))
    } else {
        None
    };

    let (repo_info, issues, my_commits, aux_ok) = if let Some(cached) = cached_aux {
        (cached.repo_info, cached.issues, cached.my_commits, true)
    } else {
        let commits_endpoint = format!(
            "repos/{repo}/commits?author={}&per_page=25{branch_param}",
            pct_encode(&login)
        );
        let (repo_res, issue_res, commit_res) = std::thread::scope(|s| {
            let repo_ref = repo.as_str();
            let ep_ref = commits_endpoint.as_str();
            let h_repo = s.spawn(move || {
                run_cli(
                    "gh",
                    &[
                        "repo",
                        "view",
                        repo_ref,
                        "--json",
                        "nameWithOwner,description,isPrivate,defaultBranchRef,url,stargazerCount,forkCount,issues,pushedAt",
                    ],
                    Some(root),
                )
            });
            let h_issue = s.spawn(move || {
                run_cli(
                    "gh",
                    &[
                        "issue",
                        "list",
                        "--repo",
                        repo_ref,
                        "--state",
                        issue_state,
                        "--limit",
                        "30",
                        "--json",
                        "number,title,state,author,labels,comments,createdAt,updatedAt,url,body",
                    ],
                    Some(root),
                )
            });
            let commit_res = run_cli("gh", &["api", ep_ref], Some(root));
            (
                h_repo.join().unwrap_or_else(|_| run_cli("gh", &["repo", "view", repo_ref, "--json", "nameWithOwner"], Some(root))),
                h_issue.join().unwrap_or_else(|_| run_cli("gh", &["issue", "list", "--repo", repo_ref, "--state", issue_state, "--limit", "30"], Some(root))),
                commit_res,
            )
        });

        let repo_info = if repo_res.ok {
            serde_json::from_str::<Value>(&repo_res.stdout).ok().map(|r| {
                json!({
                    "fullName": r["nameWithOwner"].as_str().unwrap_or(&repo),
                    "description": r["description"],
                    "isPrivate": r["isPrivate"].as_bool().unwrap_or(false),
                    "defaultBranch": r["defaultBranchRef"]["name"].as_str().unwrap_or("main"),
                    "url": r["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}")),
                    "stargazerCount": r["stargazerCount"].as_u64().unwrap_or(0),
                    "forkCount": r["forkCount"].as_u64().unwrap_or(0),
                    "openIssueCount": r["issues"]["totalCount"].as_u64().unwrap_or(0),
                    "pushedAt": r["pushedAt"],
                })
            })
        } else {
            None
        };

        let mut issues = Vec::new();
        if issue_res.ok {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&issue_res.stdout) {
                for issue in items {
                    let num = issue["number"].as_u64().unwrap_or(0);
                    let labels: Vec<String> = issue["labels"]
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|l| l["name"].as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    let comments_count = issue["comments"]
                        .as_array()
                        .map(Vec::len)
                        .or_else(|| issue["comments"]["totalCount"].as_u64().map(|n| n as usize))
                        .unwrap_or(0);
                    issues.push(json!({
                        "number": num,
                        "title": issue["title"].as_str().unwrap_or(""),
                        "state": issue["state"].as_str().unwrap_or("OPEN"),
                        "author": issue["author"]["login"].as_str().unwrap_or(""),
                        "labels": labels,
                        "commentsCount": comments_count,
                        "createdAt": issue["createdAt"].as_str().unwrap_or(""),
                        "updatedAt": issue["updatedAt"].as_str().unwrap_or(""),
                        "url": issue["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/issues/{num}")),
                        "body": issue["body"].as_str().unwrap_or("").chars().take(16000).collect::<String>(),
                    }));
                }
            }
        }

        let mut my_commits = Vec::new();
        if commit_res.ok {
            if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&commit_res.stdout) {
                for item in items {
                    let Some(sha) = item["sha"].as_str() else {
                        continue;
                    };
                    let msg = item["commit"]["message"]
                        .as_str()
                        .unwrap_or("")
                        .lines()
                        .next()
                        .unwrap_or("");
                    my_commits.push(json!({
                        "sha": sha,
                        "shortSha": sha.chars().take(7).collect::<String>(),
                        "message": msg,
                        "author": item["commit"]["author"]["name"].as_str().unwrap_or(&login),
                        "login": item["author"]["login"].as_str().unwrap_or(&login),
                        "date": item["commit"]["author"]["date"].as_str().unwrap_or(""),
                        "url": item["html_url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/commit/{sha}")),
                    }));
                }
            }
        }

        let ok_any = repo_res.ok || issue_res.ok;
        if ok_any {
            if let Ok(mut guard) = GITHUB_AUX_CACHE.lock() {
                guard.insert(
                    aux_key,
                    CachedGithubAux {
                        synced_at: now.clone(),
                        repo_info: repo_info.clone(),
                        issues: issues.clone(),
                        my_commits: my_commits.clone(),
                    },
                );
            }
        }
        (repo_info, issues, my_commits, ok_any)
    };

    let latest_sync = db
        .get_scm_sync_state(&repo)
        .ok()
        .flatten()
        .map(|s| s.last_sync_at);
    let hard_unavailable = !aux_ok && pull_requests.is_empty() && stale;
    let error = if hard_unavailable {
        Value::String("PROJECT_GITHUB_UNAVAILABLE".to_owned())
    } else {
        Value::Null
    };

    json!({
        "available": error.is_null(),
        "authSource": "gh-cli",
        "login": login,
        "remoteRepo": repo,
        "repoInfo": repo_info,
        "myCommits": my_commits,
        "pullRequests": pull_requests,
        "issues": issues,
        "syncMeta": {
            "fromCache": from_cache,
            "notModified304": not_modified_304,
            "stale": stale,
            "lastSyncAt": latest_sync,
            "syncError": sync_error,
        },
        "error": error,
        "fetchedAt": now,
    })
}

/// Fetches or returns cached per-check CI details and review threads for a single PR.
pub fn inspect_pr_detail(
    root: &Path,
    project_id: &str,
    pr_number: u64,
    force: bool,
    db: &mut WorkspaceStateDb,
) -> Result<Value, String> {
    let raw_repo = first_remote_url(root)
        .as_deref()
        .and_then(parse_git_remote_repo)
        .ok_or_else(|| "PROJECT_GITHUB_UNAVAILABLE".to_owned())?;
    let mut repo = db.resolve_repo_alias(&raw_repo).unwrap_or(raw_repo);
    let now = now_iso();

    let cached_pr = db.get_pr_fact(&repo, pr_number)?;
    let should_fetch = force
        || cached_pr.is_none()
        || cached_pr
            .as_ref()
            .is_some_and(|p| !within_cooldown(&p.synced_at, &now));

    let mut from_cache = !should_fetch;
    let mut sync_error: Option<String> = None;

    if should_fetch {
        if let Some((owner, name)) = repo.split_once('/') {
            let gql = run_cli(
                "gh",
                &[
                    "api",
                    "graphql",
                    "-f",
                    &format!("query={GRAPHQL_PR_SINGLE_QUERY}"),
                    "-f",
                    &format!("owner={owner}"),
                    "-f",
                    &format!("name={name}"),
                    "-F",
                    &format!("number={pr_number}"),
                ],
                Some(root),
            );
            if gql.ok {
                if let Ok(parsed) = serde_json::from_str::<Value>(&gql.stdout) {
                    if let Some(canon) = parsed["data"]["repository"]["nameWithOwner"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                    {
                        if !canon.eq_ignore_ascii_case(&repo) {
                            let _ = db.record_repo_rename(&repo, canon, &now);
                            repo = canon.to_owned();
                        }
                    }
                    let node = &parsed["data"]["repository"]["pullRequest"];
                    if let Some((pr, cks, ths)) = parse_graphql_pr_node(project_id, &repo, &now, node) {
                        let events = diff_pr_events(cached_pr.as_ref(), &pr, &cks, &ths);
                        for ev in &events {
                            let _ = db.append_event(ev);
                        }
                        let _ = db.upsert_pr_snapshot(&[pr], &cks, &ths);
                    } else {
                        from_cache = true;
                        sync_error = Some("GITHUB_PR_NOT_FOUND".to_owned());
                    }
                } else {
                    from_cache = true;
                    sync_error = Some("GITHUB_GRAPHQL_PARSE_FAILED".to_owned());
                }
            } else {
                from_cache = true;
                sync_error = Some(
                    gql.stderr
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("PROJECT_GITHUB_UNAVAILABLE")
                        .trim()
                        .chars()
                        .take(160)
                        .collect(),
                );
            }
        }
    }

    let Some(pr) = db.get_pr_fact(&repo, pr_number)? else {
        return Err(sync_error.unwrap_or_else(|| "PROJECT_GITHUB_UNAVAILABLE".to_owned()));
    };
    let checks = db.list_pr_checks(&repo, pr_number)?;
    let threads = db.list_pr_review_threads(&repo, pr_number)?;

    Ok(json!({
        "pr": pr_to_wire_json(&pr, &checks, &threads),
        "checks": checks,
        "reviewThreads": threads,
        "fromCache": from_cache,
        "syncError": sync_error,
        "syncedAt": pr.synced_at,
    }))
}

pub fn inspect_project_github(root: &Path, opts: &GithubInspectOptions) -> Value {
    let remote_repo = first_remote_url(root).as_deref().and_then(parse_git_remote_repo);
    let (login, missing_cli) = resolve_gh_auth(root, opts.force);

    if login.is_none() {
        let err_text = if missing_cli {
            "未检测到 GitHub CLI（gh），请先安装 GitHub CLI 并执行 gh auth login。"
        } else {
            "未检测到可用的 GitHub CLI 登录态，请先执行 gh auth login 或在设置页连接账号。"
        };
        return json!({
            "available": false,
            "authSource": "none",
            "login": null,
            "remoteRepo": remote_repo,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "error": err_text,
            "fetchedAt": now_iso(),
        });
    }
    let login = login.unwrap_or_default();
    let Some(ref repo) = remote_repo else {
        return json!({
            "available": false,
            "authSource": "gh-cli",
            "login": login,
            "remoteRepo": null,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "error": "当前仓库未配置 GitHub 远程地址（origin）。",
            "fetchedAt": now_iso(),
        });
    };

    let pr_state = match opts.pr_state.as_deref() {
        Some("open") => "open",
        Some("closed") => "closed",
        _ => "all",
    };
    let issue_state = match opts.issue_state.as_deref() {
        Some("closed") => "closed",
        Some("all") => "all",
        _ => "open",
    };
    let branch_param = opts
        .branch
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
        .map(|b| format!("&sha={}", pct_encode(b)))
        .unwrap_or_default();

    let commits_endpoint = format!(
        "repos/{repo}/commits?author={}&per_page=25{branch_param}",
        pct_encode(&login)
    );
    let (repo_res, pr_res, issue_res, commit_res) = std::thread::scope(|s| {
        let repo_ref = repo.as_str();
        let ep_ref = commits_endpoint.as_str();
        let h_repo = s.spawn(move || {
            run_cli(
                "gh",
                &[
                    "repo",
                    "view",
                    repo_ref,
                    "--json",
                    "nameWithOwner,description,isPrivate,defaultBranchRef,url,stargazerCount,forkCount,issues,pushedAt",
                ],
                Some(root),
            )
        });
        let h_pr = s.spawn(move || {
            run_cli(
                "gh",
                &[
                    "pr",
                    "list",
                    "--repo",
                    repo_ref,
                    "--state",
                    pr_state,
                    "--limit",
                    "30",
                    "--json",
                    "number,title,state,isDraft,author,headRefName,baseRefName,createdAt,updatedAt,url,additions,deletions,reviewDecision,statusCheckRollup,body",
                ],
                Some(root),
            )
        });
        let h_issue = s.spawn(move || {
            run_cli(
                "gh",
                &[
                    "issue",
                    "list",
                    "--repo",
                    repo_ref,
                    "--state",
                    issue_state,
                    "--limit",
                    "30",
                    "--json",
                    "number,title,state,author,labels,comments,createdAt,updatedAt,url,body",
                ],
                Some(root),
            )
        });
        let commit_res = run_cli("gh", &["api", ep_ref], Some(root));
        (
            h_repo.join().unwrap_or_else(|_| run_cli("gh", &["repo", "view", repo_ref, "--json", "nameWithOwner"], Some(root))),
            h_pr.join().unwrap_or_else(|_| run_cli("gh", &["pr", "list", "--repo", repo_ref, "--state", pr_state, "--limit", "30"], Some(root))),
            h_issue.join().unwrap_or_else(|_| run_cli("gh", &["issue", "list", "--repo", repo_ref, "--state", issue_state, "--limit", "30"], Some(root))),
            commit_res,
        )
    });

    let repo_info = if repo_res.ok {
        serde_json::from_str::<Value>(&repo_res.stdout).ok().map(|r| {
            json!({
                "fullName": r["nameWithOwner"].as_str().unwrap_or(repo),
                "description": r["description"],
                "isPrivate": r["isPrivate"].as_bool().unwrap_or(false),
                "defaultBranch": r["defaultBranchRef"]["name"].as_str().unwrap_or("main"),
                "url": r["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}")),
                "stargazerCount": r["stargazerCount"].as_u64().unwrap_or(0),
                "forkCount": r["forkCount"].as_u64().unwrap_or(0),
                "openIssueCount": r["issues"]["totalCount"].as_u64().unwrap_or(0),
                "pushedAt": r["pushedAt"],
            })
        })
    } else {
        None
    };

    let mut pull_requests = Vec::new();
    if pr_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&pr_res.stdout) {
            for pr in items {
                let rollup = pr["statusCheckRollup"].as_array().cloned().unwrap_or_default();
                let failed = rollup
                    .iter()
                    .filter(|c| {
                        matches!(c["conclusion"].as_str(), Some("FAILURE" | "ERROR"))
                            || matches!(c["state"].as_str(), Some("FAILURE"))
                    })
                    .count();
                let pending = rollup
                    .iter()
                    .filter(|c| {
                        c["status"].as_str() == Some("IN_PROGRESS")
                            || c["state"].as_str() == Some("PENDING")
                    })
                    .count();
                let checks_summary = if rollup.is_empty() {
                    Value::Null
                } else if failed > 0 {
                    Value::String(format!("{failed} 项检查失败"))
                } else if pending > 0 {
                    Value::String(format!("{pending} 项进行中"))
                } else {
                    Value::String(format!("{} 项检查通过", rollup.len()))
                };
                let num = pr["number"].as_u64().unwrap_or(0);
                pull_requests.push(json!({
                    "number": num,
                    "title": pr["title"].as_str().unwrap_or(""),
                    "state": pr["state"].as_str().unwrap_or("OPEN"),
                    "isDraft": pr["isDraft"].as_bool().unwrap_or(false),
                    "author": pr["author"]["login"].as_str().unwrap_or(""),
                    "headRef": pr["headRefName"].as_str().unwrap_or(""),
                    "baseRef": pr["baseRefName"].as_str().unwrap_or(""),
                    "createdAt": pr["createdAt"].as_str().unwrap_or(""),
                    "updatedAt": pr["updatedAt"].as_str().unwrap_or(""),
                    "url": pr["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/pull/{num}")),
                    "additions": pr["additions"].as_u64().unwrap_or(0),
                    "deletions": pr["deletions"].as_u64().unwrap_or(0),
                    "reviewDecision": pr["reviewDecision"],
                    "checksSummary": checks_summary,
                    "body": pr["body"].as_str().unwrap_or("").chars().take(16000).collect::<String>(),
                }));
            }
        }
    }

    let mut issues = Vec::new();
    if issue_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&issue_res.stdout) {
            for issue in items {
                let num = issue["number"].as_u64().unwrap_or(0);
                let labels: Vec<String> = issue["labels"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l["name"].as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let comments_count = issue["comments"]
                    .as_array()
                    .map(Vec::len)
                    .or_else(|| issue["comments"]["totalCount"].as_u64().map(|n| n as usize))
                    .unwrap_or(0);
                issues.push(json!({
                    "number": num,
                    "title": issue["title"].as_str().unwrap_or(""),
                    "state": issue["state"].as_str().unwrap_or("OPEN"),
                    "author": issue["author"]["login"].as_str().unwrap_or(""),
                    "labels": labels,
                    "commentsCount": comments_count,
                    "createdAt": issue["createdAt"].as_str().unwrap_or(""),
                    "updatedAt": issue["updatedAt"].as_str().unwrap_or(""),
                    "url": issue["url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/issues/{num}")),
                    "body": issue["body"].as_str().unwrap_or("").chars().take(16000).collect::<String>(),
                }));
            }
        }
    }

    let mut my_commits = Vec::new();
    if commit_res.ok {
        if let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&commit_res.stdout) {
            for item in items {
                let Some(sha) = item["sha"].as_str() else {
                    continue;
                };
                let msg = item["commit"]["message"]
                    .as_str()
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("");
                my_commits.push(json!({
                    "sha": sha,
                    "shortSha": sha.chars().take(7).collect::<String>(),
                    "message": msg,
                    "author": item["commit"]["author"]["name"].as_str().unwrap_or(&login),
                    "login": item["author"]["login"].as_str().unwrap_or(&login),
                    "date": item["commit"]["author"]["date"].as_str().unwrap_or(""),
                    "url": item["html_url"].as_str().map(str::to_owned).unwrap_or_else(|| format!("https://github.com/{repo}/commit/{sha}")),
                }));
            }
        }
    }

    let error = if !repo_res.ok && !pr_res.ok && !issue_res.ok {
        Value::String("PROJECT_GITHUB_UNAVAILABLE".to_owned())
    } else {
        Value::Null
    };
    json!({
        "available": error.is_null(),
        "authSource": "gh-cli",
        "login": login,
        "remoteRepo": repo,
        "repoInfo": repo_info,
        "myCommits": my_commits,
        "pullRequests": pull_requests,
        "issues": issues,
        "error": error,
        "fetchedAt": now_iso(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePrRequest {
    pub title: String,
    pub body: String,
    pub head: String,
    pub base: String,
    #[serde(default)]
    pub draft: bool,
}

pub fn create_github_pr(root: &Path, req: &CreatePrRequest) -> Result<(String, Option<u64>), String> {
    let title = req.title.trim();
    let head = req.head.trim();
    let base = req.base.trim();
    if title.is_empty()
        || head.is_empty()
        || base.is_empty()
        || head.starts_with('-')
        || base.starts_with('-')
    {
        return Err("PROJECT_PR_INVALID".to_owned());
    }
    let repo = first_remote_url(root)
        .as_deref()
        .and_then(parse_git_remote_repo)
        .ok_or_else(|| "PROJECT_GITHUB_UNAVAILABLE".to_owned())?;
    let mut args = vec![
        "pr",
        "create",
        "--repo",
        repo.as_str(),
        "--head",
        head,
        "--base",
        base,
        "--title",
        title,
        "--body",
        req.body.as_str(),
    ];
    if req.draft {
        args.push("--draft");
    }
    let res = run_cli("gh", &args, Some(root));
    if !res.ok {
        let msg = res.stderr.trim();
        return Err(if msg.is_empty() {
            "PROJECT_GITHUB_UNAVAILABLE".to_owned()
        } else {
            msg.chars().take(240).collect()
        });
    }
    let url = res
        .stdout
        .lines()
        .rfind(|l| !l.trim().is_empty())
        .map(str::trim)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://github.com/{repo}/pulls"));
    let number = url
        .rsplit_once("/pull/")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next())
        .and_then(|s| s.parse::<u64>().ok());
    Ok((url, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_etag_304_and_200_headers_accurately() {
        let res304 = parse_http_etag_probe(
            "HTTP/2.0 304 Not Modified\r\nETag: W/\"abc-123\"\r\n\r\n",
            "",
            true,
        );
        assert!(res304.not_modified);
        assert!(res304.ok);
        assert_eq!(res304.etag.as_deref(), Some("W/\"abc-123\""));

        let res200 = parse_http_etag_probe(
            "HTTP/1.1 200 OK\netag: \"xyz-999\"\n\n[]",
            "",
            true,
        );
        assert!(!res200.not_modified);
        assert!(res200.ok);
        assert_eq!(res200.etag.as_deref(), Some("\"xyz-999\""));

        let res_err = parse_http_etag_probe("HTTP/2 403 Forbidden\n\n", "rate limit", false);
        assert!(!res_err.not_modified);
        assert!(!res_err.ok);
    }

    #[test]
    fn parses_graphql_checks_threads_and_emits_deduped_events_on_semantic_change() {
        let node = json!({
            "number": 481,
            "title": "Fix gate diagnostics",
            "state": "OPEN",
            "isDraft": false,
            "author": { "login": "alice" },
            "headRefName": "feat/agent-handoff",
            "baseRefName": "main",
            "headRefOid": "827cd97abcdef",
            "createdAt": "2026-12-09T01:00:00Z",
            "updatedAt": "2026-12-09T02:00:00Z",
            "url": "https://github.com/org/helm/pull/481",
            "additions": 42,
            "deletions": 8,
            "reviewDecision": "REVIEW_REQUIRED",
            "mergeable": "MERGEABLE",
            "mergeStateStatus": "UNSTABLE",
            "body": "Body",
            "commits": {
                "nodes": [{
                    "commit": {
                        "oid": "827cd97abcdef",
                        "statusCheckRollup": {
                            "contexts": {
                                "nodes": [
                                    {
                                        "__typename": "CheckRun",
                                        "name": "ui-tests",
                                        "status": "COMPLETED",
                                        "conclusion": "FAILURE",
                                        "detailsUrl": "https://github.com/org/helm/runs/1",
                                        "title": "Test failed",
                                        "summary": "1 assertion failed",
                                        "startedAt": "2026-12-09T01:55:00Z",
                                        "completedAt": "2026-12-09T01:56:00Z"
                                    },
                                    {
                                        "__typename": "StatusContext",
                                        "context": "lint",
                                        "state": "SUCCESS",
                                        "targetUrl": "https://github.com/org/helm/runs/2",
                                        "description": "ok",
                                        "createdAt": "2026-12-09T01:55:00Z"
                                    }
                                ]
                            }
                        }
                    }
                }]
            },
            "reviewThreads": {
                "nodes": [
                    {
                        "id": "PRRT_1",
                        "isResolved": false,
                        "isOutdated": false,
                        "path": "ui/src/pages/projects/index.tsx",
                        "line": 120,
                        "comments": {
                            "nodes": [{
                                "author": { "login": "bob" },
                                "body": "Please guard narrow viewport width.",
                                "url": "https://github.com/org/helm/pull/481#discussion_r1",
                                "createdAt": "2026-12-09T01:58:00Z",
                                "updatedAt": "2026-12-09T01:58:00Z"
                            }]
                        }
                    }
                ]
            }
        });

        let (pr, checks, threads) =
            parse_graphql_pr_node("proj-1", "org/helm", "2026-12-09T02:01:00Z", &node).unwrap();
        assert_eq!(pr.number, 481);
        assert_eq!(pr.mergeable, "MERGEABLE");
        assert_eq!(checks.len(), 2);
        assert_eq!(threads.len(), 1);
        assert_eq!(threads[0].line, Some(120));

        let evs = diff_pr_events(None, &pr, &checks, &threads);
        assert!(evs.iter().any(|e| e.kind == "ci_failed"));
        assert!(evs.iter().any(|e| e.kind == "review_comment"));

        // Identical semantic hash emits zero duplicate events!
        let evs_same = diff_pr_events(Some(&pr), &pr, &checks, &threads);
        assert!(evs_same.is_empty());
    }

    #[test]
    fn parse_http_etag_probe_handles_301_redirect_chain() {
        let redirected = concat!(
            "HTTP/2 301\r\n",
            "location: https://api.github.com/repositories/123/pulls\r\n",
            "\r\n",
            "HTTP/2 200\r\n",
            "etag: W/\"renamed-etag-99\"\r\n",
            "content-type: application/json\r\n",
            "\r\n",
            "[]"
        );
        let out = parse_http_etag_probe(redirected, "", true);
        assert!(out.ok);
        assert!(!out.not_modified);
        assert_eq!(out.status_code, Some(200));
        assert_eq!(out.etag.as_deref(), Some("W/\"renamed-etag-99\""));

        // HTTP 200 JSON body containing the literal text "304 Not Modified" must NOT trip 304!
        let body_mentions_304 = concat!(
            "HTTP/2 200\r\n",
            "etag: W/\"fresh-etag-1\"\r\n",
            "\r\n",
            "[{\"title\":\"Handle 304 Not Modified cleanly\"}]"
        );
        let out2 = parse_http_etag_probe(body_mentions_304, "", true);
        assert!(out2.ok);
        assert!(!out2.not_modified);
        assert_eq!(out2.status_code, Some(200));
    }
}
