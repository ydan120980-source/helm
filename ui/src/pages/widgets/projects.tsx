import { useMemo } from "react";
import { IconArrowUpRight } from "@tabler/icons-react";
import {
  AgentConcentricSpinner,
  AgentMark,
  AgentShimmerText,
  IconButton,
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
import { projectNavigation } from "@ui/data/project-host";
import { OVERALL_STATUS_LABELS, HOOK_SYNC_STATE_LABELS, BREAKER_LEVEL_LABELS } from "@ui/data/governance-host";
import { useWidgetBoard, useWidgetGithub, useWidgetGovernance, useWidgetStorage } from "@ui/data/widget-data";
import { type WidgetProps, frame, percent } from "./shared";

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let index = 0;
  while (value >= 1024 && index < units.length - 1) {
    value /= 1024;
    index++;
  }
  return (value >= 100 ? Math.round(value) : value >= 10 ? value.toFixed(1) : value.toFixed(2)) + " " + units[index];
}

function Empty({ text }: { text: string }) {
  return <p className="text-caption text-muted-foreground" data-widget-empty>{text}</p>;
}

const openProjects = () => showView("projects");

/** 工作区看板: Apple Control Center 2x2 lane tiles + active project/worktree digest. */
export function ProjectsBoard({ config }: WidgetProps) {
  const { projects, board, loading, error, available } = useWidgetBoard();
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开项目" onClick={openProjects} />;

  const summary = useMemo(() => {
    const counts = board?.counts ?? {
      working: projects.filter(p => p.dirtyCount > 0 && p.conflictCount === 0).length,
      needsYou: projects.filter(p => p.conflictCount > 0).length,
      inReview: 0,
      ready: projects.filter(p => p.isGit && p.dirtyCount === 0 && p.conflictCount === 0).length,
      total: projects.length,
    };
    const seats = board
      ? [...board.lanes.needsYou, ...board.lanes.working, ...board.lanes.inReview, ...board.lanes.ready]
      : [];
    const dirtyTotal = projects.reduce((sum, p) => sum + (p.dirtyCount || 0), 0);
    return { counts, seats, dirtyTotal };
  }, [projects, board]);

  if (!available) {
    return frame(config, { title: "工作区看板", meta: openBtn }, <Empty text="桌面端运行后展示本地工作区与分支看板" />);
  }
  if (!projects.length && !board?.counts.total) {
    return frame(
      config,
      { title: "工作区看板", meta: openBtn },
      <Empty text={loading ? "正在读取项目…" : error ? "暂时无法读取工作区状态" : "还没有添加项目"} />,
    );
  }

  const tiles = [
    { key: "working", label: "进行中", value: String(summary.counts.working), unit: "个", tone: widgetTone(config.color, 0, "codex") },
    { key: "needs", label: "待你处理", value: String(summary.counts.needsYou), unit: "项", tone: "warn" as ChartTone, warn: summary.counts.needsYou > 0 },
    { key: "review", label: "评审中", value: String(summary.counts.inReview), unit: "PR", tone: widgetTone(config.color, 2, "claude") },
    { key: "ready", label: "已就绪", value: String(summary.counts.ready), unit: "个", tone: widgetTone(config.color, 1, "antigravity") },
  ];

  const rows: DetailRow[] = summary.seats.length
    ? summary.seats.slice(0, config.size === "l" ? 5 : 3).map(seat => ({
        key: seat.projectId + ":" + seat.worktreeId,
        lead: seat.status === "working" ? (
          <AgentConcentricSpinner size={14} tone="accent" />
        ) : seat.primaryAgent ? (
          <AgentMark agent={seat.primaryAgent} variant="icon" size={16} />
        ) : undefined,
        name: seat.projectName + (seat.branch ? " · " + seat.branch : ""),
        value: seat.status === "working" ? (
          <AgentShimmerText text={seat.statusLabel} active />
        ) : (
          seat.statusLabel
        ),
        share: seat.dirtyCount > 0 ? seat.dirtyCount + " 改动" : undefined,
      }))
    : projects.slice(0, config.size === "l" ? 5 : 3).map(proj => ({
        key: proj.id,
        name: proj.name + (proj.branch ? " · " + proj.branch : ""),
        value: proj.conflictCount > 0 ? proj.conflictCount + " 冲突" : proj.dirtyCount > 0 ? proj.dirtyCount + " 改动" : "干净",
      }));

  return frame(
    config,
    {
      title: "工作区看板",
      sub: projects.length + " 个项目",
      meta: summary.counts.needsYou > 0
        ? <WidgetPill tone="warn">{summary.counts.needsYou} 待处理</WidgetPill>
        : openBtn,
    },
    config.size === "s" ? (
      <WidgetTileGrid tiles={tiles.slice(0, 2)} aria-label="工作区状态统计" />
    ) : (
      <>
        <WidgetTileGrid tiles={tiles} aria-label="工作区四栏统计" />
        {rows.length ? <WidgetDetails rows={rows} aria-label="活跃工作树列表" /> : null}
      </>
    ),
  );
}

/** 治理与门禁: Apple Activity-ring coverage hero + status matrix for checks. */
export function ProjectsGovernance({ config }: WidgetProps) {
  const { project, governance, loading, error } = useWidgetGovernance();
  const openGov = () => {
    if (project) projectNavigation.focusProject({ projectId: project.id, tab: "governance" });
    openProjects();
  };
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开代码检查" onClick={openGov} />;

  if (!project || !governance) {
    return frame(
      config,
      { title: "代码检查", meta: openBtn },
      <Empty text={loading ? "正在加载…" : project && error ? "暂时无法读取检查状态" : "添加项目后可查看代码检查状态"} />,
    );
  }

  const latest = governance.latestRun ?? null;
  const coverage = latest?.coverage ?? null;
  const pct = coverage ? Math.round(coverage.coveragePct) : (governance.doctor.applicableCount > 0
    ? Math.round((governance.doctor.installedCount / governance.doctor.applicableCount) * 100)
    : 0);
  const verdict = latest ? (OVERALL_STATUS_LABELS[latest.overallStatus] ?? latest.verdictLabel) : "未检查";
  const ringTone: ChartTone = latest?.overallStatus === "fail" || latest?.overallStatus === "blocked"
    ? "warn"
    : widgetTone(config.color, 0, "antigravity");

  const rings = [
    {
      key: "coverage",
      value: pct,
      tone: ringTone,
      state: latest ? "normal" as const : "stale" as const,
      label: "检查覆盖 " + pct + "%",
    },
    ...(coverage && coverage.executed > 0 ? [{
      key: "pass",
      value: Math.round((coverage.passed / coverage.executed) * 100),
      tone: widgetTone(config.color, 1, "codex"),
      state: coverage.failed > 0 ? "stale" as const : "normal" as const,
      label: "通过率 " + Math.round((coverage.passed / coverage.executed) * 100) + "%",
    }] : []),
  ];

  const metrics = [
    { key: "verdict", label: "当前结论", value: verdict, tone: ringTone },
    { key: "tools", label: "工具就绪", value: governance.doctor.installedCount + " / " + governance.doctor.applicableCount, tone: widgetTone(config.color, 1, "codex") },
    { key: "violations", label: "路径告警", value: governance.liveViolations.length + " 处", tone: governance.liveViolations.length > 0 ? "warn" as ChartTone : undefined },
    { key: "hooks", label: "Git 钩子", value: HOOK_SYNC_STATE_LABELS[governance.hooks.state] ?? governance.hooks.state },
  ];

  const matrixCells = latest?.checks.length
    ? latest.checks.map(check => ({
        key: check.id,
        state: (check.status === "pass" || check.status === "cached")
          ? "ok" as const
          : (check.status === "fail" || check.status === "blocked")
            ? "warn" as const
            : "idle" as const,
        tip: check.name + " · " + (check.summary || check.status),
        tone: widgetTone(config.color, 0, "antigravity"),
      }))
    : governance.doctor.tools.filter(t => t.applicable).map(tool => ({
        key: tool.id,
        state: tool.installed ? "ok" as const : "stale" as const,
        tip: tool.name + " · " + (tool.installed ? (tool.version ?? "已安装") : "未安装"),
        tone: widgetTone(config.color, 1, "codex"),
      }));

  const tripped = governance.circuitBreaker.level !== "normal";
  return frame(
    config,
    {
      title: "代码检查",
      sub: project.name,
      meta: tripped
        ? <WidgetPill tone="warn">{BREAKER_LEVEL_LABELS[governance.circuitBreaker.level]}</WidgetPill>
        : openBtn,
    },
    config.size === "s" ? (
      <WidgetRingSummary rings={rings.slice(0, 1)} centerValue={pct + "%"} centerSub={verdict} metrics={metrics.slice(0, 2)} aria-label="代码检查覆盖率" />
    ) : (
      <>
        <WidgetRingSummary rings={rings} centerValue={pct + "%"} centerSub={latest ? "覆盖率" : "工具就绪"} metrics={metrics} aria-label="代码检查与覆盖率" />
        {matrixCells.length ? <WidgetDotMatrix cells={matrixCells} aria-label="门禁检查项状态矩阵" /> : null}
        {config.size === "l" && latest?.checks.length ? (
          <WidgetDetails
            aria-label="门禁检查明细"
            rows={latest.checks.slice(0, 5).map(check => ({
              key: check.id,
              tone: check.status === "fail" || check.status === "blocked" ? "warn" : widgetTone(config.color, 0, "antigravity"),
              name: check.name,
              value: check.status === "pass" ? "通过" : check.status === "fail" ? "失败" : check.status === "blocked" ? "受阻" : check.status === "cached" ? "缓存" : "未运行",
            }))}
          />
        ) : null}
      </>
    ),
  );
}

/** GitHub 同步与 PR: Sync pulse + PR/CI dot matrix across active worktrees. */
export function ProjectsGithub({ config }: WidgetProps) {
  const { state: gh } = useWidgetGithub();
  const { board } = useWidgetBoard();
  const openGh = () => showView("projects");
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开 GitHub 面板" onClick={openGh} />;

  const prSeats = useMemo(() => {
    if (!board) return [];
    const all = [...board.lanes.needsYou, ...board.lanes.inReview, ...board.lanes.working, ...board.lanes.ready];
    return all.filter(seat => seat.prNumber !== null);
  }, [board]);

  const ciFailed = prSeats.reduce((s, x) => s + x.ciFailedCount, 0);
  const ciPending = prSeats.reduce((s, x) => s + x.ciPendingCount, 0);
  const ciPassed = prSeats.reduce((s, x) => s + x.ciPassedCount, 0);
  const unresolved = prSeats.reduce((s, x) => s + x.unresolvedReviewCount, 0);

  const connected = gh.connection.status === "connected";
  if (!connected && !prSeats.length) {
    return frame(config, { title: "GitHub 同步", meta: openBtn }, <Empty text="连接 GitHub 后可追踪仓库同步、PR 评审与 CI 检查" />);
  }

  const syncTone = gh.sync.status === "error" ? "warn" : gh.sync.status === "ok" ? "live" : "neutral";
  const syncLabel = gh.sync.status === "syncing" ? "同步中" : gh.sync.status === "ok" ? "已同步" : gh.sync.status === "error" ? "同步出错" : "待同步";

  const tiles = [
    { key: "prs", label: "活跃 PR", value: String(prSeats.length), unit: "个", tone: widgetTone(config.color, 0, "codex") },
    { key: "ci", label: "CI 失败", value: String(ciFailed), unit: ciPending > 0 ? "+" + ciPending + " 进行中" : "项", tone: "warn" as ChartTone, warn: ciFailed > 0 },
    { key: "reviews", label: "待处理评审", value: String(unresolved), unit: "条", tone: widgetTone(config.color, 2, "claude"), warn: unresolved > 0 },
    { key: "days", label: "已同步", value: gh.sync.days !== null ? String(gh.sync.days) : String(gh.repositories?.length ?? 0), unit: gh.sync.days !== null ? "天" : "仓", tone: widgetTone(config.color, 1, "antigravity") },
  ];

  const cells = prSeats.flatMap(seat => {
    const out: { key: string; state: "ok" | "warn" | "stale" | "idle"; tip: string; tone?: ChartTone }[] = [];
    if (seat.ciFailedCount > 0) out.push({ key: seat.worktreeId + "-fail", state: "warn", tip: "PR #" + seat.prNumber + " · " + seat.ciFailedCount + " 项 CI 失败" });
    else if (seat.ciPendingCount > 0) out.push({ key: seat.worktreeId + "-pend", state: "stale", tip: "PR #" + seat.prNumber + " · " + seat.ciPendingCount + " 项 CI 运行中" });
    else if (seat.ciPassedCount > 0) out.push({ key: seat.worktreeId + "-ok", state: "ok", tip: "PR #" + seat.prNumber + " · " + seat.ciPassedCount + " 项 CI 通过", tone: widgetTone(config.color, 1, "antigravity") });
    else out.push({ key: seat.worktreeId + "-idle", state: "idle", tip: "PR #" + seat.prNumber + " · 暂无 CI 检查" });
    return out;
  });

  return frame(
    config,
    {
      title: "GitHub 同步",
      sub: gh.connection.login ? "@" + gh.connection.login : undefined,
      meta: <WidgetPill tone={syncTone}>{syncLabel}</WidgetPill>,
    },
    config.size === "s" ? (
      <WidgetTileGrid tiles={tiles.slice(0, 2)} aria-label="GitHub 摘要" />
    ) : (
      <>
        <WidgetTileGrid tiles={tiles} aria-label="GitHub 与 PR 指标" />
        {cells.length ? <WidgetDotMatrix cells={cells} aria-label={"PR CI 状态矩阵，通过 " + ciPassed + "，失败 " + ciFailed} /> : null}
        <WidgetDetails
          aria-label="GitHub 详情"
          rows={[
            ...(gh.sync.repository ? [{ key: "repo", name: "同步仓库", value: gh.sync.repository }] : []),
            ...prSeats.slice(0, config.size === "l" ? 4 : 2).map(seat => ({
              key: "pr-" + seat.prNumber,
              name: "#" + seat.prNumber + " " + (seat.taskTitle || seat.branch || seat.projectName),
              value: seat.ciFailedCount > 0 ? "CI 失败" : seat.unresolvedReviewCount > 0 ? seat.unresolvedReviewCount + " 条评审" : "CI 通过",
            })),
          ]}
        />
      </>
    ),
  );
}

/** 产物与缓存: macOS Storage segmented bar + proportional rank bars for reclaimable directories. */
export function ProjectsStorage({ config }: WidgetProps) {
  const { report, loading, error, available } = useWidgetStorage();
  const openBtn = <IconButton icon={IconArrowUpRight} size="compact" label="打开空间管理" onClick={openProjects} />;

  const view = useMemo(() => {
    if (!report) return null;
    const byCat = { build: 0, deps: 0, output: 0, cache: 0 };
    for (const g of report.groups) {
      for (const a of g.artifacts) {
        if (a.category in byCat) byCat[a.category] += a.sizeBytes;
      }
    }
    const groupsSorted = [...report.groups]
      .filter(g => g.totalBytes > 0)
      .sort((a, b) => b.reclaimableBytes - a.reclaimableBytes || b.totalBytes - a.totalBytes);
    const maxBytes = groupsSorted[0]?.totalBytes || report.totalBytes || 1;
    return { byCat, groupsSorted, maxBytes };
  }, [report]);

  if (!available) {
    return frame(config, { title: "产物与缓存", meta: openBtn }, <Empty text="桌面端运行后可扫描项目构建产物与共享缓存" />);
  }
  if (!report || !view) {
    return frame(
      config,
      { title: "产物与缓存", meta: openBtn },
      <Empty text={loading ? "正在扫描构建目录…" : error ? "扫描构建目录失败，稍后自动重试" : "暂无构建产物占用记录"} />,
    );
  }

  const segments = [
    { key: "build", value: view.byCat.build, tone: widgetTone(config.color, 0, "claude"), label: "构建产物 " + formatBytes(view.byCat.build) },
    { key: "deps", value: view.byCat.deps, tone: widgetTone(config.color, 1, "codex"), label: "依赖目录 " + formatBytes(view.byCat.deps) },
    { key: "output", value: view.byCat.output, tone: widgetTone(config.color, 2, "antigravity"), label: "输出包 " + formatBytes(view.byCat.output) },
    { key: "cache", value: view.byCat.cache, tone: widgetTone(config.color, 3, "cursor"), label: "本地缓存 " + formatBytes(view.byCat.cache) },
  ];

  const rankItems = view.groupsSorted.slice(0, config.size === "l" ? 5 : 3).map((group, idx) => ({
    key: group.projectId + ":" + group.worktreeId,
    name: group.projectName + (group.isMain ? "" : " · " + group.worktreeName),
    value: formatBytes(group.reclaimableBytes || group.totalBytes),
    share: percent(group.totalBytes, report.totalBytes),
    fraction: group.totalBytes / view.maxBytes,
    tone: widgetTone(config.color, idx, idx === 0 ? "claude" : "codex"),
  }));

  return frame(
    config,
    {
      title: "产物与缓存",
      sub: report.scannedProjects + " 个项目",
      meta: report.reclaimableBytes > 0 ? <WidgetPill tone="warn">可清理 {formatBytes(report.reclaimableBytes)}</WidgetPill> : openBtn,
    },
    config.size === "s" ? (
      <>
        <WidgetFigure size="md" value={formatBytes(report.totalBytes)} after="构建占用" />
        <WidgetShares segments={segments} aria-label="构建产物分类占比" />
      </>
    ) : (
      <>
        <div className="flex flex-wrap items-baseline justify-between gap-x-3 gap-y-1">
          <WidgetFigure size="md" value={formatBytes(report.totalBytes)} after="总占用" />
          <span className="shrink-0 whitespace-nowrap text-caption text-muted-foreground tabular-nums">占用中 {formatBytes(report.inUseBytes)}</span>
        </div>
        <WidgetShares tall segments={segments} aria-label="构建产物分类占比" />
        {rankItems.length ? <WidgetRankBars items={rankItems} aria-label="各项目产物空间占用" /> : null}
      </>
    ),
  );
}
