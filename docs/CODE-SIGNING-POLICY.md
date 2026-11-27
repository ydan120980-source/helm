# Code Signing Policy

This project (**Helm**) uses **SignPath Foundation** to cryptographically sign official Windows release binaries so users can verify publisher authenticity and software integrity without Microsoft Defender SmartScreen unknown-publisher warnings.

> **Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).**

## Scope of Signed Artifacts

- Only official tagged releases built from the protected `main` branch are signed.
- Signed artifacts are limited to Helm's own Windows x64 Tauri desktop release installer (`Helm_<version>_x64-setup.exe`) and its accompanying Helm desktop binary.
- Third-party executables, developer local builds, pull-request artifacts, and unreviewed branches are **never** signed.

## Build Provenance & Security Controls

- **Trusted Build Environment**: Release installers are built exclusively on GitHub-hosted `windows-latest` runners via [`.github/workflows/release-tauri.yml`](../.github/workflows/release-tauri.yml) from immutable Git tags.
- **Verifiable Submission**: Unsigned build artifacts are uploaded to GitHub Actions storage and submitted to SignPath via `signpath/github-action-submit-signing-request` using `github-artifact-id`, allowing SignPath to independently verify repository, commit, and workflow origin metadata.
- **Post-Signing Verification & Two-Layer Update Integrity**:
  1. After SignPath completes Authenticode signing, the release workflow runs `Get-AuthenticodeSignature` and aborts immediately unless `Status == Valid`.
  2. Only **after** the Authenticode-signed installer is verified does the workflow generate the Tauri Ed25519 updater signature (`.sig` with `--app-version`) and `latest-tauri.json`, ensuring exact byte consistency between the Authenticode-signed `.exe`, `nsis-receipt.json` (SHA-256), and in-app updater verification.
  3. All releases are uploaded as **Draft** GitHub Releases and are published only after maintainer review.

## Team Roles & Access Control

- **Committers & Reviewers**: Project maintainers with write access to the repository. Changes targeting releases are verified by automated CI checks (`.github/workflows/ci.yml` — JS lint, TypeScript typecheck, unit tests, runtime audit, and full Rust workspace tests).
- **Approvers**: Designated release maintainers who review and approve signing requests in SignPath. Multi-Factor Authentication (MFA) is enforced on both GitHub and SignPath accounts.

## Privacy Policy

Helm is local-first and does not collect telemetry, analytics, or crash reports. Local usage statistics and session transcripts remain on the user's machine; external network requests occur only for explicitly user-initiated actions (such as connected quota accounts, manual/configured GitHub private-repo aggregate sync, public price catalog sync, or update checks). See [docs/PRIVACY.md](PRIVACY.md) and [SECURITY.md](../SECURITY.md) for the complete privacy and security boundaries.

---

## 代码签名策略（中文摘要）

- **免费代码签名服务**：由 [SignPath.io](https://signpath.io/) 提供，证书由 [SignPath Foundation](https://signpath.org/) 签发。
- **签名范围**：仅限从受保护 `main` 分支标签经 GitHub Actions（`.github/workflows/release-tauri.yml`）构建的 Helm Windows x64 正式安装包；绝不签署本地临时包或第三方二进制。
- **双重校验与发布门禁**：SignPath 完成 Authenticode 签名后，工作流强制校验证书状态为 `Valid`，随后再对该最终安装包生成 Tauri Ed25519 `.sig` 与 `latest-tauri.json`，并附带 `nsis-receipt.json`（SHA-256）以草稿 Release 形式交付维护者人工发布。
- **隐私边界**：应用不收集遥测数据，详见 [docs/PRIVACY.md](PRIVACY.md) 与 [SECURITY.md](../SECURITY.md)。
