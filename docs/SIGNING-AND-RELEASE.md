# Helm Windows 代码签名与正式发布指南

Helm 的 Windows 正式发布包含**两层独立且互补的签名**：

| 签名层级 | 用途 | 成本与来源 | 对应配置 |
| --- | --- | --- | --- |
| **Layer 1 · Windows Authenticode** | 消除/降低 Windows SmartScreen「未知发布者」告警、验证发布者身份、确保可执行文件与 NSIS 安装包未被篡改 | 需向受信任 CA 申请（如 SignPath Foundation 免费 OSS、Certum Open Source Cloud、商业 OV/EV） | `WINDOWS_SIGN_COMMAND` 或 `WINDOWS_CERTIFICATE_THUMBPRINT` + `WINDOWS_TIMESTAMP_URL` |
| **Layer 2 · Tauri Updater Minisign (Ed25519)** | 验证应用内自动更新清单 `latest-tauri.json`、`.sig` 签名与版本号一致性 | **完全免费**，本地用 Tauri CLI 一键生成 | `TAURI_SIGNING_PRIVATE_KEY`（Secret）、`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`（Secret）、`QUOTADOCK_UPDATER_PUBLIC_KEY`（Variable） |

## 严格签名顺序红线

**必须先做 Windows Authenticode 签名，再生成 Tauri Minisign `.sig`。**

- 若通过 `WINDOWS_SIGN_COMMAND` 或 `WINDOWS_CERTIFICATE_THUMBPRINT` 接入 `scripts/m1/package-tauri-release-windows.ps1`，Tauri 会在打包主程序与 NSIS 安装包时自动调用 Authenticode 签名，**然后再计算 `.sig`**，顺序天然正确。
- 若使用 **SignPath Foundation** 等异步 CI 签名服务（先产出未签名安装包 → 上传 SignPath 签名 → 下载已签名安装包），则**必须在取回 Authenticode 签名后的 `.exe` 之后**，再用本地 `package-lock.json` 锁定的 `.\node_modules\.bin\tauri.cmd signer sign --app-version <版本> <已签名安装包>` 重新生成 `.sig` 并写入 `latest-tauri.json`（禁止在持有签名私钥的步骤调用 `npx --yes`）。

## 1. 生成 Tauri Updater 密钥对（免费、可立即完成）

在离线或个人受控终端生成（切勿提交私钥到仓库）：

```powershell
# 先执行 npm ci 安装锁定的 @tauri-apps/cli，再调用本地二进制生成密钥
.\node_modules\.bin\tauri.cmd signer generate -w "$env:USERPROFILE\.helm-signing\helm-updater.key"
```

将生成结果配置到 GitHub 仓库 `Settings → Secrets and variables → Actions`：

- Secret `TAURI_SIGNING_PRIVATE_KEY`：私钥文件全文
- Secret `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`：私钥口令（若设置了口令）
- Variable `QUOTADOCK_UPDATER_PUBLIC_KEY`：对应 `.pub` 公钥单行文本（编译期嵌入 `src-tauri/src/update_host.rs`）

## 2. 接入正式 Windows Authenticode 证书

### 路线 A（推荐 · 免费开源）：SignPath Foundation（已内置于 `.github/workflows/release-tauri.yml`）

在通过 [SignPath Foundation](https://signpath.org/apply.html) 审核后，在 GitHub 仓库 `Settings → Secrets and variables → Actions` 配置：

- Secret `SIGNPATH_API_TOKEN`：SignPath CI 用户 API Token
- Variable `SIGNPATH_ORGANIZATION_ID`：SignPath 组织 ID
- Variable `SIGNPATH_PROJECT_SLUG`（可选，默认 `helm`）
- Variable `SIGNPATH_SIGNING_POLICY_SLUG`（可选，默认 `release-signing`）
- Variable `SIGNPATH_ARTIFACT_CONFIGURATION_SLUG`（可选，默认 `nsis-installer`）

触发 `.github/workflows/release-tauri.yml` 时选择 `signing_provider = signpath`：工作流会自动完成「构建未签名安装包 → 上传 GitHub Artifact → 提交 SignPath 签名 → `Get-AuthenticodeSignature` 强制核验 `Valid` → 重新执行 `tauri signer sign --app-version` 生成 `.sig` 与 `latest-tauri.json` → 创建草稿 Release」。

### 路线 B：自定义云 HSM / 本机证书（`package-tauri-release-windows.ps1`）

`scripts/m1/package-tauri-release-windows.ps1` 支持两种标准方式（二选一，不可同时设置）：

#### 方式 B1：`WINDOWS_SIGN_COMMAND`（云 HSM / CI 签名工具）

适用于 Certum SimplySign 封装脚本、SSL.com `CodeSignTool`、DigiCert KeyLocker `smctl`、Azure Artifact Signing `SignTool` 等。命令中**必须包含 `%1`**（Tauri 会依次替换为主程序与 NSIS 安装包的绝对路径）：

```powershell
# 示例（以 signtool + SHA-256 + RFC 3161 时间戳为例）
$env:WINDOWS_SIGN_COMMAND = 'signtool.exe sign /tr http://time.certum.pl /td sha256 /fd sha256 /sha1 <40位指纹> "%1"'
```

#### 方式 B2：`WINDOWS_CERTIFICATE_THUMBPRINT`（本机证书存储 / 虚拟智能卡）

```powershell
$env:WINDOWS_CERTIFICATE_THUMBPRINT = '<40位十六进制SHA-1指纹>'
$env:WINDOWS_TIMESTAMP_URL = 'http://time.certum.pl' # 或 http://timestamp.digicert.com
```

## 3. 打包前只读预检与强校验

```powershell
# 预检当前环境密钥与签名配置（不触发构建、不联网）
pwsh -NoProfile -File scripts/m1/package-tauri-release-windows.ps1 -CheckOnly -RequireAuthenticode

# 正式构建（启用 Authenticode 强门禁：只要 Get-AuthenticodeSignature 状态非 Valid 即中止构建）
pwsh -NoProfile -File scripts/m1/package-tauri-release-windows.ps1 -TargetDir "$env:TEMP\helm-release-target" -RequireAuthenticode
```

打包完成后，脚本会自动把 `authenticodeStatus`、`authenticodeSubject`、`authenticodeThumbprint`、`authenticodeTimestamped` 与安装包 `sha256` 写入 `nsis-receipt.json`。

## 4. 升级兼容性锚点提醒

无论更换何种发布者名称或签名证书，以下标识在迁移方案落地前**不得改动**：

- `src-tauri/tauri.conf.json` 中的 `"identifier": "dev.quotadock.reader"`（影响 `%APPDATA%\dev.quotadock.reader` 账本与 `--statusline` 路径）
- `src-tauri/windows/hooks.nsh` 的卸载清理目录
- DPAPI 加密熵前缀与单实例唤醒事件名
