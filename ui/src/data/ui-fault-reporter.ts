/**
 * Pure, PII-redacting, sliding-window rate-limited UI fault reporter.
 *
 * Forwards uncaught JS errors and unhandled promise rejections into Helm's unified
 * Health Signal Engine without ever leaking local usernames, URL query tokens, or
 * API keys, and without letting error storms clear active cooldown windows or throw
 * recursively.
 */

export interface UiFaultPayload {
  dedupeKey: string;
  title: string;
  summary: string;
  severity: "p0" | "p1" | "p2";
}

export interface UiFaultReporterOptions {
  dedupeWindowMs?: number;
  maxDedupeEntries?: number;
  globalWindowMs?: number;
  maxReportsPerGlobalWindow?: number;
  now?: () => number;
}

const CONTROL_CHARS_RE = /[\x00-\x08\x0b\x0c\x0e-\x1f\x7f]/g;
const WIN_USER_PATH_RE = /[A-Za-z]:\\Users\\[^\\\s"'`<>|]+/gi;
const POSIX_USER_PATH_RE = /\/(?:Users|home)\/[^/\s"'`<>|]+/g;
const URL_QUERY_HASH_RE = /(https?:\/\/[^\s?#"'`<>]+)[?#][^\s"'`<>]*/gi;
const BEARER_RE = /\bBearer\s+[A-Za-z0-9._~+/=-]{6,}/gi;
const SECRET_PREFIX_RE = /\b(?:sk-\w[\w-]{7,}|gh[pousr]_[A-Za-z0-9]{8,}|AIza[0-9A-Za-z_-]{16,}|xox[baprs]-\w[\w-]{7,})\b/g;
const SECRET_KV_RE = /\b(token|access_token|refresh_token|api[_-]?key|password|passwd|secret|cookie|authorization)\s*([=:])\s*([^\s,;'"`&}]+)/gi;

export function sanitizeFaultText(raw: string, maxLen: number): string {
  if (!raw) return "";
  let s = raw
    .replace(CONTROL_CHARS_RE, " ")
    .replace(WIN_USER_PATH_RE, "~")
    .replace(POSIX_USER_PATH_RE, "~")
    .replace(URL_QUERY_HASH_RE, "$1")
    .replace(BEARER_RE, "Bearer [REDACTED]")
    .replace(SECRET_PREFIX_RE, "[REDACTED]")
    .replace(SECRET_KV_RE, "$1$2[REDACTED]")
    .trim();
  if (s.length > maxLen) {
    s = s.slice(0, maxLen);
  }
  return s;
}

export function safeErrorString(value: unknown, fallback: string): string {
  try {
    if (value == null) return fallback;
    if (typeof value === "string") return value || fallback;
    if (typeof value === "number" || typeof value === "boolean") return String(value);
    if (typeof value === "symbol") return value.description ? `Symbol(${value.description})` : "Symbol";
    if (value instanceof Error) return value.message || value.name || fallback;
    if (typeof value === "object") {
      const maybeMsg = (value as { message?: unknown }).message;
      if (typeof maybeMsg === "string" && maybeMsg.trim()) return maybeMsg;
      try {
        const str = Object.prototype.toString.call(value);
        if (str && str !== "[object Object]") return str;
      } catch {
        /* ignore */
      }
      try {
        const json = JSON.stringify(value);
        if (json && json !== "{}") return json;
      } catch {
        /* ignore circular / getter throws */
      }
      return fallback;
    }
    return String(value);
  } catch {
    return fallback;
  }
}

export function createUiFaultReporter(
  send: (payload: UiFaultPayload) => Promise<unknown> | void,
  options: UiFaultReporterOptions = {},
) {
  const dedupeWindowMs = options.dedupeWindowMs ?? 30_000;
  const maxDedupeEntries = options.maxDedupeEntries ?? 40;
  const globalWindowMs = options.globalWindowMs ?? 60_000;
  const maxReportsPerGlobalWindow = options.maxReportsPerGlobalWindow ?? 8;
  const nowFn = options.now ?? (() => Date.now());

  const recentFaults = new Map<string, number>();
  const globalTimestamps: number[] = [];
  let reporting = false;

  const pruneDedupe = (now: number) => {
    for (const [key, ts] of recentFaults) {
      if (now - ts >= dedupeWindowMs) {
        recentFaults.delete(key);
      }
    }
    while (recentFaults.size >= maxDedupeEntries) {
      const oldestKey = recentFaults.keys().next().value;
      if (oldestKey === undefined) break;
      recentFaults.delete(oldestKey);
    }
  };

  const report = (kind: "error" | "rejection", rawMessage: unknown, rawDetail: unknown): boolean => {
    if (reporting) return false;
    reporting = true;
    try {
      const cleanMsg =
        sanitizeFaultText(safeErrorString(rawMessage, "未知前端异常"), 160) || "未知前端异常";
      const cleanDetail =
        sanitizeFaultText(safeErrorString(rawDetail, cleanMsg), 500) || cleanMsg;
      const dedupeKey = `${kind}:${cleanMsg.slice(0, 80)}`;
      const now = nowFn();

      const prev = recentFaults.get(dedupeKey);
      if (prev !== undefined && now - prev < dedupeWindowMs) {
        return false;
      }

      while (globalTimestamps.length > 0 && now - globalTimestamps[0] >= globalWindowMs) {
        globalTimestamps.shift();
      }
      if (globalTimestamps.length >= maxReportsPerGlobalWindow) {
        return false;
      }

      pruneDedupe(now);
      recentFaults.set(dedupeKey, now);
      globalTimestamps.push(now);

      const payload: UiFaultPayload = {
        dedupeKey,
        title:
          kind === "rejection"
            ? `前端未处理异步异常：${cleanMsg}`
            : `前端运行时异常：${cleanMsg}`,
        summary: cleanDetail,
        severity: "p1",
      };

      const res = send(payload);
      if (res && typeof (res as Promise<unknown>).catch === "function") {
        void (res as Promise<unknown>).catch(() => {});
      }
      return true;
    } catch {
      return false;
    } finally {
      reporting = false;
    }
  };

  return { report };
}
