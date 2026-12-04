import { useMemo, useState } from "react";
import { Segmented } from "@ui/kit/core-controls";
import { EmptyState } from "@ui/kit/core-surfaces";
import { compactTokens, formatUsdSummary } from "@ui/kit/format";
import {
  MiniKpiGrid,
  MiniShareLegend,
  MiniSurface,
  MiniTrendColumns,
  type MiniKpiCell,
  type MiniTrendColumn,
} from "@ui/kit/mini-shell";
import { WidgetDetails, WidgetShares, widgetTone, type DetailRow } from "@ui/kit/widgets";
import { getGlobals } from "@ui/data/globals";
import type { UsageRow } from "@ui/data/types";
import type { MiniUsageSummary } from "@ui/data/mini-host";

type Period = "today" | "7d" | "30d" | "all";
type TrendMetric = "tokens" | "cost";

function shiftIsoDate(iso: string, days: number): string {
  const [y, m, d] = iso.split("-").map(Number);
  const dt = new Date(Date.UTC(y, m - 1, d + days));
  return dt.toISOString().slice(0, 10);
}

function shortDate(iso: string): string {
  return Number(iso.slice(5, 7)) + "/" + Number(iso.slice(8, 10));
}

function agentDisplayName(id: string): string {
  return getGlobals().agentCatalog?.agents?.[id]?.name ?? id;
}

function sumNullable(rows: UsageRow[], field: "inputUncached" | "output" | "cacheRead" | "cacheWrite" | "estimatedCostUsd"): number | null {
  const known = rows.filter(r => r[field] !== null && r[field] !== undefined);
  if (!known.length) return null;
  return known.reduce((acc, r) => acc + (r[field] ?? 0), 0);
}

function fmtUsd(value: number | null): string {
  const usd = getGlobals().displayValues?.usd ?? ((v: number | null) => (v === null ? "未计价" : "$" + v.toFixed(2)));
  return formatUsdSummary(value, usd);
}

function fmtTok(value: number | null): string {
  return value === null ? "未报告" : compactTokens(value, { trimZeros: true });
}

/** Largest-remainder integer percentages guaranteeing exact sum of 100 across positive parts. */
function roundPercentsTo100(values: number[]): number[] {
  const sum = values.reduce((a, b) => a + b, 0);
  if (sum <= 0) return values.map(() => 0);
  const exact = values.map(v => (v / sum) * 100);
  const floored = exact.map(v => Math.floor(v));
  let remainder = 100 - floored.reduce((a, b) => a + b, 0);
  const order = exact
    .map((v, idx) => ({ idx, frac: v - floored[idx] }))
    .sort((a, b) => b.frac - a.frac);
  for (let i = 0; i < order.length && remainder > 0; i += 1) {
    floored[order[i].idx] += 1;
    remainder -= 1;
  }
  return floored;
}

export function StatsTab({ usage }: { usage: MiniUsageSummary | null }) {
  const [period, setPeriod] = useState<Period>("today");
  const [metric, setMetric] = useState<TrendMetric>("cost");

  const view = useMemo(() => {
    if (!usage || !usage.today) return null;
    const today = usage.today;
    const cutoff =
      period === "today"
        ? today
        : period === "7d"
          ? shiftIsoDate(today, -6)
          : period === "30d"
            ? shiftIsoDate(today, -29)
            : null;

    const scoped = cutoff ? usage.daily.filter(r => r.date >= cutoff) : usage.daily;
    const useAllTime = period === "all";

    const totalTokens = useAllTime ? usage.allTime.totalTokens : scoped.reduce((s, r) => s + r.totalTokens, 0);
    const input = useAllTime ? usage.allTime.inputUncached : sumNullable(scoped, "inputUncached");
    const output = useAllTime ? usage.allTime.output : sumNullable(scoped, "output");
    const cacheRead = useAllTime ? usage.allTime.cacheRead : sumNullable(scoped, "cacheRead");
    const cacheWrite = useAllTime ? usage.allTime.cacheWrite : sumNullable(scoped, "cacheWrite");
    const cost = useAllTime ? usage.allTime.estimatedCostUsd : sumNullable(scoped, "estimatedCostUsd");
    const agentsCount = useAllTime
      ? usage.allTime.activeAgents
      : new Set(scoped.filter(r => r.totalTokens > 0).map(r => r.agent)).size;
    const sessionsCount =
      period === "today" ? usage.todaySessions : useAllTime ? usage.allTime.sessions : null;

    const yesterdayDate = shiftIsoDate(today, -1);
    const yesterdayCost = period === "today" ? sumNullable(usage.daily.filter(r => r.date === yesterdayDate), "estimatedCostUsd") : null;
    let costSub = "估算值";
    if (period === "today" && cost !== null && yesterdayCost !== null && yesterdayCost > 0) {
      const pct = Math.round(((cost - yesterdayCost) / yesterdayCost) * 100);
      costSub = "比昨日 " + (pct >= 0 ? "↑" : "↓") + Math.abs(pct) + "%";
    } else if (totalTokens === 0) {
      costSub = "当前周期无用量";
    } else if (cost === null) {
      costSub = "缺少模型定价";
    } else {
      costSub = period === "today" ? "今日累计" : period === "7d" ? "近 7 天累计" : period === "30d" ? "近 30 天累计" : "全周期累计";
    }

    const cacheBase = (input ?? 0) + (cacheRead ?? 0) + (cacheWrite ?? 0);
    const cacheRate = input !== null && cacheRead !== null && cacheBase > 0 ? (cacheRead / cacheBase) * 100 : null;

    const kpis: MiniKpiCell[] = [
      {
        key: "cost",
        label: "估算费用",
        value: fmtUsd(cost),
        sub: costSub,
        unknown: cost === null,
      },
      {
        key: "tokens",
        label: "总 Token",
        value: compactTokens(totalTokens, { trimZeros: true }),
        sub: "输入 " + fmtTok(input) + " · 输出 " + fmtTok(output),
      },
      {
        key: "cache",
        label: "缓存命中",
        value: cacheRate === null ? "未报告" : cacheRate.toFixed(1) + "%",
        sub: "写入 " + fmtTok(cacheWrite) + " · 命中 " + fmtTok(cacheRead),
        unknown: cacheRate === null,
      },
      {
        key: "sessions",
        label: period === "today" ? "今日会话" : period === "all" ? "累计会话" : "活跃 Agent",
        value: sessionsCount !== null ? String(sessionsCount) : String(agentsCount),
        sub: sessionsCount !== null ? agentsCount + " 个 Agent" : scoped.length + " 条日记录",
      },
    ];

    const shareTotal = (input ?? 0) + (output ?? 0) + (cacheRead ?? 0) + (cacheWrite ?? 0);
    const shares = [
      { key: "input", label: "输入", value: input ?? 0, tone: widgetTone("mono", 0) },
      { key: "output", label: "输出", value: output ?? 0, tone: widgetTone("mono", 1) },
      { key: "read", label: "缓存读取", value: cacheRead ?? 0, tone: widgetTone("mono", 2) },
      { key: "write", label: "缓存写入", value: cacheWrite ?? 0, tone: widgetTone("mono", 3) },
    ];

    const positiveShares = shares.filter(s => s.value > 0);
    const sharePcts = roundPercentsTo100(positiveShares.map(s => s.value));
    const shareLegend = positiveShares.map((s, idx) => ({
      key: s.key,
      label: s.label,
      pct: sharePcts[idx],
      tone: s.tone,
    }));

    // Agent breakdown ranked by selected metric
    const agentIds = [...new Set(scoped.map(r => r.agent))];
    const byAgent = agentIds
      .map(agent => {
        const own = scoped.filter(r => r.agent === agent);
        const tok = own.reduce((s, r) => s + r.totalTokens, 0);
        const usd = sumNullable(own, "estimatedCostUsd");
        const models = [...new Set(own.map(r => r.model).filter(Boolean))].slice(0, 3);
        return { agent, tok, usd, models };
      })
      .sort((a, b) => (metric === "cost" ? (b.usd ?? -1) - (a.usd ?? -1) : b.tok - a.tok) || b.tok - a.tok);

    // Trend columns: 24h hourly for "today", daily bars for 7d/30d/all
    let columns: MiniTrendColumn[] = [];
    let axis: string[] = [];
    if (period === "today") {
      const todayHourly = usage.hourly.filter(r => r.date === today);
      columns = Array.from({ length: 24 }, (_, hr) => {
        const rowsAt = todayHourly.filter(r => r.hour === hr);
        const under = metric === "cost" && rowsAt.some(r => r.totalTokens > r.pricedTokens);
        const segs = byAgent
          .map(entry => {
            const own = rowsAt.filter(r => r.agent === entry.agent);
            const val =
              metric === "cost"
                ? own.reduce((s, r) => s + (r.estimatedCostUsd ?? 0), 0)
                : own.reduce((s, r) => s + r.totalTokens, 0);
            return { key: entry.agent, value: val, tone: widgetTone("agent", 0, entry.agent) };
          })
          .filter(seg => seg.value > 0);
        return { key: "h-" + hr, label: String(hr).padStart(2, "0") + ":00", under, segments: segs };
      });
      axis = ["00:00", "06:00", "12:00", "18:00", "23:00"];
    } else {
      let dates: string[];
      if (period === "all") {
        const distinct = [...new Set(scoped.map(r => r.date))].sort();
        if (distinct.length > 0) {
          const anchor = distinct[distinct.length - 1];
          const span = Math.min(30, Math.max(7, distinct.length));
          dates =
            distinct.length >= 7
              ? distinct.slice(-span)
              : Array.from({ length: 7 }, (_, i) => shiftIsoDate(anchor, -(6 - i)));
        } else {
          dates = Array.from({ length: 7 }, (_, i) => shiftIsoDate(today, -(6 - i)));
        }
      } else {
        const span = period === "7d" ? 7 : 30;
        dates = Array.from({ length: span }, (_, i) => shiftIsoDate(today, -(span - 1 - i)));
      }
      columns = dates.map(date => {
        const rowsAt = scoped.filter(r => r.date === date);
        const under = metric === "cost" && rowsAt.some(r => r.totalTokens > r.pricedTokens);
        const segs = byAgent
          .map(entry => {
            const own = rowsAt.filter(r => r.agent === entry.agent);
            const val =
              metric === "cost"
                ? own.reduce((s, r) => s + (r.estimatedCostUsd ?? 0), 0)
                : own.reduce((s, r) => s + r.totalTokens, 0);
            return { key: entry.agent, value: val, tone: widgetTone("agent", 0, entry.agent) };
          })
          .filter(seg => seg.value > 0);
        return { key: date, label: shortDate(date), under, segments: segs };
      });
      axis = [shortDate(dates[0]), shortDate(dates[Math.floor(dates.length / 2)]), shortDate(dates[dates.length - 1])];
    }

    const breakdownCost = byAgent.reduce((sum, entry) => sum + (entry.usd ?? 0), 0);
    const breakdownTokens = byAgent.reduce((sum, entry) => sum + entry.tok, 0);
    const detailRows: DetailRow[] = byAgent.slice(0, 3).map(entry => ({
      key: entry.agent,
      tone: widgetTone("agent", 0, entry.agent),
      name: agentDisplayName(entry.agent),
      value: (
        <span className="inline-flex items-baseline gap-1.5">
          <span className="text-caption font-normal text-muted-foreground">
            {compactTokens(entry.tok, { trimZeros: true })}
          </span>
          <b className="font-semibold text-foreground">{fmtUsd(entry.usd)}</b>
        </span>
      ),
      share:
        metric === "cost" && breakdownCost > 0 && entry.usd !== null
          ? Math.round((entry.usd / breakdownCost) * 100) + "%"
          : breakdownTokens > 0
            ? Math.round((entry.tok / breakdownTokens) * 100) + "%"
            : undefined,
      sub: entry.models.map(m => ({ key: m, name: m, value: "" })),
    }));

    const hasTrendData = columns.some(c => c.segments.length > 0);
    return { kpis, shares, shareLegend, shareTotal, columns, axis, detailRows, hasTrendData, totalTokens };
  }, [usage, period, metric]);

  if (!view) {
    return (
      <MiniSurface data-mini-card="stats-empty">
        <EmptyState message="还没有用量统计记录" />
      </MiniSurface>
    );
  }

  const periodLabel = period === "today" ? "今天" : period === "7d" ? "近 7 天" : period === "30d" ? "近 30 天" : "全部";

  return (
    <>
      <div className="mini-seg-full mini-seg-primary" data-mini-period-tabs="">
        <Segmented
          size="compact"
          value={period}
          onChange={setPeriod}
          aria-label="统计周期"
          items={[
            { value: "today", label: "今天" },
            { value: "7d", label: "近 7 天" },
            { value: "30d", label: "近 30 天" },
            { value: "all", label: "全部" },
          ]}
        />
      </div>

      <MiniSurface data-mini-card="stats-kpi">
        <MiniKpiGrid items={view.kpis} />
        {view.shareTotal > 0 ? (
          <div className="flex flex-col gap-2 pt-0.5">
            <WidgetShares
              aria-label="Token 构成占比"
              segments={view.shares.map(s => ({
                key: s.key,
                value: s.value,
                tone: s.tone,
                label: s.label + " " + compactTokens(s.value, { trimZeros: true }),
              }))}
            />
            <MiniShareLegend items={view.shareLegend} />
          </div>
        ) : null}
      </MiniSurface>

      <MiniSurface data-mini-card="stats-trend">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-baseline gap-1.5">
            <span className="mini-group-title">使用趋势</span>
            <span className="text-caption text-muted-foreground">{periodLabel}</span>
          </div>
          <div className="mini-seg-inline">
            <Segmented
              size="compact"
              value={metric}
              onChange={setMetric}
              aria-label="趋势指标"
              items={[
                { value: "tokens", label: "Token" },
                { value: "cost", label: "费用" },
              ]}
            />
          </div>
        </div>
        {view.hasTrendData ? (
          <MiniTrendColumns
            columns={view.columns}
            axis={view.axis}
            aria-label={periodLabel + "使用趋势"}
          />
        ) : (
          <p className="py-5 text-center text-caption text-muted-foreground">
            {metric === "cost" && view.totalTokens > 0 ? "当前周期暂无已计价费用" : "该周期暂无趋势记录"}
          </p>
        )}
        {view.detailRows.length ? <WidgetDetails aria-label="按 Agent 排行" rows={view.detailRows} /> : null}
      </MiniSurface>
    </>
  );
}
