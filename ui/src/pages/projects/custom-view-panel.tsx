import { useCallback, useEffect, useRef, useState } from "react";
import {
  IconActivity,
  IconAlertTriangle,
  IconBook,
  IconCheck,
  IconChecklist,
  IconCpu,
  IconGauge,
  IconGitBranch,
  IconLayoutDashboard,
  IconLayersSubtract,
  IconPin,
  IconPinFilled,
  IconRefresh,
  IconShieldCheck,
  IconSparkles,
  IconTerminal2,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  DeclarativeSurfaceRenderer,
  IconButton,
  InlineConfirmAction,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type CustomViewSpec,
  type ResolvedCustomView,
  type SurfaceAction,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";

export function CustomViewIcon({ icon, size = 14 }: { icon?: string | null; size?: number }) {
  switch ((icon ?? "").toLowerCase()) {
    case "checklist":
      return <IconChecklist size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "shield-check":
      return <IconShieldCheck size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "cpu":
      return <IconCpu size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "git-branch":
      return <IconGitBranch size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "sparkles":
      return <IconSparkles size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "alert-triangle":
      return <IconAlertTriangle size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "activity":
      return <IconActivity size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "book":
      return <IconBook size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "terminal":
      return <IconTerminal2 size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "gauge":
      return <IconGauge size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    case "layers":
      return <IconLayersSubtract size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
    default:
      return <IconLayoutDashboard size={size} className="shrink-0 text-muted-foreground" aria-hidden="true" />;
  }
}

export function refreshPolicyLabel(view: CustomViewSpec): string {
  if (view.refresh.mode === "interval") {
    const sec = Math.max(30, view.refresh.intervalSec ?? 60);
    return `每 ${sec}s 刷新（失焦暂停）`;
  }
  if (view.refresh.mode === "on_focus") {
    return "聚焦自动刷新";
  }
  return "手动刷新";
}

export const BUILD_CUSTOM_VIEW_PROMPT =
  "请阅读 Helm 官方技能 `helm-view-builder` 与资源 `helm://schema/custom-surface`，根据我当前项目需要，生成一个声明式安全自定义工作面（CustomViewSpec，仅使用白名单内置数据源与 Helm Kit 块），并通过 `helm_view_upsert` 或 `helm --cli view save --stdin` 写入 Helm。";

export function CustomViewPanel({
  item,
  projectId,
  onChanged,
  onDeleted,
  onOpenFile,
  onNavigatePage,
  onRunGovernanceTier,
  onOpenStylePanel,
  onBuildHandoff,
  onOpenAddLesson,
  onOpenAgentTerminal,
}: {
  item: ResolvedCustomView;
  projectId?: string | null;
  onChanged: () => Promise<void> | void;
  onDeleted?: () => void;
  onOpenFile?: (projectId: string, relPath: string, line?: number | null) => void;
  onNavigatePage?: (page: string) => void;
  onRunGovernanceTier?: (tier: "quick" | "pre_commit" | "full") => void;
  onOpenStylePanel?: () => void;
  onBuildHandoff?: (sessionKey?: string | null) => void;
  onOpenAddLesson?: () => void;
  onOpenAgentTerminal?: (agentId: string) => void;
}) {
  const bridge = getProjectBridge();
  const [liveItem, setLiveItem] = useState<ResolvedCustomView>(item);
  const [refreshing, setRefreshing] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const refreshSeqRef = useRef(0);

  useEffect(() => {
    refreshSeqRef.current += 1;
    setLiveItem(item);
  }, [item]);

  const view = liveItem.view;
  const effectiveProjectId = view.projectId ?? projectId ?? null;

  const handleRefresh = useCallback(async () => {
    if (!bridge?.meshViewResolve) return;
    const seq = ++refreshSeqRef.current;
    setRefreshing(true);
    try {
      const res = await bridge.meshViewResolve(view.id, effectiveProjectId);
      if (seq === refreshSeqRef.current && res.ok) setLiveItem(res.resolved);
    } finally {
      if (seq === refreshSeqRef.current) setRefreshing(false);
    }
  }, [bridge, view.id, effectiveProjectId]);

  // Resource-hygienic refresh: interval >= 30s strictly pauses when document is hidden or unfocused.
  useEffect(() => {
    if (view.refresh.mode === "manual") return;
    if (view.refresh.mode === "on_focus") {
      const onFocus = () => {
        if (document.visibilityState === "visible") void handleRefresh();
      };
      window.addEventListener("focus", onFocus);
      return () => window.removeEventListener("focus", onFocus);
    }
    const ms = Math.max(30, view.refresh.intervalSec ?? 60) * 1000;
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible" && document.hasFocus()) {
        void handleRefresh();
      }
    }, ms);
    return () => window.clearInterval(timer);
  }, [view.id, view.refresh.mode, view.refresh.intervalSec, handleRefresh]);

  const handleConfirm = async (pin: boolean) => {
    if (!bridge?.meshViewConfirm) return;
    setBusyAction(pin ? "confirm-pin" : "confirm");
    try {
      const res = await bridge.meshViewConfirm(view.id, pin);
      if (res.ok) {
        toast.show(pin ? "已保留并钉住工作面" : "已确认保留工作面");
        await onChanged();
      } else {
        toast.show("确认失败，请重试", { tone: "warn" });
      }
    } finally {
      setBusyAction(null);
    }
  };

  const handleTogglePin = async () => {
    if (!bridge?.meshViewPin) return;
    setBusyAction("pin");
    try {
      const res = await bridge.meshViewPin(view.id, !view.pinned);
      if (res.ok) {
        toast.show(res.view.pinned ? "已钉住到工作面顶部" : "已取消钉住");
        await onChanged();
      }
    } finally {
      setBusyAction(null);
    }
  };

  const handleDelete = async () => {
    if (!bridge?.meshViewDelete) return;
    setBusyAction("delete");
    try {
      const res = await bridge.meshViewDelete(view.id);
      if (res.ok) {
        toast.show("已移除自定义工作面");
        onDeleted?.();
        await onChanged();
      } else {
        toast.show("移除失败，请重试", { tone: "warn" });
      }
    } finally {
      setBusyAction(null);
    }
  };

  const handleAction = async (act: SurfaceAction) => {
    switch (act.intent) {
      case "refresh_view":
        await handleRefresh();
        return;
      case "copy_text":
        if (act.value) await copyPlainText(act.value, "已复制");
        return;
      case "open_file":
        if (act.value && effectiveProjectId && onOpenFile) {
          onOpenFile(effectiveProjectId, act.value, act.line);
        }
        return;
      case "navigate_page":
        if (act.value && onNavigatePage) onNavigatePage(act.value);
        return;
      case "run_governance_tier": {
        const tier = act.value === "full" || act.value === "pre_commit" ? act.value : "quick";
        onRunGovernanceTier?.(tier);
        return;
      }
      case "open_storage_cleanup":
        onNavigatePage?.("projects.storage");
        return;
      case "open_style_panel":
        onOpenStylePanel?.();
        return;
      case "build_handoff":
        onBuildHandoff?.(act.value ?? null);
        return;
      case "add_lesson":
        onOpenAddLesson?.();
        return;
      case "open_agent_terminal": {
        const targetAgent = act.value?.trim() || "claude";
        if (onOpenAgentTerminal) {
          onOpenAgentTerminal(targetAgent);
        } else if (effectiveProjectId && bridge?.meshLaunchAgentTerminal) {
          const res = await bridge.meshLaunchAgentTerminal(effectiveProjectId, targetAgent, {});
          if (!res.ok) toast.show("启动 Agent 终端失败", { tone: "warn" });
        } else {
          toast.show("请先选择一个项目再打开 Agent 终端", { tone: "warn" });
        }
        return;
      }
      default:
        return;
    }
  };

  return (
    <div className="pj-hub-inspector-inner" data-hub-custom-view={view.id}>
      <header className="pj-hub-seat-header">
        <div className="flex flex-col gap-1">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <CustomViewIcon icon={view.icon} size={16} />
            <h2 className="truncate text-subtitle font-semibold text-foreground">{view.title}</h2>
            <span className="pj-pill pj-pill-neutral shrink-0">
              {view.scope === "global" ? "全局工作面" : "项目工作面"}
            </span>
            {view.pendingConfirm ? (
              <span className="pj-pill pj-pill-warn shrink-0">{"待确认"}</span>
            ) : null}
          </div>
          {view.description ? (
            <p className="text-micro text-muted-foreground">{view.description}</p>
          ) : null}
          <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground">
            <span className="inline-flex items-center gap-1">
              <AgentMark agent={view.sourceAgent} variant="icon" size={14} />
              <span>{`来源 ${view.sourceAgent}`}</span>
            </span>
            <span aria-hidden="true">{"·"}</span>
            <span>{refreshPolicyLabel(view)}</span>
            <span aria-hidden="true">{"·"}</span>
            <span className="tabular-nums">{`更新于 ${formatRunWhen(liveItem.resolvedAt)}`}</span>
          </div>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          <IconButton
            icon={view.pinned ? IconPinFilled : IconPin}
            size="compact"
            label={view.pinned ? "取消钉住工作面" : "钉住工作面"}
            disabled={busyAction !== null}
            onClick={() => void handleTogglePin()}
          />
          <IconButton
            icon={IconRefresh}
            size="compact"
            label="立即刷新工作面数据"
            disabled={refreshing}
            onClick={() => void handleRefresh()}
          />
          <InlineConfirmAction
            label="移除"
            confirmLabel="确认移除"
            busy={busyAction === "delete"}
            onConfirm={handleDelete}
          />
        </div>
      </header>

      <div className="pj-hub-inspector-scroll">
        {view.pendingConfirm ? (
          <div className="pj-hub-callout" data-tone="warn" data-custom-view-confirm-bar>
            <IconSparkles size={15} className="mt-0.5 shrink-0" aria-hidden="true" />
            <div className="min-w-0 flex-1">
              <div className="text-caption font-semibold text-foreground">
                {`由 ${view.sourceAgent} 新建的自定义工作面`}
              </div>
              <div className="mt-0.5 text-micro text-muted-foreground">
                {"仅使用 Helm 内置只读数据源与原生组件渲染。确认保留后将常驻在你的工作面列表中。"}
              </div>
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-1.5">
              <Button
                variant="primary"
                size="compact"
                leadingIcon={IconCheck}
                loading={busyAction === "confirm"}
                onClick={() => void handleConfirm(false)}
              >
                {"保留"}
              </Button>
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconPin}
                loading={busyAction === "confirm-pin"}
                onClick={() => void handleConfirm(true)}
              >
                {"保留并钉住"}
              </Button>
              <Button
                variant="ghost"
                size="compact"
                loading={busyAction === "delete"}
                onClick={() => void handleDelete()}
              >
                {"撤回"}
              </Button>
            </div>
          </div>
        ) : null}

        <section className="pj-hub-section">
          {liveItem.resolvedBlocks.length > 0 ? (
            <DeclarativeSurfaceRenderer
              blocks={liveItem.resolvedBlocks}
              onOpenFile={
                effectiveProjectId && onOpenFile
                  ? (relPath, line) => onOpenFile(effectiveProjectId, relPath, line)
                  : undefined
              }
              onAction={act => void handleAction(act)}
            />
          ) : (
            <p className="text-caption text-muted-foreground">
              {"该工作面尚未配置数据源或展示块。"}
            </p>
          )}
        </section>
      </div>
    </div>
  );
}
