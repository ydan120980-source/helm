'use strict';
// Offline CheckOnly validation for scripts/m1/package-tauri-release-windows.ps1 signing configuration.
// Never invokes cargo, tauri build, signtool, or the network.
const test = require('node:test');
const assert = require('node:assert/strict');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const SCRIPT = path.join(__dirname, '..', '..', 'scripts', 'm1', 'package-tauri-release-windows.ps1');

function powershell() {
  const probe = spawnSync('pwsh', ['-NoProfile', '-Command', '$PSVersionTable.PSVersion.Major'], { encoding: 'utf8' });
  return probe.status === 0 ? 'pwsh' : null;
}

const shell = powershell();

function checkOnly(args = [], env = {}) {
  const cleanEnv = { ...process.env };
  for (const key of [
    'CARGO_TARGET_DIR',
    'TAURI_SIGNING_PRIVATE_KEY',
    'QUOTADOCK_UPDATER_PUBLIC_KEY',
    'WINDOWS_SIGN_COMMAND',
    'WINDOWS_CERTIFICATE_THUMBPRINT',
    'WINDOWS_TIMESTAMP_URL',
  ]) {
    delete cleanEnv[key];
  }
  return spawnSync(shell, ['-NoProfile', '-NonInteractive', '-File', SCRIPT, '-CheckOnly', ...args], {
    encoding: 'utf8',
    env: { ...cleanEnv, ...env },
  });
}

test('tauri release CheckOnly reports unsigned defaults and requires Authenticode when requested', { skip: !shell && 'no pwsh on this machine' }, () => {
  const base = checkOnly(['-TargetDir', __dirname, '-ManualPreview']);
  assert.equal(base.status, 0, base.stdout + base.stderr);
  const state = JSON.parse(base.stdout);
  assert.equal(state.updateMode, 'manual-preview');
  assert.equal(state.authenticodeMode, 'unsigned');
  assert.equal(state.authenticodeConfigured, false);
  assert.equal(state.readyForSelectedMode, true);

  const strict = checkOnly(['-TargetDir', __dirname, '-ManualPreview', '-RequireAuthenticode']);
  assert.equal(strict.status, 0, strict.stdout + strict.stderr);
  const strictState = JSON.parse(strict.stdout);
  assert.equal(strictState.requireAuthenticode, true);
  assert.equal(strictState.readyForSelectedMode, false);
});

test('tauri release CheckOnly validates Authenticode signCommand, thumbprint, and timestampUrl', { skip: !shell && 'no pwsh on this machine' }, () => {
  const validCmd = checkOnly(['-TargetDir', __dirname, '-ManualPreview', '-RequireAuthenticode'], {
    WINDOWS_SIGN_COMMAND: 'signtool.exe sign /fd sha256 "%1"',
  });
  assert.equal(validCmd.status, 0, validCmd.stdout + validCmd.stderr);
  const cmdState = JSON.parse(validCmd.stdout);
  assert.equal(cmdState.authenticodeMode, 'sign-command');
  assert.equal(cmdState.authenticodeConfigured, true);
  assert.equal(cmdState.readyForSelectedMode, true);

  const validThumb = checkOnly(['-TargetDir', __dirname, '-ManualPreview', '-RequireAuthenticode'], {
    WINDOWS_CERTIFICATE_THUMBPRINT: '0123456789abcdef0123456789abcdef01234567',
    WINDOWS_TIMESTAMP_URL: 'http://time.certum.pl',
  });
  assert.equal(validThumb.status, 0, validThumb.stdout + validThumb.stderr);
  const thumbState = JSON.parse(validThumb.stdout);
  assert.equal(thumbState.authenticodeMode, 'thumbprint');
  assert.equal(thumbState.readyForSelectedMode, true);

  const missingPlaceholder = checkOnly([], { WINDOWS_SIGN_COMMAND: 'signtool.exe sign /fd sha256' });
  assert.notEqual(missingPlaceholder.status, 0);
  assert.match(missingPlaceholder.stdout + missingPlaceholder.stderr, /INVALID_WINDOWS_SIGN_COMMAND/);

  const badThumb = checkOnly([], { WINDOWS_CERTIFICATE_THUMBPRINT: 'not-a-sha1' });
  assert.notEqual(badThumb.status, 0);
  assert.match(badThumb.stdout + badThumb.stderr, /INVALID_WINDOWS_THUMBPRINT/);

  const badTs = checkOnly([], { WINDOWS_TIMESTAMP_URL: 'https://user:pass@timestamp.example.invalid' });
  assert.notEqual(badTs.status, 0);
  assert.match(badTs.stdout + badTs.stderr, /INVALID_WINDOWS_TIMESTAMP_URL/);

  const ambiguous = checkOnly([], {
    WINDOWS_SIGN_COMMAND: 'signtool.exe sign "%1"',
    WINDOWS_CERTIFICATE_THUMBPRINT: '0123456789abcdef0123456789abcdef01234567',
  });
  assert.notEqual(ambiguous.status, 0);
  assert.match(ambiguous.stdout + ambiguous.stderr, /AMBIGUOUS_AUTHENTICODE_CONFIG/);
});
