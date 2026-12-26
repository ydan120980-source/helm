import { useState } from "react";
import {
  IconActivity,
  IconAlertTriangle,
  IconChevronDown,
  IconMicroscope,
  IconSend,
} from "@tabler/icons-react";
import { AgentMark, Button } from "@ui/kit";
import type { ContextHealthItem, ContextHealthSummary } from "@ui/data";

function formatCompactTokens(tokens?: number | null): string {
  if (tokens == null || !Number.isFinite(tokens)) return "未知";
  if (tokens >= 1_000_000) return `${(tokens / 1_000_000).toFixed(2)}M`;
  if (tokens >= 1_000) return `${(tokens / 1_000).toFixed(0)}K`;
  return String(Math.round(tokens));
}

function levelBadge(item: ContextHealthItem): { text: string; cls: string } {
  if (item.cacheDropAlert) {
    return { text: "缓存击穿", cls: "pj-pill pj-pill-error" };
  }
  switch (item.level) {
    case "critical":
      return { text: "临界 · 立即交接", cls: "pj-pill pj-pill-error" };
    case "compact_soon":
      return { text: "建议压缩或交接", cls: "pj-pill pj-pill-warn" };
    case "watch":
      return { text: "偏高关注", cls: "pj-pill pj-pill-neutral" };
    case "healthy":
      return { text: "健康", cls: "pj-pill pj-pill-ok" };
    default:
      return { text: "上限未知", cls: "pj-pill pj-pill-neutral" };
  }
}

/**
 * Compact, zero-noise Context Window Health strip shared between Agent Hub and Sessions.
 * Highlights only sessions needing attention (`>= 55%` occupancy or prompt cache drops)
 * while letting users expand to view all recent sessions (including honest unknown-limit models).
 */
export function ContextHealthStrip({
  summary,
  onInspectBloat,
  onHandoff,
  compactWhenQuiet = true,
}: {
  summary: ContextHealthSummary | null | undefined;
  onInspectBloat: (item: ContextHealthItem) => void;
  onHandoff: (item: ContextHealthItem) => void;
  compactWhenQuiet?: boolean;
}) {
  const [expanded, setExpanded] = useState(false);

  if (!summary || summary.items.length === 0) return null;

  const alertItems = summary.items.filter(
    it =>
      it.cacheDropAlert ||
      it.level === "critical" ||
      it.level === "compact_soon" ||
      it.level === "watch",
  );

  if (compactWhenQuiet && alertItems.length === 0) {
    return null;
  }

  const shown = expanded ? summary.items.slice(0, 10) : alertItems.slice(0, 3);
  const urgentCount = summary.criticalCount + summary.compactSoonCount;

  return (
    <section className="pj-hub-section" aria-label="上下文健康" data-context-health-strip>
      <div className="pj-hub-section-head">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          {urgentCount > 0 || summary.cacheDropCount > 0 ? (
            <IconAlertTriangle size={14} className="pj-tone-warn shrink-0" aria-hidden="true" />
          ) : (
            <IconActivity size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
          )}
          <span className="text-caption font-semibold text-foreground">{"上下文健康"}</span>
          {summary.criticalCount > 0 ? (
            <span className="pj-pill pj-pill-error tabular-nums">{`${summary.criticalCount} 临界`}</span>
          ) : null}
          {summary.compactSoonCount > 0 ? (
            <span className="pj-pill pj-pill-warn tabular-nums">{`${summary.compactSoonCount} 建议交接`}</span>
          ) : null}
          {summary.cacheDropCount > 0 ? (
            <span className="pj-pill pj-pill-error tabular-nums">{`${summary.cacheDropCount} 缓存骤降`}</span>
          ) : null}
          <span className="text-micro text-muted-foreground tabular-nums">
            {`近 ${summary.hours}h · ${summary.totalSessions} 条活跃会话`}
          </span>
        </div>
        {summary.items.length > shown.length || expanded ? (
          <Button
            variant="ghost"
            size="compact"
            trailingIcon={IconChevronDown}
            onClick={() => setExpanded(v => !v)}
          >
            {expanded ? "收起" : `全部 (${summary.items.length})`}
          </Button>
        ) : null}
      </div>

      <div className="flex flex-col divide-y divide-border/40 rounded-xl border border-border/50 bg-surface-1">
        {shown.map(item => {
          const badge = levelBadge(item);
          const occText =
            item.occupancyPct != null && item.contextWindowLimit != null
              ? `${item.occupancyPct.toFixed(0)}% · ${formatCompactTokens(item.latestContextTokens)} / ${formatCompactTokens(item.contextWindowLimit)}`
              : item.latestContextTokens != null
                ? `${formatCompactTokens(item.latestContextTokens)} tok · 上限未知`
                : "占用未知";
          return (
            <div
              key={item.sessionKey}
              className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
              data-context-health-row={item.sessionKey}
            >
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-2">
                  <AgentMark agent={item.agent} variant="icon" size={14} />
                  <span className="truncate text-caption font-medium text-foreground">
                    {item.title}
                  </span>
                  <span className={`${badge.cls} shrink-0`}>{badge.text}</span>
                  <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">
                    {occText}
                  </span>
                </div>
                <div className="mt-0.5 flex flex-wrap items-center gap-x-2 text-micro text-muted-foreground">
                  {item.projectName ? <span>{item.projectName}</span> : null}
                  {item.model ? <span className="font-mono">{item.model}</span> : null}
                  {item.cacheHitRatio != null ? (
                    <span className="tabular-nums">{`缓存命中 ${Math.round(item.cacheHitRatio * 100)}%`}</span>
                  ) : null}
                  {item.cacheDropDetail ? (
                    <span className="text-destructive">{item.cacheDropDetail}</span>
                  ) : null}
                </div>
              </div>
              <div className="flex shrink-0 items-center gap-1.5">
                <Button
                  variant="ghost"
                  size="compact"
                  leadingIcon={IconMicroscope}
                  onClick={() => onInspectBloat(item)}
                >
                  {"膨胀归因"}
                </Button>
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconSend}
                  onClick={() => onHandoff(item)}
                >
                  {"一键交接"}
                </Button>
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
