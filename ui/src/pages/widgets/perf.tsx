import { useMemo } from "react";
import { IconArrowUpRight } from "@tabler/icons-react";
import {
  AgentMark,
  IconButton,
  Segmented,
  WidgetBudgetTrack,
  WidgetDetails,
  WidgetDotMatrix,
  WidgetFigure,
  WidgetPill,
  WidgetRankBars,
  WidgetRingSummary,
  WidgetShares,
  WidgetTileGrid,
  widgetTone,
  type ChartTone,
  type DetailRow,
} from "@ui/kit";
import { showView } from "@ui/data";
import type { UsageRow } from "@ui/data";
import { changeWidgets } from "@ui/data/widgets";
import { useUsage, useWidgetInsights, useWidgetQuota, useWidgetSources } from "@ui/data/widget-data";
import { type WidgetProps, agentName, frame, money, percent, short } from "./shared";
import { lastDays } from "./dates";

function Empty({ text }: { text: string }) {
  return <p className="text-caption text-muted-foreground" data-widget-empty>{text}</p>;
}

const scoped = (rows: UsageRow[], agent: string) => (agent === "all" ? rows : rows.filter(row => row.agent === agent));

function formatDurationMs(ms: number | null): string {
  if (ms === null || !Number.isFinite(ms) || ms <= 0) return "—";
  if (ms < 1000) return Math.round(ms) + "ms";
  return (ms / 1000).toFixed(ms >= 10_000 ? 0 : 1) + "s";
}

function formatRateNum(rate: number | null): string {
  if (rate === null || !Number.isFinite(rate) || rate <= 0) return "—";
  return rate >= 10 ? String(Math.round(rate)) : rate.toFixed(1);
}

/** 生成速度与延迟: Dual concentric Activity rings (Speed + Cache Hit) + TTFT/Duration tiles + Agent speed rank bars. */
export function PerfSpeed({ config }: WidgetProps) {
  const usage = useUsage();
  const days = Number(config.period ?? "7");

  const view = useMemo(() => {
    if (!usage?.today) return null;
    const from = lastDays(usage.today, days)[0];
    const rows = scoped(usage.rows, config.agent).filter(row => row.date >= from);
    let decodeOut = 0, decodeMs = 0, e2eOut = 0, e2eMs = 0, ftMs = 0, ftRec = 0, durMs = 0, durRec = 0;
    let cacheRead = 0, inputTotal = 0;
    const byAgent = new Map<string, { decodeOut: number; decodeMs: number; e2eOut: number; e2eMs: number; recs: number }>();

    for (const row of rows) {
      if (row.inputUncached !== null && row.cacheRead !== null) {
        const inp = row.inputUncached + row.cacheRead + (row.cacheWrite ?? 0);
        if (inp > 0) { cacheRead += row.cacheRead; inputTotal += inp; }
      }
      const p = row.perf;
      if (!p) continue;
      decodeOut += p.decodeOutputTokens ?? 0;
      decodeMs += p.decodeMs ?? 0;
      e2eOut += p.e2eOutputTokens ?? 0;
      e2eMs += p.e2eMs ?? 0;
      ftMs += p.firstTokenMs ?? 0;
      ftRec += p.firstTokenRecords ?? 0;
      durMs += p.durationMs ?? 0;
      durRec += p.durationRecords ?? 0;
      const cur = byAgent.get(row.agent) ?? { decodeOut: 0, decodeMs: 0, e2eOut: 0, e2eMs: 0, recs: 0 };
      cur.decodeOut += p.decodeOutputTokens ?? 0;
      cur.decodeMs += p.decodeMs ?? 0;
      cur.e2eOut += p.e2eOutputTokens ?? 0;
      cur.e2eMs += p.e2eMs ?? 0;
      cur.recs += (p.decodeRecords ?? 0) || (p.e2eRecords ?? 0);
      byAgent.set(row.agent, cur);
    }

    const decodeRate = decodeMs >= 1000 && decodeOut > 0 ? (decodeOut / decodeMs) * 1000 : null;
    const e2eRate = e2eMs >= 1000 && e2eOut > 0 ? (e2eOut / e2eMs) * 1000 : null;
    const primaryRate = e2eRate ?? decodeRate;
    const ttftAvg = ftRec > 0 ? ftMs / ftRec : null;
    const durAvg = durRec > 0 ? durMs / durRec : null;
    const cacheHitPct = inputTotal > 0 ? Math.round((cacheRead / inputTotal) * 100) : null;

    const agentSpeeds = [...byAgent.entries()]
      .map(([agent, stat]) => {
        const r = stat.e2eMs >= 1000 && stat.e2eOut > 0
          ? (stat.e2eOut / stat.e2eMs) * 1000
          : stat.decodeMs >= 1000 && stat.decodeOut > 0
            ? (stat.decodeOut / stat.decodeMs) * 1000
            : null;
        return { agent, rate: r };
      })
      .filter((x): x is { agent: string; rate: number } => x.rate !== null && x.rate > 0)
      .sort((a, b) => b.rate - a.rate);

    return { decodeRate, e2eRate, primaryRate, ttftAvg, durAvg, cacheHitPct, agentSpeeds, hasAny: primaryRate !== null || cacheHitPct !== null || durAvg !== null };
  }, [usage, config.agent, days]);

  const pick = (
    <Segmented
      size="compact"
      value={String(days)}
      aria-label="性能统计天数"
      onChange={value => changeWidgets((m, s) => m.update(s, config.key, { period: value }))}
      items={[{ value: "7", label: "7 天" }, { value: "14", label: "14 天" }, { value: "30", label: "30 天" }]}
    />
  );

  if (!view || !view.hasAny) {
    return frame(config, { title: "生成速度与延迟", meta: config.size === "s" ? null : pick }, <Empty text="最近暂无速度数据" />);
  }

  const speedPct = view.primaryRate !== null ? Math.min(100, Math.round((view.primaryRate / 120) * 100)) : null;
  const rings = [
    {
      key: "speed",
      value: speedPct,
      tone: widgetTone(config.color, 0, view.agentSpeeds[0]?.agent ?? "codex"),
      state: speedPct !== null ? "normal" as const : "unknown" as const,
      label: "输出速率 " + formatRateNum(view.primaryRate) + " tok/s",
    },
    ...(view.cacheHitPct !== null ? [{
      key: "cache",
      value: view.cacheHitPct,
      tone: widgetTone(config.color, 1, "antigravity"),
      state: "normal" as const,
      label: "缓存命中 " + view.cacheHitPct + "%",
    }] : []),
  ];

  const metrics = [
    { key: "decode", label: "持续速度", value: view.decodeRate !== null ? formatRateNum(view.decodeRate) + " tok/s" : "—", tone: widgetTone(config.color, 0, "codex") },
    { key: "ttft", label: "首字响应", value: formatDurationMs(view.ttftAvg), tone: widgetTone(config.color, 2, "claude") },
    { key: "cache", label: "缓存命中", value: view.cacheHitPct !== null ? view.cacheHitPct + "%" : "—", tone: widgetTone(config.color, 1, "antigravity") },
    { key: "dur", label: "平均耗时", value: formatDurationMs(view.durAvg) },
  ];

  const maxSpeed = view.agentSpeeds[0]?.rate || 1;
  return frame(
    config,
    { title: "生成速度与延迟", sub: config.size === "s" ? "近 " + days + " 天" : undefined, meta: config.size === "s" ? null : pick },
    config.size === "s" ? (
      <WidgetRingSummary
        rings={rings}
        centerValue={formatRateNum(view.primaryRate)}
        centerSub="tok/s"
        metrics={metrics.slice(0, 2)}
        aria-label="模型生成速度与首字延迟"
      />
    ) : (
      <>
        <WidgetRingSummary
          rings={rings}
          centerValue={formatRateNum(view.primaryRate)}
          centerSub={view.e2eRate !== null ? "生成 tok/s" : "持续 tok/s"}
          metrics={metrics}
          aria-label="模型生成速度与缓存命中双环"
        />
        {view.agentSpeeds.length ? (
          <WidgetRankBars
            aria-label="各 Agent 生成速度排行"
            items={view.agentSpeeds.slice(0, config.size === "l" ? 5 : 3).map((item, idx) => ({
              key: item.agent,
              lead: <AgentMark agent={item.agent} variant="icon" size={16} />,
              name: agentName(item.agent),
              value: formatRateNum(item.rate) + " tok/s",
              fraction: item.rate / maxSpeed,
              tone: widgetTone(config.color, idx, item.agent),
            }))}
          />
        ) : null}
      </>
    ),
  );
}

/** 模型用量排行: Apple Screen-Time proportional soft-filled rank bars + share strip. */
export function UsageModels({ config }: WidgetProps) {
  const usage = useUsage();
  const days = Number(config.period ?? "30");

  const view = useMemo(() => {
    if (!usage?.today) return null;
    const from = lastDays(usage.today, days)[0];
    const rows = scoped(usage.rows, config.agent).filter(row => row.date >= from);
    const map = new Map<string, { model: string; agent: string; tokens: number; cost: number | null }>();
    let total = 0;
    for (const row of rows) {
      total += row.totalTokens;
      const key = row.model || "未知模型";
      const cur = map.get(key) ?? { model: key, agent: row.agent, tokens: 0, cost: null };
      cur.tokens += row.totalTokens;
      if (row.estimatedCostUsd !== null) cur.cost = (cur.cost ?? 0) + row.estimatedCostUsd;
      map.set(key, cur);
    }
    const items = [...map.values()].sort((a, b) => b.tokens - a.tokens);
    return { items, total };
  }, [usage, config.agent, days]);

  const pick = (
    <Segmented
      size="compact"
      value={String(days)}
      aria-label="模型排行的统计天数"
      onChange={value => changeWidgets((m, s) => m.update(s, config.key, { period: value }))}
      items={[{ value: "7", label: "7 天" }, { value: "14", label: "14 天" }, { value: "30", label: "30 天" }]}
    />
  );

  if (!view || !view.items.length) {
    return frame(config, { title: "模型用量排行", meta: config.size === "s" ? null : pick }, <Empty text={"近 " + days + " 天没有模型用量记录"} />);
  }

  const limit = config.size === "s" ? 3 : config.size === "l" ? 7 : 5;
  const shown = view.items.slice(0, limit);
  const peak = shown[0]?.tokens || 1;

  return frame(
    config,
    {
      title: "模型用量排行",
      sub: config.size === "s" ? "近 " + days + " 天" : undefined,
      meta: config.size === "s" ? null : pick,
    },
    <>
      <WidgetShares
        aria-label="模型 Token 占比"
        segments={shown.map((item, idx) => ({
          key: item.model,
          value: item.tokens,
          tone: widgetTone(config.color, idx, item.agent),
          label: item.model + " " + short(item.tokens),
        }))}
      />
      <WidgetRankBars
        aria-label="热门模型用量排行"
        items={shown.map((item, idx) => ({
          key: item.model,
          lead: <AgentMark agent={item.agent} variant="icon" size={16} />,
          name: item.model,
          value: short(item.tokens),
          share: percent(item.tokens, view.total),
          fraction: item.tokens / peak,
          tone: widgetTone(config.color, idx, item.agent),
        }))}
      />
    </>,
  );
}

/** 积分与余额: Unified overview of credit packages & cash balances across all providers. */
export function QuotaWallets({ config }: WidgetProps) {
  const { host, grid } = useWidgetQuota();
  const m = host.model;

  const view = useMemo(() => {
    const entries: {
      key: string;
      agent: string;
      name: string;
      unit: string;
      amountNum: number;
      amountText: string;
      shareNum: number;
      warn: boolean;
      sub: string;
    }[] = [];

    for (const card of grid.shown) {
      if (config.agent !== "all" && card.item.agent !== config.agent) continue;
      const quota = card.item.quota;
      if (!quota) continue;
      const body = m.bodyView(card.item, false);
      if (body.kind !== "wallet" && body.kind !== "money-rows") continue;
      const name = m.displayName(card.key, card.capability.name) + (card.many && card.item.alias ? " · " + card.item.alias : "");
      if (body.kind === "wallet" && body.total) {
        const item = body.total.item;
        const num = Number(item.remaining);
        const isCurrency = item.unit === "currency";
        const valText = item.state === "unlimited"
          ? "无限"
          : m.remainingText(item);
        entries.push({
          key: card.key,
          agent: card.item.agent,
          name,
          unit: isCurrency ? (item.currency || "USD") : "credits",
          amountNum: Number.isFinite(num) ? Math.max(0, num) : 0,
          amountText: valText,
          shareNum: Number.isFinite(num) && num > 0 ? num : 0,
          warn: card.warn || item.state === "exhausted",
          sub: card.warn ? "需处理" : item.state === "exhausted" ? "已用尽" : (body.sum?.reported?.length ? body.sum.reported.length + " 个包" : "余额"),
        });
      } else if (body.kind === "money-rows" && body.rows?.length) {
        const bodyRows = body.rows;
        const first = bodyRows[0].item;
        const num = Number(first.remaining);
        entries.push({
          key: card.key,
          agent: card.item.agent,
          name,
          unit: first.currency || first.unit || "credits",
          amountNum: Number.isFinite(num) ? Math.max(0, num) : 0,
          amountText: m.remainingText(first),
          shareNum: Number.isFinite(num) && num > 0 ? num : 0,
          warn: card.warn || first.state === "exhausted",
          sub: bodyRows.length + " 项",
        });
      }
    }
    const totalCredits = entries.filter(e => e.unit === "credits").reduce((s, e) => s + e.amountNum, 0);
    const maxByUnit = new Map<string, number>();
    for (const entry of entries) {
      maxByUnit.set(entry.unit, Math.max(maxByUnit.get(entry.unit) ?? 0, entry.shareNum));
    }
    const normalized = entries.map(entry => {
      const unitPeak = maxByUnit.get(entry.unit) || 0;
      const positive = entry.shareNum > 0 && unitPeak > 0;
      const ratio = positive ? entry.shareNum / unitPeak : 0;
      return { ...entry, positive, ratio, segWeight: positive ? Math.max(0.12, ratio) : 0 };
    });
    const positiveSegments = normalized.filter(entry => entry.positive);
    return { entries: normalized, positiveSegments, totalCredits };
  }, [grid, m, config.agent]);

  if (!view.entries.length) {
    return frame(config, { title: "积分与余额" }, <Empty text="还没有连接积分包或余额类账号（如 WorkBuddy、DeepSeek）" />);
  }

  return frame(
    config,
    {
      title: "积分与余额",
      sub: view.entries.length + " 个账户",
      accent: view.entries[0]?.agent,
      meta: view.totalCredits > 0 ? <WidgetPill>{Math.round(view.totalCredits).toLocaleString()} 积分</WidgetPill> : null,
    },
    <>
      {view.positiveSegments.length > 0 ? (
        <WidgetShares
          tall={config.size !== "s"}
          aria-label="积分与余额分布"
          segments={view.positiveSegments.map((entry, idx) => ({
            key: entry.key,
            value: entry.segWeight,
            tone: entry.warn ? "warn" : widgetTone(config.color, idx, entry.agent),
            label: entry.name + " " + entry.amountText,
          }))}
        />
      ) : null}
      <WidgetRankBars
        aria-label="各账户积分与余额"
        items={view.entries.slice(0, config.size === "l" ? 6 : config.size === "s" ? 2 : 4).map((entry, idx) => ({
          key: entry.key,
          lead: <AgentMark agent={entry.agent} variant="icon" size={16} />,
          name: entry.name,
          value: entry.amountText,
          share: entry.sub,
          fraction: entry.ratio,
          tone: entry.warn ? "warn" : widgetTone(config.color, idx, entry.agent),
        }))}
      />
    </>,
  );
}

/** 预算与待处理: Month-pace marker track + budget breakdown & unacknowledged attention items. */
export function CostBudgets({ config }: WidgetProps) {
  const { host, version: insightsVersion } = useWidgetInsights();
  const usage = useUsage();
  const openCost = () => showView("cost");
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开费用与预算" onClick={openCost} />;

  const view = useMemo(() => {
    const wb = host?.get().view ?? null;
    const budgets = wb?.budgetOverview?.budgets ?? [];
    const attention = (host?.items() ?? []).filter(item => !item.acknowledged);
    const today = usage?.today ?? wb?.today ?? null;
    let paceFraction: number | null = null;
    if (today && today.length >= 10) {
      const y = Number(today.slice(0, 4)), mo = Number(today.slice(5, 7)), d = Number(today.slice(8, 10));
      if (Number.isFinite(y) && Number.isFinite(mo) && Number.isFinite(d)) {
        const daysInMonth = new Date(y, mo, 0).getDate();
        if (daysInMonth > 0) paceFraction = d / daysInMonth;
      }
    }
    const primary = budgets.find(b => b.limitUsd !== null && b.limitUsd > 0) ?? budgets[0] ?? null;
    return { budgets, primary, attention, paceFraction };
  }, [host, insightsVersion, usage?.today]);

  if (!view.primary && !view.attention.length) {
    return frame(config, { title: "预算与提醒", meta: openBtn }, <Empty text="暂未设置预算，也没有待处理提醒" />);
  }

  const p = view.primary;
  const spent = p?.total.lower ?? 0;
  const limit = p?.limitUsd ?? null;
  const fraction = limit && limit > 0 ? spent / limit : 0;
  const overPace = limit && limit > 0 && view.paceFraction !== null ? fraction > view.paceFraction + 0.08 : false;

  const rows: DetailRow[] = [
    ...view.budgets.slice(0, 3).map(row => ({
      key: "b-" + row.scope + "-" + row.period + "-" + (row.projectName ?? ""),
      tone: row.state === "exceeded" ? "warn" as ChartTone : widgetTone(config.color, 0, "codex"),
      name: host ? host.format.budgetName(row) : (row.projectLabel || "总预算"),
      value: money(row.total.lower) + (row.limitUsd !== null ? " / " + money(row.limitUsd) : ""),
    })),
    ...view.attention.slice(0, config.size === "l" ? 4 : 2).map(item => ({
      key: "a-" + item.id,
      tone: "warn" as ChartTone,
      name: item.title || item.what,
      value: item.kindLabel,
    })),
  ];

  return frame(
    config,
    {
      title: "预算与提醒",
      meta: view.attention.length > 0 ? <WidgetPill tone="warn">{view.attention.length} 项提醒</WidgetPill> : openBtn,
    },
    <>
      {p && limit !== null && limit > 0 ? (
        <>
          <div className="flex items-baseline justify-between gap-2">
            <WidgetFigure size={config.size === "s" ? "md" : "lg"} value={money(spent)} after={"/ " + money(limit)} />
            <span className="text-caption font-semibold tabular-nums text-muted-foreground">{Math.round(fraction * 100)}%</span>
          </div>
          <WidgetBudgetTrack
            fraction={fraction}
            paceFraction={p.period === "monthly" ? view.paceFraction : null}
            tone={widgetTone(config.color, 0, "codex")}
            warn={overPace || fraction >= 0.9}
            leftLabel={p.remainingUsd !== null ? "剩余 " + money(Math.max(0, p.remainingUsd)) : undefined}
            rightLabel={p.period === "monthly" && view.paceFraction !== null ? "时间进度 " + Math.round(view.paceFraction * 100) + "%" : undefined}
            aria-label="预算消耗与时间进度对比"
          />
        </>
      ) : null}
      {config.size !== "s" && rows.length ? <WidgetDetails rows={rows} aria-label="预算与告警明细" /> : null}
    </>,
  );
}

/** Agent 健康与更新: Crisp status pulse matrix + CLI upgrade & source health tiles. */
export function AgentsHealth({ config }: WidgetProps) {
  const { host: sourcesHost, version: sourcesVersion } = useWidgetSources();
  const usage = useUsage();
  const openSources = () => showView("sources");
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开 Agent 管理" onClick={openSources} />;

  const view = useMemo(() => {
    const statuses = usage?.sources ?? sourcesHost?.get().statuses ?? [];
    const installerRows = sourcesHost?.installers().snapshot?.rows ?? [];
    const byAgent = new Map<string, { agent: string; status: string; records: number; error: string | null; update: boolean; version: string | null; latest: string | null }>();

    for (const s of statuses) {
      const sessionOnly = s.status === "error" && (s.errors?.length ?? 0) > 0 && s.errors!.every(err => err === "USAGE_UNREPORTED");
      byAgent.set(s.agent, {
        agent: s.agent,
        status: sessionOnly ? "session-only" : s.status,
        records: s.observedRecords ?? 0,
        error: sessionOnly ? null : (s.errors?.[0] ?? null),
        update: false,
        version: null,
        latest: null,
      });
    }
    for (const row of installerRows) {
      const cur = byAgent.get(row.agent) ?? {
        agent: row.agent,
        status: row.state === "installed" ? "verified" : "not-detected",
        records: 0,
        error: null,
        update: false,
        version: null,
        latest: null,
      };
      cur.update = Boolean(row.updateAvailable);
      cur.version = row.version ?? cur.version;
      cur.latest = row.latest ?? cur.latest;
      byAgent.set(row.agent, cur);
    }

    const list = [...byAgent.values()].filter(x => config.agent === "all" || x.agent === config.agent);
    const active = list.filter(x => x.status !== "not-detected" || x.version !== null);
    const healthy = active.filter(x => x.status !== "error").length;
    const errors = active.filter(x => x.status === "error");
    const upgrades = active.filter(x => x.update);
    return { active, healthy, errors, upgrades };
  }, [usage?.sources, sourcesHost, sourcesVersion, config.agent]);

  if (!view.active.length) {
    return frame(config, { title: "Agent 健康与更新", meta: openBtn }, <Empty text="尚未检测到已安装的本地 AI Agent" />);
  }

  const tiles = [
    { key: "ok", label: "正常", value: String(view.healthy), unit: "个", tone: widgetTone(config.color, 1, "antigravity") },
    { key: "upg", label: "可升级", value: String(view.upgrades.length), unit: "个", tone: widgetTone(config.color, 0, "codex") },
    ...(config.size !== "s" ? [
      { key: "err", label: "异常", value: String(view.errors.length), unit: "个", tone: "warn" as ChartTone, warn: view.errors.length > 0 },
      { key: "all", label: "已检测到", value: String(view.active.length), unit: "个", tone: widgetTone(config.color, 2, "claude") },
    ] : []),
  ];

  const cells = view.active.map((item, idx) => ({
    key: item.agent,
    state: item.status === "error"
      ? "warn" as const
      : item.update
        ? "stale" as const
        : item.records > 0 || item.status === "verified"
          ? "ok" as const
          : "idle" as const,
    tip: agentName(item.agent)
      + (item.version ? " v" + item.version : "")
      + (item.update && item.latest ? " → 可升至 " + item.latest : "")
      + (item.error ? " · 异常" : item.records > 0 ? " · " + item.records + " 条记录" : " · 已就绪"),
    tone: widgetTone(config.color, idx, item.agent),
  }));

  const detailRows: DetailRow[] = [
    ...view.errors.map(item => ({
      key: "err-" + item.agent,
      lead: <AgentMark agent={item.agent} variant="icon" size={16} />,
      name: agentName(item.agent),
      value: "读取异常",
      tone: "warn" as ChartTone,
    })),
    ...view.upgrades.slice(0, 3).map(item => ({
      key: "upg-" + item.agent,
      lead: <AgentMark agent={item.agent} variant="icon" size={16} />,
      name: agentName(item.agent),
      value: (item.version ?? "") + " → " + (item.latest ?? "新版"),
    })),
  ];

  return frame(
    config,
    {
      title: "Agent 健康与更新",
      sub: view.active.length + " 个活跃",
      meta: view.upgrades.length > 0
        ? <WidgetPill>{view.upgrades.length} 个可升级</WidgetPill>
        : view.errors.length > 0
          ? <WidgetPill tone="warn">{view.errors.length} 异常</WidgetPill>
          : openBtn,
    },
    <>
      <WidgetDotMatrix cells={cells} aria-label="本地 Agent 健康矩阵" />
      <WidgetTileGrid tiles={tiles} aria-label="Agent 运行与升级统计" />
      {config.size !== "s" && detailRows.length ? <WidgetDetails rows={detailRows} aria-label="异常与可升级列表" /> : null}
    </>,
  );
}
