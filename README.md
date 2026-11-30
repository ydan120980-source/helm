# Helm

**本地优先的 AI 编码 Agent 桌面工作台** — 只读统计本机各 Agent 的 Token 用量与 API 等价费用、并排阅读多会话记录、管理 Git/Worktree 项目工作台，并按需查询账号额度。
**A local-first Windows workbench for AI coding agents** — read-only token usage analytics and API-equivalent cost, a multi-session transcript reader, a Git/worktree project workspace, and explicit account quota monitoring.

[Tauri v2](https://tauri.app/) + Rust + React 19 · Windows 10/11 x64 · MIT

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-lightgrey)
![Desktop](https://img.shields.io/badge/desktop-Tauri%20v2%20%2B%20Rust-orange)
![Status](https://img.shields.io/badge/status-preview-yellow)

> **界面语言**：当前版本的界面为简体中文（尚未提供英文界面）。本文档为中英对照。

![Helm 概览](assets/screenshots/overview.png)

---

## 下载 / Download

### 直接下载 / Direct download

> **当前版本 / Current release:** [**v0.1.9-preview.1**](https://github.com/ydan120980-source/helm/releases/tag/v0.1.9-preview.1)（pre-release）· 安装包 **约 7.6 MB**

- **[⬇ 下载安装包 Helm_0.1.9-preview.1_x64-setup.exe](https://github.com/ydan120980-source/helm/releases/download/v0.1.9-preview.1/Helm_0.1.9-preview.1_x64-setup.exe)**
- [下载构建凭据 nsis-receipt.json](https://github.com/ydan120980-source/helm/releases/download/v0.1.9-preview.1/nsis-receipt.json)（用于校验，不必安装）

所有版本见 [Releases](https://github.com/ydan120980-source/helm/releases)。请只从本仓库的 Releases 下载安装包，不要使用他人转发的文件。

### 要下载哪个文件 / Which file do I need?

| 文件 | 说明 |
| --- | --- |
| `Helm_<version>_x64-setup.exe` | **唯一需要下载的文件**。Windows x64 安装程序（NSIS，每用户安装，不弹 UAC）。 |
| `nsis-receipt.json` | 构建凭据：版本、安装包大小、SHA-256、签名状态。用于校验你下载到的文件。 |

### 安装 / Install

1. 双击 `Helm_<version>_x64-setup.exe`。
2. 按向导安装。默认装到 **当前用户** 目录 `%LOCALAPPDATA%\Helm`，不需要管理员权限，不需要重启。
3. 安装完成后从开始菜单或桌面快捷方式启动 **Helm**。

卸载：设置 → 应用 → **Helm** → 卸载（或运行安装目录下的 `uninstall.exe`）。卸载向导里可勾选 **“删除应用程序数据”** 一并清除本机统计（默认不勾选，统计会保留）。

### ⚠️ 当前为未签名预览版 / Unsigned preview

本项目的预览安装包**尚未做 Authenticode 签名**（[SignPath Foundation](https://signpath.org/) 的开源签名申请进行中），因此 Windows 会提示风险，这是**预期行为**：

- **SmartScreen 蓝屏提示** → 点 **“更多信息”** → **“仍要运行”**。
- **“Windows 已保护你的电脑”** → 同上。
- 若你的设备启用了 **Smart App Control**（Windows 11），未签名程序可能被直接拦截。可在“Windows 安全中心 → 应用和浏览器控制 → Smart App Control”中临时关闭后再安装。
- 想先确认这个文件确实未签名：右键安装包 → 属性 → **数字签名** 标签页显示“无数字签名”，这符合预览版的预期；请改用下面的 SHA-256 校验。

签名版本发布后，本文档会更新为“已签名”说明。签名范围与构建来源见 [docs/CODE-SIGNING-POLICY.md](docs/CODE-SIGNING-POLICY.md)。

### 校验下载 / Verify the download

每个 Release 都附带 `nsis-receipt.json`，其中 `sha256` 字段就是安装包的摘要：

```powershell
# 1) 计算你下载的文件
Get-FileHash .\Helm_<version>_x64-setup.exe -Algorithm SHA256

# 2) 与 Release 页面 nsis-receipt.json 里的 sha256 比对
#    本例 v0.1.9-preview.1：
#    5cf54aa27eb71bd88d15afe8a6e3c980dca1ccf28e57952c5ad058f86eed6fb1
#    大小：8017689 字节
```

两者一致才继续安装。

### 系统要求 / Requirements

| 项目 | 要求 |
| --- | --- |
| 操作系统 | Windows 10 / 11 x64（不支持 ARM64 / 32 位） |
| 运行时 | **Microsoft Edge WebView2 Runtime**（Win11 与多数 Win10 已内置；缺失时安装程序会自动下载安装，**首次安装需要联网**） |
| 磁盘 | 安装约 21 MB；统计数据随用量增长（记录数越多越大，10 万条记录约 70 MB） |
| 额外依赖 | 无需安装 Node.js、Rust 或 VC++ 运行库 |
| 网络 | 应用本身离线可用；仅额度查询、价格快照同步、更新检查会联网 |

### 首次启动 / First run

1. 首次打开会列出本机检测到的 Agent，点 **完成** 即可进入；此时已经开始统计（所有来源默认只读）。
2. 数据全部保存在本机：**`%APPDATA%\dev.quotadock.reader`**（统计、偏好、额度缓存、会话分组）。卸载默认保留该目录。
3. 想先看效果：尚未连接任何账号时，概览页底部有 **“查看示例卡片”**，点开是用合成数据演示的额度窗口，不连接任何账号（点“返回未连接状态”即可退出示例）。
4. 额度监控是**显式操作**：只有你点“连接额度”并完成登录，应用才会向该服务查询余额。

---

## 能做什么 / What it does

### 概览：今天的用量、花费与额度窗口

按 Agent 汇总当日 Token 与 API 等价费用，展示用量构成（输入 / 输出 / 缓存读取 / 缓存写入），并把各账号的额度窗口（如 5 小时、每周）集中显示。上图即是概览页。

### 统计：跨 Agent 的用量与成本

累计 / 30 天 / 7 天 / 今天四个口径，按 Agent 与模型下钻；含**计价覆盖率**——明确区分“已计价”“没有价格”“来源未报告完整”，未定价的部分单独列出而不是当作 0 元。

![统计与费用](assets/screenshots/cost.png)

### 会话：跨 Agent 的多会话阅读

扫描各 Agent 的会话记录，按项目分组，可并排打开多个会话；支持按轮次阅读、查找、复制与导出 Markdown。**只读**——不修改任何 Agent 的文件。

![会话](assets/screenshots/sessions.png)

### Agent 管理：来源、配置与健康检查

18 个内置来源的读取状态、文件位置、字段覆盖与问题诊断集中在同一页；可单独停用某个来源，或在预览后修改所选 Agent 的配置文件（带加密恢复记录）。

![Agent 管理](assets/screenshots/agents.png)

### 其他

- **项目工作台**：把本地 Git 仓库加进来，看 commit 树、工作区变更、Worktree 与冲突，并把会话与项目预算关联。
- **额度监控**：Codex / Claude Code / Copilot / DeepSeek / Z.AI 等提供只读额度查询；快用完、快重置、已恢复时会发系统通知。
- **托盘常驻**：托盘与浮窗显示最紧张的额度，关闭窗口默认留在托盘。

---

## 支持的 Agent / Supported agents

18 个内置来源 + 自定义 JSONL/NDJSON。用量读取全部只读、只用本机已有的记录。

| Agent | 本机用量来源 | 额度支持 |
| --- | --- | --- |
| Codex | `~/.codex/sessions`、`~/.codex/archived_sessions`（JSONL / `.jsonl.zst`） | 官方 Codex CLI |
| Claude Code | `~/.claude/projects`、`~/.claude/transcripts` | 官方 CLI OAuth / 状态栏被动 / Web（实验） |
| OpenCode | `~/.local/share/opencode`（SQLite / JSON） | Console Zen 设备登录 / Web（实验） |
| WorkBuddy | `~/.workbuddy/projects`、`workbuddy.db` | 客户端登录 / Credit API |
| MiMo Code | `~/.local/share/mimocode`（SQLite） | Web（实验） |
| Gemini CLI | `~/.gemini/tmp`（`chats` JSON/JSONL） | Code Assist OAuth / Web（实验） |
| Cursor | `~/.cursor/projects`（SDK `index.db` / `runs.ndjson` / usage CSV） | 客户端登录 / Web（实验） |
| ZCode | `~/.zcode/cli/db/db.sqlite` | 设备登录 / API Key |
| DeepSeek Harness | `~/.dsh/sessions`、`~/.dsh/profiles/desktop/sessions`（JSONL / zstd） | 官方 API 余额 / Web（实验） |
| Antigravity | `~/.gemini/antigravity/brain` | 官方 CLI `/usage` / 状态栏被动 |
| GitHub Copilot | `~/.copilot/session-state` / OTel | API（`GITHUB_TOKEN` / `gh auth token`） |
| Cline | VS Code `saoudrizwan.claude-dev/tasks`、`~/.cline/data/sessions` | API（实验） |
| Pi | `~/.pi/agent/sessions`（v3 JSONL） | 仅用量 |
| Continue | `~/.continue/dev_data/devdata.sqlite` | 仅用量（估算） |
| Kilo Code | VS Code `kilocode.kilo-code/tasks`、`~/.local/share/kilo/kilo.db` | API（实验） |
| Qwen Code | `~/.qwen/projects/*/chats/*.jsonl` | 仅用量（无上游额度接口） |
| Kimi | `~/.kimi/sessions`、`~/.kimi-code/sessions`（`wire.jsonl`） | API（实验） |
| Qoder | `~/.qoder`、`~/.qoder-cn`（JSONL 与本地库） | Web（实验，Global / CN 隔离） |

> 未在这张表里的 Agent，可以通过“添加我的 Agent”导入自定义 JSONL/NDJSON，并自行指定字段映射。

---

## 计价口径 / Pricing semantics

内置价格快照来自 [models.dev](https://models.dev/)（`src/m1/models-dev-prices.json`）与手工维护的补充表（`src/m1/prices.json`）。三条规则贯穿全应用：

- **未知不等于 0**：缺失的 Token 字段与未知价格保持 `null`，从不补零。
- **未定价就明说**：没有价格的模型单独归类，不会悄悄按 0 元展示；页面会给出计价覆盖率。
- **不使用真实账单**：费用是“API 等价估算”，按公开价目表推算，与你实际订阅/充值金额无关。

价格同步规则见 [docs/m1/PRICING-SYNC-20261004.md](docs/m1/PRICING-SYNC-20261004.md)；`npm run pricing:check` 检查漂移，`npm run pricing:sync` 重新生成。

---

## 隐私与安全 / Privacy & security

完整说明见 [docs/PRIVACY.md](docs/PRIVACY.md) 与 [SECURITY.md](SECURITY.md)。要点：

1. **用量采集不读认证文件**：采集白名单拒绝 `auth`、`credentials`、`config`、`settings`、`storage`、`token` 类文件。额度凭据只在用户显式连接时按各适配器的固定字段读取。
2. **来源只读**：SQLite 连同已提交的 WAL 页一起读入内存查询，不加写锁、不做迁移、不 checkpoint，不修改 Agent 的任何数据。
3. **无遥测、无自动上传**：统计与会话内容只留在本机。可选的 GitHub 私有仓库同步只上传每日聚合计数，且必须由用户手动触发。
4. **不调用模型**：额度适配器只访问只读的计费/额度端点，从不发送 prompt 或工具调用。
5. **渲染层零外网**：界面 CSP 只放行本机 IPC（`connect-src ipc: http://ipc.localhost`），不允许任何外部网络目标；主进程同样拒绝非 `file:` / `devtools:` 的请求。

---

## 从源码构建 / Build from source

前置：Windows 10/11 x64、Node.js ≥ 22.15.0、Rust stable（`x86_64-pc-windows-msvc`）、Git。打包脚本会把 `CARGO_TARGET_DIR` 指到一个独立目录，因此请先准备一个至少有 20 GB 空闲的盘并把它传进来（`-TargetDir`）。

```powershell
# 1) 依赖与前端
npm ci --ignore-scripts --no-audit --no-fund
npm run verify          # ESLint + TypeScript + 单元测试
npm run build:ui        # 重建 ui/ → design/desktop-reference/ui/

# 2) Rust 工作区
node scripts/m1/stage-tauri-reader.js
cargo test --workspace --locked -j 1

# 3) 打包 Windows x64 NSIS 安装程序（先做环境自检）
pwsh -NoProfile -File scripts/m1/package-tauri-release-windows.ps1 -CheckOnly -TargetDir 'D:\helm-target' -Target x86_64-pc-windows-msvc
```

去掉 `-CheckOnly` 即真正构建；不加 `-Target` 时默认是 `x86_64-pc-windows-gnu`，官方发布流程用的是 msvc。

贡献流程、必须通过的检查与数据语义不变量见 [CONTRIBUTING.md](CONTRIBUTING.md)。

### 目录结构 / Layout

```text
crates/usage-engine/        Rust：用量采集、账本存储、计价、会话阅读、项目工作台
crates/quota-engine/        Rust：额度提供方目录、适配器、DPAPI 凭据库、GitHub 与更新客户端
src-tauri/                  Tauri v2 桌面宿主：IPC、WebView2 登录、托盘、更新
ui/                         React 19 + TypeScript + Tailwind v4 前端源码
design/desktop-reference/   渲染层资源与构建后的 UI 产物
src/m1/, src/quota/         参考 JS 实现与一致性基线
scripts/m1/                 构建、打包、审计与验证脚本
tests/m1/                   单元与契约测试
```

---

## 状态与已知限制 / Status & known limitations

- **预览版**：版本号带 `-preview.N`，属于 pre-release；更新检查在预览版中关闭，需要手动下载新版本。
- **未签名**：见上文“未签名预览版”。
- **仅中文界面**：界面文案暂为简体中文，英文界面尚未开始。
- **Windows only**：暂无 macOS / Linux 计划。
- **每个来源的字段覆盖不同**：部分 Agent 只有 Token 没有耗时或缓存字段，界面会显示“未报告”而不是伪造数值。

---

## 文档 / Documentation

- [代码签名策略 Code Signing Policy](docs/CODE-SIGNING-POLICY.md)
- [签名与发布手册 Signing & Release](docs/SIGNING-AND-RELEASE.md)
- [隐私与数据处理 Privacy](docs/PRIVACY.md)
- [安全策略 Security](SECURITY.md)
- [贡献指南 Contributing](CONTRIBUTING.md)
- [数据契约 Data Contract](docs/m1/DATA-CONTRACT.md)
- [上游溯源 Upstream Provenance](docs/UPSTREAM-PROVENANCE.md)
- [变更记录 Changelog](CHANGELOG.md)

---

## 许可 / License

MIT — 见 [LICENSE](LICENSE)。第三方声明与素材许可见 [NOTICE](NOTICE)、[docs/m1/UPSTREAM.md](docs/m1/UPSTREAM.md) 与 [design/desktop-reference/LICENSES.md](design/desktop-reference/LICENSES.md)。

上游致谢：本项目部分设计参考自 [token-monitor](https://github.com/Javis603/token-monitor)（MIT）。
