import { compactTokens, formatUsdSummary } from "@ui/kit/format";
import { getGlobals } from "@ui/data";
import type { MiniQuotaRow } from "@ui/data/mini-host";

const WINDOW_LABELS: Record<string, string> = {
  "1h": "每小时",
  hourly: "每小时",
  "one hour": "每小时",
  "hourly limit": "每小时",
  "hourly limit remaining": "每小时",
  "5h": "5 小时",
  "five hour": "5 小时",
  "five hour limit": "5 小时",
  "five hour limit remaining": "5 小时",
  day: "每天",
  daily: "每天",
  "daily limit": "每天",
  "daily limit remaining": "每天",
  week: "每周",
  weekly: "每周",
  "weekly limit": "每周",
  "weekly limit remaining": "每周",
  month: "每月",
  monthly: "每月",
  "monthly limit": "每月",
  "monthly limit remaining": "每月",
};

const UNIT_LABELS: Record<string, string> = {
  credits: "积分",
  requests: "次",
  tokens: "Token",
};

export function localizeWindowLabel(label: string): string {
  const trimmed = label.trim();
  return WINDOW_LABELS[trimmed.toLowerCase()] ?? trimmed;
}

export function isCreditOrBalanceRow(row: MiniQuotaRow): boolean {
  if (row.kind === "credit" || row.kind === "balance") return true;
  return (
    (row.unit === "credits" || row.unit === "currency" || row.unit === "requests" || row.unit === "tokens") &&
    row.remainingAmount != null &&
    Number.isFinite(row.remainingAmount)
  );
}

export function cleanGroupAlias(agent: string, agentName: string, alias: string | null | undefined): string | null {
  const trimmed = alias?.trim() ?? "";
  if (!trimmed) return null;
  if (
    trimmed.toLowerCase() === agentName.trim().toLowerCase() ||
    trimmed.toLowerCase() === agent.trim().toLowerCase()
  ) {
    return null;
  }
  return trimmed;
}

export function formatExpiryDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const d = new Date(ms);
  return `${d.getMonth() + 1} 月 ${d.getDate()} 日到期`;
}

export function formatResetCountdown(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return "";
  const ms = Date.parse(iso) - nowMs;
  if (!Number.isFinite(ms)) return "";
  if (ms <= 0) return "即将重置";
  const minutes = Math.max(1, Math.round(ms / 60000));
  if (minutes < 60) return `${minutes} 分钟后重置`;
  const hours = Math.floor(minutes / 60);
  const rem = minutes % 60;
  if (hours < 24) return rem ? `${hours} 小时 ${rem} 分后重置` : `${hours} 小时后重置`;
  const days = Math.floor(hours / 24);
  const remH = hours % 24;
  return remH ? `${days} 天 ${remH} 小时后重置` : `${days} 天后重置`;
}

export function formatShortClockOrDate(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return "—";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "—";
  const d = new Date(ms);
  const diffH = (ms - nowMs) / 3_600_000;
  if (diffH >= -1 && diffH < 24) {
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  }
  return `${d.getMonth() + 1} 月 ${d.getDate()} 日`;
}

export function formatShortResetText(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const d = new Date(ms);
  const diffH = (ms - nowMs) / 3_600_000;
  if (diffH >= -1 && diffH < 24) {
    return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")} 重置`;
  }
  return `${d.getMonth() + 1} 月 ${d.getDate()} 日重置`;
}

export function localTodayIso(nowMs = Date.now()): string {
  const d = new Date(nowMs);
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

export function formatUpdatedClock(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return null;
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

export function formatAmount(value: number, unit: string | null | undefined, currency: string | null | undefined): string {
  if (unit === "currency") {
    const fixed = value.toLocaleString("zh-CN", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    if (currency === "CNY") return "¥" + fixed;
    if (currency === "USD") return "$" + fixed;
    return fixed;
  }
  return Math.abs(value - Math.round(value)) < 0.005
    ? Math.round(value).toLocaleString("zh-CN")
    : value.toLocaleString("zh-CN", { maximumFractionDigits: 1 });
}

export function creditUnitSuffix(unit: string | null | undefined, currency: string | null | undefined): string {
  if (unit === "currency") {
    return currency && currency !== "USD" && currency !== "CNY" ? " " + currency : "";
  }
  return unit && UNIT_LABELS[unit] ? " " + UNIT_LABELS[unit] : "";
}

export function shiftIsoDate(iso: string, days: number): string {
  const [y, m, d] = iso.split("-").map(Number);
  const dt = new Date(Date.UTC(y || 2026, (m || 1) - 1, (d || 1) + days));
  return dt.toISOString().slice(0, 10);
}

const SHORT_PILL_NAMES: Record<string, string> = {
  deepseek: "DeepSeek",
  claude: "Claude",
  copilot: "Copilot",
  gemini: "Gemini",
  mimo: "MiMo",
  qwen: "Qwen",
  kilo: "Kilo",
};

export function agentDisplayName(id: string): string {
  return getGlobals().agentCatalog?.agents?.[id]?.name ?? id;
}

export function shortAgentPillName(id: string, fullName?: string): string {
  if (SHORT_PILL_NAMES[id]) return SHORT_PILL_NAMES[id];
  return fullName?.trim() || agentDisplayName(id);
}

export function formatMiniTokens(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "0";
  return compactTokens(value, { trimZeros: true });
}

export function formatMiniUsd(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "未计价";
  if (value >= 1000) {
    return "$" + Math.round(value).toLocaleString("en-US");
  }
  const usd = getGlobals().displayValues?.usd ?? ((v: number | null) => (v === null ? "未计价" : "$" + v.toFixed(2)));
  return formatUsdSummary(value, usd);
}

/** Picks primary + first non-redundant secondary percentage window for an account.
 *  Filters out stale duplicate rows carrying the same window label as primary without a distinct pool label. */
export function pickAccountPercentRows(rows: MiniQuotaRow[]): {
  primary: MiniQuotaRow | null;
  secondary: MiniQuotaRow | null;
  secondaryLabel: string;
} {
  const primary = rows[0] ?? null;
  if (!primary) return { primary: null, secondary: null, secondaryLabel: "" };
  const primaryWin = localizeWindowLabel(primary.window);
  for (let i = 1; i < rows.length; i += 1) {
    const row = rows[i];
    const win = localizeWindowLabel(row.window);
    const pool = row.poolLabel?.trim() || "";
    const distinctPool = pool && pool !== win && pool !== primaryWin ? pool : "";
    if (win === primaryWin && !distinctPool && !row.fresh) continue;
    return {
      primary,
      secondary: row,
      secondaryLabel: win === primaryWin && distinctPool ? distinctPool : win,
    };
  }
  return { primary, secondary: null, secondaryLabel: "" };
}
