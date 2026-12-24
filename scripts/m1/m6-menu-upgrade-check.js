'use strict';

const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { execFileSync, spawn } = require('node:child_process');
const { once } = require('node:events');
const { setTimeout: delay } = require('node:timers/promises');
const { chromium, _electron } = require('playwright');
const { identifier } = require('../../src-tauri/tauri.conf.json');
const { productName: releaseProductName } = require('../../src-tauri/tauri.release.conf.json');
const { desktopReadiness } = require('./desktop-readiness');
const { seed } = require('./memory-gate-fixture');
const { cleanup, showView, until } = require('./ui-settle');

const [installed, upgradeSetup, electronExecutable, receipt] = process.argv.slice(2).map(value => path.resolve(value));
assert(process.platform === 'win32' && installed && upgradeSetup && electronExecutable && receipt,
  'Usage: node scripts/m1/m6-menu-upgrade-check.js <installed exe> <0.1.9 preview NSIS> <Electron exe> <receipt>');
const installDir = path.dirname(installed);
assert(path.basename(installDir) === 'tauri-installed'
  && path.basename(path.dirname(installDir)) === 'temporary'
  && ['helm.exe', 'quotadock-desktop.exe'].includes(path.basename(installed)), 'EXPECTED_OWNED_TEST_INSTALLATION');
const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'quotadock-m6-install-'));
const sourceHome = path.join(scratch, 'home');
const legacy = path.join(scratch, 'legacy-electron');
const legacyUsage = path.join(scratch, 'legacy-usage');
const appData = path.join(scratch, 'fixture-app-data', identifier);
const ledger = path.join(appData, 'usage', 'statistics.json');
const quota = path.join(appData, 'quota');
const accountFile = path.join(quota, 'quota-accounts.json');
const prefs = path.join(quota, 'desktop-shell.json');
const report = { syntheticOnly: true };
let stage = 'admission';
let child, browser;

const json = file => JSON.parse(fs.readFileSync(file, 'utf8'));
const digest = file => crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
function fingerprints(directory) {
  return Object.fromEntries(fs.readdirSync(directory, { recursive: true, withFileTypes: true })
    .filter(entry => entry.isFile()).map(entry => path.join(entry.parentPath, entry.name)).sort()
    .map(file => [path.relative(directory, file), digest(file)]));
}

function registration() {
  const escaped = String(releaseProductName || 'Helm').replaceAll("'", "''");
  const command = '[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false); ' +
    "$rows=@(Get-ItemProperty -Path 'HKCU:/Software/Microsoft/Windows/CurrentVersion/Uninstall/*' " +
    `| Where-Object DisplayName -eq '${escaped}'); ConvertTo-Json -InputObject @($rows | Select-Object DisplayVersion,UninstallString) -Compress`;
  return JSON.parse(execFileSync('powershell.exe', ['-NoProfile', '-Command', command],
    { encoding: 'utf8', windowsHide: true }));
}

async function open() {
  child = spawn(installed, ['--probe', '--fixture', '--cold-tray', '--ledger-restart'], {
    env: { ...process.env, TEMP: scratch, TMP: scratch },
    stdio: ['pipe', 'ignore', 'ignore'], windowsHide: true
  });
  child.stdin.on('error', () => {});
  await once(child, 'spawn');
  child.stdin.write('open\n');
  const deadline = Date.now() + 45000;
  while (Date.now() < deadline && child.exitCode === null) {
    for (const name of fs.readdirSync(scratch).filter(name => name.startsWith('quotadock-reader-'))) {
      const file = path.join(scratch, name, 'WebView2', 'EBWebView', 'DevToolsActivePort');
      const value = await fs.promises.readFile(file, 'utf8').catch(() => '');
      const port = Number(value.split(/\r?\n/)[0]);
      if (!Number.isInteger(port) || port < 1024 || port > 65535) continue;
      const url = 'http://127.0.0.1:' + port;
      const response = await fetch(url + '/json/version', { signal: AbortSignal.timeout(400) }).catch(() => null);
      if (!response?.ok) continue;
      browser = await chromium.connectOverCDP(url);
      const page = browser.contexts()[0].pages()[0];
      await until(page, () => window.usageData?.ready());
      return page;
    }
    await delay(150);
  }
  throw Error('UPGRADE_WEBVIEW_NOT_READY');
}

async function stop() {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const exit = once(child, 'exit');
  child.stdin.end('quit\n');
  const stopped = await Promise.race([exit.then(() => true), delay(15000, false, { ref: false })]);
  if (!stopped) throw Error('TEST_HOST_DID_NOT_QUIT');
  if (browser?.isConnected()) await browser.close();
}

async function electronReading() {
  const app = await _electron.launch({ executablePath: electronExecutable, args: [
    '--usage-data-dir', legacyUsage, '--quota-data-dir', legacy,
    '--m1-fixture-root', sourceHome
  ], timeout: 60000 });
  try {
    const page = await app.firstWindow();
    await page.waitForURL(/^(?:file|helm):/);
    await until(page, () => window.usageData?.ready());
    await page.evaluate(() => window.usageBridge.refresh());
    await showView(page, 'sessions');
    await page.evaluate(() => window.sessionsHost.drillDown('all', 'all'));
    await until(page, () => window.sessionsHost.list()?.sessions.some(row => row.agent === 'claude'));
    await page.evaluate(() => window.sessionsHost.read(window.sessionsHost.list().sessions.find(row => row.agent === 'claude')));
    await page.locator('[data-reader-turn]').first().waitFor();
    return true;
  } finally {
    await app.close();
  }
}

async function main() {
  assert(desktopReadiness().eligible, 'DESKTOP_NOT_ELIGIBLE');
  const beforeInstall = registration();
  assert(beforeInstall.length === 1 && beforeInstall[0].DisplayVersion === '0.1.8'
    && beforeInstall[0].UninstallString.includes(installDir), 'PREDECESSOR_INSTALLATION_INVALID');
  seed(sourceHome);
  stage = 'old-electron';
  report.electronBefore = await electronReading();
  const fixture = path.join(__dirname, '../../crates/quota-engine/tests/fixtures/legacy-safe-storage.cjs');
  const environment = { ...process.env };
  delete environment.ELECTRON_RUN_AS_NODE;
  execFileSync(require('electron'), [fixture, legacy], { env: environment, windowsHide: true, timeout: 30000 });
  const old = fingerprints(legacy);
  const oldUsage = fingerprints(legacyUsage);
  stage = 'native-import';
  let page = await open();
  report.predecessorVersion = await page.evaluate(async () => (await window.usageBridge.dataInfo()).version);
  assert.equal(report.predecessorVersion, '0.1.8');
  await page.evaluate(async () => {
    await window.usageBridge.setRefreshInterval(0);
    await window.usageBridge.refresh();
    await window.shellBridge.set({ guided: true, closeToTray: true, watch: { low: 30 } });
  });
  const guide = page.getByRole('dialog', { name: '连接你的 Agent', exact: true });
  if (await guide.isVisible()) await guide.getByRole('button', { name: '完成', exact: true }).click();
  console.log(JSON.stringify({ stage, pid: child.pid, legacyDirectory: legacy }));
  const deadline = Date.now() + 300000;
  while ((!fs.existsSync(accountFile) || json(accountFile).accounts.length < 3) && Date.now() < deadline) await delay(200);
  const cache = json(accountFile);
  assert.equal(cache.accounts.length, 3, 'NATIVE_IMPORT_NOT_COMPLETED');
  const imported = cache.accounts.find(account => account.adapter === 'deepseek-api');
  assert(imported?.sealedCredential?.length > 0, 'PORTABLE_CREDENTIAL_NOT_RESEALED');
  assert(cache.accounts.filter(account => account.adapter !== 'deepseek-api')
    .every(account => !account.sealedCredential), 'NONPORTABLE_CREDENTIAL_COPIED');
  report.resealed = true;
  report.reloginAccounts = await page.evaluate(async () => (await window.quotaBridge.providers()).state.accounts
    .filter(account => account.status === 'login-required').length);
  assert.equal(report.reloginAccounts, 2);
  assert.deepEqual(fingerprints(legacy), old, 'OLD_ELECTRON_PROFILE_CHANGED');
  assert.deepEqual(fingerprints(legacyUsage), oldUsage, 'OLD_ELECTRON_LEDGER_CHANGED');
  report.legacyHashesUnchanged = true;
  stage = 'prepare-upgrade';
  await page.locator('[data-caption="toggleMaximize"]').click();
  await until(page, async () => (await window.windowBridge.state()).maximized);
  await stop();
  assert.equal(json(prefs).maximized, true, 'WINDOW_STATE_NOT_PERSISTED');
  const persisted = [ledger, prefs, accountFile].map(digest);
  stage = 'install-upgrade';
  execFileSync(upgradeSetup, ['/S', '/D=' + installDir], { windowsHide: true, timeout: 90000 });
  const afterInstall = registration();
  assert(afterInstall.length === 1 && /^0\.1\.9/.test(afterInstall[0].DisplayVersion)
    && afterInstall[0].UninstallString.includes(installDir), 'UPGRADE_INSTALLATION_IDENTITY_CHANGED');
  assert.deepEqual([ledger, prefs, accountFile].map(digest), persisted, 'INSTALLER_CHANGED_APP_STATE');
  page = await open();
  report.upgraded = await page.evaluate(async () => {
    const data = await window.usageBridge.dataInfo();
    const shell = await window.shellBridge.get();
    const windowState = await window.windowBridge.state();
    const accounts = (await window.quotaBridge.providers()).state.accounts;
    return {
      runningVersion: data.version,
      preferences: shell.guided && shell.closeToTray && shell.watch.low === 30,
      maximized: windowState.maximized,
      credentials: accounts.some(account => account.adapter === 'deepseek-api' && account.credentialReady),
      relogin: accounts.filter(account => account.status === 'login-required').length === 2
    };
  });
  assert.equal(report.upgraded.runningVersion, '0.1.9-preview');
  assert(Object.values(report.upgraded).every(Boolean), 'UPGRADE_STATE_CHANGED');
  assert.deepEqual([ledger, prefs, accountFile].map(digest), persisted, 'RESTART_CHANGED_APP_STATE');
  report.singleInstallation = true;
  await stop();
  stage = 'rollback';
  execFileSync(path.join(installDir, 'uninstall.exe'), ['/S'], { windowsHide: true, timeout: 90000 });
  assert.equal(registration().length, 0, 'PREVIEW_STILL_REGISTERED');
  assert.deepEqual(fingerprints(legacy), old, 'ROLLBACK_CHANGED_ELECTRON_PROFILE');
  assert.deepEqual(fingerprints(legacyUsage), oldUsage, 'ROLLBACK_CHANGED_ELECTRON_LEDGER');
  report.electronAfter = await electronReading();
}

main().catch(error => {
  report.failure = { stage, code: /^[A-Z][A-Z_]+$/.test(error.message) ? error.message : error.name };
  process.exitCode = 1;
}).finally(async () => {
  await stop().catch(() => { process.exitCode = 1; });
  await cleanup(scratch);
  report.scratchRemoved = !fs.existsSync(scratch);
  fs.writeFileSync(receipt, JSON.stringify(report, null, 2) + '\n');
  console.log(JSON.stringify(report));
});
