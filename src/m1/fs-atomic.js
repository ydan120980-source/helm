'use strict';
// Canonical crash-safe atomic file persistence for local state and caches.
const fs = require('node:fs');
const path = require('node:path');
const { randomUUID } = require('node:crypto');

function makeTemp(file, guard) {
  const candidate = file + '.' + randomUUID() + '.tmp';
  return guard ? guard(candidate) : candidate;
}

function writeBytesAtomic(file, data, { mode = 0o600, guard } = {}) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temporary = makeTemp(file, guard);
  try {
    fs.writeFileSync(temporary, data, { flag: 'wx', mode });
    fs.renameSync(temporary, file);
  } catch (error) {
    try { fs.unlinkSync(temporary); } catch {}
    throw error;
  }
}

function writeTextAtomic(file, text, options = {}) {
  writeBytesAtomic(file, text, options);
}

function writeJsonAtomic(file, value, { pretty = false, mode = 0o600, guard } = {}) {
  const text = pretty ? JSON.stringify(value, null, 2) : JSON.stringify(value);
  writeBytesAtomic(file, text, { mode, guard });
}

function writeStreamAtomic(file, writer, { mode = 0o600, guard } = {}) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const temporary = makeTemp(file, guard);
  try {
    const fd = fs.openSync(temporary, 'wx', mode);
    try { writer(text => fs.writeFileSync(fd, text)); } finally { fs.closeSync(fd); }
    fs.renameSync(temporary, file);
  } catch (error) {
    try { fs.unlinkSync(temporary); } catch {}
    throw error;
  }
}

module.exports = { writeBytesAtomic, writeTextAtomic, writeJsonAtomic, writeStreamAtomic };
