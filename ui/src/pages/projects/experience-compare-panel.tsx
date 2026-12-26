import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconActivity,
  IconBook,
  IconCheck,
  IconChevronLeft,
  IconChevronRight,
  IconClick,
  IconCopy,
  IconCrosshair,
  IconDeviceDesktop,
  IconDeviceLaptop,
  IconDeviceMobile,
  IconEyeCheck,
  IconGauge,
  IconLink,
  IconMicroscope,
  IconPlayerPause,
  IconPlayerPlay,
  IconRefresh,
  IconSend,
  IconX,
} from "@tabler/icons-react";
import {
  Button,
  HairlineRow,
  IconButton,
  Segmented,
  subscribeBodyClass,
  Switch,
  TextField,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type CompareLayoutMode,
  type CompareSessionSpec,
  type CompareViewportPreset,
  type FrontendPerfMetrics,
  type LiveDomAuditReport,
  type PreparedCompareBridge,
  type VisualGatePolicy,
  type VisualRedlineRuleMeta,
  type WorkspaceItem,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";
import { VisualGateStrip } from "./visual-gate-strip";

interface PickedElement {
  slot: "before" | "after";
  selector: string;
  componentStack: string[];
  textPreview: string;
  computedSummary: string;
  animationTimestampMs: number | null;
  playbackRate: number;
}

const SPEED_ITEMS = [
  { value: "1", label: "1×" },
  { value: "0.5", label: "0.5×" },
  { value: "0.25", label: "0.25×" },
  { value: "0.1", label: "0.1×" },
];

const VIEWPORT_LABELS: Record<CompareViewportPreset, string> = {
  fluid: "自适应",
  desktop_1440: "1440×900",
  laptop_1280: "1280×800",
  mobile_390: "390×844",
};

const VIEWPORT_TARGET_WIDTH: Record<CompareViewportPreset, number | null> = {
  fluid: null,
  desktop_1440: 1440,
  laptop_1280: 1280,
  mobile_390: 390,
};

function isValidLoopbackPreviewUrl(raw: string): boolean {
  const t = raw.trim();
  if (!t) return true;
  if (t.length > 512 || /[\s\x00-\x1f\x7f]/.test(t)) return false;
  try {
    const u = new URL(t);
    if (u.protocol !== "http:" && u.protocol !== "https:") return false;
    if (u.username || u.password) return false;
    const h = u.hostname.toLowerCase();
    if (h !== "127.0.0.1" && h !== "localhost" && h !== "[::1]" && h !== "::1") return false;
    if (u.port) {
      const p = Number(u.port);
      if (!Number.isInteger(p) || p < 1 || p > 65535) return false;
    }
    return true;
  } catch {
    return false;
  }
}

function readReducedMotionPref(): boolean {
  if (typeof document !== "undefined") {
    const attr = document.body.getAttribute("data-motion");
    if (attr === "off" || attr === "reduced") return true;
  }
  if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
    return window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  }
  return false;
}

export function ExperienceComparePanel({
  projectId,
  projectName,
  compareSessions = [],
  workspaceItems = [],
  visualGatePolicy,
  visualGateRules = [],
  onChanged,
  onOpenPerfAutopsy,
}: {
  projectId: string | null;
  projectName?: string | null;
  compareSessions?: CompareSessionSpec[];
  workspaceItems?: WorkspaceItem[];
  visualGatePolicy?: VisualGatePolicy | null;
  visualGateRules?: VisualRedlineRuleMeta[];
  onChanged: () => Promise<void> | void;
  onOpenPerfAutopsy?: () => void;
}) {
  const bridge = getProjectBridge();
  const activeSession = useMemo(
    () =>
      compareSessions.find(s => !projectId || s.projectId === projectId) ??
      compareSessions[0] ??
      null,
    [compareSessions, projectId],
  );

  const [layoutMode, setLayoutMode] = useState<CompareLayoutMode>(
    activeSession?.layoutMode ?? "split",
  );
  const [viewportPreset, setViewportPreset] = useState<CompareViewportPreset>(
    activeSession?.viewportPreset ?? "fluid",
  );
  const [playbackRate, setPlaybackRate] = useState<number>(activeSession?.playbackRate ?? 1);
  const [paused, setPaused] = useState(false);
  const [animTimestampMs, setAnimTimestampMs] = useState<number>(0);
  const [syncScroll, setSyncScroll] = useState<boolean>(activeSession?.syncScroll ?? true);
  const [syncClick, setSyncClick] = useState<boolean>(activeSession?.syncClick ?? true);
  const [annotateMode, setAnnotateMode] = useState(false);
  const [curtainPct, setCurtainPct] = useState(50);
  const [draggingCurtain, setDraggingCurtain] = useState(false);

  const [configOpen, setConfigOpen] = useState(false);
  const [beforeUrlInput, setBeforeUrlInput] = useState(activeSession?.beforeUrl ?? "");
  const [afterUrlInput, setAfterUrlInput] = useState(activeSession?.afterUrl ?? "");
  const [titleInput, setTitleInput] = useState(activeSession?.title ?? "");
  const [prepared, setPrepared] = useState<PreparedCompareBridge | null>(null);
  const [bridgeEpoch, setBridgeEpoch] = useState<number>(0);
  const [bridgeBusy, setBridgeBusy] = useState(false);

  const [picked, setPicked] = useState<PickedElement | null>(null);
  const [note, setNote] = useState("");
  const [expected, setExpected] = useState("");
  const [recordLesson, setRecordLesson] = useState(true);
  const [submittingNote, setSubmittingNote] = useState(false);
  const [promotingId, setPromotingId] = useState<string | null>(null);
  const [domAudit, setDomAudit] = useState<{
    before?: LiveDomAuditReport | null;
    after?: LiveDomAuditReport | null;
  }>({});
  const [livePerf, setLivePerf] = useState<{
    before?: FrontendPerfMetrics | null;
    after?: FrontendPerfMetrics | null;
  }>({});
  const [perfProbing, setPerfProbing] = useState(false);
  const [savingPerf, setSavingPerf] = useState(false);
  const [isDarkTheme, setIsDarkTheme] = useState<boolean>(() =>
    typeof document !== "undefined" ? document.body.classList.contains("dark") : false,
  );
  const [reducedMotion, setReducedMotion] = useState<boolean>(readReducedMotionPref);
  const [measuredPaneW, setMeasuredPaneW] = useState<number>(0);

  const beforeFrameRef = useRef<HTMLIFrameElement | null>(null);
  const afterFrameRef = useRef<HTMLIFrameElement | null>(null);
  const stageRootRef = useRef<HTMLElement | null>(null);
  const paneMeasureRef = useRef<HTMLDivElement | null>(null);
  const curtainVpFrameRef = useRef<HTMLDivElement | null>(null);
  const perfProbeTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (perfProbeTimerRef.current != null) {
        window.clearTimeout(perfProbeTimerRef.current);
        perfProbeTimerRef.current = null;
      }
    };
  }, []);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const syncBody = () => {
      setIsDarkTheme(document.body.classList.contains("dark"));
      setReducedMotion(readReducedMotionPref());
    };
    syncBody();
    const unsub = subscribeBodyClass(syncBody);
    const mq =
      typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-reduced-motion: reduce)")
        : null;
    mq?.addEventListener?.("change", syncBody);
    return () => {
      unsub();
      mq?.removeEventListener?.("change", syncBody);
    };
  }, []);

  // Measure actual available viewport shell width so 1440 / 1280 / 390 render at real logical widths
  useEffect(() => {
    const el = paneMeasureRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const update = () => {
      const w = Math.round(el.clientWidth);
      if (w > 0) setMeasuredPaneW(w);
    };
    update();
    const ro = new ResizeObserver(update);
    ro.observe(el);
    return () => ro.disconnect();
  }, [layoutMode]);

  const targetLogicalW = VIEWPORT_TARGET_WIDTH[viewportPreset];
  const viewportScale = useMemo(() => {
    if (!targetLogicalW || measuredPaneW <= 0) return 1;
    const insetPad = viewportPreset === "mobile_390" && measuredPaneW > targetLogicalW + 16 ? 16 : 0;
    const avail = Math.max(120, measuredPaneW - insetPad);
    return Math.min(1, Math.max(0.2, avail / targetLogicalW));
  }, [targetLogicalW, measuredPaneW, viewportPreset]);

  useEffect(() => {
    const root = stageRootRef.current;
    if (!root) return;
    root.style.setProperty("--curtain-pct", `${curtainPct}%`);
    if (targetLogicalW) {
      root.style.setProperty("--vp-w", `${targetLogicalW}px`);
      root.style.setProperty("--vp-scale", String(Number(viewportScale.toFixed(4))));
    } else {
      root.style.setProperty("--vp-w", "100%");
      root.style.setProperty("--vp-scale", "1");
    }
  }, [curtainPct, targetLogicalW, viewportScale, layoutMode]);

  // Sync all session controls when activeSession switches or updates externally (CLI / MCP)
  useEffect(() => {
    if (!activeSession) return;
    setBeforeUrlInput(activeSession.beforeUrl ?? "");
    setAfterUrlInput(activeSession.afterUrl ?? "");
    setTitleInput(activeSession.title ?? "");
    setLayoutMode(activeSession.layoutMode ?? "split");
    setViewportPreset(activeSession.viewportPreset ?? "fluid");
    setPlaybackRate(activeSession.playbackRate ?? 1);
    setSyncScroll(activeSession.syncScroll ?? true);
    setSyncClick(activeSession.syncClick ?? true);
  }, [activeSession?.id, activeSession?.updatedAt]);

  // Escape keyboard escape hatch: dismiss composer first, then exit annotateMode
  useEffect(() => {
    if (!picked && !annotateMode) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (picked) {
        e.preventDefault();
        setPicked(null);
      } else if (annotateMode) {
        e.preventDefault();
        setAnnotateMode(false);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [picked, annotateMode]);

  const prepareBridge = useCallback(
    async (bUrl: string | null, aUrl: string | null) => {
      if (!bridge?.meshCompareBridgePrepare) return false;
      setBridgeBusy(true);
      try {
        const res = await bridge.meshCompareBridgePrepare(bUrl, aUrl);
        if (res.ok) {
          const initialTheme =
            typeof document !== "undefined" && document.body.classList.contains("dark")
              ? "dark"
              : "light";
          const appendInitialTheme = (url: string, mode: string) => {
            if (mode !== "sandbox" || /[?&]theme=(light|dark)/.test(url)) return url;
            return `${url}${url.includes("?") ? "&" : "?"}theme=${initialTheme}`;
          };
          setPrepared({
            ...res.bridge,
            beforeIframeUrl: appendInitialTheme(res.bridge.beforeIframeUrl, res.bridge.beforeMode),
            afterIframeUrl: appendInitialTheme(res.bridge.afterIframeUrl, res.bridge.afterMode),
          });
          setBridgeEpoch(e => e + 1);
          return true;
        }
        toast.show("本地预览桥仅支持本机 localhost / 127.0.0.1 / [::1] 合法端口", { tone: "warn" });
        return false;
      } finally {
        setBridgeBusy(false);
      }
    },
    [bridge],
  );

  useEffect(() => {
    void prepareBridge(activeSession?.beforeUrl ?? null, activeSession?.afterUrl ?? null);
  }, [activeSession?.beforeUrl, activeSession?.afterUrl, prepareBridge]);

  const beforeTargetOrigin = useMemo(() => {
    const raw = prepared?.beforeOrigin || prepared?.origin;
    if (raw) return raw;
    return typeof window !== "undefined" ? window.location.origin : "*";
  }, [prepared?.beforeOrigin, prepared?.origin]);

  const afterTargetOrigin = useMemo(() => {
    const raw = prepared?.afterOrigin || prepared?.origin;
    if (raw) return raw;
    return typeof window !== "undefined" ? window.location.origin : "*";
  }, [prepared?.afterOrigin, prepared?.origin]);

  const postToFrames = useCallback(
    (payload: Record<string, unknown>, target?: "before" | "after" | "both") => {
      const mode = target ?? "both";
      if (mode === "both" || mode === "before") {
        beforeFrameRef.current?.contentWindow?.postMessage(payload, beforeTargetOrigin);
      }
      if (mode === "both" || mode === "after") {
        afterFrameRef.current?.contentWindow?.postMessage(payload, afterTargetOrigin);
      }
    },
    [beforeTargetOrigin, afterTargetOrigin],
  );

  const pushOptionsToFrames = useCallback(() => {
    postToFrames({
      type: "helm:set-options",
      theme: isDarkTheme ? "dark" : "light",
      reducedMotion,
      annotateMode,
      syncScroll,
      syncClick,
      playbackRate,
      paused,
    });
  }, [isDarkTheme, reducedMotion, annotateMode, syncScroll, syncClick, playbackRate, paused, postToFrames]);

  // Live-sync theme / reducedMotion / speed / pause without reloading iframe URLs
  useEffect(() => {
    pushOptionsToFrames();
  }, [pushOptionsToFrames]);

  useEffect(() => {
    const onMessage = (ev: MessageEvent) => {
      const beforeWin = beforeFrameRef.current?.contentWindow ?? null;
      const afterWin = afterFrameRef.current?.contentWindow ?? null;
      let fromSlot: "before" | "after" | null = null;
      let expectedOrigin: string | null = null;
      if (ev.source && ev.source === beforeWin) {
        fromSlot = "before";
        expectedOrigin = beforeTargetOrigin;
      } else if (ev.source && ev.source === afterWin) {
        fromSlot = "after";
        expectedOrigin = afterTargetOrigin;
      } else {
        return;
      }
      if (expectedOrigin && expectedOrigin !== "*" && ev.origin !== expectedOrigin) {
        return;
      }
      const msg = ev.data;
      if (!msg || typeof msg !== "object" || typeof msg.type !== "string") return;
      const otherSlot: "before" | "after" = fromSlot === "before" ? "after" : "before";

      if (msg.type === "helm:scroll" && syncScroll) {
        postToFrames(
          { type: "helm:apply-scroll", ratioX: msg.ratioX ?? 0, ratioY: msg.ratioY ?? 0 },
          otherSlot,
        );
      } else if (msg.type === "helm:click" && syncClick) {
        postToFrames(
          { type: "helm:apply-click", selector: msg.selector ?? null, rx: msg.rx, ry: msg.ry },
          otherSlot,
        );
      } else if (msg.type === "helm:anim-time" && typeof msg.timestampMs === "number") {
        if (fromSlot === "after" || layoutMode === "single") {
          setAnimTimestampMs(msg.timestampMs);
        }
      } else if (msg.type === "helm:annotate-cancel") {
        setPicked(prev => {
          if (prev) return null;
          setAnnotateMode(false);
          return null;
        });
      } else if (msg.type === "helm:annotate-pick") {
        setPicked({
          slot: fromSlot,
          selector: String(msg.selector || ""),
          componentStack: Array.isArray(msg.componentStack) ? msg.componentStack.map(String) : [],
          textPreview: String(msg.textPreview || ""),
          computedSummary: String(msg.computedSummary || ""),
          animationTimestampMs:
            typeof msg.animationTimestampMs === "number" ? msg.animationTimestampMs : null,
          playbackRate: typeof msg.playbackRate === "number" ? msg.playbackRate : playbackRate,
        });
      } else if (msg.type === "helm:dom-audit-result" && msg.report) {
        setDomAudit(prev => ({ ...prev, [fromSlot]: msg.report as LiveDomAuditReport }));
      } else if (msg.type === "helm:perf-probe-result" && msg.metrics) {
        setLivePerf(prev => {
          const next = { ...prev, [fromSlot]: msg.metrics as FrontendPerfMetrics };
          const allReady = layoutMode === "single" ? Boolean(next.after) : Boolean(next.before && next.after);
          if (allReady) {
            if (perfProbeTimerRef.current != null) {
              window.clearTimeout(perfProbeTimerRef.current);
              perfProbeTimerRef.current = null;
            }
            setPerfProbing(false);
          }
          return next;
        });
      }
    };
    window.addEventListener("message", onMessage);
    return () => window.removeEventListener("message", onMessage);
  }, [syncScroll, syncClick, playbackRate, layoutMode, beforeTargetOrigin, afterTargetOrigin, postToFrames]);

  const handleSaveUrls = async (useSandbox = false) => {
    const b = useSandbox ? null : beforeUrlInput.trim() || null;
    const a = useSandbox ? null : afterUrlInput.trim() || null;
    if (!useSandbox && (!isValidLoopbackPreviewUrl(b ?? "") || !isValidLoopbackPreviewUrl(a ?? ""))) {
      toast.show("地址校验失败：仅允许本地 localhost / 127.0.0.1 / [::1] 合法端口", { tone: "warn" });
      return;
    }
    if (useSandbox) {
      setBeforeUrlInput("");
      setAfterUrlInput("");
    }
    if (projectId && bridge?.meshCompareUpsert) {
      const saved = await bridge.meshCompareUpsert({
        id: activeSession?.id ?? null,
        projectId,
        title: titleInput.trim() || "改前 / 改后体验对比",
        beforeUrl: b,
        afterUrl: a,
        viewportPreset,
        layoutMode,
        playbackRate,
        syncScroll,
        syncClick,
      });
      if (!saved.ok) {
        toast.show("地址校验失败：仅允许本地 localhost / 127.0.0.1 / [::1] 服务", { tone: "warn" });
        return;
      }
      await onChanged();
    }
    const ok = await prepareBridge(b, a);
    if (!ok) return;
    setConfigOpen(false);
    toast.show(useSandbox ? "已切回内置体验对比沙盒" : "已连接本地同源预览桥");
  };

  const handleStep = (deltaMs: number) => {
    setPaused(true);
    postToFrames({ type: "helm:step-anim", deltaMs });
  };

  const handleRunDomAudit = () => {
    setDomAudit({});
    postToFrames({ type: "helm:run-dom-audit" });
    toast.show("正在对预览视口执行实时 DOM 裁切与动效体检");
  };

  const handleRunPerfProbe = () => {
    if (perfProbeTimerRef.current != null) {
      window.clearTimeout(perfProbeTimerRef.current);
      perfProbeTimerRef.current = null;
    }
    setLivePerf({});
    setPerfProbing(true);
    postToFrames({ type: "helm:run-perf-probe" });
    perfProbeTimerRef.current = window.setTimeout(() => {
      perfProbeTimerRef.current = null;
      setPerfProbing(false);
    }, 1800);
    toast.show("正在对改前/改后视口执行 900ms 真实帧率与长任务采样");
  };

  const handleSavePerfToAutopsy = async () => {
    if (!projectId || !bridge?.meshPerfRecord) return;
    if (!livePerf.before && !livePerf.after) return;
    setSavingPerf(true);
    try {
      const groupKey = activeSession?.id ? `compare-${activeSession.id}` : "compare-frontend-live";
      const baseTitle = activeSession?.title || (projectName ? `${projectName} 前端体验对比` : "前端体验对比");
      let savedCount = 0;
      if (livePerf.before) {
        const r1 = await bridge.meshPerfRecord({
          projectId,
          groupKey,
          title: `${baseTitle}（改前实测）`,
          domain: "frontend",
          phase: "before",
          provenance: "measured",
          sourceAgent: "compare-probe",
          urlOrCommand: activeSession?.beforeUrl ?? "compare-sandbox://before",
          frontend: livePerf.before,
        });
        if (r1.ok) savedCount += 1;
      }
      if (livePerf.after) {
        const r2 = await bridge.meshPerfRecord({
          projectId,
          groupKey,
          title: `${baseTitle}（改后实测）`,
          domain: "frontend",
          phase: "after",
          provenance: "measured",
          sourceAgent: "compare-probe",
          urlOrCommand: activeSession?.afterUrl ?? "compare-sandbox://after",
          frontend: livePerf.after,
        });
        if (r2.ok) savedCount += 1;
      }
      if (savedCount > 0) {
        toast.show(`已将 ${savedCount} 条前端实测样本存入性能验尸台`);
        await onChanged();
      } else {
        toast.show("写入性能验尸台失败", { tone: "warn" });
      }
    } finally {
      setSavingPerf(false);
    }
  };

  const updateCurtainFromClientX = (clientX: number) => {
    const box = curtainVpFrameRef.current;
    if (!box) return;
    const rect = box.getBoundingClientRect();
    if (rect.width <= 0) return;
    const pct = Math.round(((clientX - rect.left) / rect.width) * 100);
    setCurtainPct(Math.max(5, Math.min(95, pct)));
  };

  const handleSubmitAnnotation = async () => {
    if (!projectId || !bridge?.meshVisualAnnotate || !picked) return;
    if (!note.trim()) {
      toast.show("请用一句话描述观察到的视觉或动效问题", { tone: "warn" });
      return;
    }
    setSubmittingNote(true);
    try {
      const vpLabel = `${VIEWPORT_LABELS[viewportPreset]} · ${isDarkTheme ? "dark" : "light"}`;
      const res = await bridge.meshVisualAnnotate({
        projectId,
        sessionId: activeSession?.id ?? null,
        side: picked.slot,
        note: note.trim(),
        expected: expected.trim() || null,
        selector: picked.selector || null,
        componentStack: picked.componentStack,
        viewport: vpLabel,
        beforeAfterRef: activeSession?.title ?? "compare-sandbox",
        animationTimestampMs: picked.animationTimestampMs,
        playbackRate: picked.playbackRate,
        computedSummary: picked.computedSummary || null,
        recordLesson,
      });
      if (res.ok) {
        await copyPlainText(
          res.result.agentPrompt,
          res.result.lesson
            ? "批注已派发给 Agent、复制到剪贴板并同步记入错题本"
            : "批注已派发给 Agent 并复制精准修复指令",
        );
        setPicked(null);
        setNote("");
        setExpected("");
        await onChanged();
      } else {
        toast.show("提交视觉批注失败", { tone: "warn" });
      }
    } finally {
      setSubmittingNote(false);
    }
  };

  const handlePromoteFinding = async (item: WorkspaceItem) => {
    if (!bridge?.meshFindingPromoteLesson) return;
    setPromotingId(item.id);
    try {
      const res = await bridge.meshFindingPromoteLesson(item.projectId, item.id);
      if (res.ok) {
        toast.show("已将该条视觉驳回沉淀入项目错题本");
        await onChanged();
      } else {
        toast.show("记入错题本失败", { tone: "warn" });
      }
    } finally {
      setPromotingId(null);
    }
  };

  const visualFindings = useMemo(
    () =>
      workspaceItems
        .filter(
          i =>
            i.kind === "finding" &&
            (!projectId || i.projectId === projectId) &&
            (i.tags.includes("visual-annotation") ||
              i.tags.includes("visual-hard-gate") ||
              i.finding?.selector != null ||
              i.finding?.category === "ui" ||
              i.finding?.category === "motion"),
        )
        .slice(0, 8),
    [workspaceItems, projectId],
  );

  const beforeSrc = prepared?.beforeIframeUrl ?? "";
  const afterSrc = prepared?.afterIframeUrl ?? "";
  const vpHeaderTag =
    targetLogicalW && viewportScale < 0.995
      ? `${VIEWPORT_LABELS[viewportPreset]} · ${Math.round(viewportScale * 100)}%`
      : VIEWPORT_LABELS[viewportPreset];

  return (
    <div className="pj-hub-inspector-inner" data-hub-compare-panel>
      <header className="pj-hub-seat-header">
        <div className="flex flex-col gap-0.5">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <IconEyeCheck size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
            <h2 className="truncate text-subtitle font-semibold text-foreground">
              {projectName ? `体验对比台 · ${projectName}` : "体验对比台（改前 / 改后实时验收）"}
            </h2>
            <span className="pj-pill pj-pill-neutral shrink-0">
              {prepared?.afterMode === "proxy" ? "本地开发服同源桥" : "内置对比沙盒"}
            </span>
          </div>
          <p className="text-micro text-muted-foreground">
            {"同屏对比改前与改后实渲染：支持真实视口等比缩放、同步滚动/点击、0.1×–1× 慢放定格与 ±50ms 逐帧检查、点选批注直通 Agent。"}
          </p>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          <Button
            variant={configOpen ? "secondary" : "ghost"}
            size="compact"
            leadingIcon={IconLink}
            onClick={() => setConfigOpen(v => !v)}
          >
            {configOpen ? "收起地址" : "本地端口"}
          </Button>
          <Button
            variant="ghost"
            size="compact"
            leadingIcon={IconMicroscope}
            onClick={handleRunDomAudit}
          >
            {"DOM 体检"}
          </Button>
          <span className="inline-flex shrink-0" data-compare-perf-probe-btn>
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconGauge}
              loading={perfProbing}
              onClick={handleRunPerfProbe}
            >
              {"前端采样"}
            </Button>
          </span>
          <IconButton
            icon={IconRefresh}
            size="compact"
            label="重载对比视口"
            disabled={bridgeBusy}
            onClick={() =>
              void prepareBridge(activeSession?.beforeUrl ?? null, activeSession?.afterUrl ?? null)
            }
          />
        </div>
      </header>

      {/* Compact Experience Control Strip (2 balanced rows across 1280 & 1440) */}
      <div className="pj-compare-toolbar tabular-nums" data-compare-toolbar>
        <div className="pj-compare-toolbar-row">
          <div className="flex flex-wrap items-center gap-2">
            <Segmented
              size="compact"
              value={layoutMode}
              onChange={v => setLayoutMode(v as CompareLayoutMode)}
              aria-label="切换对比布局"
              items={[
                { value: "split", label: "左右并排" },
                { value: "curtain", label: "帘幕叠比" },
                { value: "single", label: "仅看改后" },
              ]}
            />
            <Segmented
              size="compact"
              value={viewportPreset}
              onChange={v => setViewportPreset(v as CompareViewportPreset)}
              aria-label="切换预览视口宽度"
              items={[
                { value: "fluid", label: "自适应" },
                { value: "desktop_1440", label: "1440" },
                { value: "laptop_1280", label: "1280" },
                { value: "mobile_390", label: "390" },
              ]}
            />
          </div>
          <span className="inline-flex shrink-0" data-compare-annotate-toggle>
            <Button
              variant={annotateMode ? "primary" : "secondary"}
              size="compact"
              leadingIcon={IconCrosshair}
              onClick={() => setAnnotateMode(v => !v)}
            >
              {annotateMode ? "点选批注中 (Esc 退出)" : "点选批注"}
            </Button>
          </span>
        </div>

        <div className="pj-compare-toolbar-row">
          <div className="flex flex-wrap items-center gap-1.5">
            <Segmented
              size="compact"
              value={String(playbackRate)}
              onChange={v => setPlaybackRate(Number(v) || 1)}
              aria-label="切换动效播放倍速"
              items={SPEED_ITEMS}
            />
            <Button
              variant={paused ? "primary" : "secondary"}
              size="compact"
              leadingIcon={paused ? IconPlayerPlay : IconPlayerPause}
              onClick={() => setPaused(v => !v)}
            >
              {paused ? "继续" : "定格"}
            </Button>
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconChevronLeft}
              onClick={() => handleStep(-50)}
            >
              {"-50ms"}
            </Button>
            <Button
              variant="ghost"
              size="compact"
              trailingIcon={IconChevronRight}
              onClick={() => handleStep(50)}
            >
              {"+50ms"}
            </Button>
            <span
              className="font-mono text-micro text-muted-foreground tabular-nums"
              data-compare-anim-clock
            >
              {`${animTimestampMs} ms`}
            </span>
          </div>

          <div className="flex flex-wrap items-center gap-3">
            <label className="pj-compare-switch-label text-micro text-foreground">
              <span>{"同步滚动"}</span>
              <Switch
                checked={syncScroll}
                onChange={setSyncScroll}
                label="启用改前改后同步滚动"
                labelHidden
              />
            </label>
            <label className="pj-compare-switch-label text-micro text-foreground">
              <IconClick size={13} className="text-muted-foreground" aria-hidden="true" />
              <span>{"同步点击"}</span>
              <Switch
                checked={syncClick}
                onChange={setSyncClick}
                label="启用改前改后同步点击"
                labelHidden
              />
            </label>
          </div>
        </div>
      </div>

      <div className="pj-hub-inspector-scroll">
        {/* Optional local dev-server URL configuration drawer */}
        {configOpen ? (
          <section className="pj-hub-section" data-compare-url-form>
            <div className="flex flex-col gap-2.5 rounded-xl border border-border/50 bg-card p-3">
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <TextField
                  label="改前本地预览地址（仅限 localhost / 127.0.0.1）"
                  placeholder="例如 http://127.0.0.1:4173"
                  value={beforeUrlInput}
                  onChange={setBeforeUrlInput}
                  maxLength={256}
                  fullWidth
                />
                <TextField
                  label="改后本地预览地址（仅限 localhost / 127.0.0.1）"
                  placeholder="例如 http://127.0.0.1:5173"
                  value={afterUrlInput}
                  onChange={setAfterUrlInput}
                  maxLength={256}
                  fullWidth
                />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-micro text-muted-foreground">
                  {"Helm 通过本机随机端口独立代理剥离跨域限制，支持根相对路径 SPA，永不转发外网；留空则加载内置沙盒。"}
                </span>
                <div className="flex items-center gap-2">
                  <Button variant="ghost" size="compact" onClick={() => void handleSaveUrls(true)}>
                    {"使用内置沙盒"}
                  </Button>
                  <Button
                    variant="primary"
                    size="compact"
                    loading={bridgeBusy}
                    onClick={() => void handleSaveUrls(false)}
                  >
                    {"连接对比预览"}
                  </Button>
                </div>
              </div>
            </div>
          </section>
        ) : null}

        {/* Click-to-Annotate Floating Card (bg-card keeps status pills crisp in Light & Dark) */}
        {picked ? (
          <section className="pj-hub-section" data-compare-annotation-composer>
            <div className="flex flex-col gap-2.5 rounded-xl border border-border/70 bg-card p-3">
              <div className="flex items-start justify-between gap-2">
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="pj-pill pj-pill-head">
                      {picked.slot === "before" ? "改前画面" : "改后画面"}
                    </span>
                    {picked.componentStack.length > 0 ? (
                      <span
                        className="kit-status-tag max-w-full truncate font-mono"
                        title={picked.componentStack.join(" > ")}
                      >
                        {picked.componentStack.join(" > ")}
                      </span>
                    ) : null}
                    {picked.animationTimestampMs != null ? (
                      <span className="kit-status-tag font-mono tabular-nums">
                        {`${picked.animationTimestampMs}ms · ${picked.playbackRate}×`}
                      </span>
                    ) : null}
                  </div>
                  <p className="mt-1 truncate font-mono text-micro text-muted-foreground" title={picked.selector || undefined}>
                    {picked.selector || "(未捕获选择器)"}
                  </p>
                  {picked.computedSummary ? (
                    <p className="mt-0.5 text-micro text-muted-foreground tabular-nums">
                      {picked.computedSummary}
                    </p>
                  ) : null}
                </div>
                <IconButton
                  icon={IconX}
                  size="compact"
                  label="取消此条批注"
                  onClick={() => setPicked(null)}
                />
              </div>

              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <TextField
                  label="哪里看着不舒服 / 哪里有瑕疵"
                  placeholder="例如：圆角不够圆润，悬停时卡片高度抖动"
                  value={note}
                  onChange={setNote}
                  maxLength={360}
                  fullWidth
                />
                <TextField
                  label="期望改成的效果（可选）"
                  placeholder="例如：统一使用 rounded-xl 与仅对 transform 做临界阻尼动效"
                  value={expected}
                  onChange={setExpected}
                  maxLength={320}
                  fullWidth
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <label className="pj-compare-switch-label text-micro text-foreground">
                  <span>{"同时沉淀入项目错题本（下次自动防再犯）"}</span>
                  <Switch
                    checked={recordLesson}
                    onChange={setRecordLesson}
                    label="同时记入项目错题本"
                    labelHidden
                  />
                </label>
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconSend}
                  loading={submittingNote}
                  disabled={!projectId || !note.trim()}
                  onClick={() => void handleSubmitAnnotation()}
                >
                  {"发给 Agent 并复制指令"}
                </Button>
              </div>
            </div>
          </section>
        ) : null}

        {/* Live DOM Audit Readout Strip (zero-noise: renders only after clicking DOM 体检) */}
        {(domAudit.before || domAudit.after) ? (
          <section className="pj-hub-section" data-compare-dom-audit>
            <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
              {(["before", "after"] as const).map(slot => {
                const rep = domAudit[slot];
                if (!rep) return null;
                const issues =
                  rep.docOverflowX + rep.clipped + rep.layoutTransitions + rep.smallTargets + rep.brokenImages;
                return (
                  <div
                    key={slot}
                    className="flex flex-col gap-1 rounded-xl border border-border/50 bg-card px-3 py-2 text-micro"
                  >
                    <div className="flex items-center justify-between gap-2">
                      <span className="font-semibold text-foreground">
                        {slot === "before" ? "改前 DOM 体检" : "改后 DOM 体检"}
                      </span>
                      <span className={`pj-pill tabular-nums ${issues === 0 ? "pj-pill-ok" : "pj-pill-warn"}`}>
                        {issues === 0 ? `0 项异常 · ${rep.viewport}` : `${issues} 项异常 · ${rep.viewport}`}
                      </span>
                    </div>
                    <div className="flex flex-wrap gap-x-3 gap-y-0.5 text-muted-foreground tabular-nums">
                      <span>{`横向溢出 ${rep.docOverflowX}px`}</span>
                      <span>{`裁切 ${rep.clipped}`}</span>
                      <span>{`布局过渡 ${rep.layoutTransitions}`}</span>
                      <span>{`小热区 ${rep.smallTargets}`}</span>
                      <span>{`破图 ${rep.brokenImages}`}</span>
                    </div>
                    {rep.samples.length > 0 ? (
                      <p className="truncate font-mono text-muted-foreground" title={rep.samples.join("；")}>
                        {rep.samples.slice(0, 2).join(" · ")}
                      </p>
                    ) : null}
                  </div>
                );
              })}
            </div>
          </section>
        ) : null}

        {/* Live Frontend Perf Probe Readout Strip */}
        {(livePerf.before || livePerf.after) ? (
          <section className="pj-hub-section" data-compare-perf-result>
            <div className="flex flex-col gap-2 rounded-xl border border-border/50 bg-card px-3 py-2.5 text-micro">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  <IconGauge size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span className="font-semibold text-foreground">
                    {"前端实时帧率与长任务采样结果（900ms 真实探针）"}
                  </span>
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  <span className="inline-flex shrink-0" data-compare-perf-save-btn>
                    <Button
                      variant="primary"
                      size="compact"
                      leadingIcon={IconActivity}
                      loading={savingPerf}
                      disabled={!projectId}
                      onClick={() => void handleSavePerfToAutopsy()}
                    >
                      {"存入性能验尸台"}
                    </Button>
                  </span>
                  {onOpenPerfAutopsy ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      onClick={onOpenPerfAutopsy}
                    >
                      {"查看证据卡"}
                    </Button>
                  ) : null}
                  <IconButton
                    icon={IconX}
                    size="compact"
                    label="收起前端采样结果"
                    onClick={() => setLivePerf({})}
                  />
                </div>
              </div>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 tabular-nums">
                {(["before", "after"] as const).map(slot => {
                  const m = livePerf[slot];
                  if (!m) return null;
                  return (
                    <div
                      key={slot}
                      className="flex flex-wrap items-center justify-between gap-x-2.5 gap-y-1 rounded-lg border border-border/40 bg-surface-1 px-2.5 py-1.5"
                    >
                      <span className="font-semibold text-foreground">
                        {slot === "before" ? "改前采样" : "改后采样"}
                      </span>
                      <div className="flex flex-wrap gap-x-2.5 gap-y-0.5 text-muted-foreground">
                        <span>{`FPS ${m.avgFps != null ? m.avgFps.toFixed(1) : "未知"}`}</span>
                        <span>{`掉帧 ${m.droppedFrames != null ? m.droppedFrames : "未知"}`}</span>
                        <span>{`长任务 ${m.longTaskCount != null ? m.longTaskCount : "未知"}`}</span>
                        <span>{`CLS ${m.clsScore != null ? m.clsScore.toFixed(3) : "未知"}`}</span>
                        <span>{`JS 堆 ${m.jsHeapMb != null ? `${m.jsHeapMb.toFixed(1)} MB` : "未知"}`}</span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          </section>
        ) : null}

        {/* Dual / Curtain / Single Live Preview Stage */}
        <section
          ref={stageRootRef}
          className="pj-compare-stage-wrap"
          data-compare-stage
          data-layout={layoutMode}
        >
          {layoutMode === "curtain" ? (
            <div className="flex flex-col gap-1.5">
              <div className="pj-compare-curtain-controls" data-viewport={viewportPreset}>
                <div className="grid grid-cols-3 items-center text-micro text-muted-foreground">
                  <span className="truncate">{activeSession?.beforeLabel ?? "改前基线"}</span>
                  <span className="text-center font-mono font-medium text-foreground tabular-nums">
                    {`${curtainPct}% · ${vpHeaderTag}`}
                  </span>
                  <span className="truncate text-right">{activeSession?.afterLabel ?? "改后新版本"}</span>
                </div>
                <input
                  type="range"
                  min={5}
                  max={95}
                  value={curtainPct}
                  onChange={e => setCurtainPct(Number(e.target.value))}
                  className="pj-compare-range"
                  aria-label="拖动对比帘幕比例"
                />
              </div>
              <div
                ref={paneMeasureRef}
                className="pj-compare-curtain-box"
                data-viewport={viewportPreset}
                data-dragging={draggingCurtain ? "true" : undefined}
              >
                <div ref={curtainVpFrameRef} className="pj-compare-vp-frame">
                  <div className="pj-compare-curtain-layer">
                    <div className="pj-compare-vp-inner">
                      <iframe
                        key={`before-curtain-${bridgeEpoch}`}
                        ref={beforeFrameRef}
                        title="改前基线实时预览"
                        src={beforeSrc}
                        className="pj-compare-frame"
                        onLoad={pushOptionsToFrames}
                      />
                    </div>
                  </div>
                  <div className="pj-compare-curtain-layer pj-compare-curtain-after-layer">
                    <div className="pj-compare-vp-inner">
                      <iframe
                        key={`after-curtain-${bridgeEpoch}`}
                        ref={afterFrameRef}
                        title="改后新版本实时预览"
                        src={afterSrc}
                        className="pj-compare-frame"
                        onLoad={pushOptionsToFrames}
                      />
                    </div>
                  </div>
                  <div
                    role="slider"
                    tabIndex={0}
                    aria-label="拖动帘幕对比分割线"
                    aria-valuemin={5}
                    aria-valuemax={95}
                    aria-valuenow={curtainPct}
                    className="pj-compare-curtain-divider"
                    onPointerDown={e => {
                      e.currentTarget.setPointerCapture(e.pointerId);
                      setDraggingCurtain(true);
                      updateCurtainFromClientX(e.clientX);
                    }}
                    onPointerMove={e => {
                      if (!draggingCurtain) return;
                      updateCurtainFromClientX(e.clientX);
                    }}
                    onPointerUp={e => {
                      if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                        e.currentTarget.releasePointerCapture(e.pointerId);
                      }
                      setDraggingCurtain(false);
                    }}
                    onPointerCancel={() => setDraggingCurtain(false)}
                    onKeyDown={e => {
                      if (e.key === "ArrowLeft") {
                        e.preventDefault();
                        setCurtainPct(p => Math.max(5, p - 5));
                      } else if (e.key === "ArrowRight") {
                        e.preventDefault();
                        setCurtainPct(p => Math.min(95, p + 5));
                      }
                    }}
                  >
                    <span className="pj-compare-curtain-knob" />
                  </div>
                </div>
              </div>
            </div>
          ) : (
            <div
              className={
                layoutMode === "split" ? "pj-compare-split-grid" : "pj-compare-single-grid"
              }
            >
              {layoutMode === "split" ? (
                <div className="pj-compare-pane" data-compare-pane="before">
                  <div className="pj-compare-pane-head">
                    <span className="inline-flex min-w-0 items-center gap-1.5 text-micro font-semibold text-foreground">
                      {viewportPreset === "mobile_390" ? (
                        <IconDeviceMobile size={13} className="shrink-0" aria-hidden="true" />
                      ) : viewportPreset === "laptop_1280" ? (
                        <IconDeviceLaptop size={13} className="shrink-0" aria-hidden="true" />
                      ) : (
                        <IconDeviceDesktop size={13} className="shrink-0" aria-hidden="true" />
                      )}
                      <span className="truncate">{activeSession?.beforeLabel ?? "改前基线"}</span>
                    </span>
                    <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">
                      {vpHeaderTag}
                    </span>
                  </div>
                  <div className="pj-compare-frame-shell" data-viewport={viewportPreset}>
                    <div className="pj-compare-vp-frame">
                      <div className="pj-compare-vp-inner">
                        <iframe
                          key={`before-split-${bridgeEpoch}`}
                          ref={beforeFrameRef}
                          title="改前基线实时预览"
                          src={beforeSrc}
                          className="pj-compare-frame"
                          onLoad={pushOptionsToFrames}
                        />
                      </div>
                    </div>
                  </div>
                </div>
              ) : null}

              <div className="pj-compare-pane" data-compare-pane="after">
                <div className="pj-compare-pane-head">
                  <span className="inline-flex min-w-0 items-center gap-1.5 text-micro font-semibold text-foreground">
                    {viewportPreset === "mobile_390" ? (
                      <IconDeviceMobile size={13} className="shrink-0" aria-hidden="true" />
                    ) : viewportPreset === "laptop_1280" ? (
                      <IconDeviceLaptop size={13} className="shrink-0" aria-hidden="true" />
                    ) : (
                      <IconDeviceDesktop size={13} className="shrink-0" aria-hidden="true" />
                    )}
                    <span className="truncate">{activeSession?.afterLabel ?? "改后新版本"}</span>
                  </span>
                  <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">
                    {`${vpHeaderTag} · ${playbackRate}×`}
                  </span>
                </div>
                <div
                  ref={paneMeasureRef}
                  className="pj-compare-frame-shell"
                  data-viewport={viewportPreset}
                >
                  <div className="pj-compare-vp-frame">
                    <div className="pj-compare-vp-inner">
                      <iframe
                        key={`after-split-${bridgeEpoch}`}
                        ref={afterFrameRef}
                        title="改后新版本实时预览"
                        src={afterSrc}
                        className="pj-compare-frame"
                        onLoad={pushOptionsToFrames}
                      />
                    </div>
                  </div>
                </div>
              </div>
            </div>
          )}
        </section>

        {/* Project Visual Redline Hard Gate Strip */}
        <VisualGateStrip
          surface="inset"
          projectId={projectId}
          initialPolicy={visualGatePolicy}
          initialRules={visualGateRules}
          onPolicyChanged={onChanged}
        />

        {/* Recent Visual Annotations & One-Click Promote to Lessons */}
        {visualFindings.length > 0 ? (
          <section className="pj-hub-section" data-compare-findings-list>
            <div className="pj-hub-section-head">
              <span className="text-caption font-semibold text-foreground">
                {`视觉批注与红线拦截记录 (${visualFindings.length})`}
              </span>
            </div>
            <ul role="list" className="m-0 flex list-none flex-col p-0">
              {visualFindings.map(item => {
                const fp = item.finding;
                const promoted = Boolean(fp?.promotedLessonId);
                return (
                  <li key={item.id} data-visual-finding-item={item.id}>
                    <HairlineRow
                      leading={<IconCrosshair size={14} aria-hidden="true" />}
                      title={
                        <span className="inline-flex flex-wrap items-center gap-1.5">
                          <span>{item.title}</span>
                          {fp?.viewport ? (
                            <span className="kit-status-tag tabular-nums">{fp.viewport}</span>
                          ) : null}
                          {fp?.animationTimestampMs != null ? (
                            <span className="kit-status-tag font-mono tabular-nums">
                              {`${fp.animationTimestampMs}ms`}
                            </span>
                          ) : null}
                          {promoted ? (
                            <span className="pj-pill pj-pill-ok">{"已入错题本"}</span>
                          ) : null}
                        </span>
                      }
                      subtitle={fp?.selector ? `选择器：${fp.selector}` : item.summary ?? undefined}
                      meta={
                        <>
                          {fp?.componentStack && fp.componentStack.length > 0 ? (
                            <span className="font-mono">{fp.componentStack.join(" > ")}</span>
                          ) : null}
                          <span>{formatRunWhen(item.updatedAt)}</span>
                        </>
                      }
                      trailing={
                        <div className="flex shrink-0 items-center gap-1">
                          <IconButton
                            icon={IconCopy}
                            size="compact"
                            label="复制给 Agent 修复"
                            onClick={() =>
                              void copyPlainText(
                                `请修复视觉 Finding ${item.id}：${item.title}${fp?.selector ? `（选择器 ${fp.selector}）` : ""}${fp?.expected ? `，期望：${fp.expected}` : ""}`,
                                "已复制视觉修复指令",
                              )
                            }
                          />
                          {!promoted ? (
                            <Button
                              variant="ghost"
                              size="compact"
                              leadingIcon={IconBook}
                              loading={promotingId === item.id}
                              onClick={() => void handlePromoteFinding(item)}
                            >
                              {"入错题本"}
                            </Button>
                          ) : (
                            <span className="inline-flex items-center gap-1 px-1.5 text-micro text-muted-foreground">
                              <IconCheck size={13} aria-hidden="true" />
                              {"已记"}
                            </span>
                          )}
                        </div>
                      }
                    />
                  </li>
                );
              })}
            </ul>
          </section>
        ) : null}
      </div>
    </div>
  );
}
