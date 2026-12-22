import { useMemo } from "react";
import { AgentMark } from "@ui/kit/agent-mark";
import { Button, Segmented } from "@ui/kit/core-controls";
import { EmptyState } from "@ui/kit/core-surfaces";
import {
  MiniEyeToggle,
  MiniFigure,
  MiniInteractiveRow,
  MiniQuotaBar,
} from "@ui/kit/mini-shell";
import type { MiniQuotaRow, MiniUsageSummary } from "@ui/data/mini-host";
import {
  cleanGroupAlias,
  creditUnitSuffix,
  formatAmount,
  formatExpiryDate,
  formatMiniTokens,
  formatMiniUsd,
  formatShortResetText,
  isCreditOrBalanceRow,
  localizeWindowLabel,
  localTodayIso,
  pickAccountPercentRows,
  shiftIsoDate,
} from "./format";

interface OverviewPercentAccount {
  accountKey: string;
  agent: string;
  agentName: string;
  alias: string | null;
  percentRows: MiniQuotaRow[];
}

/** Clean typographic card for credit/balance agents (WorkBuddy / Qoder / DeepSeek) — zero progress bars, zero 剩余 xx%. */
export function CreditBalanceRowView({
  row,
  measure,
  disambiguate = false,
  onOpenAgent,
}: {
  row: MiniQuotaRow;
  measure: "remaining" | "used";
  disambiguate?: boolean;
  onOpenAgent: (agent: string, accountId?: string) => void;
}) {
  const hasCap = row.totalAmount != null && Number.isFinite(row.totalAmount) && row.totalAmount > 0;
  const remVal = row.remainingAmount ?? 0;
  const shownVal = measure === "used" && hasCap
    ? (row.usedAmount ?? Math.max(0, (row.totalAmount ?? 0) - remVal))
    : remVal;
  const suffix = creditUnitSuffix(row.unit, row.currency);
  const valStr = formatAmount(shownVal, row.unit, row.currency);
  const totalStr = hasCap ? formatAmount(row.totalAmount ?? 0, row.unit, row.currency) : null;
  const low = row.fresh && hasCap && row.remaining < 20;
  const cleanAlias = cleanGroupAlias(row.agent, row.agentName, row.alias);
  const poolTitle = row.poolLabel?.trim() || localizeWindowLabel(row.window) || "";
  const headerSub = cleanAlias || (disambiguate && poolTitle && poolTitle !== row.agentName ? poolTitle : "");

  const fullMetaNote = row.unit === "currency"
    ? (row.poolLabel || localizeWindowLabel(row.window) || "账户余额")
    : (formatExpiryDate(row.expiresAt) || row.poolLabel || localizeWindowLabel(row.window) || "");
  const shortMeta = row.unit === "currency"
    ? fullMetaNote.split(" · ")[0].split(/[（(]/)[0].trim()
    : fullMetaNote;
  const metaNote = shortMeta && shortMeta === headerSub
    ? (formatExpiryDate(row.expiresAt) || (row.unit === "currency" ? "账户余额" : ""))
    : shortMeta;

  return (
    <MiniInteractiveRow
      className="mini-credit-row mini-a1-credit-card"
      data-mini-row={row.key}
      ariaLabel={`查看 ${row.agentName} 详情`}
      onClick={() => onOpenAgent(row.agent, row.account)}
    >
      <div className="mini-a1-credit-top">
        <span className="mini-a1-credit-agent">
          <AgentMark agent={row.agent} variant="icon" size={14} />
          <span>{row.agentName}</span>
          {headerSub ? <span className="mini-a1-credit-alias">{headerSub}</span> : null}
        </span>
        {row.packCount && row.packCount > 1 ? (
          <span className="mini-a1-credit-tag">{row.packCount} 个包</span>
        ) : row.unit === "currency" ? (
          <span className="mini-a1-credit-tag">余额</span>
        ) : null}
      </div>

      <div className="mini-a1-credit-figure">
        <span className="mini-credit-val mini-a1-credit-num" data-low={low ? "true" : undefined}>
          {valStr}
          {!totalStr ? suffix : ""}
        </span>
        {totalStr ? (
          <span className="mini-a1-credit-cap">
            / {totalStr}
            {suffix}
          </span>
        ) : null}
      </div>

      {metaNote ? <span className="mini-credit-sub mini-a1-credit-sub" title={fullMetaNote}>{metaNote}</span> : null}
    </MiniInteractiveRow>
  );
}

export function QuotaTab({
  rows,
  usage,
  measure,
  dockPins,
  nowMs,
  onMeasureChange,
  onToggleDockPin,
  onSelectAgent,
  onOpenStats,
  onOpenConnect,
  onOpenSessions,
  onOpenProjects,
}: {
  rows: MiniQuotaRow[];
  usage: MiniUsageSummary | null;
  measure: "remaining" | "used";
  dockPins: string[];
  nowMs: number;
  onMeasureChange: (next: "remaining" | "used") => void;
  onToggleDockPin: (key: string) => void;
  onSelectAgent: (agent: string, accountId?: string) => void;
  onOpenStats: () => void;
  onOpenConnect: () => void;
  onOpenSessions?: () => void;
  onOpenProjects?: () => void;
}) {
  const { percentAccounts, creditRows } = useMemo(() => {
    const pMap = new Map<string, OverviewPercentAccount>();
    const credits: MiniQuotaRow[] = [];
    for (const row of rows) {
      if (isCreditOrBalanceRow(row)) {
        credits.push(row);
        continue;
      }
      const key = `${row.agent}::${row.account}`;
      const existing = pMap.get(key);
      if (!existing) {
        pMap.set(key, {
          accountKey: key,
          agent: row.agent,
          agentName: row.agentName,
          alias: cleanGroupAlias(row.agent, row.agentName, row.alias),
          percentRows: [row],
        });
      } else {
        existing.percentRows.push(row);
      }
    }
    return { percentAccounts: [...pMap.values()], creditRows: credits };
  }, [rows]);

  const pulse = useMemo(() => {
    const today = usage?.today ?? localTodayIso(nowMs);
    const d30Start = shiftIsoDate(today, -29);
    const daily = usage?.daily ?? [];
    let todayTokens = 0;
    let todayCost: number | null = null;
    let d30Cost: number | null = null;
    for (const r of daily) {
      if (r.date === today) {
        todayTokens += r.totalTokens ?? 0;
        if (r.estimatedCostUsd !== null && r.estimatedCostUsd !== undefined && Number.isFinite(r.estimatedCostUsd)) {
          todayCost = (todayCost ?? 0) + r.estimatedCostUsd;
        }
      }
      if (r.date >= d30Start && r.date <= today) {
        if (r.estimatedCostUsd !== null && r.estimatedCostUsd !== undefined && Number.isFinite(r.estimatedCostUsd)) {
          d30Cost = (d30Cost ?? 0) + r.estimatedCostUsd;
        }
      }
    }
    return { todayTokens, todayCost, d30Cost };
  }, [usage, nowMs]);

  const recentActivity = useMemo(() => {
    const list = usage?.recentSessions ?? [];
    const projects = new Map<string, number>();
    for (const s of list) {
      const name = (s.project || "").trim();
      if (name && name !== "未知项目") projects.set(name, (projects.get(name) ?? 0) + 1);
    }
    const maxRows = creditRows.length > 0 ? 2 : 3;
    const items = list.slice(0, maxRows).map(s => {
      const tokens = s.days.reduce((sum, d) => sum + (d.totalTokens ?? 0), 0);
      const mins = Math.max(0, Math.round((nowMs - Date.parse(s.end)) / 60000));
      const ago = !Number.isFinite(mins) ? "" : mins < 1 ? "刚刚" : mins < 60 ? `${mins} 分钟前` : mins < 1440 ? `${Math.floor(mins / 60)} 小时前` : `${Math.floor(mins / 1440)} 天前`;
      return {
        key: s.key,
        agent: s.agent,
        title: (s.title || s.project || "未命名会话").trim(),
        project: s.project || "",
        tokens,
        ago,
      };
    });
    return {
      items,
      projectNames: [...projects.keys()].slice(0, 3),
      projectCount: projects.size,
      todaySessions: usage?.todaySessions ?? 0,
    };
  }, [usage, nowMs, creditRows.length]);

  const pctValue = (row: MiniQuotaRow) => {
    const rem = Math.max(0, Math.min(100, Math.round(row.remaining)));
    return measure === "used" ? 100 - rem : rem;
  };

  if (!rows.length && !pulse.todayTokens && !usage?.allTime.totalTokens) {
    return (
      <div className="mini-a1-empty" data-mini-card="quota-empty">
        <EmptyState
          message="还没有连接额度或用量记录"
          action={
            <Button variant="primary" size="compact" onClick={onOpenConnect}>
              连接额度
            </Button>
          }
        />
      </div>
    );
  }

  const pulseTodayMuted = pulse.todayTokens === 0 || pulse.todayCost === null;
  const pulseTodayCostText = pulse.todayTokens === 0 ? "—" : formatMiniUsd(pulse.todayCost);

  return (
    <div className="mini-a1-overview" data-mini-overview="">
      {/* When local usage exists but zero quota accounts are connected, render a calm onboarding card above Today Pulse. */}
      {rows.length === 0 ? (
        <section className="mini-a1-connect-card" data-mini-connect-prompt="" aria-label="连接额度引导">
          <div className="mini-a1-connect-copy">
            <span className="mini-a1-connect-title">还没有连接额度</span>
            <span className="mini-a1-connect-sub">
              连接账号即可查看剩余额度与重置时间
            </span>
          </div>
          <Button variant="primary" size="compact" onClick={onOpenConnect}>
            连接额度
          </Button>
        </section>
      ) : null}

      {/* Percentage Quota Accounts — borderless, restrained monochrome bars (amber ONLY when < 20%) */}
      {percentAccounts.length > 0 ? (
        <section className="mini-a1-ov-section" aria-label="额度窗口">
          <div className="mini-a1-ov-head">
            <span className="mini-a1-section-label">额度窗口</span>
            <div className="mini-seg-pill">
              <Segmented
                size="compact"
                value={measure}
                onChange={onMeasureChange}
                aria-label="额度读数方式"
                items={[
                  { value: "remaining", label: "剩余" },
                  { value: "used", label: "已用" },
                ]}
              />
            </div>
          </div>

          <div className="mini-a1-ov-list">
            {percentAccounts.map(item => {
              const { primary: p, secondary: s, secondaryLabel } = pickAccountPercentRows(item.percentRows);
              if (!p) return null;
              const low = p.fresh && p.remaining < 20;
              const pinned = dockPins.includes(p.key);
              const subNote = s
                ? `${secondaryLabel} ${s.fresh ? pctValue(s) + "%" : "待刷新"}`
                : p.resetsAt
                  ? formatShortResetText(p.resetsAt, nowMs)
                  : "";
              return (
                <MiniInteractiveRow
                  key={item.accountKey}
                  className="mini-a1-ov-row"
                  data-mini-row={p.key}
                  ariaLabel={`查看 ${item.agentName}${item.alias ? " " + item.alias : ""} 详情`}
                  onClick={() => onSelectAgent(item.agent, p.account)}
                >
                  <div className="mini-a1-ov-row-top">
                    <span className="mini-a1-ov-agent">
                      <AgentMark agent={item.agent} variant="icon" size={16} />
                      <span className="mini-a1-ov-name">{item.agentName}</span>
                      {(() => {
                        const raw = [item.alias, localizeWindowLabel(p.window)].filter(Boolean).join(" · ");
                        const sep = raw.lastIndexOf(" · ");
                        const tail = sep > 0 ? raw.slice(sep + 3) : "";
                        if (sep > 0 && tail.length > 0 && tail.length <= 10) {
                          return (
                            <>
                              <span className="mini-a1-ov-meta">{raw.slice(0, sep)}</span>
                              <span className="mini-a1-ov-cadence">· {tail}</span>
                            </>
                          );
                        }
                        return <span className="mini-a1-ov-meta">{raw}</span>;
                      })()}
                    </span>
                    <span className="mini-a1-ov-right">
                      <span className="mini-a1-ov-pct" data-low={low ? "true" : undefined}>
                        {p.fresh ? `${pctValue(p)}%` : "待刷新"}
                      </span>
                      {subNote ? <span className="mini-a1-ov-sub">· {subNote}</span> : null}
                      <MiniEyeToggle
                        pinned={pinned}
                        tipAlign="end"
                        label={pinned ? "从任务栏额度条移除" : "固定到任务栏额度条"}
                        onClick={() => onToggleDockPin(p.key)}
                      />
                    </span>
                  </div>
                  <MiniQuotaBar
                    percent={p.fresh ? pctValue(p) : null}
                    tone={low ? "warn" : "neutral"}
                    size="slim"
                    hatched={!p.fresh}
                    ariaLabel={`${item.agentName} ${localizeWindowLabel(p.window)}`}
                  />
                </MiniInteractiveRow>
              );
            })}
          </div>
        </section>
      ) : null}

      {/* Credit & Currency Balance Cards — always visible, zero progress bars */}
      {creditRows.length > 0 ? (
        <section className="mini-a1-ov-section" aria-label="积分与余额" data-mini-credits-section="">
          <span className="mini-a1-section-label">积分与余额</span>
          <div className="mini-a1-credit-grid" data-cols={creditRows.length === 1 ? "1" : "2"}>
            {creditRows.map(row => {
              const dupAgent = creditRows.filter(other => other.agent === row.agent).length > 1;
              return (
                <CreditBalanceRowView
                  key={row.key}
                  row={row}
                  measure={measure}
                  disambiguate={dupAgent}
                  onOpenAgent={onSelectAgent}
                />
              );
            })}
          </div>
        </section>
      ) : null}

      {/* Bottom Today Pulse Strip */}
      <MiniInteractiveRow
        className="mini-a1-pulse-strip"
        data-mini-row="today-pulse"
        ariaLabel="查看完整统计"
        onClick={onOpenStats}
      >
        <div className="mini-a1-pulse-col">
          <span className="mini-a1-section-label">今日估算费用</span>
          <span className="mini-a1-pulse-main" data-muted={pulseTodayMuted ? "true" : undefined}>
            <MiniFigure text={pulseTodayCostText} />
            {pulse.d30Cost !== null ? (
              <span className="mini-a1-pulse-sub">· 30 天 {formatMiniUsd(pulse.d30Cost)}</span>
            ) : null}
          </span>
        </div>
        <div className="mini-a1-pulse-col is-right">
          <span className="mini-a1-section-label">今日 Token</span>
          <span className="mini-a1-pulse-tok">
            <MiniFigure text={formatMiniTokens(pulse.todayTokens)} />
          </span>
        </div>
      </MiniInteractiveRow>

      {/* Compact Recent Sessions & Active Projects Quick Pulse */}
      {recentActivity.items.length > 0 ? (
        <section className="mini-a1-ov-section" aria-label="最近会话与活跃项目" data-mini-recent-section="">
          <div className="mini-a1-ov-head">
            <span className="mini-a1-section-label">
              最近会话
              {recentActivity.todaySessions > 0 ? ` · 今日 ${recentActivity.todaySessions} 个` : ""}
            </span>
            {recentActivity.projectCount > 0 && onOpenProjects ? (
              <button
                type="button"
                className="mini-a1-link-chip"
                onClick={onOpenProjects}
                aria-label="打开活跃项目工作台"
              >
                {recentActivity.projectCount} 个活跃项目
              </button>
            ) : null}
          </div>
          <div className="mini-a1-recent-list">
            {recentActivity.items.map(item => (
              <MiniInteractiveRow
                key={item.key}
                className="mini-a1-recent-row"
                data-mini-row={`session-${item.key}`}
                ariaLabel={`打开会话 ${item.title}`}
                onClick={() => onOpenSessions?.()}
              >
                <AgentMark agent={item.agent} variant="icon" size={14} />
                <span className="mini-a1-recent-title">{item.title}</span>
                <span className="mini-a1-recent-meta">
                  {item.tokens > 0 ? formatMiniTokens(item.tokens) : ""}
                  {item.ago ? (item.tokens > 0 ? ` · ${item.ago}` : item.ago) : ""}
                </span>
              </MiniInteractiveRow>
            ))}
          </div>
        </section>
      ) : null}
    </div>
  );
}
