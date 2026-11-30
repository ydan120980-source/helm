import type { PerfView } from "../data/types";

export interface SpeedMetaView {
  label: string;
  tag: "E2E" | "Decode" | null;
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
    const samples = perf.e2eRecords ? "基于 " + perf.e2eRecords.toLocaleString() + " 条耗时 ≥ 1s 样本" : null;
    if (allHaveFirstToken && perf.decodeSpeed) {
      const decodeDetail = "流式（去首字） " + perf.decodeSpeed;
      return {
        label: "端到端速度",
        tag: "E2E",
        sub: "流式 " + perf.decodeSpeed,
        decodeDetail,
        basis: "含首字等待与推理 token",
        tip: ["端到端输出速度（含首字等待与推理 token）", decodeDetail, samples].filter(Boolean).join(" · "),
      };
    }
    if (allHaveFirstToken) {
      return {
        label: "端到端速度",
        tag: "E2E",
        sub: perf.e2eRecords ? perf.e2eRecords.toLocaleString() + " 条样本" : null,
        decodeDetail: null,
        basis: "含首字等待与推理 token · 流式段不足 1s",
        tip: ["端到端输出速度（含首字等待与推理 token；流式段不足 1s，未计流式速度）", samples].filter(Boolean).join(" · "),
      };
    }
    if (partialFirstToken) {
      const coverage = durRecords > 0 ? `（${ftRecords.toLocaleString()}/${durRecords.toLocaleString()}）` : "";
      if (perf.decodeSpeed) {
        const decodeSamples = perf.decodeRecords ? `（基于 ${perf.decodeRecords.toLocaleString()} 条）` : "";
        const decodeDetail = "流式（去首字） " + perf.decodeSpeed + decodeSamples;
        return {
          label: "端到端速度",
          tag: "E2E",
          sub: "流式 " + perf.decodeSpeed,
          decodeDetail,
          basis: "含推理 token · 部分记录含首字等待" + coverage,
          tip: [`端到端输出速度（含推理 token；部分记录含首字等待${coverage}）`, decodeDetail, samples].filter(Boolean).join(" · "),
        };
      }
      return {
        label: "端到端速度",
        tag: "E2E",
        sub: perf.e2eRecords ? perf.e2eRecords.toLocaleString() + " 条样本" : null,
        decodeDetail: null,
        basis: "含推理 token · 部分记录含首字等待" + coverage,
        tip: [`端到端输出速度（含推理 token；部分记录含首字等待${coverage}，其余未记首字或流式段不足 1s，未计流式速度）`, samples].filter(Boolean).join(" · "),
      };
    }
    return {
      label: "端到端速度",
      tag: "E2E",
      sub: perf.e2eRecords ? perf.e2eRecords.toLocaleString() + " 条样本" : null,
      decodeDetail: null,
      basis: "含推理 token · 该来源未记录首字时刻",
      tip: ["端到端输出速度（含推理 token；该来源未记录首字时刻）", samples].filter(Boolean).join(" · "),
    };
  }
  if (perf.speedKind === "decode") {
    const samples = perf.decodeRecords ? "基于 " + perf.decodeRecords.toLocaleString() + " 条含首字记录" : null;
    return {
      label: "流式速度",
      tag: "Decode",
      sub: perf.decodeRecords ? perf.decodeRecords.toLocaleString() + " 条样本" : null,
      decodeDetail: null,
      basis: "去首字等待 · 含推理 token",
      tip: ["流式输出速度（去首字等待，含推理 token）", samples].filter(Boolean).join(" · "),
    };
  }
  return { label: "速度", tag: null, sub: null, decodeDetail: null, basis: null, tip: "输出速度" };
}

export function speedTooltip(perf?: PerfView | null): string | undefined {
  return perf?.speed ? speedMeta(perf).tip : undefined;
}

export function requestSpeedTooltip(row: { firstTokenMs: number | null; decodeTps: number | null; e2eTps: number | null }): string | undefined {
  if (formatTps(row.e2eTps) === null) return undefined;
  const decodeText = formatTps(row.decodeTps);
  if (row.firstTokenMs !== null && decodeText !== null) {
    return `端到端速度（含首字等待与推理 token） · 流式（去首字） ${decodeText}`;
  }
  if (row.firstTokenMs !== null) {
    return "端到端速度（含首字等待与推理 token；流式段不足 1s，未计流式速度）";
  }
  return "端到端速度（含推理 token；该来源未记录首字时刻）";
}

export function requestE2eTileTooltip(row: { firstTokenMs: number | null }): string {
  return row.firstTokenMs !== null
    ? "含首字等待与推理 token（耗时 ≥ 1s 且输出 ≥ 100 token）"
    : "含推理 token；该来源未记录首字时刻（耗时 ≥ 1s 且输出 ≥ 100 token）";
}

export function requestDecodeTileTooltip(row: { firstTokenMs: number | null; decodeTps: number | null }): string {
  if (row.firstTokenMs === null) {
    return "该来源未记录首字时刻，无法计算去首字流式速度";
  }
  if (formatTps(row.decodeTps) !== null) {
    return "扣除首字等待后的流式生成速度，含推理 token（流式 ≥ 1s 且输出 ≥ 100 token）";
  }
  return "本次请求输出不足 100 token 或流式段不足 1s，未计流式速度";
}
