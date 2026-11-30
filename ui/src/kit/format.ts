/** Canonical compact numeric and USD display formatters for React surfaces. */
export function compactTokens(value: number | null | undefined, { trimZeros = false, unknown = "未知" }: { trimZeros?: boolean; unknown?: string } = {}): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return unknown;
  if (value >= 1e9) return (value / 1e9).toFixed(1) + "B";
  if (value >= 1e6) {
    return trimZeros ? (value / 1e6).toFixed(2).replace(/\.?0+$/, "") + "M" : (value / 1e6).toFixed(1) + "M";
  }
  if (value >= 1e3) {
    return trimZeros ? (value / 1e3).toFixed(1).replace(/\.0$/, "") + "K" : (value / 1e3).toFixed(1) + "K";
  }
  return String(trimZeros ? Math.round(value) : value);
}

export function formatUsdSummary(
  value: number | null | undefined,
  usd: (n: number) => string,
  unknown = "未计价",
): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return unknown;
  return value > 0 && value < 0.005 ? "<$0.01" : usd(value);
}

export function splitBytes(value: number | null | undefined, unknown = "未知"): { num: string; unit: string } {
  if (value === null || value === undefined || !Number.isFinite(value) || value < 0) {
    return { num: unknown, unit: "" };
  }
  if (value === 0) return { num: "0", unit: "B" };
  const units = ["B", "KB", "MB", "GB", "TB"];
  let n = value;
  let idx = 0;
  while (n >= 1024 && idx < units.length - 1) {
    n /= 1024;
    idx += 1;
  }
  const decimals = idx === 0 ? 0 : n >= 100 ? 0 : n >= 10 ? 1 : 2;
  return { num: n.toFixed(decimals), unit: units[idx] };
}

export function formatBytes(value: number | null | undefined, unknown = "未知"): string {
  const { num, unit } = splitBytes(value, unknown);
  return unit ? `${num} ${unit}` : num;
}
