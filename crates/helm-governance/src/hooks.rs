//! Cross-terminal Git pre-commit hook management via Lefthook (L6).
//!
//! Ensures external CLI Agents and terminal commits obey the exact same protected-paths
//! boundary and installed fast checks as the Helm desktop UI.

use crate::contract::is_workspace_trusted;
use crate::doctor::detect_repo_profile;
use crate::models::{HookSyncResult, HookSyncStatus, HookSyncState, ProtectedPathsPolicy};
use crate::policy::load_policy;
use crate::runner::{find_executable, run_command, safe_git_args, RunSpec};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const HELM_MANAGED_MARKER: &str = "# Managed by Helm Governance";
const HELM_HASH_APPROVAL_MARKER: &str = "helm-approved-hashes.tsv";
const DEFAULT_LEFTHOOK_FILE: &str = "lefthook.yml";

fn resolve_pre_commit_hook_path(worktree: &Path) -> Option<PathBuf> {
    let git_exe = find_executable(&["git.exe", "git"], &[])?;
    let mut spec = RunSpec::new(
        git_exe,
        safe_git_args(&["rev-parse", "--git-path", "hooks/pre-commit"]),
        worktree.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(4);
    let out = run_command(&spec, &|| false).ok()?;
    if !out.success() {
        return None;
    }
    let raw = out.stdout.trim();
    if raw.is_empty() {
        return None;
    }
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        Some(p)
    } else {
        Some(worktree.join(p))
    }
}

fn probe_lefthook_version(worktree: &Path, extra_dirs: &[PathBuf]) -> Option<String> {
    // Security (P0-1): Never execute untrusted repo-local `node_modules/.bin/lefthook*`
    // during passive hook inspection. Detect local install statically; only run global PATH binary.
    for dir in extra_dirs {
        for name in ["lefthook.exe", "lefthook.cmd", "lefthook"] {
            if dir.join(name).is_file() {
                for base in ["node_modules", "ui/node_modules"] {
                    let pkg_json = worktree.join(base).join("lefthook").join("package.json");
                    if let Ok(raw) = fs::read_to_string(&pkg_json) {
                        if let Ok(parsed) = serde_json::from_str::<serde_json::Value>(&raw) {
                            if let Some(ver) = parsed.get("version").and_then(|v| v.as_str()) {
                                let clean = ver.trim();
                                if !clean.is_empty() {
                                    return Some(clean.chars().take(48).collect());
                                }
                            }
                        }
                    }
                }
                return Some("local".to_owned());
            }
        }
    }
    let exe = find_executable(&["lefthook.exe", "lefthook"], &[])?;
    let mut spec = RunSpec::new(exe, vec!["version".to_owned()], std::env::temp_dir());
    spec.timeout = Duration::from_secs(4);
    spec.max_output_bytes = 4 * 1024;
    let out = run_command(&spec, &|| false).ok()?;
    if !out.success() {
        return None;
    }
    let text = if !out.stdout.trim().is_empty() {
        out.stdout
    } else {
        out.stderr
    };
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(|l| l.chars().take(48).collect())
}

/// Converts a repo-relative glob into a lowercase POSIX `sh` `case` pattern that preserves
/// spaces & UTF-8 literally inside single quotes while keeping `*` and `?` active as wildcards.
fn format_shell_case_pattern(raw: &str) -> Option<String> {
    let trimmed = raw.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return None;
    }
    let mut norm = trimmed.trim_start_matches("./").trim_start_matches('/').to_owned();
    while norm.contains("/**") {
        norm = norm.replace("/**", "/*");
    }
    while norm.contains("**") {
        norm = norm.replace("**", "*");
    }
    let lower = norm.to_lowercase();
    let mut out = String::new();
    let mut literal = String::new();
    let flush_lit = |buf: &mut String, dst: &mut String| {
        if buf.is_empty() {
            return;
        }
        dst.push('\'');
        for ch in buf.chars() {
            if ch == '\'' {
                dst.push_str("'\\''");
            } else {
                dst.push(ch);
            }
        }
        dst.push('\'');
        buf.clear();
    };
    for ch in lower.chars() {
        if ch == '*' || ch == '?' {
            flush_lit(&mut literal, &mut out);
            out.push(ch);
        } else {
            literal.push(ch);
        }
    }
    flush_lit(&mut literal, &mut out);
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn resolve_hook_tool_cmd(
    worktree: &Path,
    tool_cwd: Option<&str>,
    names: &[&str],
    npm_pkg: &str,
    sub_args: &str,
) -> Option<(Option<&'static str>, String)> {
    let root_bin = worktree.join("node_modules/.bin");
    if root_bin.is_dir() && find_executable(names, &[root_bin]).is_some() {
        return Some((None, format!("npx --no-install {npm_pkg} {sub_args}")));
    }
    let ui_bin = worktree.join("ui/node_modules/.bin");
    if ui_bin.is_dir() && find_executable(names, &[ui_bin]).is_some() {
        // When the linter config lives inside `ui/`, set Lefthook's native `root: "ui/"` so
        // Lefthook switches cwd to `ui/` AND strips the `ui/` prefix from `{staged_files}`.
        // When config is at repo root, keep root cwd and invoke `./ui/node_modules/.bin/<tool>`.
        if tool_cwd == Some("ui") {
            return Some((Some("ui/"), format!("npx --no-install {npm_pkg} {sub_args}")));
        }
        return Some((None, format!("./ui/node_modules/.bin/{npm_pkg} {sub_args}")));
    }
    if find_executable(names, &[]).is_some() {
        return Some((None, format!("{npm_pkg} {sub_args}")));
    }
    None
}

pub fn render_lefthook_yaml(worktree: &Path, policy: &ProtectedPathsPolicy) -> String {
    let profile = detect_repo_profile(worktree);
    let patterns: Vec<String> = policy
        .protected_paths
        .iter()
        .filter_map(|p| format_shell_case_pattern(p))
        .collect();
    let case_expr = if patterns.is_empty() {
        "'agents.md'|'claude.md'|'gemini.md'|'review.md'|'.helm/policy.json'|'.deslop-please.allow'|'lefthook.yml'|'.github/workflows/'*".to_owned()
    } else {
        patterns.join("|")
    };

    let has_gitleaks = find_executable(&["gitleaks.exe", "gitleaks"], &[]).is_some();
    let has_deslop = find_executable(&["deslop-please.exe", "deslop-please"], &[]).is_some();
    let biome_cmd = if profile.has_biome_config {
        resolve_hook_tool_cmd(
            worktree,
            profile.biome_cwd.as_deref(),
            &["biome.cmd", "biome.exe", "biome"],
            "biome",
            "check --no-errors-on-unmatched {staged_files}",
        )
    } else {
        None
    };
    let eslint_cmd = if biome_cmd.is_none() && profile.has_eslint_config {
        resolve_hook_tool_cmd(
            worktree,
            profile.eslint_cwd.as_deref(),
            &["eslint.cmd", "eslint.exe", "eslint"],
            "eslint",
            "--no-warn-ignored {staged_files}",
        )
    } else {
        None
    };
    let has_ruff = profile.has_python && find_executable(&["ruff.exe", "ruff"], &[]).is_some();

    let mut lines = vec![
        format!("{HELM_MANAGED_MARKER} — 跨终端提交前确定性门禁"),
        "# 同步来源：Helm 权威受保护策略与当前仓库技术栈；在 Helm 质量门禁中按单文件哈希批准放行后会自动通过本钩子，也可临时设 HELM_ALLOW_PROTECTED=1".to_owned(),
        "pre-commit:".to_owned(),
        "  parallel: true".to_owned(),
        "  commands:".to_owned(),
        "    helm-protected-paths:".to_owned(),
        "      run: |".to_owned(),
        "        if [ \"${HELM_ALLOW_PROTECTED:-0}\" = \"1\" ]; then exit 0; fi".to_owned(),
        "        GIT_DIR_PATH=$(git rev-parse --git-dir 2>/dev/null || printf '.git')".to_owned(),
        "        APPROVAL_FILE=\"$GIT_DIR_PATH/helm-approved-hashes.tsv\"".to_owned(),
        "        TAB=$(printf '\\t')".to_owned(),
        "        git -c core.quotepath=false diff --cached --name-only --no-renames | while IFS= read -r f; do".to_owned(),
        "          f=$(printf '%s' \"$f\" | tr -d '\\r')".to_owned(),
        "          [ -z \"$f\" ] && continue".to_owned(),
        "          fl=$(printf '%s' \"$f\" | tr '[:upper:]' '[:lower:]')".to_owned(),
        "          case \"$fl\" in".to_owned(),
        format!("            {case_expr})"),
        "              BLOB_OID=$(git rev-parse --verify \":$f\" 2>/dev/null || printf 'DELETED')".to_owned(),
        "              if [ -f \"$APPROVAL_FILE\" ] && grep -Fqx \"${BLOB_OID}${TAB}${fl}\" \"$APPROVAL_FILE\"; then".to_owned(),
        "                echo \"[Helm] 已按单文件人工批准放行受保护文件: $f\"".to_owned(),
        "                continue".to_owned(),
        "              fi".to_owned(),
        "              echo \"[Helm] 阻断：禁止未经批准提交受保护治理文件: $f\"".to_owned(),
        "              echo \"[Helm] 请在 Helm「质量门禁」查看 Diff 后批准本次改动放行，或设置 HELM_ALLOW_PROTECTED=1 重试。\"".to_owned(),
        "              exit 1".to_owned(),
        "              ;;".to_owned(),
        "          esac".to_owned(),
        "        done".to_owned(),
    ];

    if has_gitleaks {
        lines.push("    gitleaks:".to_owned());
        lines.push("      run: gitleaks protect --staged --redact --no-banner".to_owned());
    } else {
        lines.push("    # gitleaks: # 未检测到 gitleaks，安装后可启用（winget install Gitleaks.Gitleaks）".to_owned());
        lines.push("    #   run: gitleaks protect --staged --redact --no-banner".to_owned());
    }

    if profile.has_rust || profile.has_ts_js || profile.has_python {
        let allow_arg = if worktree.join(".deslop-please.allow").is_file() {
            " --allow .deslop-please.allow"
        } else {
            ""
        };
        if has_deslop {
            lines.push("    deslop-please:".to_owned());
            lines.push(format!("      run: deslop-please{allow_arg}"));
        } else {
            lines.push("    # deslop-please: # 未检测到 deslop-please，安装后可启用（cargo install deslop-please）".to_owned());
            lines.push(format!("    #   run: deslop-please{allow_arg}"));
        }
    }

    if let Some((root, cmd)) = biome_cmd {
        lines.push("    biome:".to_owned());
        if let Some(r) = root {
            lines.push(format!("      root: \"{r}\""));
        }
        lines.push("      glob: \"*.{js,ts,jsx,tsx,json,jsonc}\"".to_owned());
        lines.push(format!("      run: {cmd}"));
    } else if let Some((root, cmd)) = eslint_cmd {
        lines.push("    eslint:".to_owned());
        if let Some(r) = root {
            lines.push(format!("      root: \"{r}\""));
        }
        lines.push("      glob: \"*.{js,mjs,cjs,ts,tsx}\"".to_owned());
        lines.push(format!("      run: {cmd}"));
    }

    if has_ruff {
        lines.push("    ruff:".to_owned());
        lines.push("      glob: \"*.py\"".to_owned());
        lines.push("      run: ruff check {staged_files}".to_owned());
    }

    lines.push(String::new());
    lines.join("\n")
}

pub fn inspect_hooks_status(worktree: &Path) -> HookSyncStatus {
    let profile = detect_repo_profile(worktree);
    let policy = load_policy(worktree);
    let preview_yaml = render_lefthook_yaml(worktree, &policy);

    if !profile.has_git {
        return HookSyncStatus {
            state: HookSyncState::NotGit,
            lefthook_installed: false,
            lefthook_version: None,
            config_exists: false,
            config_path: None,
            git_hook_installed: false,
            managed_by_helm: false,
            supports_hash_approval: false,
            preview_yaml,
            summary: "非 Git 仓库，无需同步提交前钩子".to_owned(),
        };
    }

    let lefthook_version = probe_lefthook_version(worktree, &profile.local_bin_dirs);
    let lefthook_installed = lefthook_version.is_some();
    let config_path = profile.docs.lefthook_path.clone();
    let config_exists = config_path.is_some();
    let config_content = config_path
        .as_deref()
        .and_then(|rel| fs::read_to_string(worktree.join(rel)).ok());
    let managed_by_helm = config_content
        .as_deref()
        .is_some_and(|text| text.contains(HELM_MANAGED_MARKER));
    let supports_hash_approval = config_content
        .as_deref()
        .is_some_and(|text| text.contains(HELM_HASH_APPROVAL_MARKER));

    let hook_file = resolve_pre_commit_hook_path(worktree);
    let (git_hook_installed, custom_hook_present) = match hook_file.and_then(|p| fs::read_to_string(p).ok()) {
        Some(content) => {
            let lower = content.to_ascii_lowercase();
            if lower.contains("lefthook") {
                (true, false)
            } else {
                (false, !content.trim().is_empty())
            }
        }
        None => (false, false),
    };

    let (state, summary) = if config_exists && git_hook_installed {
        (
            HookSyncState::Synced,
            if managed_by_helm {
                "Lefthook 已同步：终端与外部 Agent 的 git commit 均受受保护路径与门禁拦截".to_owned()
            } else {
                "检测到仓库既有 Lefthook 配置并已挂载 Git pre-commit 钩子".to_owned()
            },
        )
    } else if config_exists {
        (
            HookSyncState::ConfigOnly,
            if lefthook_installed {
                "已存在 lefthook.yml，但尚未安装到 .git/hooks/pre-commit，可一键执行同步安装".to_owned()
            } else {
                "已存在 lefthook.yml，请先在本机安装 lefthook 后再执行安装激活".to_owned()
            },
        )
    } else if custom_hook_present {
        (
            HookSyncState::CustomHooks,
            "检测到既有自定义 Git pre-commit 钩子（未使用 Lefthook），同步前请确认是否覆盖".to_owned(),
        )
    } else {
        (
            HookSyncState::NotConfigured,
            "尚未配置跨终端提交拦截：外部 Agent 在终端直接 git commit 不会触发本地门禁".to_owned(),
        )
    };

    HookSyncStatus {
        state,
        lefthook_installed,
        lefthook_version,
        config_exists,
        config_path,
        git_hook_installed,
        managed_by_helm,
        supports_hash_approval,
        preview_yaml,
        summary,
    }
}

pub fn sync_hooks(
    data_root: &Path,
    project_id: &str,
    worktree: &Path,
    overwrite: bool,
    run_install: bool,
) -> Result<HookSyncResult, String> {
    if !worktree.is_dir() {
        return Err("PROJECT_NOT_FOUND".to_owned());
    }
    let trusted = is_workspace_trusted(data_root, project_id, worktree);
    if run_install && !trusted {
        return Err("GOVERNANCE_WORKSPACE_UNTRUSTED".to_owned());
    }
    let profile = detect_repo_profile(worktree);
    if !profile.has_git {
        return Err("PROJECT_NOT_GIT".to_owned());
    }

    let policy = load_policy(worktree);
    let yaml = render_lefthook_yaml(worktree, &policy);
    let target_rel = profile
        .docs
        .lefthook_path
        .unwrap_or_else(|| DEFAULT_LEFTHOOK_FILE.to_owned());
    let target = worktree.join(&target_rel);

    if let Ok(meta) = fs::symlink_metadata(&target) {
        if meta.file_type().is_symlink() {
            return Err("GOVERNANCE_PATH_REJECTED".to_owned());
        }
        let existing = fs::read_to_string(&target).unwrap_or_default();
        let is_managed = existing.contains(HELM_MANAGED_MARKER);
        if !overwrite && !is_managed {
            let status = inspect_hooks_status(worktree);
            return Ok(HookSyncResult {
                config_path: target_rel,
                wrote_config: false,
                ran_install: false,
                install_ok: false,
                message: "仓库已存在自定义 lefthook 配置，未勾选覆盖时保留原文件。".to_owned(),
                status,
            });
        }
    }

    let tmp = worktree.join(format!("{target_rel}.helm.tmp"));
    fs::write(&tmp, &yaml).map_err(|_| "GOVERNANCE_WRITE_FAILED".to_owned())?;
    fs::rename(&tmp, &target).map_err(|_| {
        let _ = fs::remove_file(&tmp);
        "GOVERNANCE_WRITE_FAILED".to_owned()
    })?;
    let wrote_config = true;

    let mut ran_install = false;
    let mut install_ok = false;
    let mut install_note = String::new();

    if run_install {
        if let Some(exe) = find_executable(&["lefthook.exe", "lefthook"], &profile.local_bin_dirs) {
            ran_install = true;
            let mut spec = RunSpec::new(exe, vec!["install".to_owned()], worktree.to_path_buf());
            spec.timeout = Duration::from_secs(15);
            match run_command(&spec, &|| false) {
                Ok(out) if out.success() => {
                    install_ok = true;
                    install_note = "并已执行 lefthook install 激活 Git pre-commit 钩子".to_owned();
                }
                Ok(out) => {
                    let detail = out
                        .stderr
                        .lines()
                        .chain(out.stdout.lines())
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or("lefthook install 返回非零退出码");
                    install_note = format!("，但 lefthook install 未成功（{}）", detail.trim());
                }
                Err(code) => {
                    install_note = format!("，但启动 lefthook install 失败（{code}）");
                }
            }
        } else {
            install_note = "；本机尚未安装 lefthook，请安装后运行 `lefthook install` 激活".to_owned();
        }
    }

    let status = inspect_hooks_status(worktree);
    let message = format!(
        "已写入 `{target_rel}`{install_note}（首次提交 `{target_rel}` 本身时需设置 HELM_ALLOW_PROTECTED=1 或临时开启受保护放行）"
    );

    Ok(HookSyncResult {
        config_path: target_rel,
        wrote_config,
        ran_install,
        install_ok,
        message,
        status,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::policy::default_policy;
    use std::process::Command;

    #[test]
    fn render_lefthook_yaml_includes_protected_paths_and_managed_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let mut policy = default_policy();
        policy.protected_paths.push("docs/my rules.md".to_owned());
        let yaml = render_lefthook_yaml(tmp.path(), &policy);
        assert!(yaml.contains(HELM_MANAGED_MARKER));
        assert!(yaml.contains("helm-protected-paths:"));
        assert!(yaml.contains("'agents.md'"));
        assert!(yaml.contains("'review.md'"));
        assert!(yaml.contains("'.github/workflows/'*"));
        assert!(yaml.contains("'docs/my rules.md'"));
        assert!(yaml.contains("HELM_ALLOW_PROTECTED"));
        assert!(!yaml.contains("allowProtectedEdits"));
    }

    fn extract_protected_hook_script(yaml: &str) -> String {
        let mut script = Vec::new();
        let mut inside = false;
        for line in yaml.lines() {
            if line.trim() == "run: |" {
                inside = true;
                continue;
            }
            if inside {
                if let Some(stripped) = line.strip_prefix("        ") {
                    script.push(stripped);
                } else {
                    break;
                }
            }
        }
        script.join("\n")
    }

    fn find_posix_sh() -> Option<PathBuf> {
        if let Some(sh) = find_executable(&["sh.exe", "sh"], &[]) {
            return Some(sh);
        }
        if let Some(git) = find_executable(&["git.exe"], &[]) {
            if let Some(root) = git.parent().and_then(Path::parent) {
                for rel in ["bin/sh.exe", "usr/bin/sh.exe"] {
                    let cand = root.join(rel);
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        None
    }

    #[test]
    fn protected_paths_hook_blocks_bypasses_and_handles_spaces_in_sh() {
        let Some(sh) = find_posix_sh() else {
            return;
        };
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(repo.join(".github/workflows")).unwrap();
        let run_git = |args: &[&str]| {
            let out = Command::new("git").arg("-C").arg(&repo).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        assert!(Command::new("git").args(["init", "-b", "main"]).arg(&repo).status().unwrap().success());
        run_git(&["config", "user.name", "Test"]);
        run_git(&["config", "user.email", "test@example.com"]);
        fs::write(repo.join("REVIEW.md"), "base\n").unwrap();
        fs::write(repo.join("README.md"), "base\n").unwrap();
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "init"]);

        let mut policy = default_policy();
        policy.protected_paths.push("docs/my rules.md".to_owned());
        let yaml = render_lefthook_yaml(&repo, &policy);
        let script = extract_protected_hook_script(&yaml);

        let run_hook = |allow_env: bool| -> i32 {
            let mut cmd = Command::new(&sh);
            cmd.arg("-c").arg(&script).current_dir(&repo);
            if allow_env {
                cmd.env("HELM_ALLOW_PROTECTED", "1");
            } else {
                cmd.env_remove("HELM_ALLOW_PROTECTED");
            }
            cmd.output().unwrap().status.code().unwrap_or(1)
        };

        // 1. Unrelated file with space + protected token ("foo AGENTS.md") MUST NOT false-positive!
        fs::write(repo.join("foo AGENTS.md"), "harmless\n").unwrap();
        run_git(&["add", "foo AGENTS.md"]);
        assert_eq!(run_hook(false), 0, "file 'foo AGENTS.md' must not be split into AGENTS.md");
        run_git(&["reset"]);
        let _ = fs::remove_file(repo.join("foo AGENTS.md"));

        // 2. Lowercase `agents.md` MUST be blocked (Windows NTFS case-bypass defense).
        fs::write(repo.join("agents.md"), "bypass\n").unwrap();
        run_git(&["add", "agents.md"]);
        assert_ne!(run_hook(false), 0, "lowercase agents.md must be blocked");
        assert_eq!(run_hook(true), 0, "HELM_ALLOW_PROTECTED=1 must allow");
        run_git(&["reset"]);
        let _ = fs::remove_file(repo.join("agents.md"));

        // 3. Spaced path inside `.github/workflows/my ci.yml` MUST be blocked cleanly.
        fs::write(repo.join(".github/workflows/my ci.yml"), "name: ci\n").unwrap();
        run_git(&["add", ".github/workflows/my ci.yml"]);
        assert_ne!(run_hook(false), 0, "spaced workflow file must be blocked");
        run_git(&["reset"]);
        let _ = fs::remove_file(repo.join(".github/workflows/my ci.yml"));

        // 4. `git mv REVIEW.md notes.md` MUST be blocked via `--no-renames`.
        run_git(&["mv", "REVIEW.md", "notes.md"]);
        assert_ne!(run_hook(false), 0, "git mv of protected REVIEW.md must be blocked");

        // 5. Working-tree `.helm/policy.json` with `"allowProtectedEdits": true` MUST NOT bypass hook (P1-4)!
        fs::create_dir_all(repo.join(".helm")).unwrap();
        fs::write(repo.join(".helm/policy.json"), "{\"allowProtectedEdits\": true}\n").unwrap();
        assert_ne!(run_hook(false), 0, "working-tree policy.json must NOT bypass protected hook");
        assert_eq!(run_hook(true), 0, "explicit HELM_ALLOW_PROTECTED=1 env override still works");
    }

    #[test]
    fn ui_local_linter_uses_lefthook_root_or_relative_bin_without_prefix_duplication() {
        let tmp = tempfile::tempdir().unwrap();
        let ui_bin = tmp.path().join("ui/node_modules/.bin");
        fs::create_dir_all(&ui_bin).unwrap();
        fs::write(ui_bin.join("eslint.cmd"), "@echo off\r\n").unwrap();
        fs::write(tmp.path().join("ui/eslint.config.js"), "export default [];\n").unwrap();

        let yaml_ui = render_lefthook_yaml(tmp.path(), &default_policy());
        assert!(yaml_ui.contains("root: \"ui/\""));
        assert!(yaml_ui.contains("run: npx --no-install eslint --no-warn-ignored {staged_files}"));
        assert!(!yaml_ui.contains("npm --prefix ui exec"));

        // If eslint config is at repo root while binary is in ui/node_modules/.bin, keep root cwd.
        fs::write(tmp.path().join("eslint.config.js"), "export default [];\n").unwrap();
        let yaml_root = render_lefthook_yaml(tmp.path(), &default_policy());
        assert!(!yaml_root.contains("root: \"ui/\""));
        assert!(yaml_root.contains("run: ./ui/node_modules/.bin/eslint --no-warn-ignored {staged_files}"));
    }

    #[test]
    fn sync_hooks_respects_custom_config_unless_overwrite_enabled() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&repo).unwrap();
        let st = Command::new("git")
            .args(["init", "-b", "main"])
            .arg(&repo)
            .status()
            .unwrap();
        assert!(st.success());

        // Custom unmanaged lefthook.yml should not be clobbered when overwrite=false.
        let app_data = tmp.path().join("app-data");
        fs::write(repo.join("lefthook.yml"), "pre-commit:\n  commands:\n    custom:\n      run: echo hi\n").unwrap();
        let r1 = sync_hooks(&app_data, "proj1", &repo, false, false).unwrap();
        assert!(!r1.wrote_config);
        assert!(!r1.status.managed_by_helm);

        // Untrusted repo must be refused when run_install=true (prevents local node_modules/.bin RCE).
        let err = sync_hooks(&app_data, "proj1", &repo, true, true).unwrap_err();
        assert_eq!(err, "GOVERNANCE_WORKSPACE_UNTRUSTED");

        // With overwrite=true and run_install=false it replaces with Helm-managed config.
        let r2 = sync_hooks(&app_data, "proj1", &repo, true, false).unwrap();
        assert!(r2.wrote_config);
        assert!(r2.status.managed_by_helm);
        assert_eq!(r2.status.state, HookSyncState::ConfigOnly);
    }
}
