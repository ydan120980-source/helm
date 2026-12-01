import { useEffect, useMemo, useState } from "react";
import {
  AgentMark,
  Button,
  Disclosure,
  EmptyState,
  MiniEyeToggle,
  MiniSurface,
  MiniWarnStrip,
  Segmented,
  WidgetCells,
  widgetTone,
} from "@ui/kit";
import type { MiniQuotaRow } from "@ui/data/mini-host";

const PRIMARY_VISIBLE_ROWS = 4;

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
        alias: row.alias ?? null,
        rows: [row],
      });
    }
  }
  return groups;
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
  const displayPct = measure === "used" ? Math.max(0, Math.round(100 - row.remaining)) : Math.round(row.remaining);
  const word = measure === "used" ? "已用" : "剩余";
  const low = row.fresh && row.remaining <= 20;
  const noteParts = [formatResetCountdown(row.resetsAt, nowMs), row.fresh ? "" : "读数较旧"].filter(Boolean);
  const eyeLabel = pinned
    ? "取消在任务栏显示 " + row.agentName + " " + row.window
    : "在任务栏显示 " + row.agentName + " " + row.window;
  const pctClass = low
    ? "font-semibold text-warn-text"
    : row.fresh
      ? "font-semibold text-foreground"
      : "font-medium text-muted-foreground";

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
            <span className="truncate text-muted-foreground">{row.window}</span>
            <span className={low ? "shrink-0 tabular-nums text-warn-text" : "shrink-0 tabular-nums text-muted-foreground"}>
              {word} <b className={pctClass}>{displayPct}%</b>
            </span>
          </div>
          <WidgetCells
            count={40}
            on={row.fresh ? (displayPct / 100) * 40 : null}
            tone={low ? "warn" : widgetTone("agent", 0, row.agent)}
            hatched={!row.fresh}
            aria-label={row.agentName + " " + row.window + " " + word + " " + displayPct + "%"}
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
  const [nowMs, setNowMs] = useState(() => Date.now());
  useEffect(() => {
    const timer = window.setInterval(() => setNowMs(Date.now()), 30000);
    return () => window.clearInterval(timer);
  }, []);

  const primaryRows = useMemo(() => rows.slice(0, PRIMARY_VISIBLE_ROWS), [rows]);
  const extraRows = useMemo(() => rows.slice(PRIMARY_VISIBLE_ROWS), [rows]);
  const primaryGroups = useMemo(() => groupConsecutive(primaryRows), [primaryRows]);
  const extraGroups = useMemo(() => groupConsecutive(extraRows), [extraRows]);
  const nextAt = useMemo(() => nextResetClock(rows, nowMs), [rows, nowMs]);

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
          {rows.length} 个窗口{nextAt ? <> · 下次恢复 <b className="font-semibold text-foreground">{nextAt}</b></> : null}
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
            flush
            highlight="trigger"
            summary={
              "其余 " +
              extraRows.length +
              " 个窗口 · " +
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
