import { useEffect, useMemo, useRef, useState } from "react";
import { IconArrowUpRight, IconChevronLeft, IconChevronRight, IconHelpCircle } from "@tabler/icons-react";
import { AgentFilter, AgentMark, Badge, Breakdown, Button, Card, EmptyState, IconButton, Reveal, SearchField, Sheet, Value, type BreakdownPart } from "@ui/kit";
import { getGlobals, showView } from "@ui/data";
import type { RequestLogRow, RequestLogsPage } from "@ui/data/types";
import { useUsageHost } from "@ui/data/usage-host";
import { useCostHost } from "@ui/data/cost-host";
import { formatTps, requestDecodeTileTooltip, requestE2eTileTooltip, requestSpeedTooltip } from "../perf-card";

const PAGE_SIZE = 50;

function formatTokenCount(n: number | null): string {
  if (n === null || !Number.isFinite(n)) return "—";
  if (n >= 1e9) return (n / 1e9).toFixed(2) + "B";
  if (n >= 1e6) return (n / 1e6).toFixed(2) + "M";
  if (n >= 1e4) return (n / 1e3).toFixed(1) + "K";
  return n.toLocaleString();
}

function formatCost(lower: number | null, upper: number | null): string {
  if (lower === null || !Number.isFinite(lower)) return "未定价";
  const isRange = upper !== null && Number.isFinite(upper) && upper > lower + 1e-9;
  const fmt = (v: number, compactRange: boolean) =>
    v === 0
      ? "$0.00"
      : v < 0.0001
        ? "<$0.0001"
        : v >= 0.01 && (compactRange || v >= 1)
          ? "$" + v.toFixed(2)
          : "$" + v.toFixed(4);
  if (isRange) {
    const lo = fmt(lower, true);
    const hi = fmt(upper, true);
    return lo === hi ? fmt(lower, false) : lo + "–" + hi;
  }
  return fmt(lower, false);
}

function formatLocalDateTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso.replace("T", " ").slice(0, 19);
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

function formatSeconds(ms: number | null): string | null {
  if (ms === null || !Number.isFinite(ms) || ms <= 0) return null;
  const s = ms / 1000;
  return s < 60 ? s.toFixed(1) + "s" : Math.floor(s / 60) + "m" + Math.round(s % 60) + "s";
}

function formatTimestamp(iso: string, today: string): { primary: string; secondary: string | null } {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return { primary: iso.slice(11, 19) || iso.slice(0, 16), secondary: null };
  const pad = (n: number) => String(n).padStart(2, "0");
  const dayStr = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  const timeStr = `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
  if (dayStr === today) return { primary: timeStr, secondary: null };
  return {
    primary: `${pad(date.getHours())}:${pad(date.getMinutes())}`,
    secondary: `${pad(date.getMonth() + 1)}/${pad(date.getDate())}`,
  };
}

function formatProvider(provider: string, entry: string | null): string {
  if (!provider || provider === "unknown") {
    return entry === "cursor-dashboard" ? "Cursor" : "本地记录";
  }
  return provider;
}

async function openRowInSessions(row: RequestLogRow) {
  const host = window.sessionsHost;
  showView("sessions");
  if (row.sessionKey && host) {
    try {
      await host.ensure("all");
      const list = host.get().all ?? host.get().list;
      const found = list?.sessions.find(s => s.key === row.sessionKey);
      if (found && host.readable(found.agent)) {
        host.read(found);
        return;
      }
      if (found) {
        host.drillDown(found.agent, "all", found.title || found.project || "");
        return;
      }
    } catch {
      // Fall through to filtered session list below.
    }
  }
  if (host) {
    host.read(null);
    host.drillDown(row.agent, "all", row.sessionTitle || row.project || "");
  } else {
    window.sessionsUi?.drillDown(row.agent, "all", row.sessionTitle || row.project || "");
  }
}

function rowBreakdownParts(row: RequestLogRow): BreakdownPart[] {
  const totalKnown = (row.inputUncached ?? 0) + (row.output ?? 0) + (row.cacheRead ?? 0) + (row.cacheWrite ?? 0);
  const shareOf = (v: number | null) => v !== null && totalKnown > 0 ? v / totalKnown : null;
  return [
    {
      key: "input",
      label: "输入",
      tone: "vivid:input",
      share: shareOf(row.inputUncached),
      value: <Value value={row.inputUncached !== null ? row.inputUncached.toLocaleString() : null} unknown="未报告" />,
    },
    {
      key: "output",
      label: "输出",
      note: row.reasoning && row.reasoning > 0 ? `含推理 ${row.reasoning.toLocaleString()}` : undefined,
      tone: "vivid:output",
      share: shareOf(row.output),
      value: <Value value={row.output !== null ? row.output.toLocaleString() : null} unknown="未报告" />,
    },
    {
      key: "cacheRead",
      label: "缓存读取",
      note: row.cacheHitPct !== null ? `命中 ${row.cacheHitPct}%` : undefined,
      tone: "vivid:read",
      share: shareOf(row.cacheRead),
      value: <Value value={row.cacheRead !== null ? row.cacheRead.toLocaleString() : null} unknown="未报告" />,
    },
    {
      key: "cacheWrite",
      label: "缓存写入",
      tone: "vivid:write",
      share: shareOf(row.cacheWrite),
      value: <Value value={row.cacheWrite !== null ? row.cacheWrite.toLocaleString() : null} unknown="未报告" />,
    },
  ];
}

export function RequestLogsPane({ active }: { active: boolean }) {
  const usageHost = useUsageHost(active);
  const costHost = useCostHost(active);
  const uState = usageHost.get().state;
  const today = costHost.today();
  const catalog = getGlobals().agentCatalog.agents;

  const [search, setSearch] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [page, setPage] = useState(1);
  const [data, setData] = useState<RequestLogsPage | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [refreshTick, setRefreshTick] = useState(0);
  const [inspected, setInspected] = useState<RequestLogRow | null>(null);
  const reqIdRef = useRef(0);

  useEffect(() => {
    const timer = setTimeout(() => {
      setDebouncedSearch(search.trim());
      setPage(1);
    }, 180);
    return () => clearTimeout(timer);
  }, [search]);

  useEffect(() => {
    setPage(1);
  }, [uState.agent, uState.model, uState.period, uState.selectedDay]);

  useEffect(() => {
    if (!active) return;
    const onUpdate = () => setRefreshTick(t => t + 1);
    window.addEventListener("usage-data-change", onUpdate);
    return () => window.removeEventListener("usage-data-change", onUpdate);
  }, [active]);

  useEffect(() => {
    if (!active) return;
    const fn = window.usageBridge?.requestLogs;
    if (!fn) {
      const sampleRows: RequestLogRow[] = [];
      const usageRows = window.usageData?.rows?.() ?? [];
      const seenAgents = new Map<string, number>();
      const needle = debouncedSearch.trim().toLowerCase();
      for (const row of usageRows.slice(0, 60)) {
        if (uState.agent !== "all" && row.agent !== uState.agent) continue;
        if (uState.model !== "all" && row.model !== uState.model) continue;
        if (uState.selectedDay && row.date !== uState.selectedDay) continue;
        if (needle && !`${row.agent} ${row.model} ${row.provider}`.toLowerCase().includes(needle)) continue;
        seenAgents.set(row.agent, (seenAgents.get(row.agent) ?? 0) + 1);
        if (sampleRows.length >= 12) continue;
        const idx = sampleRows.length;
        const denom = (row.inputUncached ?? 0) + (row.cacheRead ?? 0);
        const hit = row.inputUncached !== null && row.cacheRead !== null && denom > 0 ? Math.round((row.cacheRead / denom) * 100) : null;
        const out = Math.max(120, Math.round((row.output ?? 800) / Math.max(1, row.records)));
        const firstTokenMs = 680 + idx * 95;
        const durationMs = firstTokenMs + Math.round((out / (52 + (idx % 4) * 14)) * 1000);
        const e2eTps = Math.round((out / (durationMs / 1000)) * 10) / 10;
        const decodeTps = durationMs - firstTokenMs >= 1000 ? Math.round((out / ((durationMs - firstTokenMs) / 1000)) * 10) / 10 : null;
        sampleRows.push({
          id: `demo-req-${row.date}-${row.agent}-${idx}`,
          timestamp: `${row.date}T${String(10 + (idx % 12)).padStart(2, "0")}:${String((idx * 11) % 60).padStart(2, "0")}:18.000Z`,
          agent: row.agent,
          provider: row.provider || "示例服务",
          model: row.model,
          entry: row.entry ?? null,
          sessionKey: null,
          inputUncached: row.inputUncached !== null ? Math.round(row.inputUncached / Math.max(1, row.records)) : null,
          output: out,
          reasoning: row.reasoning !== null ? Math.round(row.reasoning / Math.max(1, row.records)) : null,
          cacheRead: row.cacheRead !== null ? Math.round(row.cacheRead / Math.max(1, row.records)) : null,
          cacheWrite: row.cacheWrite !== null ? Math.round(row.cacheWrite / Math.max(1, row.records)) : null,
          totalTokens: Math.max(1, Math.round(row.totalTokens / Math.max(1, row.records))),
          cacheHitPct: hit,
          costLower: row.estimatedCostUsd !== null ? row.estimatedCostUsd / Math.max(1, row.records) : null,
          costUpper: row.estimatedCostUpperUsd !== null ? row.estimatedCostUpperUsd / Math.max(1, row.records) : null,
          firstTokenMs,
          durationMs,
          decodeTps,
          e2eTps,
        });
      }
      setData(sampleRows.length ? {
        total: sampleRows.length,
        page: 1,
        pageSize: PAGE_SIZE,
        totalPages: 1,
        providers: new Set(sampleRows.map(r => r.provider)).size,
        models: new Set(sampleRows.map(r => r.model)).size,
        agents: [...seenAgents.entries()].map(([id, count]) => ({ id, count })),
        rows: sampleRows,
      } : null);
      return;
    }
    const currentReq = ++reqIdRef.current;
    setLoading(true);
    setError(null);
    void fn({
      agent: uState.agent,
      model: uState.model !== "all" ? uState.model : undefined,
      search: debouncedSearch || undefined,
      period: uState.period,
      day: uState.selectedDay ?? undefined,
      page,
      pageSize: PAGE_SIZE,
    })
      .then(result => {
        if (currentReq !== reqIdRef.current) return;
        setData(result);
        setLoading(false);
      })
      .catch(() => {
        if (currentReq !== reqIdRef.current) return;
        setError("读取请求日志失败，请重试。");
        setLoading(false);
      });
  }, [active, uState.agent, uState.model, uState.period, uState.selectedDay, debouncedSearch, page, refreshTick]);

  const agentOptions = useMemo(() => {
    const recorded = new Set((data?.agents ?? []).map(f => f.id));
    return Object.entries(catalog).map(([id, meta]) => ({
      id,
      name: meta.name,
      recorded: recorded.has(id),
    }));
  }, [catalog, data?.agents]);

  return (
    <div className="flex min-w-0 flex-col gap-4" data-request-logs>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <AgentFilter
          display="icon"
          aria-label="按 Agent 筛选请求日志"
          value={uState.agent}
          onChange={id => usageHost.set({ agent: id })}
          agents={agentOptions}
        />
        <div className="min-w-56">
          <SearchField
            variant="filled"
            value={search}
            onChange={setSearch}
            placeholder="筛选模型、供应商或应用…"
            aria-label="筛选请求日志"
          />
        </div>
      </div>

      <Card>
        <div className="flex min-w-0 flex-col gap-3">
          <div className="flex flex-wrap items-baseline justify-between gap-3">
            <div className="flex flex-wrap items-baseline gap-3 text-caption text-muted-foreground tabular-nums">
              <span className="text-body font-semibold text-foreground">请求记录</span>
              <span>{data ? `${data.total.toLocaleString()} 条` : "—"}</span>
              {data ? <span>{`${data.providers} 个供应商 · ${data.models} 个模型`}</span> : null}
            </div>
            <Reveal
              aria-label="速度说明"
              trigger={
                <span className="inline-flex items-center gap-1 text-micro text-muted-foreground">
                  <IconHelpCircle size={13} aria-hidden="true" />
                  <span>速度说明</span>
                </span>
              }
              content={
                <span className="flex max-w-64 flex-col gap-1 text-left">
                  <strong className="font-semibold text-foreground">生成速度</strong>
                  <span>按整次请求总耗时估算每秒输出量（含推理 Token）；点开请求可查看除去首字等待后的持续速度。</span>
                </span>
              }
            />
          </div>

          {error ? (
            <EmptyState message={error} />
          ) : !data && loading ? (
            <EmptyState message="正在加载请求日志…" />
          ) : !data || data.rows.length === 0 ? (
            <EmptyState message="当前筛选条件下没有可展示的请求记录。" />
          ) : (
            <div className="min-w-0" data-request-logs-table>
              <div className="request-logs-grid px-2 pb-2 text-caption font-medium text-muted-foreground">
                <span>时间</span>
                <span>应用与模型</span>
                <span className="text-right">输入 / 缓存</span>
                <span className="text-right">输出</span>
                <span className="request-logs-speed justify-end text-right">速度 / 耗时</span>
                <span className="text-right">估算</span>
              </div>
              <div className="flex flex-col gap-0.5">
                {data.rows.map(row => {
                  const ts = formatTimestamp(row.timestamp, today);
                  const ttft = formatSeconds(row.firstTokenMs);
                  const dur = formatSeconds(row.durationMs);
                  const primaryTps = formatTps(row.e2eTps);
                  const speedTip = requestSpeedTooltip(row);
                  const subtitle = [
                    costHost.model.agentName(row.agent),
                    formatProvider(row.provider, row.entry),
                    row.project || row.sessionTitle || null,
                  ].filter(Boolean).join(" · ");
                  const cacheText = row.cacheRead !== null && row.cacheRead > 0
                    ? `缓存 ${formatTokenCount(row.cacheRead)}${row.cacheHitPct !== null ? ` · ${Math.round(row.cacheHitPct)}%` : ""}`
                    : null;
                  return (
                    <div
                      key={row.id}
                      role="row"
                      tabIndex={0}
                      data-request-log-row={row.id}
                      onClick={event => {
                        if ((event.target as Element).closest("button, a")) return;
                        setInspected(row);
                      }}
                      onKeyDown={e => {
                        if (e.target !== e.currentTarget) return;
                        if (e.key === "Enter" || e.key === " ") {
                          e.preventDefault();
                          setInspected(row);
                        }
                      }}
                      className="request-logs-grid request-logs-row min-h-11 cursor-pointer rounded-xl px-2 py-1.5 text-caption tabular-nums outline-none focus-visible:ring-1 focus-visible:ring-ring"
                    >
                      <span className="flex min-w-0 flex-col leading-tight" title={row.timestamp}>
                        <span className="font-mono text-caption text-foreground">{ts.primary}</span>
                        {ts.secondary ? <span className="font-mono text-micro text-muted-foreground">{ts.secondary}</span> : null}
                      </span>
                      <span className="flex min-w-0 items-center gap-2.5">
                        <AgentMark agent={row.agent} variant="icon" size={20} />
                        <span className="flex min-w-0 flex-1 flex-col leading-tight">
                          <span className="truncate font-medium text-foreground" title={row.model}>{row.model}</span>
                          <span className="truncate text-micro text-muted-foreground" title={subtitle}>{subtitle}</span>
                        </span>
                      </span>
                      <span className="flex min-w-0 flex-col items-end text-right leading-tight">
                        <span className="text-foreground">{formatTokenCount(row.inputUncached)}</span>
                        {cacheText ? <span className="truncate text-micro text-muted-foreground">{cacheText}</span> : null}
                      </span>
                      <span className="flex min-w-0 flex-col items-end text-right leading-tight">
                        <span className="font-medium text-foreground">{formatTokenCount(row.output)}</span>
                        {row.reasoning !== null && row.reasoning > 0 ? (
                          <span className="text-micro text-muted-foreground">{"推理 " + formatTokenCount(row.reasoning)}</span>
                        ) : null}
                      </span>
                      <span className="request-logs-speed flex min-w-0 flex-col items-end text-right leading-tight" title={speedTip}>
                        {primaryTps !== null ? (
                          <span className="whitespace-nowrap text-foreground">
                            {primaryTps}
                          </span>
                        ) : (
                          <span className="text-muted-foreground">{"—"}</span>
                        )}
                        {ttft || dur ? (
                          <span className="whitespace-nowrap text-micro text-muted-foreground">
                            {[ttft ? `首字 ${ttft}` : null, dur ? `总 ${dur}` : null].filter(Boolean).join(" · ")}
                          </span>
                        ) : null}
                      </span>
                      <span className="flex min-w-0 items-center justify-end gap-1 overflow-hidden whitespace-nowrap">
                        <span
                          className={"min-w-0 truncate font-semibold " + (row.costLower === null ? "text-muted-foreground" : "text-foreground")}
                          title={formatCost(row.costLower, row.costUpper)}
                        >
                          {formatCost(row.costLower, row.costUpper)}
                        </span>
                        {row.sessionKey ? (
                          <IconButton
                            icon={IconArrowUpRight}
                            size="compact"
                            label="打开对应会话"
                            onClick={event => {
                              event.stopPropagation();
                              void openRowInSessions(row);
                            }}
                          />
                        ) : null}
                      </span>
                    </div>
                  );
                })}
              </div>
              {data.totalPages > 1 ? (
                <div className="mt-3 flex flex-wrap items-center justify-between gap-3 pt-2 text-caption text-muted-foreground">
                  <span className="tabular-nums">
                    {`第 ${data.page} / ${data.totalPages} 页 · 共 ${data.total.toLocaleString()} 条`}
                  </span>
                  <div className="flex items-center gap-2">
                    <Button
                      variant="secondary"
                      size="compact"
                      disabled={loading || data.page <= 1}
                      onClick={() => setPage(p => Math.max(1, p - 1))}
                    >
                      <span className="inline-flex items-center gap-1">
                        <IconChevronLeft size={14} aria-hidden="true" />
                        <span>上一页</span>
                      </span>
                    </Button>
                    <Button
                      variant="secondary"
                      size="compact"
                      disabled={loading || data.page >= data.totalPages}
                      onClick={() => setPage(p => Math.min(data.totalPages, p + 1))}
                    >
                      <span className="inline-flex items-center gap-1">
                        <span>下一页</span>
                        <IconChevronRight size={14} aria-hidden="true" />
                      </span>
                    </Button>
                  </div>
                </div>
              ) : null}
            </div>
          )}
        </div>
      </Card>

      <Sheet
        open={Boolean(inspected)}
        onOpenChange={open => { if (!open) setInspected(null); }}
        placement="right"
        floating
        dismissDrag
        scrollable
        size="sm"
        title={inspected?.model ?? "请求详情"}
        icon={inspected ? <AgentMark agent={inspected.agent} variant="icon" size={24} /> : undefined}
        subtitle={inspected ? `${costHost.model.agentName(inspected.agent)} · ${formatProvider(inspected.provider, inspected.entry)}` : undefined}
        footer={inspected ? (
          <div className="flex w-full items-center justify-between gap-2">
            <Button variant="ghost" size="compact" onClick={() => setInspected(null)}>{"关闭"}</Button>
            <Button
              variant="primary"
              size="compact"
              onClick={() => {
                const target = inspected;
                setInspected(null);
                void openRowInSessions(target);
              }}
            >
              {inspected.sessionKey ? "打开对应对话 ›" : "查看该 Agent 会话 ›"}
            </Button>
          </div>
        ) : undefined}
      >
        {inspected ? (
          <div className="flex flex-col gap-4" data-request-log-detail>
            <div className="flex flex-col gap-1.5">
              <div className="text-figure-md font-semibold text-foreground tabular-nums">
                {formatCost(inspected.costLower, inspected.costUpper)}
              </div>
              <div className="flex flex-wrap gap-1.5">
                <Badge tone="neutral">{formatTokenCount(inspected.totalTokens) + " Token"}</Badge>
                {inspected.project ? <Badge tone="neutral">{inspected.project}</Badge> : null}
              </div>
            </div>

            <dl className="grid grid-cols-3 gap-2">
              <div className="flex flex-col gap-0.5 rounded-xl bg-hover px-2.5 py-2" title={requestE2eTileTooltip(inspected)}>
                <dt className="text-micro text-muted-foreground">生成速度</dt>
                <dd className="text-caption font-semibold text-foreground tabular-nums">
                  {formatTps(inspected.e2eTps) ?? "—"}
                </dd>
              </div>
              <div className="flex flex-col gap-0.5 rounded-xl bg-hover px-2.5 py-2" title={requestDecodeTileTooltip(inspected)}>
                <dt className="text-micro text-muted-foreground">持续速度</dt>
                <dd className="text-caption font-semibold text-foreground tabular-nums">
                  {formatTps(inspected.decodeTps) ?? "—"}
                </dd>
              </div>
              <div className="flex flex-col gap-0.5 rounded-xl bg-hover px-2.5 py-2">
                <dt className="text-micro text-muted-foreground">首字 / 总耗时</dt>
                <dd className="text-caption font-semibold text-foreground tabular-nums">
                  {[formatSeconds(inspected.firstTokenMs) ?? "—", formatSeconds(inspected.durationMs) ?? "—"].join(" / ")}
                </dd>
              </div>
            </dl>

            <section className="flex flex-col gap-2">
              <div className="flex items-baseline justify-between gap-2">
                <h3 className="text-caption font-semibold text-foreground">Token 构成</h3>
                <span className="text-micro text-muted-foreground tabular-nums">{inspected.totalTokens.toLocaleString() + " Token"}</span>
              </div>
              <Breakdown parts={rowBreakdownParts(inspected)} compact aria-label="本次请求的 Token 构成" />
            </section>

            <section className="flex flex-col gap-1.5 text-caption">
              <div className="flex items-baseline justify-between gap-3">
                <span className="text-muted-foreground">时间</span>
                <span className="font-mono text-foreground tabular-nums">{formatLocalDateTime(inspected.timestamp)}</span>
              </div>
              {inspected.sessionTitle ? (
                <div className="flex items-baseline justify-between gap-3">
                  <span className="shrink-0 text-muted-foreground">会话</span>
                  <span className="min-w-0 truncate text-right text-foreground">{inspected.sessionTitle}</span>
                </div>
              ) : null}
            </section>
          </div>
        ) : null}
      </Sheet>
    </div>
  );
}
