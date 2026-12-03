'use strict';
// Session metadata: the raw session ID and working directory, kept locally for the
// session list and its resume command. Never part of UsageSnapshotV1, its export or
// the query interface (docs/m2/SESSIONS-LAYER1-20261012.md).
const path = require('node:path');
const { sessionKey } = require('./normalize');
// Sources whose resume command has a recorded basis (SESSIONS-LAYER1-20261012.md,
// SESSIONS-NEXT-20261101.md); the others offer no command.
const RESUME = {
  codex: id => 'codex resume ' + id,
  claude: id => 'claude --resume ' + id,
  opencode: id => 'opencode -s ' + id,
  gemini: id => 'gemini --resume ' + id,
  // Official MiMo Code CLI options: --session/-s "Session ID to continue".
  mimo: id => 'mimo -s ' + id,
  // Antigravity CLI, per cc-switch's agy_config.rs (MIT): default profile only.
  antigravity: id => 'agy --conversation=' + id
};
const ID = /^[A-Za-z0-9_-]{1,128}$/;
function rawId(value) { return typeof value === 'string' && value.length > 0 && value.length <= 200 && !/[\0-\x1f\x7f]/.test(value) ? value : null; }
function directory(value) {
  if (typeof value !== 'string' || value.length > 1024 || /[\0-\x1f\x7f]/.test(value)) return null;
  const trimmed = value.trim();
  return path.win32.isAbsolute(trimmed) && !/^[/\\]{2}/.test(trimmed) || path.posix.isAbsolute(trimmed) && !trimmed.startsWith('//') ? trimmed : null;
}
// A session title the Agent itself stores as a title (a rename, a thread name, a
// title column); never text derived from a message. One line, at most 120 characters.
function title(value) {
  if (typeof value !== 'string') return null;
  const line = value.replace(/[\0-\x1f\x7f]+/g, ' ').replace(/\s+/g, ' ').trim();
  return line ? [...line].slice(0, 120).join('') : null;
}
// One observation of a session in one file. Returns null without a usable raw ID.
function observe(agent, session, cwd, salt, name = null) {
  const id = rawId(session), key = id && sessionKey(agent, id, salt);
  return key ? { key, id, cwd: directory(cwd), title: title(name) } : null;
}
function withSubagent(entry, agent, parentId, role, salt) {
  if (!entry || typeof entry !== 'object') return entry;
  const next = { ...entry, isSubagent: true };
  const pid = rawId(parentId);
  if (pid) {
    next.parentId = pid;
    next.parentKey = sessionKey(agent, pid, salt);
  }
  const cleanRole = title(role);
  if (cleanRole) next.subagentRole = cleanRole;
  return next;
}
// Files that mention the same session (copies, archives) merge; a later file can
// fill a directory the first one lacked but never replaces one it reported. A later
// title replaces an earlier one: a rename is appended after the title it replaces.
function merge(map, entries) {
  for (const entry of entries || []) {
    const old = map.get(entry.key);
    const merged = old ? { key: entry.key, id: old.id, cwd: old.cwd ?? entry.cwd, title: entry.title ?? old.title ?? null } : { key: entry.key, id: entry.id, cwd: entry.cwd, title: entry.title ?? null };
    const at = typeof old?.at === 'string' && typeof entry.at === 'string' ? (entry.at > old.at ? entry.at : old.at) : (typeof entry.at === 'string' ? entry.at : typeof old?.at === 'string' ? old.at : null);
    if (at) merged.at = at;
    const explicitMain = entry.isSubagent === false || old?.isSubagent === false;
    if (explicitMain) {
      merged.isSubagent = false;
    } else {
      if (entry.isSubagent === true || old?.isSubagent === true) merged.isSubagent = true;
      const parentKey = (typeof entry.parentKey === 'string' && entry.parentKey) ? entry.parentKey : (typeof old?.parentKey === 'string' && old.parentKey ? old.parentKey : null);
      if (parentKey) merged.parentKey = parentKey;
      const parentId = (typeof entry.parentId === 'string' && entry.parentId) ? entry.parentId : (typeof old?.parentId === 'string' && old.parentId ? old.parentId : null);
      if (parentId) merged.parentId = parentId;
      const subagentRole = (typeof entry.subagentRole === 'string' && entry.subagentRole) ? entry.subagentRole : (typeof old?.subagentRole === 'string' && old.subagentRole ? old.subagentRole : null);
      if (subagentRole) merged.subagentRole = subagentRole;
    }
    map.set(entry.key, merged);
  }
  return map;
}
function projectName(cwd) {
  if (!cwd) return null;
  const parts = cwd.split(/[/\\]+/).filter(Boolean);
  return parts.at(-1) || cwd;
}
// A PowerShell command the user pastes. The directory is a single-quoted literal,
// so $(), backticks and semicolons inside it stay text. PowerShell also closes a
// single-quoted string on the typographic quotes U+2018..U+201B; every one of
// them is doubled like the ASCII quote. The ID must match a strict pattern or
// there is no command at all.
function resumeCommand(agent, session) {
  const build = RESUME[agent];
  if (!build || !session || !ID.test(session.id || '')) return null;
  const command = build(session.id);
  return session.cwd ? "Set-Location -LiteralPath '" + session.cwd.replace(/['‘-‛]/g, '$&$&') + "'; " + command : command;
}
module.exports = { observe, withSubagent, merge, projectName, resumeCommand, directory, title };
