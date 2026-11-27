# 安全策略

## 报告漏洞

**请不要为安全问题开公开 issue。**

请通过 GitHub 的私密漏洞报告渠道联系维护者：

1. 打开仓库的 **Security** 标签页
2. 选择 **Report a vulnerability**
3. 填写复现步骤与影响

如果该渠道不可用，请开一个**不含技术细节**的 issue，只说明"需要私下沟通安全问题"，维护者会主动联系你。

报告时请包含：受影响的版本或提交、复现步骤、实际影响，以及你愿意公开的程度。请不要附上真实会话内容、认证文件、本机绝对路径或账号标识。

## 本项目的安全不变量

以下承诺按能力区分；显式连接和配置管理有独立权限边界，不能套用用量采集的白名单：

1. **用量采集不读取认证文件、不执行配置。** `src/m1/policy.js` 拒绝认证类文件；统计只投影合同允许的用量字段。独立配置检查仅读取用户这次选定范围的静态白名单，不运行 MCP、hooks 或 Skill。显式连接／刷新可按适配器合同读取固定客户端的必要登录字段，不授权后台采集读取这些字段，也不读取浏览器配置或 Cookie。
2. **不修改来源数据库；配置修改必须显式预览和应用。** 源 SQLite 字节及已提交 WAL 页仅载入内存查询，不加写锁、不迁移、不 checkpoint。配置管理可修改所选 Codex／Claude 文件，须有加密恢复记录、版本检查和本次运行内的撤销；检查、切页和选择范围不触发写入。见[配置管理合同](docs/m2/AGENT-CONFIG-CENTER-20261022.md)。
3. **不上传本机统计或会话内容。** 连接／刷新会将必要凭据发给对应服务的固定地址，官方 CLI 登录也会联系其服务；没有第三方凭据中转。应用保留的凭据使用 Windows safeStorage/DPAPI，拒绝明文回退。官方 CLI 的独立 home 可能包含其原生认证文件，不能声称它们也由应用 vault 加密。详见[隐私说明](docs/PRIVACY.md)。
4. **网络按能力隔离。** 公开价格下载、额度及授权子进程、用户触发的官方安装／版本检查各有固定路线；启用额度自动刷新后，共享计时器只刷新合格的已有连接，保留冷却和不重叠限制，不自动登录或重读外部客户端认证。主进程保留网络拦截，渲染层 CSP 为 `connect-src 'none'`。见[登录与自动刷新合同](docs/m2/LOGIN-STABILITY-20261023.md)。

## 已知安全边界

请在报告前了解当前**已知**的限制，这些是记录在案的设计现状而非新漏洞：

- **未签名构建。** `signAndEditExecutable: false`，Windows SmartScreen 会告警。`@tokscale` 原生二进制在每次 spawn 前按 `src/m1/native.js` 中固定的 SHA-256 校验，不符时以 `NATIVE_BINARY_MISMATCH` 拒绝且不启动（目前这会让该轮采集整体失败，与其他原生校验失败相同）。校验与启动之间仍有极短的检查-使用间隔；它防的是二进制损坏或被单独替换，不替代代码签名，也不防已能写入安装目录的本地攻击者。
- **网络封锁是 Node 层拦截，不是内核级管控。** `src/m1/policy.js:66` 的 `disableNetwork` 覆盖 `fetch`、`node:http/https`、`node:net`、`node:tls` 的常用入口，未覆盖 `http2`、`dgram`、全局 `WebSocket`、`net.Socket.prototype.connect` 或原生模块。当前代码不调用这些 API，但这不是沙箱级保证。
- **数据损坏走隔离，不是自动回滚。** 损坏的 `statistics.json` / `preferences.json` / `billing.json` / `model-pricing.json` / `quota-cache.json` 会被移入数据目录下的 `quarantine/`，应用以空默认值继续启动，界面上说明发生了什么。原始字节保留供检查，但**没有从 `backups/` 自动恢复数据的入口**。

## 代码签名策略（Code Signing Policy）

Helm 的 Windows 分发采用两层独立签名，并遵循以下边界：

1. **Windows Authenticode 代码签名（系统信任与发布者验证）**：仅对主仓库受保护发布标签由受控构建流程（`.github/workflows/release-tauri.yml` / `scripts/m1/package-tauri-release-windows.ps1`）产出的 Helm 应用主体与 NSIS 安装包进行 SHA-256 + RFC 3161 时间戳签名，绝不签署第三方二进制或未经评审的临时产物。在正式代码签名证书签发前，安装包保持未签名状态并在发布说明中明确标注。
2. **Tauri 应用内更新签名（Ed25519 Minisign）**：所有正式应用内更新均须由 `TAURI_SIGNING_PRIVATE_KEY` 签署 Authenticode 签名完成后的最终安装包，客户端以编译期内置公钥 `QUOTADOCK_UPDATER_PUBLIC_KEY` 验证 `.sig` 与版本号一致后再执行安装。
3. **验证与透明度**：每次发布附带 `nsis-receipt.json`（含安装包字节数、SHA-256 与 `Get-AuthenticodeSignature` 状态），供用户独立核验。

## 支持范围

仅 Windows 10 / 11 x64 是被支持与验证的平台。其他平台上的行为不作安全承诺。
