import { Value } from "@ui/kit";
import type { PerfView } from "@ui/data/types";
import { speedMeta } from "./perf-logic";

export {
  formatTps,
  requestDecodeTileTooltip,
  requestE2eTileTooltip,
  requestSpeedTooltip,
  speedMeta,
  speedTooltip,
} from "./perf-logic";

export function PerformanceCard({ perf, compact = false, title = "性能" }: {
  perf?: PerfView | null; compact?: boolean; title?: string;
}) {
  if (!perf) return null;
  const speed = speedMeta(perf);
  const ttftSub = perf.firstTokenRecords ? perf.firstTokenRecords.toLocaleString() + " 条样本" : null;
  const durationSub = perf.durationRecords ? perf.durationRecords.toLocaleString() + " 条样本" : null;
  const rows: { key: "speed" | "ttft" | "duration"; label: string; tip: string; val: string | null; sub: string | null }[] = [
    { key: "speed", label: speed.label, tip: speed.tip, val: perf.speed, sub: speed.sub },
    { key: "ttft", label: "首字估算", tip: ["首字（估算）", ttftSub].filter(Boolean).join(" · "), val: perf.ttft, sub: ttftSub },
    { key: "duration", label: "耗时估算", tip: ["耗时（估算）", durationSub].filter(Boolean).join(" · "), val: perf.duration, sub: durationSub },
  ];
  const compactSpeedLabel = perf.speedKind === "e2e" ? "端到端" : perf.speedKind === "decode" ? "流式" : "速度";
  if (compact) {
    return <section data-perf-card data-speed-kind={perf.speedKind ?? undefined} className="flex min-w-0 flex-col gap-2">
      <div className="flex items-baseline justify-between gap-2">
        <h3 className="text-caption font-semibold text-foreground">{title}</h3>
        {speed.sub ? <span className="truncate text-micro text-muted-foreground tabular-nums" title={speed.tip}>{speed.sub}</span> : null}
      </div>
      <dl className="grid grid-cols-3 gap-2 rounded-xl bg-hover px-2.5 py-2">
        {rows.map(item => <div key={item.key} className="flex min-w-0 flex-col gap-0.5" title={item.tip}>
          <dt className="truncate text-micro text-muted-foreground">{item.key === "speed" ? compactSpeedLabel : item.key === "ttft" ? "首字" : "耗时"}</dt>
          <dd className="truncate text-caption font-semibold text-foreground tabular-nums">
            <Value value={item.val} unknown="—" />
          </dd>
        </div>)}
      </dl>
    </section>;
  }
  return <section data-perf-card data-speed-kind={perf.speedKind ?? undefined} className="flex min-w-0 flex-col gap-2.5">
    <h3 className="text-body font-semibold text-foreground">{title}</h3>
    <dl className="grid grid-cols-3 gap-2">
      {rows.map(item =>
        <div key={item.key} className="flex min-w-0 flex-col gap-0.5 rounded-xl bg-hover px-3 py-2" title={item.tip}>
          <dt className="text-caption text-muted-foreground">{item.label}</dt>
          <dd className="whitespace-nowrap text-body font-semibold text-foreground tabular-nums">
            <Value value={item.val} unknown="—" />
          </dd>
          {item.sub ? <span className="truncate text-micro text-muted-foreground tabular-nums">{item.sub}</span> : null}
        </div>)}
    </dl>
  </section>;
}

export function SpeedCell({ perf, align = "right" }: { perf?: PerfView | null; align?: "left" | "right" }) {
  const speed = perf ? speedMeta(perf) : null;
  const tipParts = perf && speed ? [
    perf.speed ? speed.label + " " + perf.speed : null,
    speed.decodeDetail,
    perf.ttft ? "首字（估算） " + perf.ttft : null,
    perf.duration ? "耗时（估算） " + perf.duration : null,
    perf.speed ? speed.basis : null,
  ].filter(Boolean) : [];
  return <span
    data-speed-kind={perf?.speedKind ?? undefined}
    className={"flex items-baseline gap-1 whitespace-nowrap text-caption tabular-nums " + (align === "right" ? "justify-end text-right" : "justify-start text-left")}
    title={tipParts.length ? tipParts.join(" · ") : undefined}>
    <Value value={perf?.speed ?? null} unknown="—" />
    {perf?.speed && speed?.tag ? <span className="text-micro text-muted-foreground">{speed.tag}</span> : null}
  </span>;
}
