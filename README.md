# Helm

> **Local-first Windows desktop workbench for AI coding agents** — read-only token usage analytics, API-equivalent cost estimation, multi-session transcript reader, Git/worktree project workbench, local configuration management, and explicit account quota monitoring (Tauri v2 + Rust + React, MIT licensed).

Windows 本地 AI 编码 Agent 桌面工作台：只读解析本机多款 AI 编码 Agent 的会话记录与本地数据库，提供 Token 用量统计、API 等价费用估算、多会话并排阅读、Git/Worktree 项目工作台、本地配置管理与显式账号额度监控。本地优先，用量统计离线可用，零遥测上传。

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20x64-lightgrey)
![Desktop](https://img.shields.io/badge/desktop-Tauri%20v2%20%2B%20Rust-orange)
![Node](https://img.shields.io/badge/node-%3E%3D22.15.0-green)

## Download & Verification / 下载与校验

- **Official Downloads**: Download Windows x64 installers exclusively from [GitHub Releases](https://github.com/ydan120980-source/helm/releases) (never redistribute unsigned installers via messaging apps).
- **Verify SHA-256**: Every release includes 
sis-receipt.json alongside the installer. Verify integrity before installing:

```powershell
Get-FileHash .\Helm_0.1.9-preview.1_x64-setup.exe -Algorithm SHA256
```

- **Preview Signing Notice**: Early preview installers are built reproducibly on GitHub Actions and are currently unsigned while [SignPath Foundation](https://signpath.org/) open-source Authenticode code signing onboarding is in progress. Windows Defender SmartScreen or Windows 11 Smart App Control may warn or block unsigned previews until signed releases ship.

## Code Signing Policy / 代码签名策略

Official Windows x64 release installers distributed through [GitHub Releases](https://github.com/ydan120980-source/helm/releases) are built exclusively via GitHub Actions (`.github/workflows/release-tauri.yml`) and designed for Authenticode code signing:

- **Free code signing provided by:** [SignPath.io](https://signpath.io/)
- **Certificate issued by:** [SignPath Foundation](https://signpath.org/)

See [docs/CODE-SIGNING-POLICY.md](docs/CODE-SIGNING-POLICY.md) for signing scope, GitHub Actions build provenance, team roles, and verification steps, and [docs/SIGNING-AND-RELEASE.md](docs/SIGNING-AND-RELEASE.md) for the release & two-layer signing runbook.

## Security & Privacy Boundaries

Helm enforces four strict local-first invariants (see [SECURITY.md](SECURITY.md) and [docs/PRIVACY.md](docs/PRIVACY.md)):

1. **Usage collection never reads auth files**: Collector whitelists reject `auth`, `credentials`, `config`, `settings`, `storage`, and `token` files. Explicit quota connections only read documented credentials after user action.
2. **Read-only source access**: Source SQLite databases (including committed WAL pages) are read into isolated read-only snapshots without opening write locks, running migrations, or checkpointing source files.
3. **No telemetry or automatic uploads**: Usage statistics and session transcripts stay on the local machine. Optional GitHub private-repo sync uploads only daily aggregate counts when explicitly triggered by the user.
4. **No model inference calls**: Account quota adapters query read-only billing/quota endpoints only and never send prompts or tool calls.

## Supported Agents (18 Built-In + Custom JSONL)

| Agent | Local Usage Sources | Quota Support |
| --- | --- | --- |
| Codex | `~/.codex/sessions`, `~/.codex/archived_sessions` (JSONL / `.jsonl.zst`) | Official Codex CLI |
| Claude Code | `~/.claude/projects`, `~/.claude/transcripts` | Official CLI OAuth / Passive statusline / Experimental web |
| OpenCode | `~/.local/share/opencode` (SQLite / JSON) | Console Zen device login / Go / Experimental web |
| WorkBuddy | `~/.workbuddy/projects`, `workbuddy.db` | Client login / Credit API / Experimental web |
| MiMo Code | `~/.local/share/mimocode` (SQLite) | Experimental web |
| Gemini CLI | `~/.gemini/tmp` (`chats` JSON/JSONL) | Code Assist OAuth / Experimental Gemini web |
| Cursor | `~/.cursor/projects` (SDK `index.db` / `runs.ndjson` / usage CSV) | Client login / Experimental web |
| ZCode | `~/.zcode/cli/db/db.sqlite` | Device login / Z.ai & BigModel API key |
| DeepSeek Harness | `~/.dsh/sessions`, `~/.dsh/profiles/desktop/sessions` (JSONL / zstd) | Official API balance / Experimental web |
| Antigravity | `~/.gemini/antigravity/brain` | Official CLI `/usage` / Passive statusline |
| GitHub Copilot | `~/.copilot/session-state` / OTel | Experimental API (`GITHUB_TOKEN` / `gh auth token`) |
| Cline | VS Code `saoudrizwan.claude-dev/tasks` / `~/.cline/data/sessions` | Experimental API |
| Pi | `~/.pi/agent/sessions` (v3 JSONL) | Usage only |
| Continue | `~/.continue/dev_data/devdata.sqlite` | Usage only (estimated) |
| Kilo Code | VS Code `kilocode.kilo-code/tasks` / `~/.local/share/kilo/kilo.db` | Experimental API |
| Qwen Code | `~/.qwen/projects/*/chats/*.jsonl` | Usage only (no upstream quota API) |
| Kimi | `~/.kimi/sessions`, `~/.kimi-code/sessions` (`wire.jsonl`) | Experimental API |
| Qoder | `~/.qoder`, `~/.qoder-cn` (JSONL & local DB) | Experimental web (Global & CN isolated) |

## Pricing Semantics

Built-in pricing snapshots (`src/m1/models-dev-prices.json` and `src/m1/prices.json`) follow strict accounting rules:

- Unknown token fields stay `null` (never zero-filled).
- Unpriced models are listed explicitly (never treated as free).
- Pricing snapshot sync workflow is documented in [docs/m1/PRICING-SYNC-20261004.md](docs/m1/PRICING-SYNC-20261004.md); run `npm run pricing:check` to check drift and `npm run pricing:sync` to regenerate.

## Architecture

```text
crates/usage-engine/        Rust usage collector, ledger store, pricing, transcript reader, project workspace
crates/quota-engine/        Rust provider catalog, quota adapters, DPAPI vault, GitHub & update clients
src-tauri/                  Tauri v2 Windows desktop host, IPC commands, WebView2 login, tray, updater
ui/                         React 19 + TypeScript + Tailwind v4 frontend source
design/desktop-reference/   Renderer host assets & built UI bundle
src/m1/, src/quota/         Reference JS implementation & parity baseline
scripts/m1/                 Build, staging, audit, and verification scripts
tests/m1/                   Unit and contract tests
```

## Development & Verification (Windows 10 / 11 x64)

Prerequisites: **Windows 10/11 x64**, **Node.js >= 22.15.0**, **Rust (stable, `x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu`)**, **Git**.

```powershell
# 1. Install JS dependencies and verify lint, types, unit tests, and runtime audit
npm ci --ignore-scripts --no-audit --no-fund
node node_modules/electron/install.js
npm run verify
npm run audit:runtime

# 2. Verify Rust workspace (usage-engine, quota-engine, src-tauri)
node scripts/m1/stage-tauri-reader.js
cargo test --workspace --locked -j 1

# 3. Build Tauri Windows x64 NSIS installer
pwsh -NoProfile -File scripts/m1/package-tauri-release-windows.ps1 -CheckOnly
```

## Documentation

- [Code Signing Policy](docs/CODE-SIGNING-POLICY.md)
- [Signing & Release Runbook](docs/SIGNING-AND-RELEASE.md)
- [Privacy & Data Handling](docs/PRIVACY.md)
- [Security Policy](SECURITY.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Data Contract](docs/m1/DATA-CONTRACT.md)
- [Upstream Provenance](docs/UPSTREAM-PROVENANCE.md)

## License & Attribution

MIT — see [LICENSE](LICENSE). Third-party notices and asset licenses are listed in [NOTICE](NOTICE), [docs/m1/UPSTREAM.md](docs/m1/UPSTREAM.md), and [design/desktop-reference/LICENSES.md](design/desktop-reference/LICENSES.md).