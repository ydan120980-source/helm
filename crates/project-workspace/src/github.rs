use super::paths::{first_remote_url, now_iso, parse_git_remote_repo, run_cli};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::Path;

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct GithubInspectOptions {
    pub branch: Option<String>,
    pub pr_state: Option<String>,
    pub issue_state: Option<String>,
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

pub fn inspect_project_github(root: &Path, opts: &GithubInspectOptions) -> Value {
    let remote_repo = first_remote_url(root).as_deref().and_then(parse_git_remote_repo);
    let auth = run_cli("gh", &["auth", "status"], Some(root));
    let combined = format!("{}\n{}", auth.stdout, auth.stderr);
    let login = auth.ok.then(|| extract_gh_login(&combined)).flatten();

    if !auth.ok || login.is_none() {
        return json!({
            "available": false,
            "authSource": "none",
            "login": null,
            "remoteRepo": remote_repo,
            "repoInfo": null,
            "myCommits": [],
            "pullRequests": [],
            "issues": [],
            "error": "未检测到可用的 GitHub CLI 登录态，请先执行 gh auth login 或在设置页连接账号。",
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

    let repo_res = run_cli(
        "gh",
        &[
            "repo",
            "view",
            repo,
            "--json",
            "nameWithOwner,description,isPrivate,defaultBranchRef,url,stargazerCount,forkCount,issues,pushedAt",
        ],
        Some(root),
    );
    let pr_res = run_cli(
        "gh",
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--state",
            pr_state,
            "--limit",
            "30",
            "--json",
            "number,title,state,isDraft,author,headRefName,baseRefName,createdAt,updatedAt,url,additions,deletions,reviewDecision,statusCheckRollup,body",
        ],
        Some(root),
    );
    let issue_res = run_cli(
        "gh",
        &[
            "issue",
            "list",
            "--repo",
            repo,
            "--state",
            issue_state,
            "--limit",
            "30",
            "--json",
            "number,title,state,author,labels,comments,createdAt,updatedAt,url,body",
        ],
        Some(root),
    );
    let commits_endpoint = format!("repos/{repo}/commits?author={}&per_page=25{branch_param}", pct_encode(&login));
    let commit_res = run_cli("gh", &["api", &commits_endpoint], Some(root));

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
                        matches!(
                            c["conclusion"].as_str(),
                            Some("FAILURE" | "ERROR")
                        ) || matches!(c["state"].as_str(), Some("FAILURE"))
                    })
                    .count();
                let pending = rollup
                    .iter()
                    .filter(|c| {
                        c["status"].as_str() == Some("IN_PROGRESS") || c["state"].as_str() == Some("PENDING")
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
        .and_then(|(_, rest)| rest.split('/').next()?.parse::<u64>().ok());
    Ok((url, number))
}
