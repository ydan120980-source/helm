import { useEffect, useState, type ReactNode } from "react";
import { AgentMark, Badge, Breakdown, Button, LabelRow, LineChart, Sheet, Value, type BreakdownPart, type ChartTone, Segmented } from "@ui/kit";
import type { CostDetail, CostHost } from "@ui/data/cost-host";
import type { Rates } from "@ui/data";
import { PerformanceCard, speedMeta, speedTooltip } from "../perf-card";
import { CostAmount } from "./amount";
import { ensurePricing, usePricing } from "../settings/pricing/store";

// The detail is a floating card (owner 2026-10-28): figures in tiles, the usage composition as a
// breakdown whose parts open a detail card beside the sheet, then the daily line, the users and pricing.

/** One part of the detail card: its title (and an optional aside), then its content. */
export function Part({ title, aside, children, trend, pricing, compact = false }: { title: ReactNode; aside?: ReactNode; children: ReactNode; trend?: boolean; pricing?: boolean; compact?: boolean }) {
  return <section className={"flex flex-col " + (compact ? "gap-2" : "gap-2.5")} data-cost-detail-trend={trend ? "" : undefined} data-cost-detail-pricing={pricing ? "" : undefined}>
    <div className="flex items-baseline justify-between gap-3">
      <h3 className={(compact ? "text-caption" : "text-body") + " font-semibold text-foreground"}>{title}</h3>
      {aside ? <span className="text-caption text-muted-foreground tabular-nums">{aside}</span> : null}
    </div>
    {children}
  </section>;
}
function DetailTrend({ detail }: { detail: CostDetail }) {
  const [active, setActive] = useState<number | null>(null), series = detail.series, priced = series.some(point => point.cost !== null);
  const [wanted, setWanted] = useState<"cost" | "tokens">("cost"), metric = priced ? wanted : "tokens", cost = metric === "cost";
  const hourly = Boolean(detail.hourly);
  const heading = hourly ? (cost ? "当日小时费用" : "当日小时 Token") : (cost ? "每日费用" : "每日 Token");
  return <Part title={<span className="flex items-center gap-3">{heading}<span data-cost-detail-metric><Segmented value={metric} onChange={setWanted} size="compact" aria-label="走势看什么"
    items={[{ value: "cost" as const, label: "费用", disabled: !priced }, { value: "tokens" as const, label: "Token" }]} /></span></span>}
    aside={active === null ? (cost ? detail.costEndLabel : detail.endLabel) && (hourly ? "最近活跃 " : "最近 ") + (cost ? detail.costEndLabel : detail.endLabel) : undefined} trend>
    <LineChart
      palette="cost"
      variant="detail"
      x={series.map(point => ({ key: point.key, label: hourly ? point.label : point.key.slice(5).replace("-", "/") }))}
      series={[{ key: metric, label: heading, tone: "cost:line", style: "area", values: series.map(point => cost ? point.cost : point.value) }]}
      ticks={{ left: cost ? detail.costTicks : detail.ticks }}
      active={active}
      onActiveChange={setActive}
      endLabel={(cost ? detail.costEndLabel : detail.endLabel) ?? undefined}
      tooltip={index => series[index]?.costReadout}
      dataKey={detail.key + (hourly ? ":hour:" : ":day:") + metric}
      aria-label={detail.name + " " + heading} />
  </Part>;
}
function Pricing({ detail, host }: { detail: CostDetail; host: CostHost }) {
  const { available, data, result } = usePricing();
  const priced = window.uiPricingEditor?.model(detail.key), rates = priced?.rates as Partial<Rates> | null;
  const fixable = detail.item.gaps.some(gap => gap.fixable), incomplete = detail.item.gaps.some(gap => !gap.fixable);
  const byModel = host.state().by === "model";
  useEffect(() => { if (byModel) void ensurePricing(); }, [byModel]);
  return <Part title={byModel ? "计价" : "计价覆盖"} aside={byModel && priced?.priced ? priced.basis : undefined} pricing>
    {!byModel ?
      <p className="text-caption text-muted-foreground">{"已计入 "}
        <b className="font-semibold text-foreground tabular-nums">{host.model.pct(detail.item.coverage)}</b>{" 的 Token"}
      </p> :
      priced?.priced && rates ? <>
        {priced.mapped && priced.target ? <p className="text-caption text-muted-foreground">{"按 " + priced.target + " 计费 · 每百万 Token"}</p> : null}
        <dl className="grid grid-cols-4 gap-2">
          {(["inputUncached", "output", "cacheRead", "cacheWrite"] as const).map((key, index) => <div key={key} className="flex flex-col gap-1 rounded-xl bg-hover px-3 py-2">
            <dt className="text-caption text-foreground">{["输入", "输出", "缓存读取", "缓存写入"][index]}</dt>
            <dd className="text-body font-semibold text-foreground tabular-nums">
              <Value value={rates[key] == null ? null : host.model.rate(rates[key]!)} />
            </dd>
          </div>)}
        </dl>
      </> : available && !data ?
        <p className="text-caption text-muted-foreground">{result || "正在读取计价信息…"}</p> :
        !priced && !detail.unknown ?
          <p className="text-caption text-muted-foreground">{"计价信息在桌面应用中显示。"}</p> : null}
    {detail.item.gaps.length ?
      <ul className="flex flex-col gap-1" data-cost-detail-gaps>
        {detail.item.gaps.map(gap => <li key={gap.code} className="flex justify-between gap-3 text-caption">
          <span className="text-foreground">{gap.text}</span>
          <em className="not-italic text-muted-foreground tabular-nums">{host.short(gap.tokens)}</em>
        </li>)}
      </ul> : null}
    {byModel && priced || incomplete ?
      <div className="flex gap-2">
        {byModel && priced ?
          <Button variant="secondary" size="compact" onClick={() => host.price(detail.key)}>
            {fixable || detail.unknown && !incomplete ? "设置计费" : "调整计费"}
          </Button> : null}
        {incomplete ? <Button variant="secondary" size="compact" onClick={host.sources}>{"查看来源"}</Button> : null}
      </div> : null}
  </Part>;
}
/** Usage composition parts: cost share as the segments, inline Token count, cost, and rich hover insights. */
const vivid: Record<string, ChartTone> = { "cost:input": "vivid:input", "cost:output": "vivid:output", "cost:read": "vivid:read", "cost:write": "vivid:write" };
const fieldExplain: Record<string, string> = {
  input: "未被提示词缓存命中的常规输入 Token，按标准输入单价计费。",
  output: "模型生成的文本与推理 Token，通常是单价最高的部分。",
  read: "命中上下文缓存的输入 Token，单价远低于常规输入，是主要省费来源。",
  write: "首次写入上下文缓存的 Token，后续轮次复用时可转为缓存读取。",
};
function compositionParts(detail: CostDetail, host: CostHost): BreakdownPart[] {
  const share = (key: string) => detail.mix.find(part => part.key === key)?.value ?? null;
  const parseNum = (text: string | null) => {
    if (!text) return null;
    const n = Number(String(text).replace(/[^0-9.]/g, ""));
    return Number.isFinite(n) && n > 0 ? n : null;
  };
  const totalTokensNum = detail.item.tokens > 0 ? detail.item.tokens : null;
  const parts: BreakdownPart[] = detail.fields.map(field => {
    const costShare = detail.unknown ? null : share(field.key);
    const tokCount = parseNum(field.tokens);
    const costNum = parseNum(field.cost);
    const effRate = tokCount && costNum ? "$" + ((costNum / tokCount) * 1e6).toFixed(3) + "/M" : null;
    const tokShare = tokCount && totalTokensNum ? ((tokCount / totalTokensNum) * 100).toFixed(1) + "%" : null;
    const insights: { label: string; value: ReactNode }[] = [];
    if (field.tokens !== null) insights.push({ label: "精确 Token", value: field.tokens });
    if (tokShare) insights.push({ label: "Token 占比", value: tokShare });
    if (field.cost !== null) insights.push({ label: "分项费用", value: field.cost });
    if (effRate) insights.push({ label: "折合单价", value: effRate });
    return {
      key: field.key, label: field.label, note: field.note || undefined, tone: vivid[field.tone] ?? field.tone, share: costShare,
      value: <Value value={field.cost} unknown="未计入" />,
      sub: field.tokens !== null ? <>{field.tokens}{" Token"}</> : <Value value={null} unknown="未报告" />,
      detail: insights,
      summary: field.tokens === null ? "当前来源日志未记录该分项字段，不按 0 估算。" : fieldExplain[field.key],
    };
  });
  if ((detail.item.spread ?? 0) > 0) parts.push({
    key: "range", label: "估算区间", note: detail.rangeReason, tone: "muted", hatched: true, share: share("range"),
    value: "至多 +" + host.model.money(detail.item.spread),
    summary: "存在部分记录未拆分缓存或推理明细，该区间表示理论上限浮动。",
  });
  return parts;
}
export function DetailSheet({ detail, host }: { detail: CostDetail | null; host: CostHost }) {
  const by = host.state().by;
  return <Sheet
    open={Boolean(detail)}
    onOpenChange={open => { if (!open) host.closeDetail(); }}
    title={detail?.name ?? "费用详情"}
    icon={detail?.agent ? <AgentMark agent={detail.agent} variant="icon" size={24} /> : undefined}
    subtitle={detail ? detail.sub + " · " + detail.range : undefined}
    size="lg"
    placement="left"
    floating
    dismissDrag
    scrollable
    footer={detail ? <div className="flex gap-2" data-cost-detail-foot>
      <Button variant="secondary" size="compact"
        onClick={() => by === "agent" ? host.showAgent(detail.item.agent!) : host.showModel(detail.item.model!)}>{"在用量页查看"}</Button>
      {by === "model" ?
        <Button variant="secondary" size="compact" onClick={() => void host.copy(detail.item.model!)}>{"复制模型标识"}</Button> : null}
    </div> : undefined}>
    {detail ?
      <div data-cost-detail={detail.key} data-cost-detail-mode={by} className="flex flex-col gap-5">
        <div className="flex flex-col gap-2">
          <div className="text-figure-lg font-semibold text-foreground tabular-nums" data-cost-detail-amount
            data-value={detail.unknown ? "unknown" : undefined}>
            <CostAmount text={detail.amount} />
          </div>
          <div className="flex flex-wrap gap-2">
            <Badge tone="neutral">{"已计入 "}{detail.coverage}{" Token"}</Badge>
            {detail.change ? <Badge tone="neutral">{host.get().view.span.compare ?? "较前期"}{" "}{detail.change}</Badge> : null}
          </div>
        </div>
        <dl data-cost-detail-metrics className="grid grid-cols-3 gap-2">
          {detail.metrics.map(metric => <div key={metric.label} className="flex flex-col gap-0.5 rounded-xl bg-hover px-3 py-2">
            <dt className="text-caption text-muted-foreground">{metric.label}</dt>
            <dd className="text-body font-semibold text-foreground tabular-nums">
              <Value
                value={metric.value}
                unknown={metric.label === "日均" ? "未计入" : metric.label === "缓存命中" ? "未报告" : metric.label === "缓存约省下" ? "无法估算" : "—"} />
            </dd>
          </div>)}
        </dl>
        <PerformanceCard perf={detail.perf} />
        <Part title="用量构成" aside={detail.tokens + " Token"}>
          <div data-cost-detail-fields>
            <Breakdown parts={compositionParts(detail, host)} columns={1} aria-label={detail.name + " 的费用构成"} />
          </div>
        </Part>
        {detail.series.length ? <DetailTrend detail={detail} /> : null}
        <Part title={by === "agent" ? "模型" : "使用方"} aside={String(detail.item.users.length)}>
          <div data-cost-detail-users className="ff-scrollbar-hidden -mx-2 flex max-h-64 flex-col overflow-y-auto overflow-x-hidden px-2" tabIndex={0}
            aria-label={by === "agent" ? "Agent 的全部模型费用" : "模型的全部使用方用量"}>
            {detail.item.users.map(user => {
              const userPerf = host.model.formatPerf?.(user.perf) ?? null;
              const userTag = userPerf ? speedMeta(userPerf).tag : null;
              return <LabelRow
                key={user.key}
                leading={by === "model" && user.agent ? <AgentMark agent={user.agent} variant="icon" size={20} /> : undefined}
                title={by === "agent" ? host.displayModel(user.model!) : host.model.agentName(user.agent!)}
                tag={host.model.pct(user.share)}
                share={user.share}
                aside={
                  userPerf?.speed ? (
                    <>
                      {host.short(user.tokens) + " Token · "}
                      <span title={speedTooltip(userPerf)}>
                        {userPerf.speed + (userTag ? " " + userTag : "")}
                      </span>
                    </>
                  ) : (
                    host.short(user.tokens) + " Token"
                  )
                }
                value={by === "agent" ? <CostAmount text={host.model.amount(user.lower, user.upper)} /> : undefined} />;
            })}
          </div>
        </Part>
        <Pricing detail={detail} host={host} />
      </div> : null}
  </Sheet>;
}
