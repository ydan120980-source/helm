const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const ts = require('typescript');

function loadReporterModule() {
  const filePath = path.resolve(__dirname, '../../ui/src/data/ui-fault-reporter.ts');
  const source = fs.readFileSync(filePath, 'utf8');
  const transpiled = ts.transpileModule(source, {
    compilerOptions: {
      module: ts.ModuleKind.CommonJS,
      target: ts.ScriptTarget.ES2022,
    },
  }).outputText;
  const mod = { exports: {} };
  const ctx = vm.createContext({ module: mod, exports: mod.exports });
  vm.runInContext(transpiled, ctx, { filename: filePath });
  return mod.exports;
}

test('sanitizeFaultText redacts user paths, URL queries, bearer tokens, and secret keys', () => {
  const { sanitizeFaultText } = loadReporterModule();
  const raw =
    'Error at C:\\Users\\alice\\work\\helm\\app.tsx via https://api.example.com/v1?token=secret123#frag ' +
    'with Bearer eyJhbGciOi.secret.sig and sk-proj1234567890 and ghp_abc123456789 and api_key=mysecret\n\x00';
  const clean = sanitizeFaultText(raw, 500);
  assert.ok(!clean.includes('alice'), 'Windows user path must be redacted');
  assert.ok(!clean.includes('secret123'), 'URL query must be stripped');
  assert.ok(!clean.includes('#frag'), 'URL hash must be stripped');
  assert.ok(!clean.includes('eyJhbGciOi'), 'Bearer token must be redacted');
  assert.ok(!clean.includes('sk-proj1234567890'), 'sk- key must be redacted');
  assert.ok(!clean.includes('ghp_abc123456789'), 'ghp_ token must be redacted');
  assert.ok(!clean.includes('mysecret'), 'api_key value must be redacted');
  assert.ok(!clean.includes('\x00'), 'control chars must be stripped');
  assert.ok(clean.includes('https://api.example.com/v1'), 'URL origin/path remains useful');
});

test('safeErrorString handles Object.create(null), Symbol, and throwing getters without throwing', () => {
  const { safeErrorString } = loadReporterModule();
  const nullProto = Object.create(null);
  assert.equal(typeof safeErrorString(nullProto, 'fallback'), 'string');
  assert.equal(safeErrorString(Symbol('boom'), 'fallback'), 'Symbol(boom)');
  const throwingObj = {
    get message() {
      throw new Error('getter boom');
    },
    toString() {
      throw new Error('toString boom');
    },
  };
  assert.equal(safeErrorString(throwingObj, 'safe-fallback'), 'safe-fallback');
});

test('createUiFaultReporter caps storm volume without clearing active dedupe cooldown and guards reentrancy', () => {
  const { createUiFaultReporter } = loadReporterModule();
  let clock = 10_000;
  const sent = [];
  const reporter = createUiFaultReporter(
    payload => {
      sent.push(payload);
      // Attempt reentrant call inside send — must be ignored!
      reporter.report('error', 'reentrant-inner', 'should never fire');
    },
    {
      now: () => clock,
      dedupeWindowMs: 30_000,
      maxDedupeEntries: 40,
      globalWindowMs: 60_000,
      maxReportsPerGlobalWindow: 8,
    },
  );

  // Storm of 50 distinct errors within 1 second -> capped strictly at 8
  for (let i = 0; i < 50; i++) {
    reporter.report('error', `StormError-${i}`, `Detail-${i}`);
  }
  assert.equal(sent.length, 8, 'global sliding window must cap storm at 8 reports/min');
  assert.ok(!sent.some(p => p.title.includes('reentrant-inner')), 'reentrant calls must be blocked');

  // Repeated same error within 30s dedupe window stays suppressed even after global window advances?
  // Advance 10s (still inside 30s dedupe window): StormError-0 must NOT bypass cooldown.
  clock += 10_000;
  assert.equal(reporter.report('error', 'StormError-0', 'Detail-0'), false);

  // Advance past 60s global window -> new error accepted again
  clock += 61_000;
  assert.equal(reporter.report('rejection', 'AfterCooldown', 'Fresh detail'), true);
  assert.equal(sent.length, 9);
});
