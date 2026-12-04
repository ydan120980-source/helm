import { useMemo, useSyncExternalStore } from "react";
import { Button, Segmented } from "@ui/kit/core-controls";
import { Disclosure, EmptyState } from "@ui/kit/core-surfaces";
import { AgentMark } from "@ui/kit/agent-mark";
import { MiniEyeToggle, MiniSurface, MiniWarnStrip } from "@ui/kit/mini-shell";
import { WidgetCells, widgetTone } from "@ui/kit/widgets";
import { getAgeTick, subscribeAgeTick } from "@ui/data/age-tick";
import type { MiniQuotaRow } from "@ui/data/mini-host";

const PRIMARY_VISIBLE_ROWS = 4;

const WINDOW_LABELS: Record<string, string> = {
  "1h": "每小时",
  hourly: "每小时",
  "one hour": "每小时",
  "hourly limit": "每小时",
  "hourly limit remaining": "每小时",
  "5h": "5 小时",
  "five hour": "5 小时",
  "five hour limit": "5 小时",
  "five hour limit remaining": "5 小时",
  day: "每天",
  daily: "每天",
  "daily limit": "每天",
  "daily limit remaining": "每天",
  week: "每周",
  weekly: "每周",
  "weekly limit": "每周",
  "weekly limit remaining": "每周",
  month: "每月",
  monthly: "每月",
  "monthly limit": "每月",
  "monthly limit remaining": "每月",
};

const UNIT_LABELS: Record<string, string> = {
  credits: "积分",
  requests: "次",
  tokens: "Token",
};

function localizeWindowLabel(label: string): string {
  const trimmed = label.trim();
  return WINDOW_LABELS[trimmed.toLowerCase()] ?? trimmed;
}

function formatExpiryDate(iso: string | null | undefined): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (!Number.isFinite(ms)) return "";
  const d = new Date(ms);
  return d.getMonth() + 1 + " 月 " + d.getDate() + " 日到期";
}

function formatAmount(value: number, unit: string | null | undefined, currency: string | null | undefined): string {
  if (unit === "currency") {
    const fixed = value.toLocaleString("zh-CN", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
    return currency === "USD" ? "$" + fixed : fixed;
  }
  return Math.abs(value - Math.round(value)) < 0.005
    ? Math.round(value).toLocaleString("zh-CN")
    : value.toLocaleString("zh-CN", { maximumFractionDigits: 1 });
}

function cleanGroupAlias(agent: string, agentName: string, alias: string | null | undefined): string | null {
  const trimmed = alias?.trim() ?? "";
  if (!trimmed) return null;
  if (
    trimmed.toLowerCase() === agentName.trim().toLowerCase() ||
    trimmed.toLowerCase() === agent.trim().toLowerCase()
  ) {
    return null;
  }
  return trimmed;
}

function formatResetCountdown(iso: string | null | undefined, nowMs: number): string {
  if (!iso) return "";
  const ms = Date.parse(iso) - nowMs;
  if (!Number.isFinite(ms)) return "";
  if (ms <= 0) return "即将恢复";
  const minutes = Math.max(1, Math.round(ms / 60000));
  if (minutes < 60) return minutes + " 分钟后恢复";
  const hours = Math.floor(minutes / 60);
  const rem = minutes % 60;
  if (hours < 24) return (rem ? hours + " 小时 " + rem + " 分" : hours + " 小时") + "后恢复";
  return Math.round(hours / 24) + " 天后恢复";
}

function nextResetClock(rows: MiniQuotaRow[], nowMs: number): string | null {
  const soonest = rows
    .map(r => (r.resetsAt ? Date.parse(r.resetsAt) : NaN))
    .filter(at => Number.isFinite(at) && at > nowMs)
    .sort((a, b) => a - b)[0];
  if (!soonest) return null;
  const d = new Date(soonest);
  return String(d.getHours()).padStart(2, "0") + ":" + String(d.getMinutes()).padStart(2, "0");
}

interface AgentGroup {
  groupKey: string;
  agent: string;
  agentName: string;
  alias: string | null;
  rows: MiniQuotaRow[];
}

function groupConsecutive(rows: MiniQuotaRow[]): AgentGroup[] {
  const groups: AgentGroup[] = [];
  for (const row of rows) {
    const key = row.account + "::" + (row.alias ?? "");
    const existing = groups.find(g => g.groupKey === key);
    if (existing) {
      existing.rows.push(row);
    } else {
      groups.push({
        groupKey: key,
        agent: row.agent,
        agentName: row.agentName,
        alias: cleanGroupAlias(row.agent, row.agentName, row.alias),
        rows: [row],
      });
    }
  }
  return groups;
}

function isCreditOrBalanceRow(row: MiniQuotaRow): boolean {
  if (row.kind === "credit" || row.kind === "balance") return true;
  return (
    (row.unit === "credits" || row.unit === "currency" || row.unit === "requests" || row.unit === "tokens") &&
    row.remainingAmount != null &&
    Number.isFinite(row.remainingAmount)
  );
}

function CreditBalanceRowView({
  row,
  measure,
  nowMs,
  onOpenQuota,
}: {
  row: MiniQuotaRow;
  measure: "remaining" | "used";
  nowMs: number;
  onOpenQuota: () => void;
}) {
  const winLabel = localizeWindowLabel(row.window);
  const poolLabel = row.poolLabel?.trim() || "";
  const rowTitle = poolLabel
    ? poolLabel.includes(winLabel) || winLabel === "周期积分" || winLabel === "积分包"
      ? poolLabel
      : poolLabel + " · " + winLabel
    : winLabel;
  const hasCap = row.totalAmount != null && Number.isFinite(row.totalAmount) && row.totalAmount > 0;
  const unitSuffix =
    row.unit === "currency"
      ? row.currency && row.currency !== "USD" && row.currency !== "CNY"
        ? " " + row.currency
        : ""
      : row.unit && UNIT_LABELS[row.unit]
        ? " " + UNIT_LABELS[row.unit]
        : "";
  const formatVal = (n: number) => {
    if (row.unit === "currency") {
      const fixed = n.toLocaleString("zh-CN", { minimumFractionDigits: 2, maximumFractionDigits: 2 });
      if (row.currency === "CNY") return "¥" + fixed;
      if (row.currency === "USD") return "$" + fixed;
      return fixed;
    }
    return formatAmount(n, row.unit, row.currency);
  };
  const remVal = row.remainingAmount ?? 0;
  const shownVal =
    hasCap && measure === "used"
      ? (row.usedAmount ?? Math.max(0, (row.totalAmount ?? 0) - remVal))
      : remVal;
  const valueText = hasCap && row.totalAmount != null
    ? (measure === "used" ? "已用 " : "") + formatVal(shownVal) + " / " + formatVal(row.totalAmount) + unitSuffix
    : formatVal(shownVal) + unitSuffix;
  const timingNote = formatResetCountdown(row.resetsAt, nowMs) || formatExpiryDate(row.expiresAt);
  const subParts = [
    row.packCount && row.packCount > 1 ? `共 ${row.packCount} 个包` : "",
    timingNote ? (row.packCount && row.packCount > 1 ? "最早 " + timingNote : timingNote) : "",
    row.fresh ? "" : "读数较旧",
  ].filter(Boolean);
  const low = hasCap && row.fresh && row.remaining <= 15;

  return (
    <div
      className="mini-credit-row"
      role="button"
      tabIndex={0}
      data-tray-row={row.agent}
      data-quota-key={row.key}
      data-quota-kind={row.kind ?? "credit"}
      onClick={onOpenQuota}
      onKeyDown={event => {
        if (event.key === "Enter" || event.key === " ") {
          event.preventDefault();
          onOpenQuota();
        }
      }}
    >
      <div className="mini-credit-meta">
        <span className="mini-credit-title" title={rowTitle}>
          {rowTitle}
        </span>
        {subParts.length ? (
          <span className="mini-credit-sub">{subParts.join(" · ")}</span>
        ) : null}
      </div>
      <span className="mini-credit-val" data-low={low ? "true" : undefined}>
        {valueText}
      </span>
    </div>
  );
}

function QuotaRowView({
  row,
  measure,
  pinned,
  nowMs,
  onToggleDockPin,
  onOpenQuota,
}: {
  row: MiniQuotaRow;
  measure: "remaining" | "used";
  pinned: boolean;
  nowMs: number;
  onToggleDockPin: (key: string) => void;
  onOpenQuota: () => void;
}) {
  if (isCreditOrBalanceRow(row)) {
    return (
      <CreditBalanceRowView
        row={row}
        measure={measure}
        nowMs={nowMs}
        onOpenQuota={onOpenQuota}
      />
    );
  }
  const displayPct = measure === "used" ? Math.max(0, Math.round(100 - row.remaining)) : Math.round(row.remaining);
  const word = measure === "used" ? "已用" : "剩余";
  const low = row.fresh && row.remaining <= 20;
  const winLabel = localizeWindowLabel(row.window);
  const poolLabel = row.poolLabel?.trim() || "";
  const rowTitle = poolLabel
    ? poolLabel.includes(winLabel)
      ? poolLabel
      : poolLabel + " · " + winLabel
    : winLabel;
  const timingNote = formatResetCountdown(row.resetsAt, nowMs) || formatExpiryDate(row.expiresAt);
  const noteParts = [timingNote, row.fresh ? "" : "读数较旧"].filter(Boolean);
  const eyeLabel = pinned
    ? "取消在任务栏显示 " + row.agentName + " " + rowTitle
    : "在任务栏显示 " + row.agentName + " " + rowTitle;
  const pctClass = low
    ? "font-semibold text-warn-text"
    : row.fresh
      ? "font-semibold text-foreground"
      : "font-medium text-muted-foreground";
  const rightAria = word + " " + displayPct + "%";

  return (
    <MiniWarnStrip active={low}>
      <div
        className="flex items-center gap-2"
        data-tray-row={row.agent}
        data-quota-key={row.key}
      >
        <div
          className="mini-quota-hit flex min-w-0 flex-1 flex-col gap-1"
          role="button"
          tabIndex={0}
          onClick={onOpenQuota}
          onKeyDown={event => {
            if (event.key === "Enter" || event.key === " ") {
              event.preventDefault();
              onOpenQuota();
            }
          }}
        >
          <div className="flex items-baseline justify-between gap-2 text-caption">
            <span className="truncate text-muted-foreground" title={rowTitle}>
              {rowTitle}
            </span>
            <span className={low ? "shrink-0 tabular-nums text-warn-text" : "shrink-0 tabular-nums text-muted-foreground"}>
              {word} <b className={pctClass}>{displayPct}%</b>
            </span>
          </div>
          <WidgetCells
            count={40}
            on={row.fresh ? (displayPct / 100) * 40 : null}
            tone={low ? "warn" : widgetTone("agent", 0, row.agent)}
            hatched={!row.fresh}
            aria-label={row.agentName + " " + rowTitle + " " + rightAria}
          />
          {noteParts.length ? (
            <span className="text-micro tabular-nums text-muted-foreground">{noteParts.join(" · ")}</span>
          ) : null}
        </div>
        <MiniEyeToggle pinned={pinned} label={eyeLabel} onClick={() => onToggleDockPin(row.key)} />
      </div>
    </MiniWarnStrip>
  );
}

export function QuotaTab({
  rows,
  measure,
  dockPins,
  onMeasureChange,
  onToggleDockPin,
  onOpenQuota,
  onOpenConnect,
}: {
  rows: MiniQuotaRow[];
  measure: "remaining" | "used";
  dockPins: string[];
  onMeasureChange: (next: "remaining" | "used") => void;
  onToggleDockPin: (key: string) => void;
  onOpenQuota: () => void;
  onOpenConnect: () => void;
}) {
  const ageTick = useSyncExternalStore(subscribeAgeTick, getAgeTick);
  const nowMs = useMemo(() => Date.now(), [ageTick]);

  const percentRows = useMemo(() => rows.filter(r => !isCreditOrBalanceRow(r)), [rows]);
  const creditRows = useMemo(() => rows.filter(r => isCreditOrBalanceRow(r)), [rows]);
  const orderedRows = useMemo(() => [...percentRows, ...creditRows], [percentRows, creditRows]);
  const primaryRows = useMemo(() => orderedRows.slice(0, PRIMARY_VISIBLE_ROWS), [orderedRows]);
  const extraRows = useMemo(() => orderedRows.slice(PRIMARY_VISIBLE_ROWS), [orderedRows]);
  const primaryGroups = useMemo(() => groupConsecutive(primaryRows), [primaryRows]);
  const extraGroups = useMemo(() => groupConsecutive(extraRows), [extraRows]);
  const nextAt = useMemo(() => nextResetClock(percentRows, nowMs), [percentRows, nowMs]);

  const extraPercentCount = useMemo(() => extraRows.filter(r => !isCreditOrBalanceRow(r)).length, [extraRows]);
  const extraCreditCount = extraRows.length - extraPercentCount;
  const extraUnitLabel = extraPercentCount > 0 && extraCreditCount > 0 ? " 项" : extraCreditCount > 0 ? " 项积分/余额" : " 个窗口";

  if (!rows.length) {
    return (
      <MiniSurface data-mini-card="quota-empty">
        <EmptyState
          message="还没有连接额度"
          action={
            <Button variant="primary" size="compact" onClick={onOpenConnect}>
              连接额度
            </Button>
          }
        />
      </MiniSurface>
    );
  }

  return (
    <>
      <div className="mini-panel-bar">
        <span className="mini-panel-meta">
          {percentRows.length ? <span className="whitespace-nowrap">{percentRows.length} 窗口</span> : null}
          {percentRows.length && creditRows.length ? " · " : ""}
          {creditRows.length ? <span className="whitespace-nowrap">{creditRows.length} 积分/余额</span> : null}
          {nextAt ? (
            <>
              {" · "}
              <span className="whitespace-nowrap">
                下次恢复 <b className="font-semibold text-foreground">{nextAt}</b>
              </span>
            </>
          ) : null}
        </span>
        <div className="mini-seg-inline">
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

      <MiniSurface data-mini-card="quota-primary">
        {primaryGroups.map((group, idx) => (
          <div
            key={group.groupKey}
            className={idx > 0 ? "flex flex-col gap-2 border-t border-border pt-2.5" : "flex flex-col gap-2"}
          >
            <div className="flex items-center gap-2">
              <AgentMark agent={group.agent} variant="icon" size={16} />
              <span className="mini-group-title truncate">
                {group.agentName}
                {group.alias ? " · " + group.alias : ""}
              </span>
              {dockPins.some(pin => group.rows.some(r => r.key === pin)) ? (
                <span className="mini-inline-tag">任务栏</span>
              ) : null}
            </div>
            <div className="flex flex-col gap-2">
              {group.rows.map(row => (
                <QuotaRowView
                  key={row.key}
                  row={row}
                  measure={measure}
                  pinned={dockPins.includes(row.key)}
                  nowMs={nowMs}
                  onToggleDockPin={onToggleDockPin}
                  onOpenQuota={onOpenQuota}
                />
              ))}
            </div>
          </div>
        ))}
      </MiniSurface>

      {extraRows.length ? (
        <MiniSurface className="mini-surface-compact" data-mini-card="quota-more">
          <Disclosure
            highlight="trigger"
            summary={
              "其余 " +
              extraRows.length +
              extraUnitLabel +
              " · " +
              [...new Set(extraRows.map(r => r.agentName))].slice(0, 3).join(" · ")
            }
          >
            <div className="flex flex-col gap-2.5 pt-2">
              {extraGroups.map((group, idx) => (
                <div
                  key={group.groupKey}
                  className={idx > 0 ? "flex flex-col gap-2 border-t border-border pt-2.5" : "flex flex-col gap-2"}
                >
                  <div className="flex items-center gap-2">
                    <AgentMark agent={group.agent} variant="icon" size={16} />
                    <span className="mini-group-title truncate">
                      {group.agentName}
                      {group.alias ? " · " + group.alias : ""}
                    </span>
                    {dockPins.some(pin => group.rows.some(r => r.key === pin)) ? (
                      <span className="mini-inline-tag">任务栏</span>
                    ) : null}
                  </div>
                  <div className="flex flex-col gap-2">
                    {group.rows.map(row => (
                      <QuotaRowView
                        key={row.key}
                        row={row}
                        measure={measure}
                        pinned={dockPins.includes(row.key)}
                        nowMs={nowMs}
                        onToggleDockPin={onToggleDockPin}
                        onOpenQuota={onOpenQuota}
                      />
                    ))}
                  </div>
                </div>
              ))}
            </div>
          </Disclosure>
        </MiniSurface>
      ) : null}
    </>
  );
}
