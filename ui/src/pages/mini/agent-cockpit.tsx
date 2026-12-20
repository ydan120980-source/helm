import { useEffect, useMemo, useRef, useState } from "react";
import { IconChevronLeft, IconChevronRight } from "@tabler/icons-react";
import { AgentMark } from "@ui/kit/agent-mark";
import { Button, IconButton, Segmented } from "@ui/kit/core-controls";
import {
  MiniActivityHeatmap,
  MiniCostBars,
  MiniEyeToggle,
  MiniFigure,
  MiniQuotaBar,
  type MiniCostBarPoint,
  type MiniHeatmapMode,
} from "@ui/kit/mini-shell";
import type { MiniQuotaRow, MiniUsageSummary } from "@ui/data/mini-host";
import {
  agentDisplayName,
  cleanGroupAlias,
  creditUnitSuffix,
  formatAmount,
  formatExpiryDate,
  formatMiniTokens,
  formatMiniUsd,
  formatResetCountdown,
  formatShortClockOrDate,
  isCreditOrBalanceRow,
  localizeWindowLabel,
  localTodayIso,
  pickAccountPercentRows,
  shiftIsoDate,
} from "./format";

interface AccountBucket {
  id: string;
  label: string;
  plan: string | null;
  status: "ok" | "warn";
  percentRows: MiniQuotaRow[];
  creditRows: MiniQuotaRow[];
}

export function AgentCockpit({
  agent,
  initialAccountId,
  rows,
  usage,
  measure,
  dockPins,
  nowMs,
  onToggleDockPin,
  onOpenConnect,
  onOpenQuota,
}: {
  agent: string;
  initialAccountId?: string | null;
  rows: MiniQuotaRow[];
  usage: MiniUsageSummary | null;
  measure: "remaining" | "used";
  dockPins: string[];
  nowMs: number;
  onToggleDockPin: (key: string) => void;
  onOpenConnect: () => void;
  onOpenQuota: () => void;
}) {
  const [heatMode, setHeatMode] = useState<MiniHeatmapMode>("daily");
  const [hoveredCost, setHoveredCost] = useState<string | null>(null);

  const agentRows = useMemo(() => rows.filter(r => r.agent === agent), [rows, agent]);
  const displayName = agentRows[0]?.agentName || agentDisplayName(agent);

  const accounts = useMemo<AccountBucket[]>(() => {
    const map = new Map<string, AccountBucket>();
    for (const row of agentRows) {
      let bucket = map.get(row.account);
      if (!bucket) {
        const clean = cleanGroupAlias(row.agent, row.agentName, row.alias);
        bucket = {
          id: row.account,
          label: clean || "",
          plan: row.plan?.trim() || null,
          status: row.status === "warn" ? "warn" : "ok",
          percentRows: [],
          creditRows: [],
        };
        map.set(row.account, bucket);
      }
      if (isCreditOrBalanceRow(row)) {
        bucket.creditRows.push(row);
      } else {
        bucket.percentRows.push(row);
      }
      if (!bucket.plan && row.plan?.trim()) bucket.plan = row.plan.trim();
      if (row.status === "warn") bucket.status = "warn";
    }
    const list = [...map.values()];
    if (list.length === 1) {
      if (!list[0].label) list[0].label = displayName;
    } else {
      list.forEach((b, idx) => {
        if (!b.label) b.label = `账号 ${idx + 1}`;
      });
    }
    return list;
  }, [agentRows, displayName]);

  const [selectedAccountId, setSelectedAccountId] = useState<string>(() => initialAccountId ?? "");
  const appliedInitialRef = useRef<string | null>(null);
  useEffect(() => {
    if (!accounts.length) {
      setSelectedAccountId("");
      return;
    }
    if (
      initialAccountId &&
      initialAccountId !== appliedInitialRef.current &&
      accounts.some(a => a.id === initialAccountId)
    ) {
      appliedInitialRef.current = initialAccountId;
      setSelectedAccountId(initialAccountId);
      return;
    }
    if (!accounts.some(a => a.id === selectedAccountId)) {
      setSelectedAccountId(accounts[0].id);
    }
  }, [accounts, initialAccountId, selectedAccountId]);

  const activeIndex = Math.max(0, accounts.findIndex(a => a.id === selectedAccountId));
  const activeAccount = accounts[activeIndex] ?? null;

  // Usage aggregation scoped strictly to this Agent
  const stats = useMemo(() => {
    const today = usage?.today ?? localTodayIso(nowMs);
    const agentDaily = (usage?.daily ?? []).filter(r => r.agent === agent);
    const day30Start = shiftIsoDate(today, -29);
    const day24Start = shiftIsoDate(today, -23);
    const heatStart = shiftIsoDate(today, -(32 * 7 - 1));

    let todayTokens = 0;
    let d30Tokens = 0;
    let windowTokens = 0;
    let todayCost: number | null = null;
    let d30Cost: number | null = null;
    const costByDate = new Map<string, { cost: number; tokens: number }>();

    for (const r of agentDaily) {
      const tok = r.totalTokens ?? 0;
      const usd = r.estimatedCostUsd;
      if (r.date >= heatStart && r.date <= today) {
        windowTokens += tok;
      }
      if (r.date === today) {
        todayTokens += tok;
        if (usd !== null && usd !== undefined && Number.isFinite(usd)) {
          todayCost = (todayCost ?? 0) + usd;
        }
      }
      if (r.date >= day30Start && r.date <= today) {
        d30Tokens += tok;
        if (usd !== null && usd !== undefined && Number.isFinite(usd)) {
          d30Cost = (d30Cost ?? 0) + usd;
        }
      }
      if (r.date >= day24Start && r.date <= today) {
        const cur = costByDate.get(r.date) ?? { cost: 0, tokens: 0 };
        cur.tokens += tok;
        if (usd !== null && usd !== undefined && Number.isFinite(usd)) cur.cost += usd;
        costByDate.set(r.date, cur);
      }
    }

    const fromAllTime = usage?.allTimeByAgent?.[agent]?.totalTokens;
    const summedDaily = agentDaily.reduce((s, r) => s + (r.totalTokens ?? 0), 0);
    const cumulativeTokens = fromAllTime !== undefined ? Math.max(fromAllTime, summedDaily) : summedDaily;
    const cumulativeBase = Math.max(0, cumulativeTokens - windowTokens);

    // 24-day cost/token sparkline bars
    const hasAnyCost = [...costByDate.values()].some(v => v.cost > 0);
    const bars: MiniCostBarPoint[] = [];
    for (let i = 23; i >= 0; i -= 1) {
      const iso = shiftIsoDate(today, -i);
      const bucket = costByDate.get(iso);
      const val = hasAnyCost ? (bucket?.cost ?? 0) : (bucket?.tokens ?? 0);
      const md = `${Number(iso.slice(5, 7))}/${Number(iso.slice(8, 10))}`;
      const detail = bucket && bucket.tokens > 0
        ? `${md} · ${bucket.cost > 0 ? formatMiniUsd(bucket.cost) + " · " : ""}${formatMiniTokens(bucket.tokens)}`
        : `${md} · 无记录`;
      bars.push({ key: iso, label: md, value: val, detail });
    }

    const heatDaily = agentDaily.map(r => ({ date: r.date, totalTokens: r.totalTokens ?? 0 }));
    return {
      today,
      todayTokens,
      d30Tokens,
      cumulativeTokens,
      cumulativeBase,
      todayCost,
      d30Cost,
      hasAnyCost,
      bars,
      heatDaily,
    };
  }, [usage, agent, nowMs]);

  // Quota display breakdown for the active account (shared dedup helper matches QuotaTab overview)
  const { primary: primaryPercent, secondary: secondaryPercent, secondaryLabel } = pickAccountPercentRows(
    activeAccount?.percentRows ?? [],
  );
  const primaryCredit = activeAccount?.creditRows[0] ?? null;

  const pctValue = (row: MiniQuotaRow) => {
    const rem = Math.max(0, Math.min(100, Math.round(row.remaining)));
    return measure === "used" ? 100 - rem : rem;
  };

  const primaryLow = Boolean(primaryPercent && primaryPercent.fresh && primaryPercent.remaining < 20);
  const secondaryLow = Boolean(secondaryPercent && secondaryPercent.fresh && secondaryPercent.remaining < 20);

  const soonestIso = primaryPercent?.resetsAt || secondaryPercent?.resetsAt || primaryCredit?.resetsAt || primaryCredit?.expiresAt || null;
  const resetCaption = primaryPercent?.resetsAt
    ? formatResetCountdown(primaryPercent.resetsAt, nowMs)
    : primaryCredit?.expiresAt
      ? formatExpiryDate(primaryCredit.expiresAt)
      : primaryCredit?.resetsAt
        ? formatResetCountdown(primaryCredit.resetsAt, nowMs)
        : "";

  const pinTargetRow = primaryPercent ?? null;
  const isPinnedToDock = Boolean(pinTargetRow && dockPins.includes(pinTargetRow.key));
  const isSecondaryPinned = Boolean(secondaryPercent && dockPins.includes(secondaryPercent.key));

  const creditHasCap = Boolean(
    primaryCredit && primaryCredit.totalAmount != null && Number.isFinite(primaryCredit.totalAmount) && primaryCredit.totalAmount > 0,
  );
  const creditShownVal = primaryCredit
    ? measure === "used" && creditHasCap
      ? (primaryCredit.usedAmount ?? Math.max(0, (primaryCredit.totalAmount ?? 0) - (primaryCredit.remainingAmount ?? 0)))
      : (primaryCredit.remainingAmount ?? 0)
    : 0;
  const creditValStr = primaryCredit ? formatAmount(creditShownVal, primaryCredit.unit, primaryCredit.currency) : "";
  const creditTotalStr = primaryCredit && creditHasCap
    ? formatAmount(primaryCredit.totalAmount ?? 0, primaryCredit.unit, primaryCredit.currency)
    : null;
  const creditSuffix = primaryCredit ? creditUnitSuffix(primaryCredit.unit, primaryCredit.currency) : "";
  const creditLow = Boolean(primaryCredit && primaryCredit.fresh && creditHasCap && primaryCredit.remaining < 20);

  const d30CostMuted = stats.d30Tokens === 0 || stats.d30Cost === null;
  const d30CostText = stats.d30Tokens === 0 ? "—" : formatMiniUsd(stats.d30Cost);
  const todayCostMuted = stats.todayTokens === 0 || stats.todayCost === null;
  const todayCostText = stats.todayTokens === 0 ? "—" : formatMiniUsd(stats.todayCost);
  const tokenFallbackTrend = !stats.hasAnyCost && stats.d30Tokens > 0;
  const costSectionTitle = tokenFallbackTrend ? "用量趋势" : "成本估算";
  const costDefaultSub = stats.d30Tokens === 0
    ? "暂无记录"
    : tokenFallbackTrend
      ? "近 24 天 Token"
      : "近 30 天";

  const statusText = !activeAccount
    ? "仅本地"
    : activeAccount.status === "warn"
      ? "需处理"
      : (primaryPercent ? primaryPercent.fresh : primaryCredit?.fresh ?? true)
        ? "正常"
        : "待刷新";
  const statusTone = statusText === "正常" ? "ok" : statusText === "仅本地" ? "muted" : "warn";

  const stepAccount = (delta: number) => {
    if (accounts.length <= 1) return;
    const nextIdx = (activeIndex + delta + accounts.length) % accounts.length;
    setSelectedAccountId(accounts[nextIdx].id);
  };

  return (
    <div className="mini-a1-cockpit" data-mini-cockpit={agent}>
      {/* Top Asymmetric Split: Borderless Quota+KPIs on Left, Soft Elevated Account Card on Right */}
      <div className="mini-a1-split">
        <div className="mini-a1-hero-left">
          <div className="mini-a1-agent-head">
            <span className="mini-a1-agent-id">
              <AgentMark agent={agent} variant="icon" size={16} />
              <span>{displayName}</span>
            </span>
            {resetCaption ? <span className="mini-a1-reset-note">{resetCaption}</span> : null}
          </div>

          {primaryPercent ? (
            <div className="mini-a1-quota-block">
              <div className="mini-a1-quota-readout">
                <span className="mini-a1-hero-num-wrap">
                  <span className="mini-a1-hero-num" data-low={primaryLow ? "true" : undefined}>
                    <MiniFigure
                      text={primaryPercent.fresh ? `${pctValue(primaryPercent)}%` : "待刷新"}
                    />
                  </span>
                  <span className="mini-a1-hero-unit">
                    {localizeWindowLabel(primaryPercent.window)}
                    {measure === "used" ? "已用" : "剩余"}
                  </span>
                </span>
                {secondaryPercent ? (
                  <span className="mini-a1-secondary-wrap">
                    <span className="mini-a1-secondary-stat">
                      {secondaryLabel}{" "}
                      <b className="mini-a1-secondary-val" data-low={secondaryLow ? "true" : undefined}>
                        {secondaryPercent.fresh ? `${pctValue(secondaryPercent)}%` : "待刷新"}
                      </b>
                    </span>
                    <MiniEyeToggle
                      pinned={isSecondaryPinned}
                      label={isSecondaryPinned
                        ? `从任务栏额度条移除 ${secondaryLabel}`
                        : `固定 ${secondaryLabel} 到任务栏额度条`}
                      onClick={() => onToggleDockPin(secondaryPercent.key)}
                    />
                  </span>
                ) : (
                  <span className="mini-a1-secondary-stat">
                    {!primaryPercent.fresh
                      ? "数据待刷新"
                      : measure === "used"
                        ? `剩余 ${Math.max(0, Math.min(100, Math.round(primaryPercent.remaining)))}%`
                        : `已用 ${Math.max(0, Math.min(100, 100 - Math.round(primaryPercent.remaining)))}%`}
                  </span>
                )}
              </div>

              <div className="mini-a1-bars-stack">
                <MiniQuotaBar
                  percent={primaryPercent.fresh ? pctValue(primaryPercent) : null}
                  tone={primaryLow ? "warn" : "ok"}
                  size="primary"
                  hatched={!primaryPercent.fresh}
                  ariaLabel={`${displayName} ${localizeWindowLabel(primaryPercent.window)}`}
                />
                {secondaryPercent ? (
                  <MiniQuotaBar
                    percent={secondaryPercent.fresh ? pctValue(secondaryPercent) : null}
                    tone={secondaryLow ? "warn" : "secondary"}
                    size="slim"
                    hatched={!secondaryPercent.fresh}
                    ariaLabel={`${displayName} ${localizeWindowLabel(secondaryPercent.window)}`}
                  />
                ) : null}
              </div>
            </div>
          ) : primaryCredit ? (
            <div className="mini-a1-credit-hero" data-mini-credit-hero="">
              <span className="mini-a1-hero-num-wrap">
                <span className="mini-a1-hero-num" data-low={creditLow ? "true" : undefined}>
                  <MiniFigure text={creditValStr} />
                </span>
                {creditTotalStr ? (
                  <span className="mini-a1-hero-unit">
                    / {creditTotalStr}
                    {creditSuffix} · {measure === "used" ? "已用" : "剩余"}
                  </span>
                ) : (
                  <span className="mini-a1-hero-unit">
                    {creditSuffix.trim() || "账户余额"}
                  </span>
                )}
              </span>
              <span className="mini-a1-credit-hero-sub">
                {[
                  primaryCredit.poolLabel || localizeWindowLabel(primaryCredit.window),
                  primaryCredit.packCount && primaryCredit.packCount > 1 ? `共 ${primaryCredit.packCount} 个包` : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            </div>
          ) : (
            <div className="mini-a1-usage-only">
              <span className="mini-a1-usage-only-title">仅记录本地用量</span>
              <Button variant="ghost" size="compact" onClick={onOpenConnect}>
                连接额度
              </Button>
            </div>
          )}

          {/* 3 Clean Aligned Token KPIs — ZERO vertical divider hairlines */}
          <div className="mini-a1-kpis" data-mini-a1-kpis="">
            <div className="mini-a1-kpi">
              <span className="mini-a1-kpi-label">近 1 天</span>
              <span className="mini-a1-kpi-val">
                <MiniFigure text={formatMiniTokens(stats.todayTokens)} />
              </span>
            </div>
            <div className="mini-a1-kpi">
              <span className="mini-a1-kpi-label">30 天</span>
              <span className="mini-a1-kpi-val">
                <MiniFigure text={formatMiniTokens(stats.d30Tokens)} />
              </span>
            </div>
            <div className="mini-a1-kpi">
              <span className="mini-a1-kpi-label">累计</span>
              <span className="mini-a1-kpi-val">
                <MiniFigure text={formatMiniTokens(stats.cumulativeTokens)} />
              </span>
            </div>
          </div>
        </div>

        {/* Right: Single Softly Elevated Account Card */}
        <aside className="mini-a1-account-card" data-mini-account-card="" aria-label="账户状态">
          <div className="mini-a1-acct-top">
            <div className="mini-a1-acct-head">
              <span className="mini-a1-acct-kicker">账户</span>
              <span className="mini-a1-acct-badges">
                {activeAccount?.plan ? <span className="mini-a1-plan-pill">{activeAccount.plan}</span> : null}
                {pinTargetRow ? (
                  <MiniEyeToggle
                    pinned={isPinnedToDock}
                    tipAlign="end"
                    label={isPinnedToDock
                      ? `从任务栏额度条移除 ${localizeWindowLabel(pinTargetRow.window)}`
                      : `固定 ${localizeWindowLabel(pinTargetRow.window)} 到任务栏额度条`}
                    onClick={() => onToggleDockPin(pinTargetRow.key)}
                  />
                ) : null}
              </span>
            </div>

            {accounts.length === 2 ? (
              <div className="mini-seg-acct" data-mini-account-switcher="">
                <Segmented
                  size="compact"
                  value={activeAccount?.id ?? accounts[0].id}
                  onChange={setSelectedAccountId}
                  aria-label="切换账号"
                  items={accounts.map(acc => ({ value: acc.id, label: acc.label }))}
                />
              </div>
            ) : accounts.length >= 3 ? (
              <div className="mini-a1-acct-stepper" data-mini-account-switcher="">
                <IconButton
                  icon={IconChevronLeft}
                  size="compact"
                  label="上一个账号"
                  onClick={() => stepAccount(-1)}
                />
                <span className="mini-a1-acct-stepper-label" title={activeAccount?.label}>
                  <span className="mini-a1-acct-stepper-name">{activeAccount?.label}</span>
                  <span className="mini-a1-acct-stepper-idx">
                    {activeIndex + 1}/{accounts.length}
                  </span>
                </span>
                <IconButton
                  icon={IconChevronRight}
                  size="compact"
                  label="下一个账号"
                  onClick={() => stepAccount(1)}
                />
              </div>
            ) : (
              <button
                type="button"
                className="mini-a1-acct-name"
                onClick={onOpenQuota}
                title="在主窗口查看额度详情"
              >
                {activeAccount ? activeAccount.label : displayName}
              </button>
            )}
          </div>

          <div className="mini-a1-acct-facts">
            <div className="mini-a1-fact-row">
              <span className="mini-a1-fact-label">状态</span>
              <span className="mini-a1-fact-val" data-status={statusTone}>
                <i className="mini-a1-status-dot" data-status={statusTone} aria-hidden="true" />
                {statusText}
              </span>
            </div>
            <div className="mini-a1-fact-row">
              <span className="mini-a1-fact-label">{primaryCredit?.expiresAt && !primaryPercent ? "到期" : "下次恢复"}</span>
              <span className="mini-a1-fact-val">{formatShortClockOrDate(soonestIso, nowMs)}</span>
            </div>
          </div>
        </aside>
      </div>

      {/* Middle Band (Borderless): Header + Inline Hover Readout above 30-Day Cost, Sparkline Bars & 1-Day Cost */}
      <section className="mini-a1-cost-section" data-mini-cost-band="" aria-label={costSectionTitle}>
        <div className="mini-a1-cost-head">
          <span className="mini-a1-cost-label">{costSectionTitle}</span>
          {hoveredCost ? (
            <span className="mini-a1-cost-readout" data-mini-cost-readout="">
              {hoveredCost}
            </span>
          ) : (
            <span className="mini-a1-cost-label">近 1 天</span>
          )}
        </div>
        <div className="mini-a1-cost-band">
          <div className="mini-a1-cost-col">
            <span className="mini-a1-cost-fig" data-muted={d30CostMuted ? "true" : undefined}>
              <MiniFigure text={d30CostText} />
            </span>
            <span className="mini-a1-cost-sub">{costDefaultSub}</span>
          </div>

          <MiniCostBars
            bars={stats.bars}
            ariaLabel={`${displayName} 近 24 天用量与费用趋势`}
            onHoverChange={setHoveredCost}
          />

          <div className="mini-a1-cost-col is-right">
            <span className="mini-a1-cost-fig" data-muted={todayCostMuted ? "true" : undefined}>
              <MiniFigure text={todayCostText} />
            </span>
            <span className="mini-a1-cost-sub">{stats.todayTokens === 0 ? "无记录" : "估算值"}</span>
          </div>
        </div>
      </section>

      {/* Bottom Band (Borderless): Refined Left-Feathered Square-Tile Activity Heatmap */}
      <MiniActivityHeatmap
        daily={stats.heatDaily}
        today={stats.today}
        mode={heatMode}
        onModeChange={setHeatMode}
        weeks={32}
        cumulativeBase={stats.cumulativeBase}
        title="Token 活动"
        formatTokens={formatMiniTokens}
      />
    </div>
  );
}
