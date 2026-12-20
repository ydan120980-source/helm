import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import {
  IconChevronUp,
  IconExternalLink,
  IconPin,
  IconPinnedFilled,
  IconPower,
  IconRefresh,
} from "@tabler/icons-react";
import { IconButton, Switch } from "@ui/kit/core-controls";
import {
  MiniAgentPillBar,
  MiniFrame,
  MiniTabPanel,
  type MiniAgentPillItem,
} from "@ui/kit/mini-shell";
import { miniStore, useMiniStore } from "@ui/data/mini-host";
import { AgentCockpit } from "./agent-cockpit";
import {
  formatShortClockOrDate,
  formatUpdatedClock,
  isCreditOrBalanceRow,
  shortAgentPillName,
} from "./format";
import { QuotaTab } from "./quota-tab";
import { MiniStatsTab } from "./stats-tab";

export function MiniApp() {
  const { snapshot, refreshing, measure, store } = useMiniStore();
  const [view, setView] = useState<string>("overview");
  const [selectedAccountId, setSelectedAccountId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  const selectView = (nextView: string, accountId?: string) => {
    setView(nextView);
    setSelectedAccountId(accountId ?? null);
  };

  const rows = snapshot?.rows ?? [];
  const usage = snapshot?.usage ?? null;
  const pinned = Boolean(snapshot?.pinned);
  const pinnedRef = useRef(pinned);
  pinnedRef.current = pinned;
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const prevViewRef = useRef<string>(view);
  const [bodyFade, setBodyFade] = useState<{ top: boolean; bottom: boolean }>({ top: false, bottom: false });

  useLayoutEffect(() => {
    const el = bodyRef.current;
    if (!el) return;
    if (prevViewRef.current !== view) {
      prevViewRef.current = view;
      el.scrollTop = 0;
    }
    const syncFade = () => {
      const top = el.scrollTop > 2;
      const bottom = el.scrollHeight - el.clientHeight - el.scrollTop > 2;
      setBodyFade(prev => (prev.top === top && prev.bottom === bottom ? prev : { top, bottom }));
    };
    const ro = new ResizeObserver(syncFade);
    ro.observe(el);
    if (el.firstElementChild) ro.observe(el.firstElementChild);
    el.addEventListener("scroll", syncFade, { passive: true });
    syncFade();
    const raf = requestAnimationFrame(syncFade);
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      el.removeEventListener("scroll", syncFade);
    };
  }, [view, selectedAccountId, rows.length]);

  useEffect(() => {
    void miniStore.init();
    const mountedAt = Date.now();
    let blurTimer: ReturnType<typeof setTimeout> | null = null;
    const tick = window.setInterval(() => setNowMs(Date.now()), 30_000);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) {
        void miniStore.dismiss();
      }
    };
    const onBlur = () => {
      if (pinnedRef.current || Date.now() - mountedAt < 300) return;
      if (blurTimer) clearTimeout(blurTimer);
      blurTimer = setTimeout(() => {
        if (!pinnedRef.current && !document.hasFocus()) {
          void miniStore.dismiss();
        }
      }, 120);
    };
    const onFocus = () => {
      if (blurTimer) {
        clearTimeout(blurTimer);
        blurTimer = null;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    return () => {
      window.clearInterval(tick);
      if (blurTimer) clearTimeout(blurTimer);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
    };
  }, []);

  // Build ordered Agent pills: 「总览」 + quota-connected Agents (urgent first) + usage-only Agents (including >260d allTime)
  const pillItems = useMemo<MiniAgentPillItem[]>(() => {
    const seen = new Map<string, { label: string; warn: boolean }>();
    for (const r of rows) {
      const low = !isCreditOrBalanceRow(r) && r.fresh && r.remaining < 20;
      const prev = seen.get(r.agent);
      if (!prev) {
        seen.set(r.agent, { label: shortAgentPillName(r.agent, r.agentName), warn: low });
      } else if (low) {
        prev.warn = true;
      }
    }
    const daily = usage?.daily ?? [];
    for (const d of daily) {
      if (d.agent && (d.totalTokens ?? 0) > 0 && !seen.has(d.agent)) {
        seen.set(d.agent, { label: shortAgentPillName(d.agent), warn: false });
      }
    }
    for (const [agentId, stat] of Object.entries(usage?.allTimeByAgent ?? {})) {
      if (agentId && (stat?.totalTokens ?? 0) > 0 && !seen.has(agentId)) {
        seen.set(agentId, { label: shortAgentPillName(agentId), warn: false });
      }
    }
    const items: MiniAgentPillItem[] = [
      { id: "overview", label: "总览", isOverview: true, isPinned: true, icon: "overview" },
      { id: "stats", label: "统计", isPinned: true, icon: "stats" },
    ];
    for (const [id, meta] of seen.entries()) {
      items.push({ id, label: meta.label, warn: meta.warn });
    }
    return items;
  }, [rows, usage]);

  // Guard if selected Agent disappears after account removal
  useEffect(() => {
    if (view !== "overview" && view !== "stats" && !pillItems.some(i => i.id === view)) {
      setView("overview");
    }
  }, [view, pillItems]);

  const connectedAccounts = useMemo(() => new Set(rows.map(r => r.account)).size, [rows]);
  const soonestResetIso = useMemo(() => {
    const times = rows
      .filter(r => !isCreditOrBalanceRow(r) && r.resetsAt)
      .map(r => ({ iso: r.resetsAt!, ms: Date.parse(r.resetsAt!) }))
      .filter(x => Number.isFinite(x.ms) && x.ms > nowMs)
      .sort((a, b) => a.ms - b.ms);
    return times[0]?.iso ?? null;
  }, [rows, nowMs]);

  const headerSub = view === "overview"
    ? [
        connectedAccounts > 0 ? `${connectedAccounts} 个连接` : "本地统计",
        soonestResetIso ? `下次恢复 ${formatShortClockOrDate(soonestResetIso, nowMs)}` : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : view === "stats"
      ? "本地用量统计"
      : "用量与额度";

  const lightweightMode = snapshot?.lightweightMode ?? true;
  const updatedClock = formatUpdatedClock(usage?.collectedAt ?? rows[0]?.fetchedAt ?? null);
  // Only append live RAM beside 「极致轻量」 when the main window is actually closed in lightweight residency.
  const showLightweightRam = lightweightMode && snapshot?.mainOpen === false && typeof snapshot?.memoryMb === "number" && Number.isFinite(snapshot.memoryMb);
  const ramLabel = showLightweightRam ? `${snapshot.memoryMb!.toFixed(0)} MB` : null;

  return (
    <MiniFrame>
      <header className="mini-header">
        <div className="mini-brand">
          <span className="mini-wordmark">Helm</span>
          <span className="mini-header-sub">{headerSub}</span>
        </div>

        <div className="mini-header-actions">
          <IconButton
            icon={pinned ? IconPinnedFilled : IconPin}
            size="compact"
            label={pinned ? "取消固定（点击外部自动收起）" : "固定在顶层"}
            className={pinned ? "mini-tool-active" : undefined}
            onClick={() => store.togglePinned()}
          />
          <IconButton
            icon={IconExternalLink}
            size="compact"
            label="打开 Helm 主窗口"
            onClick={() => store.openMain(view === "overview" ? "show-quota" : "show-usage")}
          />
          <IconButton
            icon={IconChevronUp}
            size="compact"
            label="收起悬浮小窗"
            onClick={() => store.dismiss()}
          />
        </div>
      </header>

      <MiniAgentPillBar items={pillItems} activeId={view} onChange={next => selectView(next)} />

      <div
        ref={bodyRef}
        className="mini-body mini-scroll"
        data-mini-panel="main"
        data-fade-top={bodyFade.top ? "true" : undefined}
        data-fade-bottom={bodyFade.bottom ? "true" : undefined}
      >
        <MiniTabPanel tabKey={view}>
          {view === "overview" ? (
            <QuotaTab
              rows={rows}
              usage={usage}
              measure={measure}
              dockPins={snapshot?.dockPins ?? []}
              nowMs={nowMs}
              onMeasureChange={next => store.setMeasure(next)}
              onToggleDockPin={key => {
                void store.toggleDockPin(key);
              }}
              onSelectAgent={(agentId, accountId) => selectView(agentId, accountId)}
              onOpenStats={() => selectView("stats")}
              onOpenConnect={() => {
                void store.openMain("show-connect");
              }}
              onOpenSessions={() => {
                void store.openMain("show-sessions");
              }}
              onOpenProjects={() => {
                void store.openMain("show-projects");
              }}
            />
          ) : view === "stats" ? (
            <MiniStatsTab
              usage={usage}
              nowMs={nowMs}
              onSelectAgent={agentId => selectView(agentId)}
            />
          ) : (
            <AgentCockpit
              agent={view}
              initialAccountId={selectedAccountId}
              rows={rows}
              usage={usage}
              measure={measure}
              dockPins={snapshot?.dockPins ?? []}
              nowMs={nowMs}
              onToggleDockPin={key => {
                void store.toggleDockPin(key);
              }}
              onOpenConnect={() => {
                void store.openMain("show-connect");
              }}
              onOpenQuota={() => {
                void store.openMain("show-quota");
              }}
            />
          )}
        </MiniTabPanel>
      </div>

      <footer className="mini-footer">
        <div className="mini-footer-left">
          {updatedClock ? <span className="mini-footer-time">更新于 {updatedClock}</span> : null}
          <div className="mini-footer-lite">
            <Switch
              checked={lightweightMode}
              onChange={checked => {
                void store.setLightweight(checked);
              }}
              label={ramLabel ? `极致轻量 · ${ramLabel}` : "极致轻量"}
            />
          </div>
        </div>
        <div className="mini-footer-actions">
          <IconButton
            icon={IconRefresh}
            size="compact"
            label="刷新额度与用量"
            loading={refreshing}
            onClick={() => store.refresh()}
          />
          <IconButton
            icon={IconPower}
            size="compact"
            label="退出 Helm"
            className="mini-footer-quit"
            onClick={() => store.quit()}
          />
        </div>
      </footer>
    </MiniFrame>
  );
}
