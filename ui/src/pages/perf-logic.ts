import type { PerfView } from "../data/types";

export interface SpeedMetaView {
  label: string;
  tag: "生成" | "持续" | null;
  sub: string | null;
  decodeDetail: string | null;
  basis: string | null;
  tip: string;
}

/** Single canonical formatter for positive token/s rates (matches display-values.js). */
export function formatTps(rate: number | null | undefined): string | null {
  if (rate === null || rate === undefined || !Number.isFinite(rate) || rate <= 0) return null;
  if (rate >= 1) return "≈ " + Math.round(rate).toLocaleString("en-US") + " tok/s";
  if (rate >= 0.1) return "≈ " + rate.toFixed(1) + " tok/s";
  return "< 0.1 tok/s";
}

/**
 * Derive honest speed labels & tooltips from aggregated perf counters.
 * Uses 3-state TTFT coverage (`firstTokenRecords` vs `durationRecords`) so mixed-source
 * aggregates never falsely claim 100% TTFT coverage or contradict missing-TTFT sources.
 */
export function speedMeta(perf: PerfView): SpeedMetaView {
  const ftRecords = perf.firstTokenRecords ?? 0;
  const durRecords = perf.durationRecords ?? 0;
  const hasFirstToken = ftRecords > 0;
  const allHaveFirstToken = durRecords > 0 && ftRecords >= durRecords;
  const partialFirstToken = hasFirstToken && !allHaveFirstToken;

  if (perf.speedKind === "e2e") {
    const samples = perf.e2eRecords ? perf.e2eRecords.toLocaleString() + " 次请求" : null;
    if (allHaveFirstToken && perf.decodeSpeed) {
      const decodeDetail = "持续速度 " + perf.decodeSpeed;
      return {
        label: "生成速度",
        tag: "生成",
        sub: "持续 " + perf.decodeSpeed,
        decodeDetail,
        basis: "含首字等待与推理 Token",
        tip: ["按总耗时估算的生成速度（含首字等待与推理 Token）", decodeDetail, samples].filter(Boolean).join(" · "),
      };
    }
    if (allHaveFirstToken) {
      return {
        label: "生成速度",
        tag: "生成",
        sub: samples,
        decodeDetail: null,
        basis: "含首字等待与推理 Token · 持续输出过短",
        tip: ["按总耗时估算的生成速度（含首字等待与推理 Token；持续输出不足 1s，未计持续速度）", samples].filter(Boolean).join(" · "),
      };
    }
    if (partialFirstToken) {
      const coverage = durRecords > 0 ? `（${ftRecords.toLocaleString()}/${durRecords.toLocaleString()}）` : "";
      if (perf.decodeSpeed) {
        const decodeSamples = perf.decodeRecords ? `（${perf.decodeRecords.toLocaleString()} 次）` : "";
        const decodeDetail = "持续速度 " + perf.decodeSpeed + decodeSamples;
        return {
          label: "生成速度",
          tag: "生成",
          sub: "持续 " + perf.decodeSpeed,
          decodeDetail,
          basis: "含推理 Token · 部分含首字等待" + coverage,
          tip: [`按总耗时估算的生成速度（含推理 Token；部分含首字等待${coverage}）`, decodeDetail, samples].filter(Boolean).join(" · "),
        };
      }
      return {
        label: "生成速度",
        tag: "生成",
        sub: samples,
        decodeDetail: null,
        basis: "含推理 Token · 部分含首字等待" + coverage,
        tip: [`按总耗时估算的生成速度（含推理 Token；部分含首字等待${coverage}，其余未记录首字或持续输出过短）`, samples].filter(Boolean).join(" · "),
      };
    }
    return {
      label: "生成速度",
      tag: "生成",
      sub: samples,
      decodeDetail: null,
      basis: "含推理 Token · 未记录首字时间",
      tip: ["按总耗时估算的生成速度（含推理 Token；未记录首字时间）", samples].filter(Boolean).join(" · "),
    };
  }
  if (perf.speedKind === "decode") {
    const samples = perf.decodeRecords ? perf.decodeRecords.toLocaleString() + " 次请求" : null;
    return {
      label: "持续速度",
      tag: "持续",
      sub: samples,
      decodeDetail: null,
      basis: "除去首字等待 · 含推理 Token",
      tip: ["除去首字等待后的持续输出速度（含推理 Token）", samples].filter(Boolean).join(" · "),
    };
  }
  return { label: "速度", tag: null, sub: null, decodeDetail: null, basis: null, tip: "生成速度" };
}

export function speedTooltip(perf?: PerfView | null): string | undefined {
  return perf?.speed ? speedMeta(perf).tip : undefined;
}

export function requestSpeedTooltip(row: { firstTokenMs: number | null; decodeTps: number | null; e2eTps: number | null }): string | undefined {
  if (formatTps(row.e2eTps) === null) return undefined;
  const decodeText = formatTps(row.decodeTps);
  if (row.firstTokenMs !== null && decodeText !== null) {
    return `生成速度（含首字等待与推理 Token） · 持续速度 ${decodeText}`;
  }
  if (row.firstTokenMs !== null) {
    return "生成速度（含首字等待与推理 Token；持续输出不足 1s，未计持续速度）";
  }
  return "生成速度（含推理 Token；未记录首字时间）";
}

export function requestE2eTileTooltip(row: { firstTokenMs: number | null }): string {
  return row.firstTokenMs !== null
    ? "按总耗时估算（含首字等待与推理 Token）"
    : "按总耗时估算（含推理 Token；未记录首字时间）";
}

export function requestDecodeTileTooltip(row: { firstTokenMs: number | null; decodeTps: number | null }): string {
  if (row.firstTokenMs === null) {
    return "未记录首字时间，无法计算持续速度";
  }
  if (formatTps(row.decodeTps) !== null) {
    return "除去首字等待后的持续输出速度（含推理 Token）";
  }
  return "输出量较少或耗时过短，暂不计算持续速度";
}
