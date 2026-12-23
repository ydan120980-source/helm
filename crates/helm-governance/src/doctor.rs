//! Toolchain Doctor: probes project manifests and only checks external CLIs
//! applicable to the selected repository, reporting honest availability & install hints.

use crate::models::{
    now_iso, DocPresence, GateTier, GovernanceLayer, ToolDoctorEntry, ToolchainDoctorReport,
};
use crate::policy::POLICY_REL_PATH;
use crate::runner::{find_executable, run_command, RunSpec};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct DetectedRepoProfile {
    pub stacks: Vec<String>,
    pub has_git: bool,
    pub has_ts_js: bool,
    pub has_biome_config: bool,
    pub biome_cwd: Option<String>,
    pub has_eslint_config: bool,
    pub eslint_cwd: Option<String>,
    pub has_knip_config: bool,
    pub has_vitest: bool,
    pub vitest_cwd: Option<String>,
    pub has_playwright_config: bool,
    pub playwright_cwd: Option<String>,
    pub playwright_script_name: Option<String>,
    pub tsconfig_rel: Option<String>,
    pub has_rust: bool,
    pub cargo_is_workspace: bool,
    pub cargo_has_default_members: bool,
    pub has_python: bool,
    pub test_script_name: Option<String>,
    pub local_bin_dirs: Vec<PathBuf>,
    pub docs: DocPresence,
}

fn is_safe_script_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_' | '.'))
}

fn first_existing(root: &Path, rels: &[&str]) -> Option<String> {
    for rel in rels {
        let p = root.join(rel);
        if p.is_file() {
            return Some((*rel).to_owned());
        }
    }
    None
}

fn package_has_dep(pkg: &Value, name: &str) -> bool {
    ["dependencies", "devDependencies", "peerDependencies"]
        .iter()
        .any(|sec| pkg.get(*sec).and_then(Value::as_object).is_some_and(|m| m.contains_key(name)))
}

pub fn detect_repo_profile(worktree: &Path) -> DetectedRepoProfile {
    let mut stacks = Vec::new();
    let has_git = worktree.join(".git").exists();
    if has_git {
        stacks.push("git".to_owned());
    }

    let mut has_ts_js = false;
    let root_biome =
        worktree.join("biome.json").is_file() || worktree.join("biome.jsonc").is_file();
    let ui_biome =
        worktree.join("ui/biome.json").is_file() || worktree.join("ui/biome.jsonc").is_file();
    let mut has_biome_config = root_biome || ui_biome;
    let mut biome_cwd: Option<String> = if root_biome {
        None
    } else if ui_biome {
        Some("ui".to_owned())
    } else {
        None
    };

    let eslint_files = [
        "eslint.config.js",
        "eslint.config.mjs",
        "eslint.config.cjs",
        "eslint.config.ts",
        ".eslintrc",
        ".eslintrc.js",
        ".eslintrc.cjs",
        ".eslintrc.json",
    ];
    let root_eslint = eslint_files.iter().any(|name| worktree.join(name).is_file());
    let ui_eslint = eslint_files
        .iter()
        .any(|name| worktree.join("ui").join(name).is_file());
    let mut has_eslint_config = root_eslint || ui_eslint;
    let mut eslint_cwd: Option<String> = if root_eslint {
        None
    } else if ui_eslint {
        Some("ui".to_owned())
    } else {
        None
    };

    let mut has_knip_config = [
        "knip.json",
        "knip.jsonc",
        "knip.config.ts",
        "knip.config.js",
        "knip.config.mjs",
        "knip.config.cjs",
    ]
    .iter()
    .any(|name| worktree.join(name).is_file());
    let vitest_files = [
        "vitest.config.ts",
        "vitest.config.mts",
        "vitest.config.js",
        "vitest.config.mjs",
    ];
    let root_vitest = vitest_files.iter().any(|name| worktree.join(name).is_file());
    let ui_vitest = vitest_files
        .iter()
        .any(|name| worktree.join("ui").join(name).is_file());
    let mut has_vitest = root_vitest || ui_vitest;
    let mut vitest_cwd: Option<String> = if root_vitest {
        None
    } else if ui_vitest {
        Some("ui".to_owned())
    } else {
        None
    };
    let root_playwright_config = [
        "playwright.config.ts",
        "playwright.config.js",
        "playwright.config.mjs",
        "playwright.config.cjs",
    ]
    .iter()
    .any(|name| worktree.join(name).is_file());
    let ui_playwright_config = [
        "ui/playwright.config.ts",
        "ui/playwright.config.js",
        "ui/playwright.config.mjs",
        "ui/playwright.config.cjs",
    ]
    .iter()
    .any(|name| worktree.join(name).is_file());
    let mut has_playwright_config = root_playwright_config || ui_playwright_config;
    let mut playwright_cwd = if !root_playwright_config && ui_playwright_config {
        Some("ui".to_owned())
    } else {
        None
    };
    let mut playwright_script_name: Option<String> = None;

    let mut test_script_name: Option<String> = None;
    let mut local_bin_dirs = Vec::new();
    for rel_nm in ["node_modules/.bin", "ui/node_modules/.bin"] {
        let p = worktree.join(rel_nm);
        if p.is_dir() {
            local_bin_dirs.push(p);
        }
    }

    for rel_pkg in ["package.json", "ui/package.json"] {
        let pkg_path = worktree.join(rel_pkg);
        let Ok(raw) = fs::read_to_string(&pkg_path) else {
            continue;
        };
        has_ts_js = true;
        if let Ok(pkg) = serde_json::from_str::<Value>(&raw) {
            if package_has_dep(&pkg, "@biomejs/biome") {
                if !has_biome_config && rel_pkg == "ui/package.json" {
                    biome_cwd = Some("ui".to_owned());
                }
                has_biome_config = true;
            }
            if package_has_dep(&pkg, "eslint") {
                if !has_eslint_config && rel_pkg == "ui/package.json" {
                    eslint_cwd = Some("ui".to_owned());
                }
                has_eslint_config = true;
            }
            if package_has_dep(&pkg, "knip") {
                has_knip_config = true;
            }
            if package_has_dep(&pkg, "vitest") {
                if !has_vitest && rel_pkg == "ui/package.json" {
                    vitest_cwd = Some("ui".to_owned());
                }
                has_vitest = true;
            }
            if let Some(scripts) = pkg.get("scripts").and_then(Value::as_object) {
                if rel_pkg == "package.json" && test_script_name.is_none() {
                    for preferred in ["test:unit", "test", "verify"] {
                        if scripts.contains_key(preferred) && is_safe_script_name(preferred) {
                            test_script_name = Some(preferred.to_owned());
                            break;
                        }
                    }
                }
                if playwright_script_name.is_none() {
                    for preferred in ["test:e2e", "e2e", "test:playwright"] {
                        if scripts.contains_key(preferred) && is_safe_script_name(preferred) {
                            playwright_script_name = Some(preferred.to_owned());
                            has_playwright_config = true;
                            playwright_cwd = if rel_pkg == "ui/package.json" {
                                Some("ui".to_owned())
                            } else {
                                None
                            };
                            break;
                        }
                    }
                }
            }
        }
    }

    let tsconfig_rel = first_existing(worktree, &["tsconfig.json", "ui/tsconfig.json"]);
    if tsconfig_rel.is_some() {
        has_ts_js = true;
    }
    if has_ts_js {
        stacks.push("ts_js".to_owned());
    }

    let cargo_toml_path = worktree.join("Cargo.toml");
    let has_rust = cargo_toml_path.is_file();
    let (cargo_is_workspace, cargo_has_default_members) = if has_rust {
        let raw = fs::read_to_string(&cargo_toml_path).unwrap_or_default();
        (raw.contains("[workspace]"), raw.contains("default-members"))
    } else {
        (false, false)
    };
    if has_rust {
        stacks.push("rust".to_owned());
    }

    let has_python = worktree.join("pyproject.toml").is_file()
        || worktree.join("requirements.txt").is_file()
        || worktree.join("setup.py").is_file();
    if has_python {
        stacks.push("python".to_owned());
    }

    if worktree.join("go.mod").is_file() {
        stacks.push("go".to_owned());
    }

    let review_md_path = first_existing(worktree, &["REVIEW.md", ".github/REVIEW.md"]);
    let agents_md_path = first_existing(worktree, &["AGENTS.md", "CLAUDE.md", "GEMINI.md"]);
    let policy_path = first_existing(worktree, &[POLICY_REL_PATH]);
    let has_allow_file = worktree.join(".deslop-please.allow").is_file();
    let lefthook_path = first_existing(
        worktree,
        &["lefthook.yml", ".lefthook.yml", "lefthook.yaml", ".lefthook.yaml"],
    );

    DetectedRepoProfile {
        stacks,
        has_git,
        has_ts_js,
        has_biome_config,
        biome_cwd,
        has_eslint_config,
        eslint_cwd,
        has_knip_config,
        has_vitest,
        vitest_cwd,
        has_playwright_config,
        playwright_cwd,
        playwright_script_name,
        tsconfig_rel,
        has_rust,
        cargo_is_workspace,
        cargo_has_default_members,
        has_python,
        test_script_name,
        local_bin_dirs,
        docs: DocPresence {
            has_review_md: review_md_path.is_some(),
            review_md_path,
            has_agents_md: agents_md_path.is_some(),
            agents_md_path,
            has_policy_file: policy_path.is_some(),
            policy_path,
            has_allow_file,
            has_lefthook_config: lefthook_path.is_some(),
            lefthook_path,
        },
    }
}

fn probe_version(exe: &Path, args: &[&str], cwd: &Path) -> Option<String> {
    let mut spec = RunSpec::new(
        exe.to_path_buf(),
        args.iter().map(|s| (*s).to_owned()).collect(),
        cwd.to_path_buf(),
    );
    spec.timeout = Duration::from_secs(4);
    spec.max_output_bytes = 8 * 1024;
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
        .map(|l| l.chars().take(64).collect())
}

fn find_local_binary(names: &[&str], extra_dirs: &[PathBuf]) -> Option<PathBuf> {
    for dir in extra_dirs {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn read_static_npm_version(worktree: &Path, pkg_names: &[&str]) -> Option<String> {
    for pkg in pkg_names {
        for base in ["node_modules", "ui/node_modules"] {
            let pkg_json = worktree.join(base).join(pkg).join("package.json");
            if let Ok(raw) = fs::read_to_string(&pkg_json) {
                if let Ok(parsed) = serde_json::from_str::<Value>(&raw) {
                    if let Some(ver) = parsed.get("version").and_then(Value::as_str) {
                        let clean = ver.trim();
                        if !clean.is_empty() {
                            return Some(clean.chars().take(48).collect());
                        }
                    }
                }
            }
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn probe_tool(
    id: &str,
    name: &str,
    layer: GovernanceLayer,
    tier: GateTier,
    applicable: bool,
    names: &[&str],
    version_args: &[&str],
    extra_dirs: &[PathBuf],
    npm_pkgs: &[&str],
    cwd: &Path,
    install_hint: &str,
    reason: &str,
) -> ToolDoctorEntry {
    if !applicable {
        return ToolDoctorEntry {
            id: id.to_owned(),
            name: name.to_owned(),
            layer,
            tier,
            applicable: false,
            installed: false,
            version: None,
            resolved_path: None,
            install_hint: install_hint.to_owned(),
            reason: reason.to_owned(),
        };
    }
    // Security (P0-1): NEVER execute binaries from untrusted repo-local `node_modules/.bin`
    // during passive doctor inspection. Detect local binaries statically from disk + package.json.
    if !extra_dirs.is_empty() {
        if let Some(local_exe) = find_local_binary(names, extra_dirs) {
            let ver = read_static_npm_version(cwd, npm_pkgs).or_else(|| Some("local".to_owned()));
            return ToolDoctorEntry {
                id: id.to_owned(),
                name: name.to_owned(),
                layer,
                tier,
                applicable: true,
                installed: true,
                version: ver,
                resolved_path: Some(project_workspace::display_path(&local_exe)),
                install_hint: install_hint.to_owned(),
                reason: reason.to_owned(),
            };
        }
    }
    // Global PATH-only executable probe using a neutral cwd so untrusted repo config files
    // (`rust-toolchain.toml`, `.cargo/config.toml`, `.npmrc`) are never parsed passively.
    let neutral_cwd = std::env::temp_dir();
    let resolved = find_executable(names, &[]);
    let (installed, version, resolved_path) = match resolved {
        Some(exe) => {
            let ver = probe_version(&exe, version_args, &neutral_cwd);
            (
                ver.is_some(),
                ver,
                Some(project_workspace::display_path(&exe)),
            )
        }
        None => (false, None, None),
    };
    ToolDoctorEntry {
        id: id.to_owned(),
        name: name.to_owned(),
        layer,
        tier,
        applicable: true,
        installed,
        version,
        resolved_path,
        install_hint: install_hint.to_owned(),
        reason: reason.to_owned(),
    }
}

pub fn inspect_toolchain_doctor(project_id: &str, worktree: &Path) -> ToolchainDoctorReport {
    let profile = detect_repo_profile(worktree);
    let mut tools = Vec::new();

    // L5: Gitleaks (always applicable for source repos)
    tools.push(probe_tool(
        "gitleaks",
        "Gitleaks（密钥防泄露）",
        GovernanceLayer::L5,
        GateTier::Quick,
        true,
        &["gitleaks.exe", "gitleaks"],
        &["version"],
        &[],
        &[],
        worktree,
        if cfg!(windows) {
            "winget install Gitleaks.Gitleaks"
        } else {
            "brew install gitleaks"
        },
        "拦截硬编码密钥、API Token 与敏感凭据进入代码库",
    ));

    // L2: deslop-please (architecture linter, optional external companion to built-in cycle scan)
    tools.push(probe_tool(
        "deslop-please",
        "deslop-please（宏观架构门禁）",
        GovernanceLayer::L2,
        GateTier::Quick,
        profile.has_rust || profile.has_ts_js || profile.has_python,
        &["deslop-please.exe", "deslop-please"],
        &["--version"],
        &[],
        &[],
        worktree,
        "cargo install deslop-please",
        "检查循环依赖、字段泄露、浅模块与脆弱 sleep 测试（Windows 需通过 Cargo 编译安装；缺失时内置循环扫描仍运行）",
    ));

    // L3: TS / JS tools (routed by project configuration)
    if profile.has_biome_config {
        tools.push(probe_tool(
            "biome",
            "Biome（TS/JS 极速静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            true,
            &["biome.cmd", "biome.exe", "biome"],
            &["--version"],
            &profile.local_bin_dirs,
            &["@biomejs/biome"],
            worktree,
            "npm install -D @biomejs/biome",
            "检测到 Biome 配置或依赖，用于秒级代码规范检查",
        ));
    }
    if profile.has_eslint_config {
        tools.push(probe_tool(
            "eslint",
            "ESLint（JS/TS 静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            true,
            &["eslint.cmd", "eslint.exe", "eslint"],
            &["--version"],
            &profile.local_bin_dirs,
            &["eslint"],
            worktree,
            "npm ci",
            "检测到 ESLint 配置或依赖，复用项目既有 Lint 规则",
        ));
    }
    if profile.tsconfig_rel.is_some() {
        tools.push(probe_tool(
            "tsc",
            "TypeScript 类型检查 (tsc)",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            true,
            &["tsc.cmd", "tsc.exe", "tsc"],
            &["--version"],
            &profile.local_bin_dirs,
            &["typescript"],
            worktree,
            "npm ci",
            "检测到 tsconfig.json，提交前执行严格类型检查",
        ));
    }

    // L3: Rust Clippy (Tier 2 ONLY, never Tier 1)
    if profile.has_rust {
        tools.push(probe_tool(
            "clippy",
            "Cargo Clippy（Rust 静态门禁）",
            GovernanceLayer::L3,
            GateTier::PreCommit,
            true,
            &["cargo.exe", "cargo"],
            &["clippy", "--version"],
            &[],
            &[],
            worktree,
            "rustup component add clippy",
            "检测到 Cargo.toml，提交前执行 Rust 静态与架构警告检查",
        ));
    }

    // L3: Python Ruff
    if profile.has_python {
        tools.push(probe_tool(
            "ruff",
            "Ruff（Python 极速静态检查）",
            GovernanceLayer::L3,
            GateTier::Quick,
            true,
            &["ruff.exe", "ruff"],
            &["--version"],
            &[],
            &[],
            worktree,
            if cfg!(windows) {
                "winget install astral-sh.ruff"
            } else {
                "pip install ruff"
            },
            "检测到 Python 项目清单，用于毫秒级静态检查",
        ));
    }

    // L4: Project test entrypoints (independent per stack so mixed Node+Rust repos run BOTH!)
    if profile.has_vitest {
        tools.push(probe_tool(
            "project-tests-vitest",
            "Vitest（增量单元测试）",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            true,
            &["vitest.cmd", "vitest.exe", "vitest"],
            &["--version"],
            &profile.local_bin_dirs,
            &["vitest"],
            worktree,
            "npm ci",
            "检测到 Vitest 配置，提交前自动运行 --changed 增量行为测试",
        ));
    } else if profile.test_script_name.is_some() {
        tools.push(probe_tool(
            "project-tests-npm",
            "项目测试套件 (npm)",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            true,
            &["npm.cmd", "npm.exe", "npm"],
            &["--version"],
            &[],
            &[],
            worktree,
            "安装 Node.js >= 22",
            "复用 package.json 声明的测试脚本执行行为回归验证",
        ));
    }
    if profile.has_rust {
        let has_nextest = find_executable(&["cargo-nextest.exe", "cargo-nextest"], &[]).is_some();
        if has_nextest {
            tools.push(probe_tool(
                "project-tests-rust",
                "Cargo Nextest（Rust 并发单元测试）",
                GovernanceLayer::L4,
                GateTier::PreCommit,
                true,
                &["cargo-nextest.exe", "cargo-nextest"],
                &["--version"],
                &[],
                &[],
                worktree,
                "cargo install cargo-nextest --locked",
                "检测到 cargo-nextest，提交前执行快速隔离 Rust 测试",
            ));
        } else {
            tools.push(probe_tool(
                "project-tests-rust",
                "Cargo Test（Rust 单元测试）",
                GovernanceLayer::L4,
                GateTier::PreCommit,
                true,
                &["cargo.exe", "cargo"],
                &["--version"],
                &[],
                &[],
                worktree,
                "安装 Rustup 工具链（可选安装 cargo-nextest 加速）",
                "执行 Cargo 单元测试（混合仓库与 JS 测试独立运行，互不屏蔽）",
            ));
        }
    }
    if profile.has_python {
        tools.push(probe_tool(
            "project-tests-python",
            "Pytest / Python Unittest",
            GovernanceLayer::L4,
            GateTier::PreCommit,
            true,
            &["pytest.exe", "pytest", "py.exe", "python.exe", "python3"],
            &["--version"],
            &[],
            &[],
            worktree,
            "pip install pytest",
            "优先运行 pytest，未安装时自动回退至 python -m unittest discover",
        ));
    }

    // L6: Lefthook (cross-terminal Git pre-commit enforcement)
    if profile.has_git {
        tools.push(probe_tool(
            "lefthook",
            "Lefthook（跨终端 Git 钩子拦截）",
            GovernanceLayer::L6,
            GateTier::Quick,
            true,
            &["lefthook.exe", "lefthook"],
            &["version"],
            &profile.local_bin_dirs,
            &["lefthook"],
            worktree,
            if cfg!(windows) {
                "winget install EvilMartians.Lefthook"
            } else {
                "brew install lefthook"
            },
            "将受保护路径与快速门禁同步到 Git pre-commit，防止终端/外部 Agent 直接绕过 Helm 提交",
        ));
    }

    // L3 (Tier 3 Full): Knip — ONLY enabled when repo explicitly declares knip config/dep!
    if profile.has_knip_config {
        tools.push(probe_tool(
            "knip",
            "Knip（TS/JS 死代码与未用依赖）",
            GovernanceLayer::L3,
            GateTier::Full,
            true,
            &["knip.cmd", "knip.exe", "knip"],
            &["--version"],
            &profile.local_bin_dirs,
            &["knip"],
            worktree,
            "npm install -D knip",
            "检测到 knip 配置/依赖，合并前扫描未使用的文件、导出符号与冗余依赖（Tier 3）",
        ));
    }

    // L3 (Tier 3 Full): cargo-machete (fast non-compiling Rust unused deps)
    if profile.has_rust {
        tools.push(probe_tool(
            "cargo-machete",
            "cargo-machete（Rust 冗余依赖扫描）",
            GovernanceLayer::L3,
            GateTier::Full,
            true,
            &["cargo-machete.exe", "cargo-machete"],
            &["--version"],
            &[],
            &[],
            worktree,
            "cargo install cargo-machete",
            "不触发编译快速定位 Cargo.toml 中未被引用的冗余依赖（Tier 3）",
        ));

        // L5 (Tier 3 Full): cargo-deny (Rust advisories/licenses/bans)
        tools.push(probe_tool(
            "cargo-deny",
            "cargo-deny（Rust 供应链漏洞与协议审计）",
            GovernanceLayer::L5,
            GateTier::Full,
            true,
            &["cargo-deny.exe", "cargo-deny"],
            &["--version"],
            &[],
            &[],
            worktree,
            "cargo install --locked cargo-deny",
            "合并前核查 Rust 依赖安全通告（RustSec）、禁用包与开源协议（Tier 3）",
        ));
    }

    // L5 (Tier 3 Full): Trivy (multi-language dependency & IaC vulnerability scan)
    tools.push(probe_tool(
        "trivy",
        "Trivy（全栈依赖漏洞与配置审计）",
        GovernanceLayer::L5,
        GateTier::Full,
        true,
        &["trivy.exe", "trivy"],
        &["--version"],
        &[],
        &[],
        worktree,
        if cfg!(windows) {
            "winget install AquaSecurity.Trivy"
        } else {
            "brew install trivy"
        },
        "合并前扫描高危/严重依赖漏洞（CVE）与配置安全风险（Tier 3）",
    ));

    // L4 (Tier 3 Full): Playwright E2E (only when repo declares Playwright)
    if profile.has_playwright_config {
        tools.push(probe_tool(
            "playwright",
            "Playwright（端到端界面回归）",
            GovernanceLayer::L4,
            GateTier::Full,
            true,
            &["playwright.cmd", "playwright.exe", "playwright"],
            &["--version"],
            &profile.local_bin_dirs,
            &["@playwright/test", "playwright"],
            worktree,
            "npx playwright install",
            "检测到 Playwright 配置或 E2E 脚本，在合并前全量门禁执行真实界面回归（Tier 3）",
        ));
    }

    let applicable_count = tools.iter().filter(|t| t.applicable).count();
    let installed_count = tools.iter().filter(|t| t.applicable && t.installed).count();

    ToolchainDoctorReport {
        project_id: project_id.to_owned(),
        worktree_path: project_workspace::display_path(worktree),
        stacks: profile.stacks,
        docs: profile.docs,
        tools,
        applicable_count,
        installed_count,
        scanned_at: now_iso(),
    }
}
