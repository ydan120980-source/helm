'use strict';
// What a tool call changed, for the reading view's change view (docs/m2/UI-READER-PARSING-20261102.md). Only the
// Agent's own edit tools count; a file changed through a shell command is not seen. Fields per the public sources:
// Claude Code Edit/Write and DeepSeek Harness edit/write (file_path, old_string, new_string, content), Gemini CLI
// replace/write_file (same fields), OpenCode edit/write (path or filePath, oldString, newString, content), DeepSeek
// str_replace_editor (path, old_str, new_str), and the Codex patch format, also used by OpenCode and DeepSeek.
// A diff is lines prefixed "+", "-" or " ", "@@" for a hunk, and "*** " + path before each file.

const PATCH = '*** Begin Patch', LCS_CELLS = 40000, CONTEXT = 3;
const lines = text => { const list = text.split(/\r?\n/); if (list.at(-1) === '') list.pop(); return list; };
const parse = text => { try { return JSON.parse(text); } catch { return null; } };

// Lines that differ between two texts. Common ends are trimmed and kept as a little context; the middle is compared
// line by line while that stays cheap, and reads as removed then added past that.
function diffLines(before, after) {
  const a = lines(before), b = lines(after);
  let start = 0, endA = a.length, endB = b.length;
  while (start < endA && start < endB && a[start] === b[start]) start++;
  while (endA > start && endB > start && a[endA - 1] === b[endB - 1]) { endA--; endB--; }
  const out = a.slice(Math.max(0, start - CONTEXT), start).map(line => ' ' + line), n = endA - start, m = endB - start;
  if (n && m && n * m <= LCS_CELLS) {
    const table = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
    for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) table[i][j] = a[start + i] === b[start + j] ? table[i + 1][j + 1] + 1 : Math.max(table[i + 1][j], table[i][j + 1]);
    let i = 0, j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && a[start + i] === b[start + j]) { out.push(' ' + a[start + i]); i++; j++; }
      else if (i < n && (j === m || table[i + 1][j] >= table[i][j + 1])) out.push('-' + a[start + i++]);
      else out.push('+' + b[start + j++]);
    }
  } else {
    for (let i = start; i < endA; i++) out.push('-' + a[i]);
    for (let j = start; j < endB; j++) out.push('+' + b[j]);
  }
  out.push(...a.slice(endA, endA + CONTEXT).map(line => ' ' + line));
  return out;
}
const count = (list, mark) => list.reduce((sum, line) => sum + (line[0] === mark ? 1 : 0), 0);
const file = (path, kind, list, extra) => ({ entry: { path, kind, added: count(list, '+'), removed: count(list, '-'), ...extra }, list });
function assemble(sections) {
  const out = [];
  for (const { entry, list } of sections) out.push('*** ' + entry.path, ...list);
  return { files: sections.map(section => section.entry), diff: out.join('\n') };
}
// The Codex patch format: *** Add File, *** Delete File, *** Update File with an optional *** Move to.
function fromPatch(text) {
  const begin = text.indexOf(PATCH); if (begin < 0) return null;
  const sections = []; let current = null;
  for (const line of text.slice(begin + PATCH.length).split(/\r?\n/)) {
    if (line.startsWith('*** End Patch')) break;
    const head = /^\*\*\* (Add|Delete|Update) File: (.+)$/.exec(line);
    if (head) { current = { path: head[2].trim(), kind: head[1] === 'Add' ? 'add' : head[1] === 'Delete' ? 'delete' : 'edit', list: [] }; sections.push(current); continue; }
    if (!current) continue;
    const move = /^\*\*\* Move to: (.+)$/.exec(line);
    if (move) { current.to = move[1].trim(); continue; }
    if (line.startsWith('*** ')) continue;
    if (line.startsWith('@@') || /^[+\- ]/.test(line)) current.list.push(line);
  }
  return sections.length ? assemble(sections.map(section => file(section.path, section.kind, section.list, section.to ? { to: section.to } : {}))) : null;
}
const text = value => typeof value === 'string' ? value : null;
const PATH_KEYS = ['file_path', 'filePath', 'path', 'Path', 'TargetFile', 'target_file', 'targetFile', 'AbsolutePath', 'absolute_path', 'notebook_path', 'target_notebook', 'filepath', 'file'];
const OLD_KEYS = ['old_string', 'oldString', 'old_str', 'oldStr', 'old_text', 'oldText', 'Target', 'target', 'TargetContent', 'target_content', 'search', 'before', 'original'];
const NEW_KEYS = ['new_string', 'newString', 'new_str', 'newStr', 'new_text', 'newText', 'Replacement', 'replacement', 'ReplacementContent', 'replacement_content', 'replace', 'after', 'new_source', 'newSource'];
const WRITE_KEYS = ['content', 'Content', 'contents', 'Contents', 'CodeContent', 'code_content', 'file_text', 'fileText', 'text', 'Text', 'new_source', 'newSource', 'body'];
const HUNK_LIST_KEYS = ['edits', 'ReplacementChunks', 'replacement_chunks', 'replacements', 'hunks', 'changes'];

const firstKey = (obj, keys) => {
  if (!obj || typeof obj !== 'object') return null;
  for (const key of keys) if (typeof obj[key] === 'string') return obj[key];
  return null;
};
const pathOf = value => {
  if (!value || typeof value !== 'object') return null;
  for (const key of PATH_KEYS) {
    if (typeof value[key] === 'string' && value[key].trim()) return value[key].trim();
  }
  return null;
};
const isAbsPath = p => p.startsWith('/') || p.startsWith('\\') || /^[A-Za-z]:/.test(p);
function joinCwdPath(cwd, raw) {
  const trimmed = raw.trim();
  if (typeof cwd !== 'string' || !cwd.trim() || isAbsPath(trimmed)) return trimmed;
  const base = cwd.trim().replace(/[/\\]+$/, '');
  const cleanRel = trimmed.replace(/^(?:\.\/|\.\\)+/, '');
  if (base.includes('\\') && !base.includes('/')) return `${base}\\${cleanRel.replace(/\//g, '\\')}`;
  return `${base}/${cleanRel}`;
}
function parseArrayField(obj, keys) {
  if (!obj || typeof obj !== 'object') return null;
  for (const key of keys) {
    const field = obj[key];
    if (Array.isArray(field)) return field;
    if (typeof field === 'string' && field.trim().startsWith('[')) {
      const parsed = parse(field.trim());
      if (Array.isArray(parsed)) return parsed;
    }
  }
  return null;
}
function fromSearchReplaceBlocks(filePath, diff) {
  const out = [];
  let rest = diff;
  while (rest) {
    const s1 = rest.indexOf('<<<<<<< SEARCH'), s2 = rest.indexOf('------- SEARCH');
    const startIdx = s1 >= 0 && s2 >= 0 ? Math.min(s1, s2) : Math.max(s1, s2);
    if (startIdx < 0) break;
    const afterHead = rest.slice(startIdx);
    const nl = afterHead.indexOf('\n');
    if (nl < 0) break;
    const body = afterHead.slice(nl + 1);
    const sepIdx = body.startsWith('=======') ? 0 : body.indexOf('\n=======');
    if (sepIdx < 0) break;
    const before = sepIdx === 0 && body.startsWith('=======') ? '' : body.slice(0, sepIdx).replace(/\r$/, '');
    const afterSepLine = body.slice(sepIdx).replace(/^\n+/, '');
    const sepNl = afterSepLine.indexOf('\n');
    if (sepNl < 0) break;
    const replaceBody = afterSepLine.slice(sepNl + 1);
    let endIdx;
    if (replaceBody.startsWith('>>>>>>> REPLACE') || replaceBody.startsWith('+++++++ REPLACE')) {
      endIdx = 0;
    } else {
      const e1 = replaceBody.indexOf('\n>>>>>>> REPLACE'), e2 = replaceBody.indexOf('\n+++++++ REPLACE');
      endIdx = e1 >= 0 && e2 >= 0 ? Math.min(e1, e2) : Math.max(e1, e2);
    }
    if (endIdx < 0) break;
    const after = endIdx === 0 && (replaceBody.startsWith('>>>>>>> REPLACE') || replaceBody.startsWith('+++++++ REPLACE'))
      ? ''
      : replaceBody.slice(0, endIdx).replace(/\r$/, '');
    out.push(...diffLines(before, after));
    const tail = replaceBody.slice(endIdx).replace(/^\n+/, '');
    const nextNl = tail.indexOf('\n');
    if (nextNl < 0) break;
    rest = tail.slice(nextNl + 1);
  }
  return out.length ? assemble([file(filePath, 'edit', out)]) : null;
}
function cleanUnifiedPath(raw) {
  const part = raw.split('\t')[0].trim();
  if (!part || part === '/dev/null') return null;
  const stripped = part.replace(/^[ab]\//, '').trim();
  return stripped || null;
}
function fromUnifiedDiff(diffText) {
  if (!diffText.includes('@@')) return null;
  const sections = [];
  let pendingOld = null, inHunk = false;
  for (const line of lines(diffText)) {
    if (line.startsWith('--- ')) { pendingOld = cleanUnifiedPath(line.slice(4)); inHunk = false; continue; }
    if (line.startsWith('+++ ')) {
      const newPath = cleanUnifiedPath(line.slice(4));
      let kind = null, p = null;
      if (!pendingOld && newPath) { kind = 'add'; p = newPath; }
      else if (pendingOld && !newPath) { kind = 'delete'; p = pendingOld; }
      else if (pendingOld && newPath) { kind = 'edit'; p = newPath; }
      pendingOld = null;
      if (!p) continue;
      sections.push({ path: p, kind, list: [] });
      inHunk = false;
      continue;
    }
    if (line.startsWith('diff --git ')) { inHunk = false; continue; }
    if (line.startsWith('@@')) {
      inHunk = true;
      if (sections.length) sections.at(-1).list.push(line);
      continue;
    }
    if (inHunk && /^[+\- ]/.test(line) && sections.length) sections.at(-1).list.push(line);
  }
  const kept = sections.filter(s => s.list.length > 0 || s.kind === 'delete');
  return kept.length ? assemble(kept.map(s => file(s.path, s.kind, s.list))) : null;
}
function pushGrouped(sections, p, kind, list) {
  const existing = sections.find(s => s.path === p && s.kind === kind);
  if (existing) existing.list.push(...list);
  else sections.push({ path: p, kind, list: [...list] });
}
function multiFileEdits(value, items) {
  const cwd = typeof value.cwd === 'string' ? value.cwd : null;
  const sections = [];
  for (const item of items) {
    const rawPath = pathOf(item);
    if (!rawPath) continue;
    const fullPath = joinCwdPath(cwd, rawPath);
    const created = firstKey(item, ['create', 'content', 'Content', 'file_text']);
    if (created !== null) {
      pushGrouped(sections, fullPath, 'write', lines(created).map(l => '+' + l));
      continue;
    }
    const hunks = parseArrayField(item, HUNK_LIST_KEYS);
    if (hunks) {
      const list = hunks.flatMap(h => {
        const b = firstKey(h, OLD_KEYS), a = firstKey(h, NEW_KEYS);
        return b !== null && a !== null ? diffLines(b, a) : [];
      });
      if (list.length) pushGrouped(sections, fullPath, 'edit', list);
      continue;
    }
    const b = firstKey(item, OLD_KEYS), a = firstKey(item, NEW_KEYS);
    if (b !== null && a !== null) pushGrouped(sections, fullPath, 'edit', diffLines(b, a));
  }
  return sections.length ? assemble(sections.map(s => file(s.path, s.kind, s.list))) : null;
}
function normalizeToolName(name) {
  const raw = String(name ?? '');
  const tail = raw.includes(':') ? raw.slice(raw.lastIndexOf(':') + 1) : raw;
  const clean = tail.includes('.') ? tail.slice(tail.lastIndexOf('.') + 1) : tail;
  return clean.toLowerCase();
}
const EDIT_TOOLS = new Set([
  'edit', 'edit_file', 'file_edit', 'replace', 'replace_file_content', 'multi_replace_file_content',
  'replace_in_file', 'replace_string_in_file', 'multiedit', 'multi_edit', 'str_replace', 'strreplace',
  'search_replace', 'patch_file', 'update_file', 'modify_file', 'insert_edit_into_file',
]);
const WRITE_TOOLS = new Set([
  'write', 'write_file', 'write_to_file', 'create_file', 'save_file', 'overwrite_file',
  'new_file', 'notebook_edit', 'edit_notebook_file', 'edit_notebook',
]);

function change(name, input) {
  const tool = normalizeToolName(name), value = typeof input === 'string' ? parse(input) ?? input : input;
  if (typeof value === 'string') return (value.includes(PATCH) ? fromPatch(value) : null) ?? fromUnifiedDiff(value);
  if (!value || typeof value !== 'object') return null;
  const command = Array.isArray(value.command) ? value.command.join('\n') : value.command ?? value.cmd;
  for (const candidate of [value.input, value.patch, value.patchText, value.patch_text, value.diff, command]) {
    if (typeof candidate === 'string' && candidate.includes(PATCH)) return fromPatch(candidate);
  }
  if (['apply_patch', 'patch', 'patch_file', 'apply_diff', 'replace_in_file', 'edit_file'].includes(tool)) {
    for (const candidate of [value.patch, value.patchText, value.patch_text, value.diff, value.input]) {
      if (typeof candidate === 'string') {
        const unified = fromUnifiedDiff(candidate);
        if (unified) return unified;
      }
    }
  }
  if (tool === 'apply_edits' || tool === 'fast_apply_edits' || tool.endsWith('_apply_edits') || tool === 'multi_replace_string_in_file' || tool === 'multiedit' || tool === 'multi_edit') {
    const items = parseArrayField(value, ['edits', 'replacements', 'files']);
    if (items && items.some(item => pathOf(item))) return multiFileEdits(value, items);
  }
  const rawPath = pathOf(value); if (!rawPath) return null;
  const filePath = joinCwdPath(value.cwd, rawPath);
  if (['replace_in_file', 'apply_diff', 'edit_file', 'edit'].includes(tool) && typeof value.diff === 'string') {
    const sr = fromSearchReplaceBlocks(filePath, value.diff);
    if (sr) return sr;
  }
  if (EDIT_TOOLS.has(tool)) {
    const hunks = parseArrayField(value, HUNK_LIST_KEYS);
    if (hunks) {
      const list = hunks.flatMap(edit => {
        const before = firstKey(edit, OLD_KEYS), after = firstKey(edit, NEW_KEYS);
        return before !== null && after !== null ? diffLines(before, after) : [];
      });
      return list.length ? assemble([file(filePath, 'edit', list)]) : null;
    }
    const before = firstKey(value, OLD_KEYS), after = firstKey(value, NEW_KEYS);
    if (before !== null && after !== null) return assemble([file(filePath, 'edit', diffLines(before, after))]);
    const codeEdit = firstKey(value, ['code_edit', 'code']);
    if (codeEdit !== null) return assemble([file(filePath, 'edit', lines(codeEdit).map(line => '+' + line))]);
    return null;
  }
  if (WRITE_TOOLS.has(tool)) {
    const body = firstKey(value, WRITE_KEYS);
    if (body === null) return null;
    const isAppend = value.Append === true || value.append === true;
    return assemble([file(filePath, isAppend ? 'edit' : 'write', lines(body).map(line => '+' + line))]);
  }
  if (tool === 'str_replace_editor') {
    if (value.command === 'str_replace' && text(value.old_str) !== null && text(value.new_str) !== null) return assemble([file(filePath, 'edit', diffLines(value.old_str, value.new_str))]);
    if (value.command === 'create') {
      const body = firstKey(value, ['file_text', 'content']);
      return body !== null ? assemble([file(filePath, 'write', lines(body).map(line => '+' + line))]) : null;
    }
    if (value.command === 'insert' && text(value.new_str) !== null) return assemble([file(filePath, 'edit', lines(value.new_str).map(line => '+' + line))]);
  }
  if (tool === 'delete' || tool === 'delete_file' || tool === 'remove_file') return assemble([file(filePath, 'delete', [])]);
  return null;
}
// Antigravity's CODE_ACTION steps (format as read by cc-sessions-viewer, specstory-cli, wakatime-cli and deja-vu; no
// first-party format is published): an edit says "... tool to: <path>." with its diff between [diff_block_start] and
// [diff_block_end]; a new file says "Created file file://<path> with requested content." and its text is in the call.
function fromAntigravity(content, written) {
  if (typeof content !== 'string') return null;
  const begin = content.indexOf('[diff_block_start]');
  if (begin >= 0) {
    const named = /\btool to: (.+?)(?:\.\s|\.?\n|$)/.exec(content.slice(0, begin)); if (!named) return null;
    const after = content.slice(begin + 18), end = after.indexOf('[diff_block_end]');
    const list = (end < 0 ? after : after.slice(0, end)).split(/\r?\n/).filter(line => line.startsWith('@@') || /^[+\- ]/.test(line));
    return list.length ? assemble([file(named[1].trim(), 'edit', list)]) : null;
  }
  const created = /Created file file:\/\/\/?(\S+) with requested content/.exec(content); if (!created) return null;
  let path = created[1]; try { path = decodeURI(path); } catch { /* Shown as written. */ }
  if (!/^[A-Za-z]:/.test(path)) path = '/' + path;
  const text = written?.get(path.toLowerCase());
  return typeof text === 'string' ? assemble([file(path, 'write', lines(text).map(line => '+' + line))]) : null;
}
module.exports = { change, diffLines, fromPatch, fromAntigravity };
