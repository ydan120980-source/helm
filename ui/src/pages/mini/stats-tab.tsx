import { useMemo, useState } from "react";
import { IconChevronRight } from "@tabler/icons-react";
import { AgentMark } from "@ui/kit/agent-mark";
import { Segmented } from "@ui/kit/core-controls";
import { EmptyState } from "@ui/kit/core-surfaces";
import {
  MiniAgentDot,
  MiniCompositionBar,
  MiniFigure,
  MiniInteractiveRow,
  MiniStackedBars,
  type MiniCompositionSegment,
  type MiniStackedColumn,
} from "@ui/kit/mini-shell";
import type { MiniUsageSummary } from "@ui/data/mini-host";
import {
  agentDisplayName,
  formatMiniTokens,
  formatMiniUsd,
  localTodayIso,
  shiftIsoDate,
} from "./format";

type StatsRange = "today" | "7d" | "30d" | "all";
type StatsMetric = "tokens" | "cost";

const RANGE_ITEMS: { value: StatsRange; label: string }[] = [
  { value: "today", label: "今天" },
  { value: "7d", label: "近 7 天" },
  { value: "30d", label: "近 30 天" },
  { value: "all", label: "全部" },
];

const METRIC_ITEMS: { value: StatsMetric; label: string }[] = [
  { value: "tokens", label: "Token" },
  { value: "cost", label: "费用" },
];

const RANGE_LABELS: Record<StatsRange, string> = {
  today: "今天",
  "7d": "近 7 天",
  "30d": "近 30 天",
  all: "全部",
};

function shortMd(iso: string): string {
  const m = Number(iso.slice(5, 7));
  const d = Number(iso.slice(8, 10));
  return `${m}/${d}`;
}

function formatSharePct(ratio: number): string {
  if (!Number.isFinite(ratio) || ratio <= 0) return "0%";
  const pct = ratio * 100;
  if (pct < 1) return "<1%";
  return `${Math.round(pct)}%`;
}

function formatHitPct(ratio: number | null): string {
  if (ratio === null || !Number.isFinite(ratio)) return "—";
  const pct = ratio * 100;
  if (pct >= 99.5 && pct < 100) return `${(Math.floor(pct * 10) / 10).toFixed(1)}%`;
  return `${pct.toFixed(1)}%`;
}

export function MiniStatsTab({
  usage,
  nowMs,
  onSelectAgent,
}: {
  usage: MiniUsageSummary | null;
  nowMs: number;
  onSelectAgent: (agentId: string) => void;
}) {
  const [range, setRange] = useState<StatsRange>("all");
  const [metric, setMetric] = useState<StatsMetric>("cost");
  const [hoveredBar, setHoveredBar] = useState<string | null>(null);

  const today = usage?.today || localTodayIso(nowMs);

  const model = useMemo(() => {
    const daily = usage?.daily ?? [];
    const hourly = usage?.hourly ?? [];
    const allTime = usage?.allTime ?? null;

    const startDate =
      range === "today"
        ? today
        : range === "7d"
          ? shiftIsoDate(today, -6)
          : range === "30d"
            ? shiftIsoDate(today, -29)
            : null;

    const scopedDaily = startDate
      ? daily.filter(r => r.date >= startDate && r.date <= today)
      : daily;

    let totalTokens = 0;
    let costUsd: number | null = null;
    let input: number | null = null;
    let output: number | null = null;
    let cacheRead: number | null = null;
    let cacheWrite: number | null = null;
    let records = 0;
    const activeAgentSet = new Set<string>();

    const addNullable = (cur: number | null, incoming: number | null | undefined): number | null =>
      incoming !== null && incoming !== undefined && Number.isFinite(incoming)
        ? (cur ?? 0) + incoming
        : cur;

    if (range === "all" && allTime) {
      totalTokens = allTime.totalTokens;
      costUsd = allTime.estimatedCostUsd;
      input = allTime.inputUncached;
      output = allTime.output;
      cacheRead = allTime.cacheRead;
      cacheWrite = allTime.cacheWrite;
    } else {
      for (const r of scopedDaily) {
        totalTokens += r.totalTokens;
        records += r.records ?? 0;
        if (r.agent && r.totalTokens > 0) activeAgentSet.add(r.agent);
        costUsd = addNullable(costUsd, r.estimatedCostUsd);
        input = addNullable(input, r.inputUncached);
        output = addNullable(output, r.output);
        cacheRead = addNullable(cacheRead, r.cacheRead);
        cacheWrite = addNullable(cacheWrite, r.cacheWrite);
      }
    }

    const hasBreakdown = input !== null || output !== null || cacheRead !== null || cacheWrite !== null;
    // Never fabricate 100% cache hit when inputUncached is unreported (null).
    const hitDenom = input !== null && cacheRead !== null ? input + cacheRead + (cacheWrite ?? 0) : 0;
    const cacheHitRatio = input !== null && cacheRead !== null && hitDenom > 0 ? cacheRead / hitDenom : null;

    const compTotal = (input ?? 0) + (output ?? 0) + (cacheRead ?? 0) + (cacheWrite ?? 0);
    const makeCompSeg = (
      key: MiniCompositionSegment["key"],
      label: string,
      val: number | null,
    ): MiniCompositionSegment => ({
      key,
      label,
      share: val !== null && compTotal > 0 ? val / compTotal : 0,
      percentText: val === null ? "未报告" : formatSharePct(compTotal > 0 ? val / compTotal : 0),
      title: val === null ? `${label}未报告` : `${label} ${formatMiniTokens(val)} Token`,
    });
    const composition: MiniCompositionSegment[] =
      hasBreakdown && compTotal > 0
        ? [
            makeCompSeg("input", "输入", input),
            makeCompSeg("output", "输出", output),
            makeCompSeg("cacheRead", "缓存读取", cacheRead),
            makeCompSeg("cacheWrite", "缓存写入", cacheWrite),
          ]
        : [];

    // Aggregate per-Agent ranking (use allTimeByAgent for "all" so >260d history stays exact)
    const agentAgg = new Map<string, { tokens: number; cost: number | null }>();
    if (range === "all" && usage?.allTimeByAgent && Object.keys(usage.allTimeByAgent).length > 0) {
      for (const [agent, stat] of Object.entries(usage.allTimeByAgent)) {
        if (!agent || stat.totalTokens <= 0) continue;
        agentAgg.set(agent, {
          tokens: stat.totalTokens,
          cost: stat.estimatedCostUsd,
        });
      }
    } else {
      for (const r of scopedDaily) {
        if (!r.agent || r.totalTokens <= 0) continue;
        const cur = agentAgg.get(r.agent) ?? { tokens: 0, cost: null };
        cur.tokens += r.totalTokens;
        if (r.estimatedCostUsd !== null && r.estimatedCostUsd !== undefined && Number.isFinite(r.estimatedCostUsd)) {
          cur.cost = (cur.cost ?? 0) + r.estimatedCostUsd;
        }
        agentAgg.set(r.agent, cur);
      }
    }

    const totalMetricSum = [...agentAgg.values()].reduce(
      (sum, item) => sum + (metric === "cost" ? (item.cost ?? 0) : item.tokens),
      0,
    );

    const agentRows = [...agentAgg.entries()]
      .map(([agent, stat]) => {
        const unpricedInCost = metric === "cost" && stat.cost === null;
        const value = metric === "cost" ? (stat.cost ?? 0) : stat.tokens;
        const share = unpricedInCost ? null : totalMetricSum > 0 ? value / totalMetricSum : 0;
        return {
          agent,
          name: agentDisplayName(agent),
          tokens: stat.tokens,
          cost: stat.cost,
          share,
        };
      })
      .sort((a, b) =>
        metric === "cost"
          ? (b.cost ?? -1) - (a.cost ?? -1) || b.tokens - a.tokens
          : b.tokens - a.tokens || (b.cost ?? -1) - (a.cost ?? -1),
      );

    // Canonical stack order (bottom = largest Agent, top = smaller Agents)
    const agentOrder = agentRows.map(r => r.agent);

    // Build stacked trend columns
    const columns: MiniStackedColumn[] = [];
    let axisLabels: [string, string, string] = ["", "", ""];

    const rowMetric = (r: { totalTokens: number; estimatedCostUsd?: number | null }) =>
      metric === "cost"
        ? r.estimatedCostUsd !== null && r.estimatedCostUsd !== undefined && Number.isFinite(r.estimatedCostUsd)
          ? r.estimatedCostUsd
          : 0
        : r.totalTokens;

    const formatColumnTotal = (val: number) =>
      metric === "cost" ? (val > 0 ? formatMiniUsd(val) : "$0") : `${formatMiniTokens(val)} Token`;

    if (range === "today") {
      const byHour = new Map<number, Map<string, number>>();
      for (const r of hourly) {
        if (r.date && r.date !== today) continue;
        const hour = typeof r.hour === "number" ? r.hour : null;
        if (hour === null || hour < 0 || hour > 23) continue;
        const val = rowMetric(r);
        if (val <= 0) continue;
        let map = byHour.get(hour);
        if (!map) {
          map = new Map();
          byHour.set(hour, map);
        }
        map.set(r.agent, (map.get(r.agent) ?? 0) + val);
      }
      for (let h = 0; h < 24; h += 1) {
        const map = byHour.get(h);
        const segs: { agent: string; value: number }[] = [];
        let total = 0;
        if (map) {
          for (const agent of agentOrder) {
            const v = map.get(agent) ?? 0;
            if (v > 0) {
              segs.push({ agent, value: v });
              total += v;
            }
          }
          for (const [agent, v] of map.entries()) {
            if (v > 0 && !agentOrder.includes(agent)) {
              segs.push({ agent, value: v });
              total += v;
            }
          }
        }
        const hh = `${String(h).padStart(2, "0")}:00`;
        columns.push({
          key: `h-${h}`,
          label: hh,
          total,
          detail: total > 0 ? `${hh} · ${formatColumnTotal(total)}` : `${hh} · 无记录`,
          segments: segs,
        });
      }
      axisLabels = ["00:00", "12:00", "23:00"];
    } else {
      const numDays = range === "7d" ? 7 : 30;
      const trendStart = shiftIsoDate(today, -(numDays - 1));
      const byDate = new Map<string, Map<string, number>>();
      for (const r of daily) {
        if (!r.date || r.date < trendStart || r.date > today) continue;
        const val = rowMetric(r);
        if (val <= 0) continue;
        let map = byDate.get(r.date);
        if (!map) {
          map = new Map();
          byDate.set(r.date, map);
        }
        map.set(r.agent, (map.get(r.agent) ?? 0) + val);
      }
      for (let i = 0; i < numDays; i += 1) {
        const iso = shiftIsoDate(trendStart, i);
        const map = byDate.get(iso);
        const segs: { agent: string; value: number }[] = [];
        let total = 0;
        if (map) {
          for (const agent of agentOrder) {
            const v = map.get(agent) ?? 0;
            if (v > 0) {
              segs.push({ agent, value: v });
              total += v;
            }
          }
          for (const [agent, v] of map.entries()) {
            if (v > 0 && !agentOrder.includes(agent)) {
              segs.push({ agent, value: v });
              total += v;
            }
          }
        }
        const label = shortMd(iso);
        columns.push({
          key: iso,
          label,
          total,
          detail: total > 0 ? `${label} · ${formatColumnTotal(total)}` : `${label} · 无记录`,
          segments: segs,
        });
      }
      const midIso = shiftIsoDate(trendStart, Math.floor((numDays - 1) / 2));
      axisLabels = [shortMd(trendStart), shortMd(midIso), shortMd(today)];
    }

    const fourthLabel = range === "all" ? "累计会话" : range === "today" ? "今日会话" : "用量记录";
    const fourthValue =
      range === "all"
        ? String(allTime?.sessions ?? 0)
        : range === "today"
          ? String(usage?.todaySessions ?? 0)
          : records >= 10_000
            ? formatMiniTokens(records)
            : records.toLocaleString("zh-CN");
    const activeAgentsCount =
      range === "all"
        ? allTime?.activeAgents ?? agentRows.length
        : range === "today"
          ? usage?.todayActiveAgents ?? activeAgentSet.size
          : activeAgentSet.size;

    const costSub =
      range === "all"
        ? "全周期累计"
        : range === "today"
          ? "今日估算"
          : range === "7d"
            ? "近 7 天估算"
            : "近 30 天估算";

    return {
      totalTokens,
      costUsd,
      costSub,
      input,
      output,
      cacheRead,
      cacheWrite,
      hasBreakdown,
      cacheHitRatio,
      composition,
      fourthLabel,
      fourthValue,
      activeAgentsCount,
      columns,
      axisLabels,
      agentRows,
    };
  }, [usage, range, metric, today]);

  if (!usage || (model.totalTokens === 0 && !(usage.allTime?.totalTokens ?? 0))) {
    return (
      <div className="mini-a1-empty" data-mini-stats-empty="">
        <EmptyState message="还没有本地用量统计记录" />
      </div>
    );
  }

  return (
    <div className="mini-st" data-mini-stats="" data-range={range} data-metric={metric}>
      {/* Top Range Switcher + Metric Toggle */}
      <div className="mini-st-controls">
        <div className="mini-seg-pill mini-st-range">
          <Segmented
            size="compact"
            value={range}
            onChange={setRange}
            aria-label="统计周期"
            items={RANGE_ITEMS}
          />
        </div>
        <div className="mini-seg-pill">
          <Segmented
            size="compact"
            value={metric}
            onChange={setMetric}
            aria-label="趋势指标"
            items={METRIC_ITEMS}
          />
        </div>
      </div>

      {/* 4 Borderless Obsidian KPIs (Zero nested cards, crisp tabular typography) */}
      <section className="mini-st-kpis" aria-label="核心统计指标">
        <div className="mini-st-kpi" data-mini-stat-kpi="cost">
          <span className="mini-a1-section-label">估算费用</span>
          <span className="mini-st-kpi-val">
            <MiniFigure text={model.totalTokens === 0 ? "—" : formatMiniUsd(model.costUsd)} />
          </span>
          <span className="mini-st-kpi-sub">{model.costSub}</span>
        </div>

        <div className="mini-st-kpi" data-mini-stat-kpi="tokens">
          <span className="mini-a1-section-label">总 Token</span>
          <span className="mini-st-kpi-val">
            <MiniFigure text={formatMiniTokens(model.totalTokens)} />
          </span>
          <span className="mini-st-kpi-sub">
            {model.input !== null || model.output !== null
              ? [
                  model.input !== null ? `入 ${formatMiniTokens(model.input)}` : "入 未报告",
                  model.output !== null ? `出 ${formatMiniTokens(model.output)}` : "出 未报告",
                ].join(" · ")
              : "已观测总量"}
          </span>
        </div>

        <div className="mini-st-kpi" data-mini-stat-kpi="cache">
          <span className="mini-a1-section-label">缓存命中</span>
          <span className="mini-st-kpi-val">
            <MiniFigure text={formatHitPct(model.cacheHitRatio)} />
          </span>
          <span className="mini-st-kpi-sub">
            {model.cacheRead !== null || model.cacheWrite !== null
              ? [
                  model.cacheWrite !== null ? `写 ${formatMiniTokens(model.cacheWrite)}` : "写 未报告",
                  model.cacheRead !== null ? `读 ${formatMiniTokens(model.cacheRead)}` : "读 未报告",
                ].join(" · ")
              : "来源未报告缓存"}
          </span>
        </div>

        <div className="mini-st-kpi" data-mini-stat-kpi="sessions">
          <span className="mini-a1-section-label">{model.fourthLabel}</span>
          <span className="mini-st-kpi-val">
            <MiniFigure text={model.fourthValue} />
          </span>
          <span className="mini-st-kpi-sub">{model.activeAgentsCount} 个 Agent</span>
        </div>
      </section>

      {/* Token Composition Bar + 4-Item Legend */}
      {model.composition.length > 0 ? (
        <section className="mini-st-comp-band" aria-label="Token 构成比例">
          <MiniCompositionBar segments={model.composition} ariaLabel="Token 构成比例" />
        </section>
      ) : null}

      {/* Multi-Agent Stacked Usage Trend */}
      <section className="mini-st-trend" aria-label="使用趋势">
        <div className="mini-st-trend-head">
          <div className="mini-st-trend-title-wrap">
            <span className="mini-st-trend-title">使用趋势</span>
            <span className="mini-st-trend-range">{RANGE_LABELS[range]}</span>
          </div>
          <span className="mini-st-trend-readout" data-mini-st-readout="">
            {hoveredBar ?? (range === "all" ? "近 30 天分布" : "")}
          </span>
        </div>
        <MiniStackedBars
          columns={model.columns}
          axisLabels={model.axisLabels}
          ariaLabel={`使用趋势 · ${RANGE_LABELS[range]}`}
          onHoverChange={setHoveredBar}
        />
      </section>

      {/* Clickable Agent Ranking Rows (Click jumps to Agent Scheme A1 Cockpit) */}
      {model.agentRows.length > 0 ? (
        <section className="mini-st-agents" aria-label="各 Agent 用量占比">
          {model.agentRows.slice(0, 6).map(item => (
            <MiniInteractiveRow
              key={item.agent}
              className="mini-st-agent-row"
              data-mini-row={`stats-agent-${item.agent}`}
              ariaLabel={`查看 ${item.name} 额度与活动详情`}
              onClick={() => onSelectAgent(item.agent)}
            >
              <div className="mini-st-agent-left">
                <MiniAgentDot agent={item.agent} />
                <AgentMark agent={item.agent} variant="icon" size={14} />
                <span className="mini-st-agent-name">{item.name}</span>
              </div>
              <div className="mini-st-agent-right">
                <span className="mini-st-agent-tok">{formatMiniTokens(item.tokens)}</span>
                <span className="mini-st-agent-cost">{formatMiniUsd(item.cost)}</span>
                <span className="mini-st-agent-share">{item.share === null ? "—" : formatSharePct(item.share)}</span>
                <IconChevronRight size={12} className="mini-st-agent-chev" aria-hidden="true" />
              </div>
            </MiniInteractiveRow>
          ))}
        </section>
      ) : null}
    </div>
  );
}
