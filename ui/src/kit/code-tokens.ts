// Colours for code in the reading view, without a parser or a dependency: comments, strings, numbers and each
// language family's keywords. It colours and never reflows: text that fits no rule stays plain.
export type CodeToken = { text: string; kind: "keyword" | "string" | "comment" | "number" | null };

const words = (text: string) => new Set(text.split(" "));
const C = "if else for while do switch case break continue return function class new delete try catch finally throw typeof instanceof in of var let const this super import export from default extends implements interface enum type public private protected static async await yield void null true false undefined";
const FAMILIES: Record<string, { line?: string; block?: boolean; keywords: Set<string> }> = {
  c: { line: "//", block: true, keywords: words(C + " struct fn impl pub use mod match mut self trait where func package go defer chan map range var nil int long float double char bool string auto sizeof") },
  py: { line: "#", keywords: words("def class if elif else for while try except finally with as return import from yield lambda pass break continue raise global nonlocal in is not and or None True False async await self") },
  sh: { line: "#", keywords: words("if then else elif fi for while do done case esac function in return exit export local set cd echo sudo npm node git") },
  ps: { line: "#", keywords: words("function if else elseif foreach while do switch try catch finally return param begin process end throw") },
  json: { keywords: words("true false null") },
  sql: { line: "--", keywords: words("select from where join left right inner outer on group by order having insert into values update set delete create table index and or not null as limit") },
  css: { block: true, keywords: words("important") },
  yaml: { line: "#", keywords: words("true false null") },
};
const LANGUAGES: Record<string, string> = {
  js: "c", jsx: "c", ts: "c", tsx: "c", mjs: "c", cjs: "c", javascript: "c", typescript: "c", java: "c", c: "c", cpp: "c", "c++": "c", cs: "c", csharp: "c", go: "c", rust: "c", rs: "c", swift: "c", kotlin: "c", php: "c",
  py: "py", python: "py", rb: "py", ruby: "py", sh: "sh", bash: "sh", shell: "sh", zsh: "sh", ps1: "ps", powershell: "ps", pwsh: "ps",
  json: "json", jsonc: "json", sql: "sql", css: "css", scss: "css", less: "css", yaml: "yaml", yml: "yaml", toml: "yaml",
};
const isDigit = (c: number) => c >= 48 && c <= 57;
const isIdentStart = (c: number) => (c >= 65 && c <= 90) || (c >= 97 && c <= 122) || c === 95 || c === 36;
const isIdentPart = (c: number) => isIdentStart(c) || isDigit(c);
const isNumPart = (c: number) => isIdentPart(c) || c === 46;

const TOKEN_LRU_MAX = 256;
const TOKEN_LRU_MAX_CHARS = 24_576;
const tokenCache = new Map<string, CodeToken[]>();

export function clearCodeTokenCache(): void {
  tokenCache.clear();
}

/** Tokens for a known language, or null: an unknown language is left plain rather than guessed. */
export function codeTokens(text: string, lang: string): CodeToken[] | null {
  const familyKey = LANGUAGES[lang.toLowerCase()];
  const family = familyKey ? FAMILIES[familyKey] : undefined;
  if (!family) return null;
  const cacheable = text.length > 0 && text.length <= TOKEN_LRU_MAX_CHARS;
  const cacheKey = cacheable ? familyKey + "\0" + text : "";
  if (cacheable) {
    const hit = tokenCache.get(cacheKey);
    if (hit) {
      tokenCache.delete(cacheKey);
      tokenCache.set(cacheKey, hit);
      return hit;
    }
  }
  const isSql = familyKey === "sql";
  const out: CodeToken[] = [];
  const len = text.length;
  let plainStart = 0;
  let at = 0;
  const flushPlain = (end: number) => {
    if (end > plainStart) out.push({ text: text.slice(plainStart, end), kind: null });
    plainStart = end;
  };
  const push = (end: number, kind: CodeToken["kind"]) => {
    flushPlain(at);
    out.push({ text: text.slice(at, end), kind });
    at = end;
    plainStart = end;
  };
  while (at < len) {
    const code = text.charCodeAt(at);
    if (family.line && text.startsWith(family.line, at)) {
      const end = text.indexOf("\n", at);
      push(end < 0 ? len : end, "comment");
      continue;
    }
    if (family.block && code === 47 && text.charCodeAt(at + 1) === 42) {
      const end = text.indexOf("*/", at + 2);
      push(end < 0 ? len : end + 2, "comment");
      continue;
    }
    if (code === 34 || code === 39 || code === 96) {
      let end = at + 1;
      while (end < len) {
        const c = text.charCodeAt(end);
        if (c === code || (code !== 96 && c === 10)) break;
        end += c === 92 ? 2 : 1;
      }
      push(Math.min(len, end + 1), "string");
      continue;
    }
    if (isDigit(code) && (at === 0 || !isIdentPart(text.charCodeAt(at - 1)))) {
      let end = at + 1;
      while (end < len && isNumPart(text.charCodeAt(end))) end++;
      push(end, "number");
      continue;
    }
    if (isIdentStart(code)) {
      let end = at + 1;
      while (end < len && isIdentPart(text.charCodeAt(end))) end++;
      const word = text.slice(at, end);
      if (family.keywords.has(word) || (isSql && family.keywords.has(word.toLowerCase()))) {
        push(end, "keyword");
      } else {
        at = end;
      }
      continue;
    }
    at++;
  }
  flushPlain(len);
  if (cacheable) {
    if (tokenCache.size >= TOKEN_LRU_MAX) {
      const oldest = tokenCache.keys().next().value;
      if (oldest !== undefined) tokenCache.delete(oldest);
    }
    tokenCache.set(cacheKey, out);
  }
  return out;
}
