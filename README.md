# Helm

> **Local-first Windows desktop workbench for AI coding agents** — see what every agent costs, how much quota is left, and what actually happened in each session, without uploading anything. (Tauri v2 + Rust + React, MIT licensed.)

> Windows 本地 AI 编码 Agent 桌面工作台：用量、费用、额度、会话记录，一个地方看全；数据不出本机，零遥测。

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20x64-lightgrey)
![Desktop](https://img.shields.io/badge/desktop-Tauri%20v2%20%2B%20Rust-orange)
![Node](https://img.shields.io/badge/node-%3E%3D22.15.0-green)

![Helm overview — quota windows, daily cost, today's tokens](docs/assets/screenshots/overview.png)

## Why Helm / 为什么需要 Helm

If you use more than one AI coding agent — Codex, Claude Code, Cursor, OpenCode, Qoder, Antigravity — your usage is scattered across a dozen local folders, your costs are guesses, and quota limits only show up when you hit them.

Helm reads those local records, **read-only**, and turns them into one dashboard: how many tokens each agent used, what that would cost at API prices, how much quota is left, and what each session actually did. Nothing leaves your machine.

如果你同时用好几个 AI 编程 Agent，用量散在十几个本地目录里，费用靠猜，额度总在用完时才发现。Helm 只读解析这些本地记录，汇总成一个面板：每个 Agent 用了多少 Token、按 API 价算多少钱、额度还剩多少、每次会话到底做了什么。数据不出本机。

## Screenshots / 界面一览

| Usage statistics / 用量统计 | Session reader / 会话阅读 |
| --- | --- |
| ![Statistics](docs/assets/screenshots/statistics.png) | ![Session reader](docs/assets/screenshots/session-reader.png) |
| **Project workbench — Git graph & diff / 项目工作台** | **Agent management / Agent 管理** |
| ![Project Git graph](docs/assets/screenshots/project-git.png) | ![Agent management](docs/assets/screenshots/agent-management.png) |

**Tray mini card / 托盘小卡片** — the tightest quota, today's cost, and recent sessions without opening the main window. 不打开主窗口也能看最紧张的额度、今日费用和最近会话。

| Overview / 总览 | Statistics / 统计 | Per-agent quota / 单 Agent 额度 |
| --- | --- | --- |
| ![Tray overview](docs/assets/screenshots/tray-overview.png) | ![Tray statistics](docs/assets/screenshots/tray-statistics.png) | ![Tray Claude quota](docs/assets/screenshots/tray-claude.png) |

## Features / 功能

### Usage Analytics / 用量统计

- **18 built-in agents + custom JSONL** — see the [supported agents](#supported-agents-18-built-in--custom-jsonl) table.
- Total / today / 7-day / 30-day ranges; daily trends, yearly activity heatmap, per-model and per-agent breakdowns.
- **Incremental collection**: file watch + change stamps — unchanged sources are not re-parsed.
- Switching time ranges takes ~70 ms (median) on 20,000 records / 100 models in synthetic-data tests.

### Cost Estimation / 费用估算

- **API-equivalent cost** from built-in pricing snapshots, shown as an interval — never a false single number.
- Dedicated Cost page: composition per 1M tokens and per $100, monthly estimates with month-over-month comparison, subscription comparison (your monthly fee vs. API-equivalent cost), cache hit rate and estimated savings, and CSV export of aggregate tables.
- **Honest accounting**: unknown token fields stay `null` (never zero-filled); unpriced models are listed explicitly (never treated as free).

### Quota Monitoring / 额度监控

- Codex via the official CLI; Claude Code via official CLI OAuth / passive statusline; more agents via experimental web routes (see table).
- **System notifications** when quota is near exhaustion, near reset, or recovered — thresholds adjustable, and Helm only reads existing readings, never fires extra requests.
- The **tray icon and mini card show the tightest quota at a glance**; closing the window keeps Helm in the tray; optional launch at startup.

### Transcript Reader / 会话阅读

- Per-round reading with a table of contents, position bar, find, follow-along on live sessions, copy, and Markdown export.
- **Up to 3 sessions side by side**; drag to rearrange; cross-session search ("which other sessions touched this file"); `Ctrl+K` quick switch.
- Records in formats Helm does not recognize fold away instead of disappearing.

### Project Workbench, Native MCP Server & Agent Board / 项目工作台、原生 MCP 与 Agent 协同看板

- **Git / worktree project workbench**: commit graph across branches, side-by-side diffs, project docs and tech-stack overview, code governance checks (with environment-blocked separation and circuit-breaker controls), and stale build-artifact cleanup.
- **Built-in Stdio MCP Server (`helm.exe --mcp-server`), Headless CLI (`helm.exe --cli`), & Runtime Hooks (`helm.exe --hook`)**: zero external server dependencies, no public HTTP/TCP ports; exposes **55 Tools, 21+ deduplicated Resources (with real-time `resources/subscribe` push updates) + 4 Resource Templates, and 6 Prompts**, plus 4 built-in `helm-*` skill packs with conflict-safe sync. Covers dual-track extensible Code Checks (human-trusted custom check rules + live Agent audit reports) and Storage & Artifacts (worktree-safe custom artifact rules + Agent findings fused into two-step cleanup), zero-credential read-only quota/usage/source-health/session telemetry and hot-driven health signals (`helm://signals/inbox`, `helm://health/live`, Hook alert summaries, and top-level `hotAlerts`), multi-round independent reviews (`frontend` / `release` / `backend` / `fast`), an extensible Agent Workspace Bus (`finding`, `plan`, `decision`, `consensus`, `todo`, and 8 safe declarative Kit blocks), persistent refreshable Custom Views (10 read-only data sources + `.helm/views.json` templates), context-window health / bloat attribution / redacted handoff bundles / project lessons memory, and controlled UI Style Profiles.
- **Experience Compare Studio & Visual Redline Hard Gate**: side-by-side / curtain / single-pane live preview comparison via an on-demand loopback-only (`127.0.0.1:0`) proxy bridge (strictly rejecting remote hosts), with 1440 / 1280 / 390 real scaled viewports, synchronized scroll & click, 0.1×–1× motion slow-mo & ±50ms frame stepping, live DOM & frontend perf probing, click-to-annotate Agent handoff, and advisory/blocking visual & motion redline hard gates (with Stop Hook enforcement).
- **Human-Readable Performance Autopsy Studio & Anti-Bluff Evidence Cards**: pairs before/after frontend frame/long-task/CLS metrics with backend p50/p95/p99 latency, N+1 counts, and OLS steady-state memory slope leak detection (`MB/h`); includes a strictly loopback-only HTTP latency prober, refuses to zero-fill unmeasured metrics or approve fast-failing/synthetic regressions, and dispatches actionable findings directly to Agents & project lessons.
- **Full-Bleed Agent Intervention Hub & 12-Page Custom Agent Surfaces**: redesigned the Collaboration Board into a full-bleed two-pane Agent Intervention Hub (attention queue + active worktree fleet on the left, direct terminal launch / stage tracker / diffs / checks / timeline / collaboration stream on the right), streamlined Git Worktrees & Conflicts into hairline rows with an inline conflict bar, and rolled out zero-footprint declarative Agent extension slots across all 12 pages with a restrained titlebar update prompt.
- **Dynamic 18-Agent MCP Adapters, JSONC Editing & 5 Hook Protocols**: declarative auto-discovery across all 18 built-in agents with comment-preserving JSONC patching, shadow legacy config repair, per-agent custom path overrides, and arbitrary third-party tool registration — plus project-level runtime hooks for Claude Code (strictly `.mcp.json` / `.claude/settings.local.json`, never touching `~/.claude.json`), Codex, Cursor, Gemini CLI, and Qoder.
- Manage installed **Skills, MCP servers, Hooks, plugins, and instruction files** locally — changes are previewed before applying.
- **Source management**: per-source status, add local directories, disable or exclude locations. Disabling a source stops collection; history is kept.

![Project docs and README browser](docs/assets/screenshots/project-docs.png)

## Download & Verification / 下载与校验

- **Official downloads**: Windows x64 installers exclusively from [GitHub Releases](https://github.com/ydan120980-source/helm/releases). Never redistribute installers via messaging apps.
- **Verify SHA-256**: every release ships `nsis-receipt.json` alongside the installer. Verify integrity before installing:

```powershell
Get-FileHash .\Helm_0.1.14_x64-setup.exe -Algorithm SHA256
```

- Current release: **v0.1.14** (with signed Tauri updater manifest `latest-tauri.json`).

## Privacy & Security / 隐私与安全

Helm enforces four strict local-first invariants (see [SECURITY.md](SECURITY.md) and [docs/PRIVACY.md](docs/PRIVACY.md)):

1. **Usage collection never reads auth files**: collector whitelists reject `auth`, `credentials`, `config`, `settings`, `storage`, and `token` files. Explicit quota connections only read documented credentials after user action.
2. **Read-only source access**: source SQLite databases (including committed WAL pages) are read into isolated read-only snapshots without opening write locks, running migrations, or checkpointing source files.
3. **No telemetry or automatic uploads**: usage statistics and session transcripts stay on the local machine. Optional GitHub private-repo sync uploads only daily aggregate counts when explicitly triggered by the user.
4. **No model inference calls**: account quota adapters query read-only billing/quota endpoints only and never send prompts or tool calls.

The `@tokscale` native binary is verified against a fixed SHA-256 before every spawn and rejected with `NATIVE_BINARY_MISMATCH` on mismatch.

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

## Pricing Semantics / 计价口径

Built-in pricing snapshots (`src/m1/models-dev-prices.json` and `src/m1/prices.json`) follow strict accounting rules:

- Unknown token fields stay `null` (never zero-filled).
- Unpriced models are listed explicitly (never treated as free).
- Pricing snapshot sync workflow is documented in [docs/m1/PRICING-SYNC-20261004.md](docs/m1/PRICING-SYNC-20261004.md); run `npm run pricing:check` to check drift and `npm run pricing:sync` to regenerate.

## Architecture / 架构

```text
crates/usage-engine/        Rust usage collector, pricing, transcript reader
                            — usage ledger stored in local SQLite (WAL) with an incremental snapshot cache
crates/quota-engine/        Rust provider catalog, quota adapters, DPAPI vault, GitHub & update clients
crates/project-workspace/   Rust Git / worktree, storage scanner, GitHub PR & board derivation
crates/helm-governance/     Rust multi-tier code governance, protected-paths guard, UI visual audit & breaker
crates/helm-agent-mesh/     Rust independent review-loop engine, locked Agent Workspace Bus, controlled Style Profiles, 7-dimension scorecard & playbooks
src-tauri/                  Tauri v2 Windows desktop host (`helm.exe`), built-in Stdio MCP server, hooks, tray & updater
ui/                         React 19 + TypeScript + Tailwind v4 frontend source
design/desktop-reference/   Renderer host assets & built UI bundle
src/m1/, src/quota/         Reference JS implementation & parity baseline
scripts/m1/                 Build, staging, audit, and verification scripts
tests/m1/                   Unit and contract tests
```

The Rust engine is the source of truth for collection and pricing; the JS implementation in `src/m1/` / `src/quota/` is the reference and parity baseline. See [CHANGELOG.md](CHANGELOG.md) for what changed in each version.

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

## Documentation / 文档

- [Privacy & Data Handling](docs/PRIVACY.md)
- [Security Policy](SECURITY.md)
- [Contributing Guide](CONTRIBUTING.md)
- [Data Contract](docs/m1/DATA-CONTRACT.md)
- [Upstream Provenance](docs/UPSTREAM-PROVENANCE.md)

## Contributing / 参与贡献

Issues and pull requests are welcome — see [CONTRIBUTING.md](CONTRIBUTING.md). Helm is a public preview: bug reports with reproduction steps are the most helpful contribution right now.

## License & Attribution

MIT — see [LICENSE](LICENSE). Third-party notices and asset licenses are listed in [NOTICE](NOTICE), [docs/m1/UPSTREAM.md](docs/m1/UPSTREAM.md), and [design/desktop-reference/LICENSES.md](design/desktop-reference/LICENSES.md).
