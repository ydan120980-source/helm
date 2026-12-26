import { useMemo, useState } from "react";
import {
  IconActivity,
  IconAlertTriangle,
  IconBook,
  IconCheck,
  IconCopy,
  IconCpu,
  IconFlame,
  IconGauge,
  IconPlus,
  IconRefresh,
  IconSend,
  IconServer,
  IconTrash,
  IconX,
} from "@tabler/icons-react";
import {
  Button,
  EmptyState,
  HairlineRow,
  IconButton,
  Segmented,
  Switch,
  TextField,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type MemoryAutopsySummary,
  type MemorySamplePoint,
  type PerfAutopsyRun,
  type PerfEvidenceCard,
  type PerfEvidenceVerdict,
  type PerfPhase,
  type PerfProvenance,
} from "@ui/data";
import { copyPlainText, formatRunWhen } from "./governance-panels";

const VERDICT_META: Record<
  PerfEvidenceVerdict,
  { label: string; pill: string; tone: "ok" | "error" | "warn" | "neutral" }
> = {
  verified_faster: { label: "实测提速成立", pill: "pj-pill-ok", tone: "ok" },
  regressed: { label: "存在回退或泄漏", pill: "pj-pill-error", tone: "error" },
  mixed: { label: "喜忧参半", pill: "pj-pill-warn", tone: "warn" },
  insufficient_evidence: { label: "证据不足", pill: "pj-pill-neutral", tone: "neutral" },
};

const PROVENANCE_LABEL: Record<PerfProvenance, string> = {
  measured: "真实实测",
  agent_reported: "Agent 汇报",
  synthetic: "合成演示",
};

const PHASE_LABEL: Record<PerfPhase, string> = {
  before: "改前基线",
  baseline: "基线",
  after: "改后版本",
  spot: "单次点测",
};

const DOMAIN_LABEL: Record<string, string> = {
  frontend: "前端体感",
  backend: "后端接口",
  fullstack: "前后端全链路",
};

const MEMORY_VERDICT_META: Record<string, { label: string; pill: string }> = {
  leaking: { label: "疑似内存泄漏", pill: "pj-pill-error" },
  watch: { label: "缓慢爬坡需观察", pill: "pj-pill-warn" },
  stable: { label: "稳态平稳", pill: "pj-pill-ok" },
  unknown: { label: "样本不足", pill: "pj-pill-neutral" },
};

function fmtNum(v: number | null | undefined, unit = "", digits = 1): string {
  if (v == null || !Number.isFinite(v)) return "未知";
  const formatted = digits === 0 ? String(Math.round(v)) : Number(v.toFixed(digits)).toString();
  return unit ? `${formatted}${unit}` : formatted;
}

function fmtDeltaPct(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return "—";
  const sign = v > 0 ? "+" : "";
  return `${sign}${v.toFixed(1)}%`;
}

function fmtBytes(v: number | null | undefined): string {
  if (v == null || !Number.isFinite(v)) return "未知";
  if (v >= 1024 * 1024) return `${(v / (1024 * 1024)).toFixed(2)} MB`;
  if (v >= 1024) return `${(v / 1024).toFixed(1)} KB`;
  return `${Math.round(v)} B`;
}

function parseOptionalNumber(raw: string): number | null {
  const t = raw.trim();
  if (!t) return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : null;
}

function isLoopbackHttpUrl(raw: string): boolean {
  const t = raw.trim();
  if (!t || t.length > 512 || /[\s\x00-\x1f\x7f]/.test(t)) return false;
  try {
    const u = new URL(t);
    if (u.protocol !== "http:") return false;
    if (u.username || u.password) return false;
    const h = u.hostname.toLowerCase();
    return h === "127.0.0.1" || h === "localhost" || h === "[::1]" || h === "::1";
  } catch {
    return false;
  }
}

function MemorySlopeChart({
  samples,
  summary,
}: {
  samples: MemorySamplePoint[];
  summary: MemoryAutopsySummary | null | undefined;
}) {
  const chart = useMemo(() => {
    if (samples.length < 2) return null;
    const sorted = [...samples].sort((a, b) => a.elapsedSec - b.elapsedSec);
    const minT = sorted[0].elapsedSec;
    const maxT = sorted[sorted.length - 1].elapsedSec;
    const spanT = Math.max(1, maxT - minT);
    const values = sorted.map(p => p.rssMb);
    const rawMinY = Math.min(...values);
    const rawMaxY = Math.max(...values);
    const padY = Math.max(2, (rawMaxY - rawMinY) * 0.18);
    const minY = Math.max(0, rawMinY - padY);
    const maxY = rawMaxY + padY;
    const spanY = Math.max(1, maxY - minY);

    const left = 10;
    const right = 310;
    const top = 12;
    const bottom = 96;
    const width = right - left;
    const height = bottom - top;

    const coords = sorted.map(p => {
      const x = left + ((p.elapsedSec - minT) / spanT) * width;
      const y = bottom - ((p.rssMb - minY) / spanY) * height;
      return { x: Number(x.toFixed(1)), y: Number(y.toFixed(1)), rssMb: p.rssMb };
    });
    const linePoints = coords.map(c => `${c.x},${c.y}`).join(" ");
    const areaPath = `M ${coords[0].x} ${bottom} ${coords.map(c => `L ${c.x} ${c.y}`).join(" ")} L ${coords[coords.length - 1].x} ${bottom} Z`;
    return { coords, linePoints, areaPath, minY, maxY, durationSec: maxT - minT };
  }, [samples]);

  const verdict = summary?.verdict ?? "unknown";
  const verdictMeta = MEMORY_VERDICT_META[verdict] ?? MEMORY_VERDICT_META.unknown;

  return (
    <div className="pj-perf-subcard" data-perf-memory-card>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <IconCpu size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
          <span className="text-caption font-semibold text-foreground">
            {"稳态内存爬坡监测（OLS 回归）"}
          </span>
        </div>
        <span className={`pj-pill ${verdictMeta.pill}`}>{verdictMeta.label}</span>
      </div>

      {chart ? (
        <div className="pj-perf-mem-chart-wrap" data-verdict={verdict}>
          <svg
            viewBox="0 0 320 108"
            className="pj-perf-mem-svg"
            role="img"
            aria-label={`稳态内存变化曲线，当前判定：${verdictMeta.label}`}
          >
            <line x1="10" y1="12" x2="310" y2="12" className="pj-perf-mem-grid" />
            <line x1="10" y1="54" x2="310" y2="54" className="pj-perf-mem-grid" />
            <line x1="10" y1="96" x2="310" y2="96" className="pj-perf-mem-grid" />
            <path d={chart.areaPath} className="pj-perf-mem-area" />
            <polyline points={chart.linePoints} className="pj-perf-mem-line" />
            {chart.coords.map((pt, idx) => (
              <circle key={idx} cx={pt.x} cy={pt.y} r="3" className="pj-perf-mem-dot" />
            ))}
          </svg>
          <div className="flex items-center justify-between text-micro text-muted-foreground tabular-nums">
            <span>{`起点 ${fmtNum(summary?.startMb, " MB")}`}</span>
            <span>{`峰值 ${fmtNum(summary?.peakMb, " MB")}`}</span>
            <span>{`终点 ${fmtNum(summary?.endMb, " MB")}`}</span>
          </div>
        </div>
      ) : (
        <p className="rounded-lg bg-surface-1 px-3 py-2 text-micro text-muted-foreground">
          {"暂未采集连续 RSS 内存点（至少 3 个采样点且跨度 ≥ 5 秒后自动拟合爬坡速率，未测绝不估算）。"}
        </p>
      )}

      {summary ? (
        <div className="flex flex-col gap-1">
          <div className="flex flex-wrap items-center gap-2 text-micro tabular-nums">
            <span className="kit-status-tag">
              {summary.slopeMbPerHour != null
                ? `拟合速率 ${summary.slopeMbPerHour >= 0 ? "+" : ""}${summary.slopeMbPerHour.toFixed(1)} MB/h`
                : "拟合速率 未知"}
            </span>
            <span className="kit-status-tag">
              {`${summary.sampleCount} 个样本 · ${summary.durationSec.toFixed(0)}s`}
            </span>
          </div>
          <p className="text-micro text-muted-foreground">{summary.summary}</p>
        </div>
      ) : null}
    </div>
  );
}

export function PerfAutopsyPanel({
  projectId,
  projectName,
  perfRuns = [],
  perfEvidenceCards = [],
  onChanged,
  onOpenCompare,
}: {
  projectId: string | null;
  projectName?: string | null;
  perfRuns?: PerfAutopsyRun[];
  perfEvidenceCards?: PerfEvidenceCard[];
  onChanged: () => Promise<void> | void;
  onOpenCompare?: () => void;
}) {
  const bridge = getProjectBridge();

  const scopedCards = useMemo(
    () =>
      projectId
        ? perfEvidenceCards.filter(c => c.projectId === projectId)
        : perfEvidenceCards,
    [perfEvidenceCards, projectId],
  );
  const scopedRuns = useMemo(
    () => (projectId ? perfRuns.filter(r => r.projectId === projectId) : perfRuns),
    [perfRuns, projectId],
  );

  const [selectedGroupKey, setSelectedGroupKey] = useState<string | null>(null);
  const activeCard = useMemo(
    () =>
      scopedCards.find(c => c.groupKey === selectedGroupKey) ??
      scopedCards[0] ??
      null,
    [scopedCards, selectedGroupKey],
  );

  const activeRuns = useMemo(() => {
    if (!activeCard) return [];
    return scopedRuns.filter(r => r.groupKey === activeCard.groupKey);
  }, [scopedRuns, activeCard]);

  const activeAfterRun = useMemo(() => {
    if (!activeCard) return null;
    return (
      activeRuns.find(r => r.id === activeCard.afterRunId) ??
      activeRuns.find(r => r.phase === "after" || r.phase === "spot") ??
      activeRuns[0] ??
      null
    );
  }, [activeRuns, activeCard]);

  const activeBeforeRun = useMemo(() => {
    if (!activeCard) return null;
    return (
      activeRuns.find(r => r.id === activeCard.beforeRunId) ??
      activeRuns.find(r => r.phase === "before" || r.phase === "baseline") ??
      null
    );
  }, [activeRuns, activeCard]);

  // Local HTTP probe drawer state
  const [probeOpen, setProbeOpen] = useState(false);
  const [probeUrl, setProbeUrl] = useState("http://127.0.0.1:4173/");
  const [probePhase, setProbePhase] = useState<PerfPhase>("after");
  const [probeSampleCount, setProbeSampleCount] = useState("10");
  const [probeGroupKey, setProbeGroupKey] = useState("");
  const [probeBusy, setProbeBusy] = useState(false);
  const [probeError, setProbeError] = useState("");

  // Manual record drawer state
  const [recordOpen, setRecordOpen] = useState(false);
  const [recTitle, setRecTitle] = useState("");
  const [recGroupKey, setRecGroupKey] = useState("");
  const [recPhase, setRecPhase] = useState<PerfPhase>("after");
  const [recFps, setRecFps] = useState("");
  const [recLongTaskMs, setRecLongTaskMs] = useState("");
  const [recP95Ms, setRecP95Ms] = useState("");
  const [recNPlusOne, setRecNPlusOne] = useState("");
  const [recordBusy, setRecordBusy] = useState(false);

  // Dispatch & maintenance state
  const [recordLesson, setRecordLesson] = useState(true);
  const [dispatchBusy, setDispatchBusy] = useState(false);
  const [deletingRunId, setDeletingRunId] = useState<string | null>(null);
  const [refreshBusy, setRefreshBusy] = useState(false);

  const handleRefresh = async () => {
    setRefreshBusy(true);
    try {
      await onChanged();
    } finally {
      setRefreshBusy(false);
    }
  };

  const handleRunHttpProbe = async () => {
    setProbeError("");
    if (!projectId) {
      setProbeError("请先在顶部选择一个具体项目后再发起本地压测。");
      return;
    }
    const trimmed = probeUrl.trim();
    if (!isLoopbackHttpUrl(trimmed)) {
      setProbeError("安全策略拦截：本地接口压测仅允许 http://127.0.0.1 / localhost / [::1]，严禁访问外网地址。");
      toast.show("已拦截非环回地址：压测探针仅限本机 localhost / 127.0.0.1", { tone: "warn" });
      return;
    }
    if (!bridge?.meshPerfProbeHttp) {
      setProbeError("当前环境暂不支持本地接口压测探针。");
      return;
    }
    setProbeBusy(true);
    try {
      const targetGroup = probeGroupKey.trim() || null;
      const res = await bridge.meshPerfProbeHttp({
        projectId,
        url: trimmed,
        runs: Number(probeSampleCount) || 10,
        phase: probePhase,
        groupKey: targetGroup,
      });
      if (res.ok) {
        setSelectedGroupKey(res.run.groupKey);
        setProbeOpen(false);
        toast.show(`已完成 ${res.run.backend?.sampleCount ?? probeSampleCount} 次本机环回实测并刷新证据卡`);
        await onChanged();
      } else {
        const msg = res.error.includes("NON_LOOPBACK")
          ? "安全策略拦截：仅允许本机环回 HTTP 接口。"
          : `本机接口压测未完成（${res.error}）`;
        setProbeError(msg);
        toast.show(msg, { tone: "warn" });
      }
    } finally {
      setProbeBusy(false);
    }
  };

  const handleSaveManualRecord = async () => {
    if (!projectId || !bridge?.meshPerfRecord) return;
    const fps = parseOptionalNumber(recFps);
    const lt = parseOptionalNumber(recLongTaskMs);
    const p95 = parseOptionalNumber(recP95Ms);
    const nPlusOne = parseOptionalNumber(recNPlusOne);
    if (fps == null && lt == null && p95 == null && nPlusOne == null) {
      toast.show("请至少填入一项实测指标（未测指标请留空，绝不自动补 0）", { tone: "warn" });
      return;
    }
    setRecordBusy(true);
    try {
      const hasFe = fps != null || lt != null;
      const hasBe = p95 != null || nPlusOne != null;
      const res = await bridge.meshPerfRecord({
        projectId,
        groupKey: recGroupKey.trim() || null,
        title: recTitle.trim() || "手动录入性能实测",
        domain: hasFe && hasBe ? "fullstack" : hasFe ? "frontend" : "backend",
        phase: recPhase,
        provenance: "measured",
        sourceAgent: "user",
        frontend: hasFe
          ? { avgFps: fps, maxLongTaskMs: lt }
          : null,
        backend: hasBe
          ? { p95Ms: p95, nPlusOneCount: nPlusOne != null ? Math.max(0, Math.round(nPlusOne)) : null }
          : null,
      });
      if (res.ok) {
        setSelectedGroupKey(res.run.groupKey);
        setRecordOpen(false);
        setRecTitle("");
        setRecFps("");
        setRecLongTaskMs("");
        setRecP95Ms("");
        setRecNPlusOne("");
        toast.show("已录入实测数据并刷新防忽悠证据卡");
        await onChanged();
      } else {
        toast.show("录入性能实测失败", { tone: "warn" });
      }
    } finally {
      setRecordBusy(false);
    }
  };

  const handleDispatchToAgent = async () => {
    if (!activeCard || !bridge?.meshPerfDispatchFinding) return;
    setDispatchBusy(true);
    try {
      const res = await bridge.meshPerfDispatchFinding(activeCard.projectId, activeCard.groupKey, {
        recordLesson,
      });
      if (res.ok) {
        await copyPlainText(
          res.result.agentPrompt,
          res.result.lesson
            ? "性能整改单已派发给 Agent、复制精准指令并沉淀入项目错题本"
            : "性能整改单已派发给 Agent 并复制精准指令",
        );
        await onChanged();
      } else {
        toast.show("派发性能整改单失败", { tone: "warn" });
      }
    } finally {
      setDispatchBusy(false);
    }
  };

  const handleDeleteRun = async (runId: string) => {
    if (!bridge?.meshPerfDelete) return;
    setDeletingRunId(runId);
    try {
      const res = await bridge.meshPerfDelete(runId);
      if (res.ok) {
        toast.show("已删除该条实测样本");
        await onChanged();
      } else {
        toast.show("删除样本失败", { tone: "warn" });
      }
    } finally {
      setDeletingRunId(null);
    }
  };

  const activeMemorySamples = useMemo(() => {
    if (activeAfterRun?.memorySamples?.length) return activeAfterRun.memorySamples;
    if (activeBeforeRun?.memorySamples?.length) return activeBeforeRun.memorySamples;
    return [];
  }, [activeAfterRun, activeBeforeRun]);

  return (
    <div className="pj-hub-inspector-inner" data-hub-perf-panel>
      <header className="pj-hub-seat-header">
        <div className="flex flex-col gap-0.5">
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <IconActivity size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
            <h2 className="truncate text-subtitle font-semibold text-foreground">
              {projectName ? `性能验尸台 · ${projectName}` : "人话版前后端性能验尸台"}
            </h2>
            <span className="pj-pill pj-pill-neutral shrink-0 tabular-nums">
              {`${scopedCards.length} 组证据 · ${scopedRuns.length} 次实测`}
            </span>
          </div>
          <p className="text-micro text-muted-foreground">
            {"改前改后实测帧率、p95 尾延迟、N+1 与稳态内存爬坡一目了然，未测项绝不补零，杜绝口头优化。"}
          </p>
        </div>

        <div className="flex shrink-0 flex-wrap items-center gap-1.5">
          <Button
            variant={!activeCard && !probeOpen ? "primary" : "secondary"}
            size="compact"
            leadingIcon={IconServer}
            onClick={() => {
              setProbeError("");
              setProbeOpen(v => !v);
              if (!probeOpen) setRecordOpen(false);
            }}
          >
            {probeOpen ? "收起压测" : "本地接口压测"}
          </Button>
          <Button
            variant={recordOpen ? "secondary" : "ghost"}
            size="compact"
            leadingIcon={IconPlus}
            onClick={() => {
              setRecordOpen(v => !v);
              if (!recordOpen) setProbeOpen(false);
            }}
          >
            {"补录实测"}
          </Button>
          {onOpenCompare ? (
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconGauge}
              onClick={onOpenCompare}
            >
              {"去对比台采样"}
            </Button>
          ) : null}
          <IconButton
            icon={IconRefresh}
            size="compact"
            label="刷新性能验尸证据"
            disabled={refreshBusy}
            onClick={() => void handleRefresh()}
          />
        </div>
      </header>

      <div className="pj-hub-inspector-scroll">
        {/* Local Loopback HTTP Probe Drawer */}
        {probeOpen ? (
          <section className="pj-hub-section" data-perf-probe-form>
            <div className="pj-perf-drawer">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-1.5">
                  <IconServer size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                  <span className="text-caption font-semibold text-foreground">
                    {"本地环回 HTTP 接口压测（1 次预热 + 真实多轮耗时）"}
                  </span>
                </div>
                <IconButton
                  icon={IconX}
                  size="compact"
                  label="关闭本地压测面板"
                  onClick={() => setProbeOpen(false)}
                />
              </div>

              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <TextField
                  label="本机环回接口地址（仅限 http://127.0.0.1 / localhost）"
                  placeholder="例如 http://127.0.0.1:4173/api/health"
                  value={probeUrl}
                  onChange={v => {
                    setProbeUrl(v);
                    if (probeError) setProbeError("");
                  }}
                  maxLength={256}
                  fullWidth
                />
                <TextField
                  label="场景分组名（留空按接口路径自动新建分组）"
                  placeholder="例如 board-snapshot-api（同名自动配对改前/改后）"
                  value={probeGroupKey}
                  onChange={setProbeGroupKey}
                  maxLength={64}
                  fullWidth
                />
              </div>

              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <Segmented
                    size="compact"
                    value={probePhase}
                    onChange={v => setProbePhase(v as PerfPhase)}
                    aria-label="选择压测对比阶段"
                    items={[
                      { value: "before", label: "改前基线" },
                      { value: "after", label: "改后版本" },
                    ]}
                  />
                  <Segmented
                    size="compact"
                    value={probeSampleCount}
                    onChange={setProbeSampleCount}
                    aria-label="选择压测采样次数"
                    items={[
                      { value: "5", label: "5 次" },
                      { value: "10", label: "10 次" },
                      { value: "20", label: "20 次" },
                    ]}
                  />
                </div>
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconActivity}
                  loading={probeBusy}
                  onClick={() => void handleRunHttpProbe()}
                >
                  {"开始本机实测"}
                </Button>
              </div>

              {probeError ? (
                <p className="pj-perf-inline-error" role="alert" data-perf-probe-error>
                  <IconAlertTriangle size={14} className="shrink-0" aria-hidden="true" />
                  <span>{probeError}</span>
                </p>
              ) : (
                <p className="text-micro text-muted-foreground">
                  {"硬安全边界：探针只连接本机回环地址，单包上限 1 MB、总预算 15 秒，永不向任何外网域名发包。"}
                </p>
              )}
            </div>
          </section>
        ) : null}

        {/* Manual Perf Record Drawer */}
        {recordOpen ? (
          <section className="pj-hub-section" data-perf-record-form>
            <div className="pj-perf-drawer">
              <div className="flex items-center justify-between gap-2">
                <span className="text-caption font-semibold text-foreground">
                  {"补录一次性能实测（未测项请留空，保持诚实未知）"}
                </span>
                <IconButton
                  icon={IconX}
                  size="compact"
                  label="关闭补录面板"
                  onClick={() => setRecordOpen(false)}
                />
              </div>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                <TextField
                  label="场景名称"
                  placeholder="例如 订单列表滚动与接口加载"
                  value={recTitle}
                  onChange={setRecTitle}
                  maxLength={96}
                  fullWidth
                />
                <TextField
                  label="场景分组键（留空自动新建；同键配对改前/改后）"
                  placeholder="例如 order-list-flow"
                  value={recGroupKey}
                  onChange={setRecGroupKey}
                  maxLength={64}
                  fullWidth
                />
              </div>
              <div className="grid grid-cols-2 gap-2 sm:grid-cols-4">
                <TextField
                  label="前端平均 FPS"
                  placeholder="如 58.6"
                  value={recFps}
                  onChange={setRecFps}
                  maxLength={12}
                  fullWidth
                />
                <TextField
                  label="最长长任务 (ms)"
                  placeholder="如 32.0"
                  value={recLongTaskMs}
                  onChange={setRecLongTaskMs}
                  maxLength={12}
                  fullWidth
                />
                <TextField
                  label="后端 p95 (ms)"
                  placeholder="如 64.5"
                  value={recP95Ms}
                  onChange={setRecP95Ms}
                  maxLength={12}
                  fullWidth
                />
                <TextField
                  label="N+1 查库次数"
                  placeholder="如 0"
                  value={recNPlusOne}
                  onChange={setRecNPlusOne}
                  maxLength={8}
                  fullWidth
                />
              </div>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <Segmented
                  size="compact"
                  value={recPhase}
                  onChange={v => setRecPhase(v as PerfPhase)}
                  aria-label="选择录入阶段"
                  items={[
                    { value: "before", label: "改前基线" },
                    { value: "after", label: "改后版本" },
                  ]}
                />
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconCheck}
                  loading={recordBusy}
                  disabled={!projectId}
                  onClick={() => void handleSaveManualRecord()}
                >
                  {"保存并重算证据卡"}
                </Button>
              </div>
            </div>
          </section>
        ) : null}

        {/* Evidence Card Switcher Strip (only shown when >= 2 groups exist) */}
        {scopedCards.length > 1 ? (
          <section className="pj-hub-section" data-perf-group-strip>
            <div className="pj-perf-group-strip" role="tablist" aria-label="选择性能验尸场景">
              {scopedCards.map((card, idx) => {
                const selected = activeCard?.groupKey === card.groupKey;
                const meta = VERDICT_META[card.verdict];
                return (
                  <button
                    key={card.groupKey}
                    id={`perf-tab-${card.groupKey}`}
                    type="button"
                    role="tab"
                    tabIndex={selected ? 0 : -1}
                    aria-selected={selected}
                    aria-controls={`perf-tabpanel-${card.groupKey}`}
                    className="pj-perf-group-chip"
                    data-active={selected ? "true" : undefined}
                    data-perf-group-tab={card.groupKey}
                    onClick={() => setSelectedGroupKey(card.groupKey)}
                    onKeyDown={e => {
                      let nextIdx: number | null = null;
                      if (e.key === "ArrowRight") nextIdx = (idx + 1) % scopedCards.length;
                      else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + scopedCards.length) % scopedCards.length;
                      else if (e.key === "Home") nextIdx = 0;
                      else if (e.key === "End") nextIdx = scopedCards.length - 1;
                      if (nextIdx != null) {
                        e.preventDefault();
                        const nextCard = scopedCards[nextIdx];
                        setSelectedGroupKey(nextCard.groupKey);
                        document.getElementById(`perf-tab-${nextCard.groupKey}`)?.focus();
                      }
                    }}
                  >
                    <span className="pj-status-dot" data-tone={meta.tone} aria-hidden="true" />
                    <span className="truncate">{card.title}</span>
                  </button>
                );
              })}
            </div>
          </section>
        ) : null}

        {!activeCard ? (
          <section className="pj-hub-section">
            <EmptyState
              message="还没有性能验尸实测记录：先对本机开发服接口跑一次环回压测，或在体验对比台点「前端采样」采集实时帧率与长任务。"
              action={
                <div className="flex flex-wrap items-center justify-center gap-2">
                  <Button
                    variant="primary"
                    size="compact"
                    leadingIcon={IconServer}
                    onClick={() => setProbeOpen(true)}
                  >
                    {"跑一次本地接口压测"}
                  </Button>
                  {onOpenCompare ? (
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconGauge}
                      onClick={onOpenCompare}
                    >
                      {"去体验对比台采样"}
                    </Button>
                  ) : null}
                </div>
              }
            />
          </section>
        ) : (
          <>
            {/* Anti-Bluff Evidence Hero Card */}
            <section
              id={`perf-tabpanel-${activeCard.groupKey}`}
              role="tabpanel"
              aria-labelledby={`perf-tab-${activeCard.groupKey}`}
              className="pj-hub-section"
              data-perf-evidence-card
            >
              <div
                className="pj-perf-hero"
                data-verdict={activeCard.verdict}
              >
                <div className="pj-perf-hero-head">
                  <div className="pj-perf-hero-main">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span
                        className={`pj-pill ${VERDICT_META[activeCard.verdict].pill}`}
                        data-perf-verdict-badge={activeCard.verdict}
                      >
                        {VERDICT_META[activeCard.verdict].label}
                      </span>
                      <span className="kit-status-tag">
                        {DOMAIN_LABEL[activeCard.domain] ?? activeCard.domain}
                      </span>
                      <span className="kit-status-tag tabular-nums">
                        {`改前：${activeCard.beforeProvenance ? PROVENANCE_LABEL[activeCard.beforeProvenance] : "未采集"}`}
                      </span>
                      <span className="kit-status-tag tabular-nums">
                        {`改后：${activeCard.afterProvenance ? PROVENANCE_LABEL[activeCard.afterProvenance] : "未采集"}`}
                      </span>
                    </div>
                    <h3 className="mt-2 text-subtitle font-semibold text-foreground">
                      {activeCard.headline}
                    </h3>
                    <p className="mt-1 text-caption text-muted-foreground">
                      {activeCard.plainSummary}
                    </p>
                  </div>

                  <div className="pj-perf-hero-actions">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <Button
                        variant="ghost"
                        size="compact"
                        leadingIcon={IconCopy}
                        onClick={() =>
                          void copyPlainText(activeCard.agentFixPrompt, "已复制性能验尸整改指令")
                        }
                      >
                        {"复制指令"}
                      </Button>
                      <span className="inline-flex shrink-0" data-perf-dispatch-btn>
                        <Button
                          variant={
                            probeOpen || activeCard.verdict === "verified_faster"
                              ? "secondary"
                              : "primary"
                          }
                          size="compact"
                          leadingIcon={IconSend}
                          loading={dispatchBusy}
                          onClick={() => void handleDispatchToAgent()}
                        >
                          {activeCard.verdict === "verified_faster" ? "归档并同步 Agent" : "派发整改单给 Agent"}
                        </Button>
                      </span>
                    </div>
                    <label className="pj-compare-switch-label text-micro text-muted-foreground">
                      <IconBook size={13} className="shrink-0" aria-hidden="true" />
                      <span>{"同步沉淀入错题本"}</span>
                      <Switch
                        checked={recordLesson}
                        onChange={setRecordLesson}
                        label="派发整改单时同步记入项目错题本"
                        labelHidden
                      />
                    </label>
                  </div>
                </div>

                {/* Anti-Bluff Flags */}
                {activeCard.antiBluffFlags.length > 0 ? (
                  <ul
                    role="list"
                    className="pj-perf-flag-list"
                    data-perf-anti-bluff-list
                  >
                    {activeCard.antiBluffFlags.map(flag => (
                      <li
                        key={flag.id}
                        className="pj-perf-flag-row"
                        data-severity={flag.severity}
                      >
                        <IconAlertTriangle
                          size={14}
                          className="mt-0.5 shrink-0"
                          aria-hidden="true"
                        />
                        <div className="min-w-0 flex-1">
                          <span className="text-caption font-semibold text-foreground">
                            {flag.title}
                          </span>
                          <p className="text-micro text-muted-foreground">{flag.detail}</p>
                        </div>
                      </li>
                    ))}
                  </ul>
                ) : null}
              </div>
            </section>

            {/* Before -> After Metric Delta Table */}
            {activeCard.deltas.length > 0 ? (
              <section className="pj-hub-section" data-perf-delta-section>
                <div className="pj-hub-section-head">
                  <span className="text-caption font-semibold text-foreground">
                    {"改前 → 改后实测对照（未测项诚实标注「未知」）"}
                  </span>
                  <span className="text-micro text-muted-foreground tabular-nums">
                    {`更新于 ${formatRunWhen(activeCard.updatedAt)}`}
                  </span>
                </div>
                <div className="pj-perf-delta-grid tabular-nums">
                  {activeCard.deltas.map(d => {
                    const statusLabel =
                      d.status === "improved"
                        ? "明显改善"
                        : d.status === "regressed"
                          ? "反升回退"
                          : d.status === "neutral"
                            ? "基本持平"
                            : "缺对照";
                    const pillClass =
                      d.status === "improved"
                        ? "pj-pill-ok"
                        : d.status === "regressed"
                          ? "pj-pill-error"
                          : "pj-pill-neutral";
                    const digits = d.id === "cls_score" ? 3 : d.id === "db_query_count" ? 0 : 1;
                    return (
                      <div key={d.id} className="pj-perf-delta-card" data-status={d.status}>
                        <div className="flex items-center justify-between gap-2">
                          <span className="truncate text-micro font-medium text-muted-foreground">
                            {d.label}
                          </span>
                          <span className={`pj-pill ${pillClass}`}>{statusLabel}</span>
                        </div>
                        <div className="mt-1.5 flex items-baseline justify-between gap-2">
                          <div className="flex min-w-0 items-baseline gap-1.5">
                            <span className="text-micro text-muted-foreground">
                              {fmtNum(d.before, d.unit, digits)}
                            </span>
                            <span className="text-micro text-muted-foreground" aria-hidden="true">
                              {"→"}
                            </span>
                            <span className="text-subtitle font-semibold text-foreground">
                              {fmtNum(d.after, d.unit, digits)}
                            </span>
                          </div>
                          <span
                            className="font-mono text-micro font-semibold"
                            data-delta-tone={d.status}
                          >
                            {fmtDeltaPct(d.deltaPct)}
                          </span>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>
            ) : null}

            {/* Dual Autopsy Breakdown: Frontend + Backend Details (Left) & Steady-State Memory Chart (Right) */}
            <section className="pj-hub-section" data-perf-detail-grid>
              <div className="pj-perf-dual-grid">
                <div className="flex min-w-0 flex-col gap-3">
                  {/* Frontend Readout */}
                  {activeAfterRun?.frontend ? (
                    <div className="pj-perf-subcard">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex items-center gap-1.5">
                          <IconGauge size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                          <span className="text-caption font-semibold text-foreground">
                            {"前端体感实测"}
                          </span>
                        </div>
                        <span className="kit-status-tag">
                          {PHASE_LABEL[activeAfterRun.phase]}
                        </span>
                      </div>
                      <dl className="pj-perf-kv-grid tabular-nums">
                        <div className="pj-perf-kv">
                          <dt>{"平均 / P5 帧率"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.frontend.avgFps, " fps")} / ${fmtNum(activeAfterRun.frontend.p5Fps, " fps")}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"掉帧 / 长任务"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.frontend.droppedFrames, " 帧", 0)} / ${fmtNum(activeAfterRun.frontend.longTaskCount, " 次", 0)}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"总阻塞 TBT / INP"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.frontend.totalBlockingTimeMs, " ms")} / ${fmtNum(activeAfterRun.frontend.inpMs, " ms")}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"CLS / DOM 变异"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.frontend.clsScore, "", 3)} / ${fmtNum(activeAfterRun.frontend.domMutationsPerSec, " /s")}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"JS 堆占用"}</dt>
                          <dd>{fmtNum(activeAfterRun.frontend.jsHeapMb, " MB")}</dd>
                        </div>
                      </dl>
                    </div>
                  ) : null}

                  {/* Backend Readout */}
                  {activeAfterRun?.backend ? (
                    <div className="pj-perf-subcard">
                      <div className="flex items-center justify-between gap-2">
                        <div className="flex min-w-0 items-center gap-1.5">
                          <IconServer size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                          <span className="truncate text-caption font-semibold text-foreground">
                            {activeAfterRun.backend.targetLabel
                              ? `后端路径 · ${activeAfterRun.backend.targetLabel}`
                              : "后端核心路径实测"}
                          </span>
                        </div>
                        <span className="kit-status-tag tabular-nums">
                          {`${fmtNum(activeAfterRun.backend.sampleCount, " 次样本", 0)}`}
                        </span>
                      </div>
                      <dl className="pj-perf-kv-grid tabular-nums">
                        <div className="pj-perf-kv">
                          <dt>{"p50 / p95 / p99"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.backend.p50Ms, " ms")} / ${fmtNum(activeAfterRun.backend.p95Ms, " ms")} / ${fmtNum(activeAfterRun.backend.p99Ms, " ms")}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"吞吐 / 错误率"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.backend.throughputRps, " req/s")} / ${fmtNum(activeAfterRun.backend.errorRatePct, "%")}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"查库 / N+1"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.backend.dbQueryCount, " 次", 0)} / ${fmtNum(activeAfterRun.backend.nPlusOneCount, " 处", 0)}`}</dd>
                        </div>
                        <div className="pj-perf-kv">
                          <dt>{"IO 等待 / 响应体"}</dt>
                          <dd>{`${fmtNum(activeAfterRun.backend.ioWaitMs, " ms")} / ${fmtBytes(activeAfterRun.backend.payloadBytes)}`}</dd>
                        </div>
                      </dl>
                    </div>
                  ) : null}

                  {/* Hotspots */}
                  {activeCard.topHotspots.length > 0 ? (
                    <div className="pj-perf-subcard">
                      <div className="flex items-center gap-1.5">
                        <IconFlame size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                        <span className="text-caption font-semibold text-foreground">
                          {`定位到的性能热点 (${activeCard.topHotspots.length})`}
                        </span>
                      </div>
                      <ul role="list" className="m-0 flex list-none flex-col p-0">
                        {activeCard.topHotspots.map((hs, idx) => (
                          <li key={`${hs.name}-${idx}`}>
                            <HairlineRow
                              title={
                                <span className="inline-flex flex-wrap items-center gap-1.5">
                                  <span>{hs.name}</span>
                                  <span className="kit-status-tag font-mono">{hs.kind}</span>
                                </span>
                              }
                              subtitle={hs.impactSummary}
                              meta={
                                <>
                                  {hs.location ? <span className="font-mono">{hs.location}</span> : null}
                                  {hs.maxMs != null ? (
                                    <span className="tabular-nums">{`峰值 ${fmtNum(hs.maxMs, " ms")}`}</span>
                                  ) : null}
                                  {hs.count != null ? (
                                    <span className="tabular-nums">{`${hs.count} 次`}</span>
                                  ) : null}
                                </>
                              }
                            />
                          </li>
                        ))}
                      </ul>
                    </div>
                  ) : null}
                </div>

                {/* Right Column: Steady-State Memory Slope Chart */}
                <MemorySlopeChart
                  samples={activeMemorySamples}
                  summary={activeCard.memorySummary}
                />
              </div>
            </section>

            {/* Raw Run Ledger for Current Group */}
            {activeRuns.length > 0 ? (
              <section className="pj-hub-section" data-perf-runs-list>
                <div className="pj-hub-section-head">
                  <span className="text-caption font-semibold text-foreground">
                    {`本组原始实测档案 (${activeRuns.length})`}
                  </span>
                </div>
                <ul role="list" className="m-0 flex list-none flex-col p-0">
                  {activeRuns.map(run => (
                    <li key={run.id} data-perf-run-item={run.id}>
                      <HairlineRow
                        leading={<IconActivity size={14} aria-hidden="true" />}
                        title={
                          <span className="inline-flex flex-wrap items-center gap-1.5">
                            <span>{run.title}</span>
                            <span className="kit-status-tag">{PHASE_LABEL[run.phase]}</span>
                            <span className="kit-status-tag">{PROVENANCE_LABEL[run.provenance]}</span>
                          </span>
                        }
                        subtitle={run.notes || run.urlOrCommand || undefined}
                        meta={
                          <>
                            <span>{run.sourceAgent}</span>
                            {run.branch ? <span className="font-mono">{run.branch}</span> : null}
                            <span>{formatRunWhen(run.updatedAt)}</span>
                          </>
                        }
                        trailing={
                          <IconButton
                            icon={IconTrash}
                            size="compact"
                            label="删除此条实测样本"
                            disabled={deletingRunId === run.id}
                            onClick={() => void handleDeleteRun(run.id)}
                          />
                        }
                      />
                    </li>
                  ))}
                </ul>
              </section>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}
