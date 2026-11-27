'use strict';
const fs = require('node:fs');
const path = require('node:path');
const defaults = require('./protocol-defaults.json');

const SEMVER_RE = /\b(\d{1,3}\.\d{1,4}\.\d{1,4})\b/;
let cachedClaudeVersion = null;
let cachedZCodeVersion = null;

function systemRoot(env = process.env) {
  const source = env || {};
  const root = source.SystemRoot || source.WINDIR;
  if (typeof root === 'string' && /^[a-zA-Z]:[\\/]/.test(root.trim())) {
    return root.trim().replace(/[\\/]+$/, '');
  }
  return 'C:\\Windows';
}

function windowsPowerShell(env = process.env) {
  return path.join(systemRoot(env), 'System32', 'WindowsPowerShell', 'v1.0', 'powershell.exe');
}

function windowsNetstat(env = process.env) {
  return path.join(systemRoot(env), 'System32', 'netstat.exe');
}

function readPackageVersion(file) {
  try {
    const stat = fs.lstatSync(file);
    if (!stat.isFile() || stat.isSymbolicLink() || stat.size > 512 * 1024) return null;
    const pkg = JSON.parse(fs.readFileSync(file, 'utf8'));
    const match = typeof pkg?.version === 'string' ? SEMVER_RE.exec(pkg.version) : null;
    return match ? match[1] : null;
  } catch {
    return null;
  }
}

function detectClaudeCliVersion(env = process.env) {
  const source = env || {};
  const override = typeof source.QUOTADOCK_CLAUDE_CLI_VERSION === 'string' ? SEMVER_RE.exec(source.QUOTADOCK_CLAUDE_CLI_VERSION)?.[1] : null;
  if (override) return override;
  if (cachedClaudeVersion && env === process.env) return cachedClaudeVersion;
  const candidates = [];
  const appData = source.APPDATA;
  if (appData) candidates.push(path.join(appData, 'npm', 'node_modules', '@anthropic-ai', 'claude-code', 'package.json'));
  const pathEnv = source.PATH || source.Path || '';
  for (const dir of pathEnv.split(path.delimiter)) {
    const trimmed = dir.trim().replace(/^"|"$/g, '');
    if (!trimmed) continue;
    candidates.push(path.join(trimmed, 'node_modules', '@anthropic-ai', 'claude-code', 'package.json'));
    candidates.push(path.join(path.dirname(trimmed), 'lib', 'node_modules', '@anthropic-ai', 'claude-code', 'package.json'));
  }
  for (const file of candidates) {
    const ver = readPackageVersion(file);
    if (ver) {
      if (env === process.env) cachedClaudeVersion = ver;
      return ver;
    }
  }
  return defaults.claudeCliFallbackVersion;
}

function claudeOAuthUserAgent(env = process.env) {
  return `claude-cli/${detectClaudeCliVersion(env)} (external, cli)`;
}

function detectZCodeVersion(env = process.env) {
  const source = env || {};
  const override = typeof source.QUOTADOCK_ZCODE_VERSION === 'string' ? SEMVER_RE.exec(source.QUOTADOCK_ZCODE_VERSION)?.[1] : null;
  if (override) return override;
  if (cachedZCodeVersion && env === process.env) return cachedZCodeVersion;
  const localAppData = source.LOCALAPPDATA;
  if (localAppData) {
    const ver = readPackageVersion(path.join(localAppData, 'Programs', 'ZCode', 'resources', 'app', 'package.json'));
    if (ver) {
      if (env === process.env) cachedZCodeVersion = ver;
      return ver;
    }
  }
  return defaults.zcodeFallbackVersion;
}

function geminiWebQuerySignature(env = process.env) {
  const override = typeof env?.QUOTADOCK_GEMINI_WEB_SIGNATURE === 'string' ? env.QUOTADOCK_GEMINI_WEB_SIGNATURE.trim() : '';
  return override && /^[A-Za-z0-9+/=_-]{16,128}$/.test(override) ? override : defaults.geminiWebQuerySignature;
}

module.exports = {
  defaults,
  systemRoot,
  windowsPowerShell,
  windowsNetstat,
  detectClaudeCliVersion,
  claudeOAuthUserAgent,
  detectZCodeVersion,
  geminiWebQuerySignature,
};
