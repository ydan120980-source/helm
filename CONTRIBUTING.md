# Contributing to Helm

Thank you for contributing to **Helm**. This guide covers the local development workflow, required checks, and non-negotiable data semantics invariants.

## Environment

- Windows 10 / 11 x64
- Node.js `>=22.15.0`
- Rust stable toolchain (`x86_64-pc-windows-gnu`)
- Git

```powershell
npm ci --ignore-scripts --no-audit --no-fund
node node_modules/electron/install.js
npm run verify
```

## Required Checks Before Opening a PR

1. **JS / UI verification** (frontend & unified `@ui/kit` standards: [docs/UI-SYSTEM.md](docs/UI-SYSTEM.md)):
   ```powershell
   npm run build:ui       # whenever ui/ changes; keeps design/desktop-reference/ui/ in sync
   npm run build:mini     # whenever ui/ changes; keeps design/desktop-reference/tray/ in sync
   npm run verify         # ESLint + TypeScript typecheck + Node unit tests
   npm run audit:runtime  # runtime module boundary audit
   npm run governance     # packaging & boundary checks
   ```
2. **Rust workspace verification**:
   ```powershell
   node scripts/m1/stage-tauri-reader.js
   cargo test --workspace --locked -j 1
   ```
3. **Pricing changes**: run `npm run pricing:check`.

All automated tests must run strictly against isolated temporary directories and synthetic fixtures — never against real user data or real credentials.

## Data Semantics Invariants

1. **Unknown is never zero**: Never fill missing token fields or unknown prices with `0`. Keep missing values as `null`.
2. **Never disable conflict protection**: Source conflicts remain marked `partial` instead of being silently merged or dropped.
3. **Order-independent snapshot selection**: Snapshot precedence must stay deterministic regardless of input ordering (`tests/m1/snapshot-order.test.js`).
4. **Quarantine corrupt state rather than crashing or overwriting**: Invalid local JSON files are moved to `quarantine/` untouched; transient I/O errors must not overwrite valid data.
5. **Preserve upgrade compatibility anchors**: Do not alter `identifier` (`dev.quotadock.reader`), `%APPDATA%\dev.quotadock.reader` paths, or DPAPI entropy prefixes without an explicit data migration path.
6. **Never commit secrets, real paths, or user transcripts**: `tests/m1/release-privacy.test.js` guards against real machine paths in tracked files.

## Pull Requests & Releases

- Use conventional commit prefixes (`feat:`, `fix:`, `docs:`, `chore:`).
- Keep `.gitattributes` LF line endings intact.
- Releases are built exclusively via GitHub Actions (`.github/workflows/release-tauri.yml`) as draft releases; see [docs/CODE-SIGNING-POLICY.md](docs/CODE-SIGNING-POLICY.md) and [docs/SIGNING-AND-RELEASE.md](docs/SIGNING-AND-RELEASE.md).