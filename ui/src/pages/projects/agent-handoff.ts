import type {
  ArtifactEntry,
  CheckRunResult,
  CleanArtifactItemResult,
  EvidenceLedgerEntry,
  GateTier,
  GitCommitDetail,
  GitFileDiff,
  GitState,
  GitWorkingFile,
  GitWorktreeConflict,
  GitWorktreeInfo,
  GithubIssueItem,
  GithubPrItem,
  GovernanceDiagnostic,
  PrCheckItem,
  PrReviewThread,
  ProjectDocContent,
  ProjectDocEntry,
  ProjectEntry,
  ProjectGovernanceState,
  ProjectOverview,
  ProjectTestSuite,
  ProtectedViolation,
  ScopeOverlapWarning,
  SessionRow,
  SharedCacheInfo,
  ToolDoctorEntry,
} from "@ui/data";
import { getCheckDisplay, HUMAN_VIOLATION_LABELS, TIER_META } from "./governance-copy";

export type PromptDetailLevel = "compact" | "full";

export type AgentHandoffKind =
  | "governance_run"
  | "governance_check"
  | "governance_diagnostic"
  | "governance_tools"
  | "governance_violations"
  | "governance_contract"
  | "governance_breaker"
  | "governance_setup"
  | "project_snapshot"
  | "git_conflicts"
  | "git_changes"
  | "git_commit"
  | "github_pr"
  | "github_issue"
  | "ci_check_failure"
  | "pr_review_thread"
  | "scope_overlap"
  | "session_handoff"
  | "overview_doc"
  | "overview_test"
  | "storage_issue";

export interface HandoffRenderOptions {
  detail: PromptDetailLevel;
  includeMissingTools?: boolean;
  includeBoundaries?: boolean;
}

export interface RenderedHandoffView {
  text: string;
  redacted: boolean;
  truncationNote?: string;
}

export interface AgentHandoffPack {
  id: string;
  kind: AgentHandoffKind;
  title: string;
  subtitle: string;
  summaryLine: string;
  compact: string;
  full: string;
  render?: (opts: HandoffRenderOptions) => string;
  renderDetailed?: (opts: HandoffRenderOptions) => RenderedHandoffView;
  supportsMissingToolsToggle?: boolean;
  supportsBoundariesToggle?: boolean;
  redacted?: boolean;
  truncationNote?: string;
  defaultOptions?: Partial<HandoffRenderOptions>;
}

export interface ProjectHandoffContext {
  project: ProjectEntry;
  git?: GitState | null;
  worktree?: GitWorktreeInfo | null;
  overview?: ProjectOverview | null;
  governance?: ProjectGovernanceState | null;
}

const FACTUAL_DISCLAIMER =
  "说明：以下内容由 Helm 本地检测与工作台工具生成，仅陈述观测到的事实、定位与约束边界，不包含预设解决方案。";

const OVERALL_LABEL: Record<string, string> = {
  pass: "全部通过",
  partial: "部分覆盖",
  fail: "未通过",
  blocked: "受阻",
  not_run: "未体检",
};

const GATE_STATUS_LABEL: Record<string, string> = {
  pass: "通过",
  fail: "失败",
  blocked: "受阻",
  cached: "缓存通过",
  not_run: "未运行（缺工具）",
};

const CONFLICT_KIND_LABEL: Record<string, string> = {
  unmerged: "未合并冲突",
  "dirty-overlap": "多工作区同时修改同一文件",
  "branch-overlap": "多分支交叉修改同一文件",
  detached: "游离 HEAD 存在未提交改动",
  diverged: "分支分叉",
};

const CONFLICT_KIND_RANK: Record<GitWorktreeConflict["kind"], number> = {
  unmerged: 4,
  "dirty-overlap": 3,
  "branch-overlap": 2,
  detached: 1,
  diverged: 0,
};

const SECRET_PATTERNS: RegExp[] = [
  /-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|$)/g,
  /\b(?:github_pat|ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{12,}\b/g,
  /\bsk-(?:ant|proj|live|test)?-?[A-Za-z0-9_-]{16,}\b/g,
  /\bAIzaSy[A-Za-z0-9_-]{20,}\b/g,
  /\bAKIA[0-9A-Z]{16}\b/g,
  /\bxox[baprs]-[A-Za-z0-9-]{12,}\b/g,
  /\b(Bearer\s+)[A-Za-z0-9._~+/=-]{16,}\b/gi,
  /(\b(?:api[_-]?key|access[_-]?token|secret[_-]?key|client[_-]?secret|password|passwd|private[_-]?key)\s*[:=]\s*["']?)[A-Za-z0-9._~+/=-]{12,}(["']?)/gi,
];

const LEGACY_PRESCRIPTIVE_SUFFIX_RE = /[，,]\s*(?:请按单向分层解耦|请立即清理|建议从抽象层级根因重构)(?=[。.;；\s]*$)/g;

export function sanitizePromptText(raw: string): { text: string; redacted: boolean } {
  if (!raw) return { text: "", redacted: false };
  let redacted = false;
  let text = raw;
  for (let i = 0; i < SECRET_PATTERNS.length; i += 1) {
    const pattern = SECRET_PATTERNS[i];
    pattern.lastIndex = 0;
    if (i === 0) {
      text = text.replace(pattern, () => {
        redacted = true;
        return "[REDACTED_PRIVATE_KEY]";
      });
    } else if (i === 6) {
      text = text.replace(pattern, (_m, prefix: string) => {
        redacted = true;
        return `${prefix}[REDACTED]`;
      });
    } else if (i === 7) {
      text = text.replace(pattern, (_m, prefix: string, suffix: string) => {
        redacted = true;
        return `${prefix}[REDACTED]${suffix}`;
      });
    } else {
      text = text.replace(pattern, () => {
        redacted = true;
        return "[REDACTED]";
      });
    }
  }
  return { text, redacted };
}

function neutralizeSummary(raw: string): string {
  return raw.replace(LEGACY_PRESCRIPTIVE_SUFFIX_RE, "").trim();
}

export function truncateExcerpt(
  raw: string,
  maxLines: number,
  maxChars: number,
): { text: string; truncated: boolean; totalLines: number; shownLines: number; redacted: boolean } {
  const { text: clean, redacted } = sanitizePromptText(raw);
  const allLines = clean.replace(/\r\n/g, "\n").split("\n");
  const totalLines = allLines.length;
  const slicedLines = allLines.slice(0, maxLines);
  let joined = slicedLines.join("\n");
  let truncated = totalLines > maxLines;
  if (joined.length > maxChars) {
    joined = joined.slice(0, maxChars).trimEnd();
    truncated = true;
  }
  const shownLines = joined ? joined.split("\n").length : 0;
  return { text: joined, truncated, totalLines, shownLines, redacted };
}

export function resolveHandoffView(
  pack: AgentHandoffPack,
  opts?: Partial<HandoffRenderOptions>,
): RenderedHandoffView {
  const merged: HandoffRenderOptions = {
    detail: opts?.detail ?? pack.defaultOptions?.detail ?? "compact",
    includeMissingTools: opts?.includeMissingTools ?? pack.defaultOptions?.includeMissingTools ?? true,
    includeBoundaries: opts?.includeBoundaries ?? pack.defaultOptions?.includeBoundaries ?? true,
  };
  if (pack.renderDetailed) {
    return pack.renderDetailed(merged);
  }
  const text = pack.render
    ? pack.render(merged)
    : merged.detail === "full"
      ? pack.full
      : pack.compact;
  return {
    text,
    redacted: Boolean(pack.redacted),
    truncationNote: pack.truncationNote,
  };
}

interface RenderTracker {
  redacted: boolean;
  truncationNote?: string;
}

function cleanTrack(raw: string, tracker: RenderTracker): string {
  const res = sanitizePromptText(raw);
  if (res.redacted) tracker.redacted = true;
  return res.text;
}

function cleanSummaryTrack(raw: string, tracker: RenderTracker): string {
  return neutralizeSummary(cleanTrack(raw, tracker));
}

function makePack(
  meta: Omit<AgentHandoffPack, "compact" | "full" | "render" | "renderDetailed" | "redacted" | "truncationNote">,
  renderDetailed: (opts: HandoffRenderOptions) => RenderedHandoffView,
): AgentHandoffPack {
  const defaultMissing = meta.defaultOptions?.includeMissingTools ?? true;
  const defaultBoundaries = meta.defaultOptions?.includeBoundaries ?? true;
  const compactView = renderDetailed({
    detail: "compact",
    includeMissingTools: defaultMissing,
    includeBoundaries: defaultBoundaries,
  });
  const fullView = renderDetailed({
    detail: "full",
    includeMissingTools: defaultMissing,
    includeBoundaries: defaultBoundaries,
  });
  return {
    ...meta,
    compact: compactView.text,
    full: fullView.text,
    render: opts => renderDetailed(opts).text,
    renderDetailed,
    redacted: compactView.redacted || fullView.redacted,
    truncationNote: compactView.truncationNote,
  };
}

function formatBytesPlain(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${Math.round(bytes)} B`;
}

function formatTokensPlain(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0";
  if (tokens >= 1e9) return `${(tokens / 1e9).toFixed(2)}B`;
  if (tokens >= 1e6) return `${(tokens / 1e6).toFixed(1)}M`;
  if (tokens >= 1e3) return `${(tokens / 1e3).toFixed(1)}K`;
  return String(Math.round(tokens));
}

function resolveWorktree(ctx: ProjectHandoffContext): {
  path: string;
  branch: string;
  headShort: string;
  name: string;
} {
  const wt =
    ctx.worktree ??
    ctx.git?.worktrees?.find(w => w.id === ctx.git?.activeWorktreeId) ??
    ctx.git?.worktrees?.[0] ??
    null;
  const path = ctx.governance?.worktreePath || wt?.path || ctx.project.root;
  const branch =
    ctx.governance?.branch ||
    (wt?.detached ? "detached HEAD" : wt?.branch) ||
    ctx.project.branch ||
    "unknown";
  const rawHead = ctx.governance?.headSha || wt?.head || "";
  const headShort = rawHead ? rawHead.slice(0, 8) : "unborn";
  const name = wt?.name || ctx.project.name;
  return { path, branch, headShort, name };
}

function buildContextHeader(ctx: ProjectHandoffContext, tag: string, extraLines: string[] = []): string[] {
  const info = resolveWorktree(ctx);
  const lines = [
    `[Helm 检测报告 | ${tag}]`,
    `项目与工作区：${ctx.project.name} · \`${info.path}\``,
    `分支 / HEAD：\`${info.branch}\` @ \`${info.headShort}\``,
  ];
  for (const line of extraLines) {
    if (line.trim()) lines.push(line);
  }
  lines.push(FACTUAL_DISCLAIMER);
  return lines;
}

function appendBoundaryLines(
  lines: string[],
  gov: ProjectGovernanceState | null | undefined,
  detail: PromptDetailLevel,
  tracker: RenderTracker,
): void {
  if (!gov) return;
  const section: string[] = [];
  if (gov.contract) {
    const c = gov.contract;
    section.push(`- 任务范围：\`${c.taskId}\` — ${cleanTrack(c.title, tracker)}（阶段：${c.stage}${c.baseSha ? `，基准 ${c.baseSha.slice(0, 8)}` : ""}）`);
    if (c.goal.trim()) section.push(`- 任务目标：${cleanTrack(c.goal.trim(), tracker)}`);
    if (c.allowedPaths.length) section.push(`- 允许修改路径：${c.allowedPaths.join(", ")}`);
    if (c.forbiddenPaths.length) section.push(`- 禁止修改路径：${c.forbiddenPaths.join(", ")}`);
    const pendingAc = c.acceptance.filter(a => !a.checked);
    if (pendingAc.length) {
      const cap = detail === "full" ? 20 : 6;
      section.push(`- 未勾选验收项（${pendingAc.length} 项）：${pendingAc.slice(0, cap).map(a => cleanTrack(a.text, tracker)).join("；")}`);
    }
  }
  if (gov.policy?.protectedPaths.length) {
    const mode = gov.policy.allowProtectedEdits ? "临时放行中" : "严格拦截中";
    const cap = detail === "full" ? 30 : 10;
    const shown = gov.policy.protectedPaths.slice(0, cap).join(", ");
    const more = gov.policy.protectedPaths.length > cap ? ` 等共 ${gov.policy.protectedPaths.length} 条` : "";
    section.push(`- 受保护路径（${mode}）：${shown}${more}`);
  }
  if (gov.doctor?.docs.reviewMdPath) {
    section.push(`- 评审规范引用：\`${gov.doctor.docs.reviewMdPath}\``);
  }
  if (gov.doctor?.docs.agentsMdPath) {
    section.push(`- 仓库规范引用：\`${gov.doctor.docs.agentsMdPath}\``);
  }
  if (section.length) {
    lines.push("", "【当前生效边界与规范引用】", ...section);
  }
}

function formatDiagnosticLine(
  d: GovernanceDiagnostic,
  fallbackId: string,
  tracker: RenderTracker,
): string {
  const loc = d.file
    ? d.line
      ? d.column
        ? `${d.file}:${d.line}:${d.column}`
        : `${d.file}:${d.line}`
      : d.file
    : fallbackId;
  const rulePart = d.ruleId ? ` (${d.ruleId})` : "";
  const isSecretTool = d.toolId.toLowerCase().includes("gitleaks");
  const cleanMsg = cleanTrack(d.message, tracker);
  if (isSecretTool) tracker.redacted = true;
  const safeMsg = isSecretTool && !cleanMsg.trim() ? "命中密钥规则（原文已隐藏）" : cleanMsg;
  return `  - \`${loc}\`${rulePart}: ${safeMsg}`;
}

function tierLabel(tier: GateTier): string {
  return TIER_META[tier]?.label ?? tier;
}

function subtitleOf(ctx: ProjectHandoffContext): string {
  const info = resolveWorktree(ctx);
  return `${ctx.project.name} · ${info.branch} @ ${info.headShort}`;
}

/** Shared pure aggregator for multi-worktree conflicts (upgrades severity & primaryKind, merges worktreeIds). */
export function aggregateWorktreeConflicts(git: GitState | null | undefined): {
  rows: ConflictMatrixFileRowInput[];
  anomalies: GitWorktreeConflict[];
} {
  if (!git || !git.conflicts.length) return { rows: [], anomalies: [] };
  const wtById = new Map(git.worktrees.map(w => [w.id, w]));
  const fileMap = new Map<
    string,
    {
      file: string;
      severity: "error" | "warning";
      primaryKind: GitWorktreeConflict["kind"];
      wtIds: Set<string>;
    }
  >();
  const anomalies: GitWorktreeConflict[] = [];

  for (const c of git.conflicts) {
    if (!c.files.length) {
      anomalies.push(c);
      continue;
    }
    for (const f of c.files) {
      const existing = fileMap.get(f);
      if (!existing) {
        fileMap.set(f, {
          file: f,
          severity: c.severity,
          primaryKind: c.kind,
          wtIds: new Set(c.worktreeIds),
        });
      } else {
        if (c.severity === "error") existing.severity = "error";
        if ((CONFLICT_KIND_RANK[c.kind] ?? 0) > (CONFLICT_KIND_RANK[existing.primaryKind] ?? 0)) {
          existing.primaryKind = c.kind;
        }
        for (const id of c.worktreeIds) existing.wtIds.add(id);
      }
    }
  }

  const rows: ConflictMatrixFileRowInput[] = [...fileMap.values()]
    .sort((a, b) => {
      if (a.severity !== b.severity) return a.severity === "error" ? -1 : 1;
      const rankDiff = (CONFLICT_KIND_RANK[b.primaryKind] ?? 0) - (CONFLICT_KIND_RANK[a.primaryKind] ?? 0);
      return rankDiff !== 0 ? rankDiff : a.file.localeCompare(b.file);
    })
    .map(entry => {
      const cells = [...entry.wtIds]
        .map(id => wtById.get(id))
        .filter((w): w is GitWorktreeInfo => Boolean(w))
        .map(w => {
          const isUnmerged = w.unmergedFiles.includes(entry.file);
          const isDirty = w.dirtyFiles.includes(entry.file);
          return {
            wt: w,
            isUnmerged,
            isDirty,
            isBranchOnly: !isUnmerged && !isDirty,
          };
        });
      return {
        file: entry.file,
        severity: entry.severity,
        primaryKind: entry.primaryKind,
        cells,
      };
    });

  return { rows, anomalies };
}

/** 1. 质量门禁整单检测报告（支持失败项、受阻项、缺失工具缺口、实时越界与精简/完整动态切换） */
export function buildGovernanceRunHandoff(
  ctx: ProjectHandoffContext,
  inspectedRun?: EvidenceLedgerEntry | null,
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const run = inspectedRun ?? gov?.latestRun ?? null;
  const isViewingHistory = Boolean(run && gov?.latestRun && run.runId !== gov.latestRun.runId);
  const doctorById = new Map((gov?.doctor?.tools ?? []).map(t => [t.id, t]));

  const renderDetailed = (opts: HandoffRenderOptions): RenderedHandoffView => {
    const tracker: RenderTracker = { redacted: false };
    const detail = opts.detail;
    const includeMissing = opts.includeMissingTools ?? true;
    const includeBoundaries = opts.includeBoundaries ?? true;
    const lines: string[] = [];

    if (!run) {
      const ignoredSet = new Set(gov?.ignoredTools ?? []);
      const missingTools = (gov?.doctor?.tools ?? []).filter(
        t => t.applicable && t.id !== "lefthook" && !t.installed && !ignoredSet.has(t.id),
      );
      const liveViolations = gov?.liveViolations ?? [];
      lines.push(
        ...buildContextHeader(ctx, "质量门禁·现状审计快照", [
          `状态：尚未执行体检（实时越界 ${liveViolations.length} 处 · 本机缺失工具 ${missingTools.length} 项）`,
        ]),
      );

      if (liveViolations.length) {
        lines.push("", "【实时观测到的边界与受保护路径命中】");
        for (const v of liveViolations.slice(0, detail === "full" ? 40 : 15)) {
          lines.push(`- \`${v.path}\`（命中类别：${HUMAN_VIOLATION_LABELS[v.reason] ?? v.reason}；变更来源：${v.source}）`);
        }
      }

      if (includeMissing && missingTools.length) {
        lines.push("", "【未就绪的检测工具（本机探测缺失）】");
        for (const t of missingTools) {
          const display = getCheckDisplay(t.id, t.name, t.layer, t.reason);
          const hint = t.installHint ? `；环境参考线索：\`${cleanTrack(t.installHint, tracker)}\`` : "";
          lines.push(
            `- [${t.layer}/${tierLabel(t.tier)}] ${display.title}${display.toolTag ? ` (${display.toolTag})` : ""}：探测状态=本机未发现；适用依据=${t.reason || display.purpose}${hint}`,
          );
        }
      }

      const setupGaps = collectSetupGaps(gov);
      if (setupGaps.length) {
        lines.push("", "【仓库治理基建审计缺口】", ...setupGaps);
      }

      if (includeBoundaries) {
        appendBoundaryLines(lines, gov, detail, tracker);
      }

      lines.push(
        "",
        "【复测验收条件】",
        "- 在当前工作区运行 Helm 质量门禁体检后，适用检测项可正常执行且无失败或越界阻断。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    }

    const cov = run.coverage;
    const staleNote =
      !isViewingHistory && gov && !gov.latestMatchesHead
        ? " | 注意：当前工作区较本次体检时已有新改动"
        : isViewingHistory
          ? " | 注意：此为历史体检快照"
          : "";
    lines.push(
      ...buildContextHeader(ctx, `质量门禁·${tierLabel(run.tier)}`, [
        `状态：${OVERALL_LABEL[run.overallStatus] ?? run.overallStatus}${staleNote}`,
        `执行覆盖：${cov.executed}/${cov.applicable} 项（通过 ${cov.passed} · 失败 ${cov.failed} · 受阻 ${cov.blocked} · 缺工具未检 ${cov.missing}）`,
        ...(detail === "full" ? [`记录编号：\`${run.runId}\` · 耗时 ${run.durationMs}ms · 完成时间 ${run.finishedAt}`] : []),
      ]),
    );

    const violations = !isViewingHistory && gov?.liveViolations.length ? gov.liveViolations : run.protectedViolations;
    if (violations.length) {
      lines.push("", "【边界与受保护路径命中事实】");
      for (const v of violations.slice(0, detail === "full" ? 40 : 15)) {
        lines.push(`- \`${v.path}\`（命中类别：${HUMAN_VIOLATION_LABELS[v.reason] ?? v.reason}；变更来源：${v.source}）`);
      }
    }

    const issues = run.checks.filter(c => c.status === "fail" || c.status === "blocked");
    if (issues.length) {
      lines.push("", "【观测到的失败与受阻项】");
      const diagCap = detail === "full" ? 60 : Math.min(20, gov?.policy?.maxDiagnosticsInPrompt ?? 20);
      let emitted = 0;
      const seen = new Set<string>();
      for (const check of issues) {
        const tool = doctorById.get(check.id);
        const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
        const exitPart = check.exitCode !== null && check.exitCode !== undefined ? `，退出码 ${check.exitCode}` : "";
        lines.push(`- [${check.layer}] ${display.title}${display.toolTag ? ` (${display.toolTag})` : ""}（状态：${GATE_STATUS_LABEL[check.status]}${exitPart}）`);
        if (check.commandPreview) {
          lines.push(`  执行命令：\`${cleanTrack(check.commandPreview, tracker)}\``);
        }
        if (!check.diagnostics.length) {
          lines.push(`  观测摘要：${cleanSummaryTrack(check.summary, tracker)}`);
        } else {
          for (const d of check.diagnostics) {
            if (emitted >= diagCap) break;
            const line = formatDiagnosticLine(d, check.id, tracker);
            if (seen.has(line)) continue;
            seen.add(line);
            lines.push(line);
            emitted += 1;
          }
          if (check.truncated || check.diagnostics.length > diagCap) {
            lines.push(`  （该项诊断已截断，完整输出请直接复跑上述命令核查）`);
          }
        }
      }
    }

    const ignoredSet = new Set(gov?.ignoredTools ?? []);
    const missingChecks = run.checks.filter(c => c.status === "not_run" && !ignoredSet.has(c.id));
    if (includeMissing && missingChecks.length) {
      lines.push("", "【未覆盖的检测缺口（本机缺失工具）】");
      for (const check of missingChecks) {
        const tool = doctorById.get(check.id);
        const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);
        const reason = tool?.reason || display.purpose || "适用当前仓库技术栈";
        const hint = tool?.installHint ? `；环境参考线索：\`${cleanTrack(tool.installHint, tracker)}\`` : "";
        lines.push(
          `- [${check.layer}] ${display.title}${display.toolTag ? ` (${display.toolTag})` : ""}：探测状态=本机未发现可执行文件（未计入通过）；适用依据=${reason}${hint}`,
        );
      }
    }

    if (detail === "full") {
      const passed = run.checks.filter(c => c.status === "pass" || c.status === "cached");
      if (passed.length) {
        lines.push("", "【本次已通过的检查项（参考基线）】");
        for (const c of passed) {
          const display = getCheckDisplay(c.id, c.name, c.layer);
          const cmdPart = c.commandPreview ? ` · \`${cleanTrack(c.commandPreview, tracker)}\`` : "";
          lines.push(`- [${c.layer}] ${display.title}（${c.durationMs}ms${cmdPart}）`);
        }
      }
    }

    if (includeBoundaries) {
      appendBoundaryLines(lines, gov, detail, tracker);
    }

    lines.push("", "【复测验收条件】");
    if (issues.length) {
      lines.push(`- 重新运行「${tierLabel(run.tier)}」后，上述失败与受阻项退出码均为 0。`);
    }
    if (violations.length) {
      lines.push("- 工作区变更不触碰受保护路径且位于任务允许范围内。");
    }
    if (includeMissing && missingChecks.length) {
      lines.push("- 如需补齐检测覆盖率，本机可执行文件探测就绪后重跑门禁不再出现对应缺检跳过。");
    }
    lines.push("- 检测规则文件、白名单与测试断言未被放宽、注释或删除。");
    return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
  };

  const issueCount = run ? run.coverage.failed + run.coverage.blocked : (gov?.liveViolations.length ?? 0);
  const missingCount = run ? run.coverage.missing : (gov?.doctor?.tools.filter(t => t.applicable && !t.installed).length ?? 0);

  return makePack(
    {
      id: `gov-run:${run?.runId ?? "current"}`,
      kind: "governance_run",
      title: run ? `质量门禁检测报告 · ${tierLabel(run.tier)}` : "质量门禁现状审计报告",
      subtitle: subtitleOf(ctx),
      summaryLine: `包含 ${issueCount} 项异常/越界 · ${missingCount} 项工具缺口`,
      supportsMissingToolsToggle: true,
      supportsBoundariesToggle: true,
      defaultOptions: { detail: "compact", includeMissingTools: true, includeBoundaries: true },
    },
    renderDetailed,
  );
}

/** 2. 单项检查结果交接单 */
export function buildGovernanceCheckHandoff(
  ctx: ProjectHandoffContext,
  check: CheckRunResult,
  tool?: ToolDoctorEntry | null,
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const display = getCheckDisplay(check.id, check.name, check.layer, tool?.reason);

  return makePack(
    {
      id: `gov-check:${check.id}`,
      kind: "governance_check",
      title: `单项检查报告 · ${display.title}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${GATE_STATUS_LABEL[check.status]} · ${check.diagnostics.length} 条结构化定位`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const exitPart = check.exitCode !== null && check.exitCode !== undefined ? `退出码 ${check.exitCode}` : "无退出码";
      const lines = buildContextHeader(ctx, `质量门禁单项检查·${display.title}`, [
        `检查项：[${check.layer}] ${display.title}${display.toolTag ? ` (${display.toolTag})` : ""}`,
        `观测结果：${GATE_STATUS_LABEL[check.status]} · ${exitPart} · 耗时 ${check.durationMs}ms`,
      ]);

      const safeCmd = check.commandPreview ? cleanTrack(check.commandPreview, tracker) : "";
      if (safeCmd) {
        lines.push(`执行命令：\`${safeCmd}\``);
      }

      lines.push("", "【检查观测明细】", `- 摘要：${cleanSummaryTrack(check.summary, tracker)}`);

      if (check.diagnostics.length) {
        const cap = detail === "full" ? 60 : 15;
        const seen = new Set<string>();
        let count = 0;
        for (const d of check.diagnostics) {
          if (count >= cap) break;
          const line = formatDiagnosticLine(d, check.id, tracker);
          if (seen.has(line)) continue;
          seen.add(line);
          lines.push(line);
          count += 1;
        }
        if (check.diagnostics.length > cap || check.truncated) {
          lines.push(`  （展示 ${count}/${check.diagnostics.length}${check.truncated ? "+" : ""} 条，完整明细请复跑上述命令查看）`);
        }
      }

      if (check.status === "not_run" && tool) {
        lines.push(`- 适用依据：${tool.reason || display.purpose}`);
        if (tool.installHint) lines.push(`- 环境参考线索：\`${cleanTrack(tool.installHint, tracker)}\``);
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push("", "【复测验收条件】");
      if (check.status === "not_run") {
        lines.push(`- 环境探测到可用 ${display.toolTag || display.title} 后，在 Helm 刷新状态转为已就绪且可正常执行。`);
      } else if (safeCmd) {
        lines.push(`- 复跑 \`${safeCmd}\` 返回退出码 0，且未通过放宽规则或删除断言绕过检查。`);
      } else {
        lines.push(`- 重新运行「${display.title}」检查结果为通过，且未触碰受保护边界。`);
      }
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 3. 单条诊断精准交接单（file:line） */
export function buildGovernanceDiagnosticHandoff(
  ctx: ProjectHandoffContext,
  check: CheckRunResult,
  diag: GovernanceDiagnostic,
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const display = getCheckDisplay(check.id, check.name, check.layer);
  const loc = diag.file
    ? diag.line
      ? diag.column
        ? `${diag.file}:${diag.line}:${diag.column}`
        : `${diag.file}:${diag.line}`
      : diag.file
    : check.id;

  return makePack(
    {
      id: `gov-diag:${check.id}:${loc}:${diag.ruleId ?? ""}`,
      kind: "governance_diagnostic",
      title: `单点诊断交接 · ${loc}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${display.title}${diag.ruleId ? ` · ${diag.ruleId}` : ""}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const safeCmd = check.commandPreview ? cleanTrack(check.commandPreview, tracker) : "";
      const isSecretTool = diag.toolId.toLowerCase().includes("gitleaks");
      const rawMsg = cleanTrack(diag.message, tracker);
      if (isSecretTool) tracker.redacted = true;
      const safeMsg = isSecretTool && !rawMsg.trim() ? "命中密钥规则（原文已隐藏）" : rawMsg;

      const lines = buildContextHeader(ctx, `单点诊断定位·${display.title}`, [
        `触发检查：[${check.layer}] ${display.title}${check.exitCode !== null && check.exitCode !== undefined ? `（退出码 ${check.exitCode}）` : ""}`,
        ...(safeCmd ? [`执行命令：\`${safeCmd}\``] : []),
      ]);

      lines.push(
        "",
        "【观测到的单条问题】",
        `- 位置：\`${loc}\``,
        `- 严重级别：${diag.severity}`,
        ...(diag.ruleId ? [`- 规则标识：\`${diag.ruleId}\``] : []),
        `- 工具原始输出：${safeMsg}`,
      );

      if (detail === "full" && check.diagnostics.length > 1) {
        const sameFile = check.diagnostics.filter(d => d.file && d.file === diag.file && d !== diag);
        if (sameFile.length) {
          lines.push("", `【同文件其他关联诊断（共 ${sameFile.length} 条）】`);
          for (const other of sameFile.slice(0, 12)) {
            lines.push(formatDiagnosticLine(other, check.id, tracker));
          }
        }
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push(
        "",
        "【复测验收条件】",
        safeCmd
          ? `- 复跑 \`${safeCmd}\` 后，\`${loc}\`${diag.ruleId ? ` (${diag.ruleId})` : ""} 不再出现。`
          : `- 重新运行「${display.title}」后，\`${loc}\` 处问题消除且未引入新违规。`,
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 4. 缺失工具环境缺口报告（单个或批量） */
export function buildGovernanceToolGapHandoff(
  ctx: ProjectHandoffContext,
  tools: ToolDoctorEntry[],
  scopeLabel?: string,
): AgentHandoffPack {
  const missing = tools.filter(t => t.applicable && !t.installed);
  const targetTools = missing.length ? missing : tools;
  const gov = ctx.governance ?? null;
  const stacks = gov?.doctor?.stacks?.length ? gov.doctor.stacks.join(", ") : "未识别";
  const single = targetTools.length === 1 ? targetTools[0] : null;

  return makePack(
    {
      id: `gov-tools:${single ? single.id : `batch-${targetTools.length}`}`,
      kind: "governance_tools",
      title: single ? `工具缺失报告 · ${single.name}` : `缺失工具环境报告（${targetTools.length} 项）`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${targetTools.length} 项适用检测工具本机未探测到`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const label = scopeLabel || (targetTools.length === 1 ? targetTools[0].name : `全部缺失工具 (${targetTools.length} 项)`);
      const lines = buildContextHeader(ctx, `检测工具环境缺口·${label}`, [
        `识别技术栈：${stacks}`,
        `本机覆盖状态：适用 ${gov?.doctor?.applicableCount ?? targetTools.length} 项，已就绪 ${gov?.doctor?.installedCount ?? 0} 项，本次报告缺失 ${targetTools.length} 项`,
      ]);

      lines.push("", "【探测到的缺失检查工具】");
      for (const t of targetTools) {
        const display = getCheckDisplay(t.id, t.name, t.layer, t.reason);
        lines.push(
          `- [${t.layer} · ${tierLabel(t.tier)}] ${display.title}${display.toolTag ? ` (${display.toolTag})` : ""}`,
        );
        lines.push(`  - 探测结果：本机 PATH 未发现可用可执行文件（对应门禁项跳过且不计入通过）`);
        lines.push(`  - 适用依据：${t.reason || display.purpose}`);
        if (t.installHint) {
          lines.push(`  - 环境参考线索：\`${cleanTrack(t.installHint, tracker)}\``);
        }
        if (detail === "full" && display.purpose) {
          lines.push(`  - 检测职责：${display.purpose}`);
        }
      }

      if (detail === "full" && gov?.doctor) {
        const readyTools = gov.doctor.tools.filter(t => t.applicable && t.installed);
        if (readyTools.length) {
          lines.push("", "【本机已就绪的适用工具（对照参考）】");
          for (const rt of readyTools) {
            lines.push(`- ${rt.name}${rt.version ? ` (${rt.version})` : ""}${rt.resolvedPath ? ` · \`${rt.resolvedPath}\`` : ""}`);
          }
        }
      }

      lines.push(
        "",
        "【复测验收条件】",
        "- 上述缺失工具在当前系统终端 PATH 中可被正常探测并输出版本信息。",
        "- 在 Helm「质量门禁 → 工具与规范」点击刷新后，对应条目状态由未安装变为已就绪。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 5. 实时边界/受保护路径越界交接单 */
export function buildGovernanceViolationHandoff(
  ctx: ProjectHandoffContext,
  overrideViolations?: ProtectedViolation[],
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const violations = overrideViolations ?? gov?.liveViolations ?? [];

  return makePack(
    {
      id: `gov-violations:${violations.length}`,
      kind: "governance_violations",
      title: `边界越界观测报告（${violations.length} 处）`,
      subtitle: subtitleOf(ctx),
      summaryLine: violations.slice(0, 2).map(v => v.path).join("、") + (violations.length > 2 ? ` 等 ${violations.length} 处` : ""),
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, "质量门禁·实时边界越界观测", [
        `观测结果：当前工作区检测到 ${violations.length} 处命中受保护文件或超出任务范围的改动`,
      ]);

      lines.push("", "【越界与受保护文件命中清单】");
      for (const v of violations.slice(0, detail === "full" ? 60 : 20)) {
        lines.push(
          `- \`${v.path}\`（命中类别：${HUMAN_VIOLATION_LABELS[v.reason] ?? v.reason}；变更来源：${v.source}）`,
        );
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push(
        "",
        "【复测验收条件】",
        "- 刷新质量门禁状态后，实时越界命中数降为 0（或确认经人工明确授权后再调整保护策略）。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 6. 任务范围开工交接单 */
export function buildGovernanceContractBriefHandoff(ctx: ProjectHandoffContext): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const contract = gov?.contract ?? null;

  return makePack(
    {
      id: `gov-contract:${contract?.taskId ?? "none"}`,
      kind: "governance_contract",
      title: contract ? `任务开工交接单 · ${contract.title}` : "任务边界上下文交接单",
      subtitle: subtitleOf(ctx),
      summaryLine: contract
        ? `${contract.allowedPaths.length} 条允许路径 · ${contract.acceptance.filter(a => !a.checked).length} 项待验收`
        : "当前生效的受保护路径与规范引用",
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, "任务范围与边界开工交接单", [
        contract ? `任务标识：\`${contract.taskId}\` · 阶段：${contract.stage}` : "任务状态：尚未设定独立任务范围",
      ]);

      if (contract) {
        lines.push(
          "",
          "【任务目标与范围边界】",
          `- 任务名称：${cleanTrack(contract.title, tracker)}`,
          `- 任务目标：${cleanTrack(contract.goal, tracker)}`,
          ...(contract.baseSha ? [`- 基准提交：\`${contract.baseSha.slice(0, 10)}\``] : []),
          `- 允许修改路径：${contract.allowedPaths.length ? contract.allowedPaths.join(", ") : "未单独收窄（受下方受保护路径约束）"}`,
          ...(contract.forbiddenPaths.length ? [`- 禁止修改路径：${contract.forbiddenPaths.join(", ")}`] : []),
        );

        if (contract.acceptance.length) {
          lines.push("", "【验收清单现状】");
          for (const ac of contract.acceptance) {
            lines.push(`- [${ac.checked ? "x" : " "}] ${cleanTrack(ac.text, tracker)}`);
          }
        }
      }

      if (gov?.policy?.protectedPaths.length) {
        const cap = detail === "full" ? 40 : 12;
        lines.push(
          "",
          `【受保护治理路径（${gov.policy.allowProtectedEdits ? "临时放行" : "严格拦截"}）】`,
          ...gov.policy.protectedPaths.slice(0, cap).map(p => `- \`${p}\``),
        );
      }

      if (gov?.doctor?.docs.reviewMdPath || gov?.doctor?.docs.agentsMdPath) {
        lines.push("", "【仓库必读规范路径】");
        if (gov.doctor.docs.agentsMdPath) lines.push(`- \`${gov.doctor.docs.agentsMdPath}\``);
        if (gov.doctor.docs.reviewMdPath) lines.push(`- \`${gov.doctor.docs.reviewMdPath}\``);
      }

      if (detail === "full" && gov?.doctor) {
        lines.push(
          "",
          "【当前工作区门禁就绪状态】",
          `- 适用检测工具已就绪 ${gov.doctor.installedCount}/${gov.doctor.applicableCount} 项`,
          `- 终端提交钩子（Lefthook）状态：${gov.hooks.summary}`,
        );
      }

      lines.push(
        "",
        "【完工核验条件】",
        "- 所有改动位于允许范围且不触碰受保护路径；质量门禁自检及验收清单全部通过。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 7. 连续失败熔断交接单 */
export function buildGovernanceBreakerHandoff(ctx: ProjectHandoffContext): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const breaker = gov?.circuitBreaker ?? null;
  const recentRuns = gov?.recentRuns ?? [];

  return makePack(
    {
      id: `gov-breaker:${breaker?.consecutiveFailures ?? 0}`,
      kind: "governance_breaker",
      title: "连续失败熔断交接单",
      subtitle: subtitleOf(ctx),
      summaryLine: breaker
        ? `连败 ${breaker.consecutiveFailures}/${breaker.threshold} 次 · ${breaker.repeatedErrorFingerprints.length} 个重复报错点`
        : "连续失败轨迹",
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, "质量门禁·连续失败熔断交接单", [
        breaker
          ? `熔断观测：状态=${breaker.level} · 连续未通过 ${breaker.consecutiveFailures}/${breaker.threshold} 次`
          : "熔断观测：未读取到熔断状态",
      ]);

      if (breaker?.message) {
        lines.push("", "【熔断触发事实】", `- 观测描述：${cleanSummaryTrack(breaker.message, tracker)}`);
      }

      if (breaker?.repeatedErrorFingerprints.length) {
        lines.push("", "【反复命中的错误指纹】");
        for (const fp of breaker.repeatedErrorFingerprints) {
          lines.push(`- \`${cleanTrack(fp, tracker)}\``);
        }
      }

      const failedRuns = recentRuns.filter(r => r.overallStatus === "fail" || r.overallStatus === "blocked");
      if (failedRuns.length) {
        const cap = detail === "full" ? 6 : 3;
        lines.push("", `【近期连续失败轨迹（最近 ${Math.min(cap, failedRuns.length)} 次）】`);
        for (const run of failedRuns.slice(0, cap)) {
          const failedNames = run.checks
            .filter(c => c.status === "fail" || c.status === "blocked")
            .map(c => `${c.name}(${GATE_STATUS_LABEL[c.status]})`)
            .join("、");
          lines.push(
            `- ${run.finishedAt} · ${tierLabel(run.tier)} · HEAD \`${run.headSha?.slice(0, 8) ?? "unborn"}\` · 异常项：${failedNames || run.verdictLabel}`,
          );
          if (detail === "full") {
            for (const ch of run.checks.filter(c => c.status === "fail" || c.status === "blocked")) {
              for (const d of ch.diagnostics.slice(0, 5)) {
                lines.push(formatDiagnosticLine(d, ch.id, tracker));
              }
            }
          }
        }
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push(
        "",
        "【复测验收条件】",
        "- 重新运行对应门禁档位后连续失败计数清零，上述重复错误指纹不再复现。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

function collectSetupGaps(gov: ProjectGovernanceState | null | undefined): string[] {
  if (!gov) return [];
  const gaps: string[] = [];
  if (!gov.doctor.docs.hasReviewMd) {
    gaps.push("- `REVIEW.md`：仓库根目录未探测到评审规范文档");
  }
  if (!gov.doctor.docs.hasAgentsMd) {
    gaps.push("- `AGENTS.md`：仓库根目录未探测到 Agent 协作规范文档");
  }
  if (gov.hooks.state !== "synced" && gov.hooks.state !== "not_git") {
    gaps.push(`- Git 提交钩子（Lefthook）：当前状态为 \`${gov.hooks.state}\`（${gov.hooks.summary}）`);
  }
  return gaps;
}

/** 8. 治理规范与 Git Hooks 基建缺口报告 */
export function buildGovernanceSetupGapHandoff(
  ctx: ProjectHandoffContext,
  target: "review" | "agents" | "hooks" | "all",
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const targetTitle =
    target === "review"
      ? "评审规范 REVIEW.md 缺失"
      : target === "agents"
        ? "协作规范 AGENTS.md 缺失"
        : target === "hooks"
          ? "终端提交钩子 (Git Hooks) 未同步"
          : "仓库治理基建审计缺口";

  return makePack(
    {
      id: `gov-setup:${target}`,
      kind: "governance_setup",
      title: targetTitle,
      subtitle: subtitleOf(ctx),
      summaryLine: "仓库级规范文件或提交钩子审计事实",
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const stacks = gov?.doctor?.stacks?.length ? gov.doctor.stacks.join(", ") : "未识别";
      const lines = buildContextHeader(ctx, `治理基建审计·${targetTitle}`, [
        `识别技术栈：${stacks}`,
      ]);

      lines.push("", "【探测到的治理基建状态】");
      if (target === "review" || target === "all") {
        lines.push(
          gov?.doctor.docs.hasReviewMd
            ? `- \`REVIEW.md\`：已存在（\`${gov.doctor.docs.reviewMdPath}\`）`
            : "- `REVIEW.md`：未发现（仓库根目录缺少代码评审与合并红线文档）",
        );
      }
      if (target === "agents" || target === "all") {
        lines.push(
          gov?.doctor.docs.hasAgentsMd
            ? `- \`AGENTS.md\`：已存在（\`${gov.doctor.docs.agentsMdPath}\`）`
            : "- `AGENTS.md`：未发现（仓库根目录缺少 Agent 工作边界与命令约定文档）",
        );
      }
      if (target === "hooks" || target === "all") {
        if (gov?.hooks) {
          lines.push(`- Lefthook CLI：${gov.hooks.lefthookInstalled ? `已安装 (${gov.hooks.lefthookVersion ?? "可用"})` : "本机未安装"}`);
          lines.push(`- Hook 同步状态：\`${gov.hooks.state}\`（${gov.hooks.summary}）`);
          if (gov.hooks.configPath) lines.push(`- 已探测配置文件：\`${gov.hooks.configPath}\``);
          if (detail === "full" && gov.hooks.previewYaml.trim()) {
            const ex = truncateExcerpt(gov.hooks.previewYaml, 48, 3200);
            if (ex.redacted) tracker.redacted = true;
            lines.push("", "【Helm 基准 Hook 配置参考（只读快照）】", "```yaml", ex.text, "```");
          }
        }
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push(
        "",
        "【复测验收条件】",
        "- 在 Helm「质量门禁」刷新状态后，上述基建项探测状态转为已就绪或已同步。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 9. 项目顶栏全貌快照（任意子页随时一键发给新 Agent） */
export function buildProjectSnapshotHandoff(ctx: ProjectHandoffContext): AgentHandoffPack {
  const git = ctx.git ?? null;
  const overview = ctx.overview ?? null;
  const gov = ctx.governance ?? null;
  const wt = ctx.worktree ?? git?.worktrees?.find(w => w.id === git?.activeWorktreeId) ?? git?.worktrees?.[0] ?? null;

  return makePack(
    {
      id: `project-snapshot:${ctx.project.id}`,
      kind: "project_snapshot",
      title: `项目全貌快照 · ${ctx.project.name}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${git?.changes.length ?? 0} 处未提交改动 · ${git?.conflicts.length ?? 0} 项冲突`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const aheadBehind = wt && (wt.ahead > 0 || wt.behind > 0) ? `（领先 ${wt.ahead} / 落后 ${wt.behind}）` : "";
      const stacks = overview?.stack?.length
        ? overview.stack.slice(0, detail === "full" ? 16 : 6).map(s => (s.version ? `${s.name} ${s.version}` : s.name)).join("、")
        : gov?.doctor?.stacks?.join("、") || "未扫描";
      const langs = overview?.languages?.length
        ? overview.languages.slice(0, 5).map(l => `${l.name} ${Math.round(l.share * 100)}%`).join(" · ")
        : "";

      const lines = buildContextHeader(ctx, "项目工作区全貌快照", [
        `技术栈：${stacks}${langs ? ` | 语言占比：${langs}` : ""}`,
        ...(git?.remoteRepo ? [`远端仓库：${git.remoteRepo}${aheadBehind}`] : aheadBehind ? [`同步状态：${aheadBehind}`] : []),
      ]);

      if (git?.isGit) {
        const changes = git.changes ?? [];
        lines.push(
          "",
          "【工作区与 Git 观测现状】",
          `- 并行 Worktree 数：${git.worktrees.length} 个 · 当前活动工作树未提交变动：${changes.length} 个文件`,
          `- 跨 Worktree 冲突检测：${git.conflicts.length ? `${git.conflicts.length} 项异常` : "未检测到冲突"}`,
        );
        if (changes.length) {
          const cap = detail === "full" ? 40 : 12;
          for (const ch of changes.slice(0, cap)) {
            lines.push(`  - [${ch.status}] \`${ch.path}\` (+${ch.added} -${ch.removed})`);
          }
          if (changes.length > cap) {
            lines.push(`  - …其余 ${changes.length - cap} 个文件未展开`);
          }
        }
        if (git.conflicts.length) {
          for (const c of git.conflicts.slice(0, detail === "full" ? 12 : 4)) {
            lines.push(`  - 冲突 [${CONFLICT_KIND_LABEL[c.kind] ?? c.kind}]：${cleanTrack(c.summary, tracker)}`);
          }
        }
      }

      if (gov) {
        lines.push("", "【质量门禁观测摘要】");
        if (gov.liveViolations.length) {
          lines.push(`- 实时边界越界：${gov.liveViolations.length} 处（${gov.liveViolations.slice(0, 4).map(v => v.path).join("、")}）`);
        }
        if (gov.latestRun) {
          const c = gov.latestRun.coverage;
          lines.push(
            `- 最近体检（${tierLabel(gov.latestRun.tier)}）：${OVERALL_LABEL[gov.latestRun.overallStatus] ?? gov.latestRun.overallStatus}，执行 ${c.executed}/${c.applicable} 项（失败 ${c.failed} · 受阻 ${c.blocked} · 缺工具 ${c.missing}）${gov.latestMatchesHead ? "" : " · 工作区已变动"}`,
          );
        } else {
          lines.push(`- 最近体检：尚未执行（本机适用工具已就绪 ${gov.doctor.installedCount}/${gov.doctor.applicableCount}）`);
        }
        if (gov.circuitBreaker.level !== "normal") {
          lines.push(`- 熔断护栏：连败 ${gov.circuitBreaker.consecutiveFailures}/${gov.circuitBreaker.threshold} 次`);
        }
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      if (detail === "full" && overview?.tests.length) {
        lines.push("", "【已探测项目测试脚本】");
        for (const t of overview.tests.slice(0, 12)) {
          lines.push(`- ${t.scriptName} (${t.runner})：\`${cleanTrack(t.command, tracker)}\``);
        }
      }

      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

export interface ConflictMatrixFileRowInput {
  file: string;
  severity: "error" | "warning";
  primaryKind: GitWorktreeConflict["kind"];
  cells: {
    wt: GitWorktreeInfo;
    isUnmerged: boolean;
    isDirty: boolean;
    isBranchOnly: boolean;
  }[];
}

/** 10. Git 多 Worktree 冲突矩阵报告（整表或单文件） */
export function buildGitConflictsHandoff(
  ctx: ProjectHandoffContext,
  opts: {
    rows: ConflictMatrixFileRowInput[];
    anomalies?: GitWorktreeConflict[];
    targetFile?: string | null;
  },
): AgentHandoffPack {
  const targetRows = opts.targetFile
    ? opts.rows.filter(r => r.file === opts.targetFile)
    : opts.rows;
  const anomalies = opts.targetFile ? [] : (opts.anomalies ?? []);

  return makePack(
    {
      id: `git-conflicts:${opts.targetFile ?? "matrix"}`,
      kind: "git_conflicts",
      title: opts.targetFile ? `争用文件冲突报告 · ${opts.targetFile}` : "多 Worktree 冲突检测报告",
      subtitle: subtitleOf(ctx),
      summaryLine: `${targetRows.length} 个争用文件 · ${anomalies.length} 项拓扑异常`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const label = opts.targetFile ? `单文件冲突·${opts.targetFile}` : `多 Worktree 冲突矩阵 (${targetRows.length} 文件)`;
      const lines = buildContextHeader(ctx, `Git 冲突检测·${label}`, [
        `检测范围：${ctx.git?.worktrees.length ?? 0} 个并行 Worktree · 命中 ${targetRows.length} 个争用文件${anomalies.length ? ` · ${anomalies.length} 项目录/分支异常` : ""}`,
      ]);

      if (targetRows.length) {
        lines.push("", "【观测到的文件争用事实】");
        const cap = detail === "full" ? 60 : 20;
        for (const row of targetRows.slice(0, cap)) {
          lines.push(`- \`${row.file}\`（类型：${CONFLICT_KIND_LABEL[row.primaryKind] ?? row.primaryKind}；级别：${row.severity}）`);
          for (const cell of row.cells) {
            const stateText = cell.isUnmerged ? "未合并冲突" : cell.isDirty ? "工作区未提交修改" : "分支已提交修改";
            const br = cell.wt.detached ? "detached HEAD" : cell.wt.branch ?? "unknown";
            lines.push(`  - 工作树 \`${cell.wt.name}\`（分支 \`${br}\`，状态：${stateText}${detail === "full" ? `，路径：\`${cell.wt.path}\`` : ""}）`);
          }
        }
        if (targetRows.length > cap) {
          lines.push(`- …其余 ${targetRows.length - cap} 个争用文件未展开`);
        }
      }

      if (anomalies.length) {
        lines.push("", "【其他 Worktree 拓扑异常】");
        for (const a of anomalies) {
          lines.push(`- [${CONFLICT_KIND_LABEL[a.kind] ?? a.kind}] ${cleanTrack(a.summary, tracker)}`);
        }
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);

      lines.push(
        "",
        "【复测验收条件】",
        "- 刷新 Git 与工作树状态后，上述争用文件与未合并冲突清零，各并行 Worktree 修改集合保持正交。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 11. Git 工作区未提交改动 / 单文件 Diff 核查单 */
export function buildGitWorkingChangesHandoff(
  ctx: ProjectHandoffContext,
  changes: GitWorkingFile[],
  focusedDiff?: GitFileDiff | null,
): AgentHandoffPack {
  return makePack(
    {
      id: `git-changes:${focusedDiff?.path ?? "all"}`,
      kind: "git_changes",
      title: focusedDiff ? `文件改动核查单 · ${focusedDiff.path}` : "工作区改动核查单",
      subtitle: subtitleOf(ctx),
      summaryLine: `${changes.length} 个未提交文件${focusedDiff ? ` · 含 ${focusedDiff.path} Diff 摘录` : ""}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const staged = changes.filter(c => c.staged).length;
      const unstaged = changes.filter(c => c.unstaged || c.status === "untracked").length;
      const unmerged = changes.filter(c => c.status === "unmerged").length;

      const tag = focusedDiff ? `工作区改动·${focusedDiff.path}` : `工作区未提交改动 (${changes.length} 文件)`;
      const lines = buildContextHeader(ctx, `Git 变更核查·${tag}`, [
        `变更统计：共 ${changes.length} 个文件（已暂存 ${staged} · 未暂存/未跟踪 ${unstaged}${unmerged ? ` · 未合并冲突 ${unmerged}` : ""}）`,
      ]);

      const liveViolations = ctx.governance?.liveViolations ?? [];
      if (liveViolations.length) {
        lines.push("", "【关联边界越界提醒】");
        for (const v of liveViolations.slice(0, 10)) {
          lines.push(`- \`${v.path}\`（${HUMAN_VIOLATION_LABELS[v.reason] ?? v.reason}）`);
        }
      }

      if (changes.length) {
        lines.push("", "【变更文件清单】");
        const cap = detail === "full" ? 80 : 25;
        for (const ch of changes.slice(0, cap)) {
          const flags = [ch.staged ? "staged" : "", ch.unstaged ? "unstaged" : ""].filter(Boolean).join("+");
          lines.push(`- [${ch.status}${flags ? `/${flags}` : ""}] \`${ch.path}\` (+${ch.added} -${ch.removed})`);
        }
        if (changes.length > cap) {
          lines.push(`- …其余 ${changes.length - cap} 个文件未展开`);
        }
      }

      if (focusedDiff && focusedDiff.diff.trim()) {
        const maxLines = detail === "full" ? 240 : 36;
        const ex = truncateExcerpt(focusedDiff.diff, maxLines, detail === "full" ? 16000 : 2600);
        if (ex.redacted) tracker.redacted = true;
        if (ex.truncated || focusedDiff.truncated) {
          tracker.truncationNote = `Diff 已截断（展示前 ${ex.shownLines}/${ex.totalLines} 行；完整改动请直接读取 \`${focusedDiff.path}\`）`;
        }
        lines.push(
          "",
          `【聚焦文件 Diff 摘录：\`${focusedDiff.path}\`（共 ${ex.totalLines} 行，展示前 ${ex.shownLines} 行）】`,
          "```diff",
          ex.text,
          "```",
          ...(ex.truncated || focusedDiff.truncated ? [`（其余行已省略，请直接在工作区读取 \`${focusedDiff.path}\`）`] : []),
        );
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);

      lines.push(
        "",
        "【核查目标】",
        "- 请基于以上工作区改动事实与关联规范文件独立执行代码核查或问题定位，并回报具体证据。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 12. Git 单次 Commit 审计交接单 */
export function buildGitCommitHandoff(
  ctx: ProjectHandoffContext,
  commit: GitCommitDetail,
  focusedFile?: string | null,
  focusedDiff?: GitFileDiff | null,
): AgentHandoffPack {
  return makePack(
    {
      id: `git-commit:${commit.hash}:${focusedFile ?? "all"}`,
      kind: "git_commit",
      title: `提交核查单 · ${commit.shortHash}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${commit.files.length} 个文件改动 · ${commit.subject}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const cleanSubject = cleanTrack(commit.subject, tracker);
      const cleanBody = cleanTrack(commit.body || "", tracker);

      const lines = buildContextHeader(ctx, `Git 提交记录核查·${commit.shortHash}`, [
        `提交哈希：\`${commit.hash}\``,
        `作者与时间：${commit.author} · ${commit.date}`,
        `提交标题：${cleanSubject}`,
      ]);

      if (cleanBody.trim()) {
        const bodyEx = truncateExcerpt(cleanBody, detail === "full" ? 40 : 8, detail === "full" ? 3000 : 600);
        if (bodyEx.redacted) tracker.redacted = true;
        lines.push("", "【提交说明】", bodyEx.text);
      }

      lines.push("", `【变更文件清单（共 ${commit.files.length} 个）】`);
      const cap = detail === "full" ? 80 : 25;
      for (const f of commit.files.slice(0, cap)) {
        lines.push(`- [${f.status}] \`${f.path}\` (+${f.added} -${f.removed})`);
      }
      if (commit.files.length > cap) {
        lines.push(`- …其余 ${commit.files.length - cap} 个文件未展开`);
      }

      const diffText = focusedDiff?.diff || commit.diff;
      const diffLabel = focusedFile || `${commit.shortHash} 完整提交`;
      if (diffText.trim()) {
        const ex = truncateExcerpt(diffText, detail === "full" ? 240 : 36, detail === "full" ? 16000 : 2600);
        if (ex.redacted) tracker.redacted = true;
        if (ex.truncated || commit.truncated || focusedDiff?.truncated) {
          tracker.truncationNote = `提交 Diff 已截断（展示前 ${ex.shownLines}/${ex.totalLines} 行；完整变更可通过 \`git show ${commit.shortHash}\` 查看）`;
        }
        lines.push(
          "",
          `【Diff 摘录：${diffLabel}（展示 ${ex.shownLines}/${ex.totalLines} 行）】`,
          "```diff",
          ex.text,
          "```",
          ...(ex.truncated ? [`（其余行已省略，可通过 \`git show ${commit.shortHash}\` 查阅完整改动）`] : []),
        );
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 13. GitHub PR 核查/评审交接单 */
export function buildGithubPrHandoff(
  ctx: ProjectHandoffContext,
  pr: GithubPrItem,
  remoteRepo?: string | null,
): AgentHandoffPack {
  return makePack(
    {
      id: `gh-pr:${pr.number}`,
      kind: "github_pr",
      title: `GitHub PR #${pr.number} 交接单`,
      subtitle: `${pr.headRef} → ${pr.baseRef}`,
      summaryLine: `${pr.isDraft ? "Draft" : pr.state} · +${pr.additions} -${pr.deletions}${pr.checksSummary ? ` · ${pr.checksSummary}` : ""}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const repoName = remoteRepo || ctx.project.remoteRepo || ctx.project.name;
      const lines = buildContextHeader(ctx, `GitHub PR #${pr.number} 核查单`, [
        `远端仓库：${repoName} · 链接：${pr.url}`,
        `PR 标题：#${pr.number} ${cleanTrack(pr.title, tracker)}`,
        `状态与分支：${pr.isDraft ? "Draft" : pr.state} · \`${pr.headRef}\` → \`${pr.baseRef}\` · 规模 +${pr.additions} -${pr.deletions}`,
        `发起人：@${pr.author || "unknown"} · 更新于 ${pr.updatedAt}`,
        ...(pr.reviewDecision ? [`评审状态：${pr.reviewDecision}`] : []),
        ...(pr.checksSummary ? [`远端 CI 检查摘要：${cleanTrack(pr.checksSummary, tracker)}`] : []),
      ]);

      if (pr.body?.trim()) {
        const ex = truncateExcerpt(pr.body, detail === "full" ? 160 : 24, detail === "full" ? 12000 : 1800);
        if (ex.redacted) tracker.redacted = true;
        if (ex.truncated) {
          tracker.truncationNote = `PR 正文已截断（展示前 ${ex.shownLines}/${ex.totalLines} 行）`;
        }
        lines.push("", "【PR 原始描述】", ex.text);
        if (ex.truncated) lines.push(`（其余内容已省略，详见 ${pr.url}）`);
      }

      if (ctx.governance?.latestRun) {
        const r = ctx.governance.latestRun;
        lines.push(
          "",
          "【本地 Helm 质量门禁证据快照】",
          `- 档位：${tierLabel(r.tier)} · 结论：${OVERALL_LABEL[r.overallStatus] ?? r.overallStatus}`,
          `- 覆盖：执行 ${r.coverage.executed}/${r.coverage.applicable} 项（通过 ${r.coverage.passed} · 失败 ${r.coverage.failed} · 受阻 ${r.coverage.blocked} · 缺工具 ${r.coverage.missing}）`,
          `- 校验提交：\`${r.headSha?.slice(0, 8) ?? "unborn"}\`${ctx.governance.latestMatchesHead ? "（匹配当前本地 HEAD）" : "（本地工作区后续已有变动）"}`,
        );
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);

      lines.push(
        "",
        "【核查目标】",
        "- 请结合本地分支代码、远端 CI 检查状态与项目评审规范，独立核查此 PR 存在的风险或失败项。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 14. GitHub Issue 交接单 */
export function buildGithubIssueHandoff(
  ctx: ProjectHandoffContext,
  issue: GithubIssueItem,
  remoteRepo?: string | null,
): AgentHandoffPack {
  return makePack(
    {
      id: `gh-issue:${issue.number}`,
      kind: "github_issue",
      title: `GitHub Issue #${issue.number} 交接单`,
      subtitle: remoteRepo || ctx.project.name,
      summaryLine: `${issue.state}${issue.labels.length ? ` · ${issue.labels.slice(0, 3).join(", ")}` : ""}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const repoName = remoteRepo || ctx.project.remoteRepo || ctx.project.name;
      const lines = buildContextHeader(ctx, `GitHub Issue #${issue.number} 交接单`, [
        `远端仓库：${repoName} · 链接：${issue.url}`,
        `Issue 标题：#${issue.number} ${cleanTrack(issue.title, tracker)}`,
        `状态：${issue.state} · 创建者：@${issue.author || "unknown"} · 评论数：${issue.commentsCount} · 更新于 ${issue.updatedAt}`,
        ...(issue.labels.length ? [`标签：${issue.labels.join(", ")}`] : []),
      ]);

      if (issue.body?.trim()) {
        const ex = truncateExcerpt(issue.body, detail === "full" ? 160 : 28, detail === "full" ? 12000 : 2000);
        if (ex.redacted) tracker.redacted = true;
        if (ex.truncated) {
          tracker.truncationNote = `Issue 正文已截断（展示前 ${ex.shownLines}/${ex.totalLines} 行）`;
        }
        lines.push("", "【Issue 原始内容】", ex.text);
        if (ex.truncated) lines.push(`（其余内容已省略，详见 ${issue.url}）`);
      } else {
        lines.push("", "【Issue 原始内容】", "（该 Issue 未填写正文描述）");
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);

      lines.push(
        "",
        "【核查与交接说明】",
        "- 请基于上述 Issue 原始事实在本地仓库中自行核实复现路径与影响面。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 15. 会话与预算「新开干净会话交接单」 */
export function buildSessionCleanHandoff(
  ctx: ProjectHandoffContext,
  opts: {
    focusSession?: SessionRow | null;
    focusSessionTitle?: string;
    focusSessionAgentName?: string;
    todayCostUsd?: number;
    maxSessionCostUsd?: number;
    scopeLabel?: string;
  },
): AgentHandoffPack {
  const gov = ctx.governance ?? null;
  const git = ctx.git ?? null;

  return makePack(
    {
      id: `session-handoff:${opts.focusSession?.key ?? "guard"}`,
      kind: "session_handoff",
      title: "新开干净会话交接单",
      subtitle: subtitleOf(ctx),
      summaryLine: opts.focusSessionTitle
        ? `衔接「${opts.focusSessionTitle}」· 当前工作区与验收现场`
        : "汇总工作区变更、验收进度与护栏状态",
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, "新开干净会话·状态交接单", [
        ...(opts.scopeLabel ? [`筛选范围：${opts.scopeLabel}`] : []),
      ]);

      if (gov?.budgetPolicy || gov?.circuitBreaker || typeof opts.todayCostUsd === "number") {
        lines.push("", "【触发交接的护栏与费用观测】");
        if (typeof opts.todayCostUsd === "number" && gov?.budgetPolicy) {
          lines.push(`- 今日 API 等价估算：$${opts.todayCostUsd.toFixed(2)}（提醒线 $${gov.budgetPolicy.maxDailyCostUsd}）`);
        }
        if (typeof opts.maxSessionCostUsd === "number" && gov?.budgetPolicy) {
          lines.push(`- 近 24h 单会话峰值：$${opts.maxSessionCostUsd.toFixed(2)}（提醒线 $${gov.budgetPolicy.maxSessionCostUsd}）`);
        }
        if (gov?.circuitBreaker) {
          lines.push(
            `- 门禁连败计数：${gov.circuitBreaker.consecutiveFailures}/${gov.circuitBreaker.threshold} 次（状态：${gov.circuitBreaker.level}）`,
          );
          if (gov.circuitBreaker.repeatedErrorFingerprints.length) {
            lines.push(`- 重复错误指纹：${gov.circuitBreaker.repeatedErrorFingerprints.map(fp => cleanTrack(fp, tracker)).join(", ")}`);
          }
        }
      }

      if (opts.focusSession) {
        const s = opts.focusSession;
        const totalTokens = s.days.reduce((sum, d) => sum + d.totalTokens, 0);
        const cost = s.days.reduce((sum, d) => sum + (d.estimatedCostUsd ?? 0), 0);
        lines.push(
          "",
          "【原会话元数据引用（仅供按需回溯）】",
          `- 会话名称：${cleanTrack(opts.focusSessionTitle || s.title || s.id || s.agent, tracker)}`,
          `- 来源 Agent：${opts.focusSessionAgentName || s.agent}${s.models[0] ? ` · 模型 ${s.models[0]}` : ""}`,
          `- 累计观测：${formatTokensPlain(totalTokens)} Token · 估算 $${cost.toFixed(2)} · 结束于 ${s.end}`,
          ...(s.cwd ? [`- 会话工作目录：\`${s.cwd}\``] : []),
        );
      }

      if (git?.changes.length) {
        const cap = detail === "full" ? 40 : 15;
        lines.push("", `【当前工作区未提交变动（共 ${git.changes.length} 个文件）】`);
        for (const ch of git.changes.slice(0, cap)) {
          lines.push(`- [${ch.status}] \`${ch.path}\` (+${ch.added} -${ch.removed})`);
        }
        if (git.changes.length > cap) lines.push(`- …其余 ${git.changes.length - cap} 个文件未展开`);
      }

      if (gov?.latestRun) {
        const r = gov.latestRun;
        const failed = r.checks.filter(c => c.status === "fail" || c.status === "blocked");
        lines.push(
          "",
          "【最近质量门禁现场】",
          `- ${tierLabel(r.tier)}：${OVERALL_LABEL[r.overallStatus] ?? r.overallStatus}（通过 ${r.coverage.passed}/${r.coverage.applicable}，失败 ${r.coverage.failed}，受阻 ${r.coverage.blocked}，缺工具 ${r.coverage.missing}）`,
        );
        if (failed.length) {
          for (const ch of failed) {
            lines.push(`- 异常项：${ch.name}（${GATE_STATUS_LABEL[ch.status]}${ch.exitCode !== null && ch.exitCode !== undefined ? `，退出码 ${ch.exitCode}` : ""}）`);
            if (detail === "full") {
              for (const d of ch.diagnostics.slice(0, 6)) {
                lines.push(formatDiagnosticLine(d, ch.id, tracker));
              }
            }
          }
        }
      }

      appendBoundaryLines(lines, gov, detail, tracker);

      lines.push(
        "",
        "【新会话接手前提】",
        "- 请以当前磁盘工作区实际代码、未完成验收项与最新门禁状态为准重新核实上下文。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 16. 概览文档上下文交接单 */
export function buildOverviewDocHandoff(
  ctx: ProjectHandoffContext,
  doc: Pick<ProjectDocEntry, "path" | "name" | "category" | "sizeBytes">,
  content?: ProjectDocContent | null,
): AgentHandoffPack {
  const info = resolveWorktree(ctx);
  const absPath = `${info.path.replace(/[\\/]+$/, "")}/${doc.path.replace(/^[\\/]+/, "")}`;

  return makePack(
    {
      id: `overview-doc:${doc.path}`,
      kind: "overview_doc",
      title: `文档上下文交接 · ${doc.name}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${doc.path} · ${formatBytesPlain(doc.sizeBytes)}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, `项目文档引用·${doc.name}`, [
        `相对路径：\`${doc.path}\`（分类：${doc.category} · 体积：${formatBytesPlain(doc.sizeBytes)}）`,
        `完整路径：\`${absPath}\``,
      ]);

      if (content?.content) {
        if (detail === "compact") {
          const headings = content.content
            .replace(/\r\n/g, "\n")
            .split("\n")
            .filter(l => /^#{1,3}\s+/.test(l))
            .slice(0, 12);
          if (headings.length) {
            lines.push("", "【文档目录结构（节选）】", ...headings.map(h => `- ${cleanTrack(h, tracker)}`));
          }
          const ex = truncateExcerpt(content.content, 20, 1600);
          if (ex.redacted) tracker.redacted = true;
          if (ex.truncated || content.truncated) {
            tracker.truncationNote = `精简版仅附带前 ${ex.shownLines}/${ex.totalLines} 行与目录引用；切换「完整版」可展开更多正文，或由 Agent 直接读取路径`;
          }
          lines.push("", `【文档开头摘录（共 ${ex.totalLines} 行，请优先直接读取 \`${doc.path}\`）】`, ex.text);
        } else {
          const ex = truncateExcerpt(content.content, 240, 16000);
          if (ex.redacted) tracker.redacted = true;
          if (ex.truncated || content.truncated) {
            tracker.truncationNote = `文档正文已截断（展示前 ${ex.shownLines}/${ex.totalLines} 行），完整内容请直接读取 \`${doc.path}\``;
          }
          lines.push("", `【文档正文（展示前 ${ex.shownLines}/${ex.totalLines} 行）】`, ex.text);
          if (ex.truncated) lines.push(`（其余行已省略，请直接读取 \`${doc.path}\`）`);
        }
      } else {
        lines.push("", "【读取说明】", `- 请直接读取工作区文件 \`${doc.path}\` 获取全文内容。`);
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 17. 概览测试脚本交接单 */
export function buildOverviewTestSuiteHandoff(
  ctx: ProjectHandoffContext,
  suite: ProjectTestSuite,
): AgentHandoffPack {
  return makePack(
    {
      id: `overview-test:${suite.scriptName}`,
      kind: "overview_test",
      title: `测试脚本交接 · ${suite.scriptName}`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${suite.runner} · ${suite.command}`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const safeCmd = cleanTrack(suite.command, tracker);
      const lines = buildContextHeader(ctx, `测试套件执行核验·${suite.scriptName}`, [
        `脚本名称：\`${suite.scriptName}\` · 测试框架/执行器：${suite.runner}`,
        `探测命令：\`${safeCmd}\``,
        ...(suite.testFilesCount > 0 ? [`已探测测试文件数：${suite.testFilesCount} 个`] : []),
      ]);

      if (suite.detectedResults.length) {
        lines.push("", "【已探测历史测试报告产物】");
        for (const r of suite.detectedResults.slice(0, detail === "full" ? 12 : 4)) {
          lines.push(`- \`${r.path}\``);
        }
      }

      appendBoundaryLines(lines, ctx.governance, detail, tracker);

      lines.push(
        "",
        "【核验目标】",
        `- 在当前工作区执行 \`${safeCmd}\`，如实回报退出码、通过/失败用例数以及原始报错定位。`,
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 18. 空间与产物（占用锁定 / 清理失败 / 共享缓存缺口）交接单 */
export function buildStorageIssueHandoff(
  ctx: ProjectHandoffContext,
  opts: {
    lockedArtifacts?: ArtifactEntry[];
    failedCleanItems?: CleanArtifactItemResult[];
    missingCaches?: SharedCacheInfo[];
    focusLabel?: string;
  },
): AgentHandoffPack {
  const locked = opts.lockedArtifacts ?? [];
  const failed = opts.failedCleanItems ?? [];
  const caches = opts.missingCaches ?? [];

  return makePack(
    {
      id: `storage-issue:${locked.length}:${failed.length}:${caches.length}`,
      kind: "storage_issue",
      title: opts.focusLabel ? `空间环境报告 · ${opts.focusLabel}` : "空间与产物环境观测报告",
      subtitle: subtitleOf(ctx),
      summaryLine: `占用 ${locked.length} 项 · 清理失败 ${failed.length} 项 · 缓存缺口 ${caches.length} 项`,
    },
    ({ detail }) => {
      const tracker: RenderTracker = { redacted: false };
      const label = opts.focusLabel || (locked.length ? `进程占用锁定 (${locked.length} 项)` : failed.length ? `清理失败 (${failed.length} 项)` : `共享缓存缺口 (${caches.length} 项)`);
      const lines = buildContextHeader(ctx, `空间与产物环境观测·${label}`, [
        `观测汇总：进程占用目录 ${locked.length} 项 · 清理失败 ${failed.length} 项 · 未启用共享缓存 ${caches.length} 项`,
      ]);

      if (locked.length) {
        lines.push("", "【探测到被进程占用锁定的产物目录】");
        for (const a of locked.slice(0, detail === "full" ? 40 : 15)) {
          lines.push(
            `- \`${a.fullPath}\`（${a.category}/${a.ecosystem} · ${formatBytesPlain(a.sizeBytes)} · 闲置 ${a.idleDays} 天）`,
          );
          lines.push(`  - 占用事实：${cleanTrack(a.inUseReason || "目录正被运行中的进程句柄占用", tracker)}`);
        }
      }

      if (failed.length) {
        lines.push("", "【产物清理失败明细】");
        for (const f of failed.slice(0, detail === "full" ? 30 : 12)) {
          lines.push(`- \`${f.relPath}\`（状态：${f.status}；原始信息：${cleanTrack(f.message || "删除操作返回失败", tracker)}）`);
        }
      }

      if (caches.length) {
        lines.push("", "【本机共享编译/依赖缓存探测缺口】");
        for (const c of caches) {
          lines.push(
            `- ${c.label}（id=\`${c.id}\`，状态：${c.status}${c.path ? `，路径：\`${c.path}\`` : ""}）`,
          );
          lines.push(`  - 探测说明：${cleanTrack(c.hint, tracker)}`);
        }
      }

      lines.push(
        "",
        "【复测验收条件】",
        ...(locked.length || failed.length ? ["- 上述目录不再被活动进程句柄占用后，在 Helm「空间与产物」重新扫描状态转为可清理。"] : []),
        ...(caches.length ? ["- 共享编译/包缓存就绪并生效后，重新扫描探测状态转为 active。"] : []),
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}

/** 19. 远端 CI 检查失败事实交接单 */
export function buildCiCheckFailureHandoff(
  ctx: ProjectHandoffContext,
  pr: Pick<GithubPrItem, "number" | "title" | "headRef" | "baseRef" | "headSha" | "url">,
  failedChecks: PrCheckItem[],
  remoteRepo?: string | null,
): AgentHandoffPack {
  const count = failedChecks.length;
  const firstName = failedChecks[0]?.name ?? "CI 检查";
  const singleTitle = count === 1 ? `CI 失败报告 · ${firstName}` : `PR #${pr.number} CI 失败报告（${count} 项）`;

  return makePack(
    {
      id: `ci-check-failure:${pr.number}:${failedChecks.map(c => c.name).join(",")}`,
      kind: "ci_check_failure",
      title: singleTitle,
      subtitle: `${remoteRepo || ctx.project.name} · PR #${pr.number} · ${pr.headRef}`,
      summaryLine: `PR #${pr.number} · ${count} 项远端 CI 检查未通过`,
      supportsBoundariesToggle: Boolean(ctx.governance),
    },
    ({ detail, includeBoundaries }) => {
      const tracker: RenderTracker = { redacted: false };
      const shortSha = (pr.headSha || failedChecks[0]?.headSha || "").slice(0, 8) || "unknown";
      const lines = buildContextHeader(ctx, `远端 CI 失败观测·PR #${pr.number}`, [
        `PR 编号与标题：#${pr.number} — ${cleanTrack(pr.title, tracker)}`,
        `分支流向：\`${pr.headRef}\` → \`${pr.baseRef}\` · 提交 \`${shortSha}\``,
        ...(pr.url ? [`PR 链接：${cleanTrack(pr.url, tracker)}`] : []),
        `失败检查数：${count} 项`,
      ]);

      lines.push("", "【观测到的失败 CI 检查明细】");
      const cap = detail === "full" ? 30 : 8;
      for (const ck of failedChecks.slice(0, cap)) {
        const statusText = ck.conclusion || ck.status || "FAILURE";
        lines.push(`- 检查项：\`${cleanTrack(ck.name, tracker)}\`（结果：${statusText}）`);
        if (ck.summary?.trim()) {
          const ex = truncateExcerpt(ck.summary, detail === "full" ? 20 : 4, detail === "full" ? 2000 : 400);
          if (ex.redacted) tracker.redacted = true;
          if (ex.truncated && !tracker.truncationNote) {
            tracker.truncationNote = "部分 CI 摘要已按精简模式截断，可切换完整版或打开远端详情链接查看";
          }
          lines.push(`  - 摘要：${ex.text.replace(/\n+/g, " / ")}`);
        }
        if (ck.detailsUrl) {
          lines.push(`  - 远端日志入口：${cleanTrack(ck.detailsUrl, tracker)}`);
        }
      }
      if (failedChecks.length > cap) {
        lines.push(`- （其余 ${failedChecks.length - cap} 项在精简版已省略，切换完整版可全部展开）`);
      }

      if (includeBoundaries !== false) {
        appendBoundaryLines(lines, ctx.governance, detail, tracker);
      }

      lines.push(
        "",
        "【复测验收条件】",
        `- 对应分支 \`${pr.headRef}\` 本地复现并推送后，上述 ${count} 项远端 CI 检查状态全部转为 SUCCESS。`,
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 20. PR 未解决审查意见线程事实交接单 */
export function buildPrReviewThreadHandoff(
  ctx: ProjectHandoffContext,
  pr: Pick<GithubPrItem, "number" | "title" | "headRef" | "baseRef" | "headSha" | "url">,
  threads: PrReviewThread[],
  remoteRepo?: string | null,
): AgentHandoffPack {
  const count = threads.length;
  const firstLoc = threads[0]?.path
    ? `${threads[0].path}${threads[0].line ? `:${threads[0].line}` : ""}`
    : `PR #${pr.number}`;
  const title = count === 1 ? `审查意见交接 · ${firstLoc}` : `PR #${pr.number} 待处理审查意见（${count} 条）`;

  return makePack(
    {
      id: `pr-review-thread:${pr.number}:${threads.map(t => t.threadId).join(",")}`,
      kind: "pr_review_thread",
      title,
      subtitle: `${remoteRepo || ctx.project.name} · PR #${pr.number} · ${pr.headRef}`,
      summaryLine: `${count} 条未解决审查意见`,
      supportsBoundariesToggle: Boolean(ctx.governance),
    },
    ({ detail, includeBoundaries }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, `PR 审查意见观测·#${pr.number}`, [
        `PR 编号与标题：#${pr.number} — ${cleanTrack(pr.title, tracker)}`,
        `分支流向：\`${pr.headRef}\` → \`${pr.baseRef}\``,
        ...(pr.url ? [`PR 链接：${cleanTrack(pr.url, tracker)}`] : []),
        `待核实审查线程数：${count} 条`,
      ]);

      lines.push("", "【未解决的审查意见原文】");
      const cap = detail === "full" ? 30 : 8;
      for (const th of threads.slice(0, cap)) {
        const loc = th.path ? `${th.path}${th.line ? `:${th.line}` : ""}` : "PR 整体评论";
        lines.push(`- 位置：\`${cleanTrack(loc, tracker)}\` · 评论人：@${cleanTrack(th.author || "reviewer", tracker)}`);
        const ex = truncateExcerpt(th.body || "(无正文)", detail === "full" ? 24 : 5, detail === "full" ? 2400 : 480);
        if (ex.redacted) tracker.redacted = true;
        if (ex.truncated && !tracker.truncationNote) {
          tracker.truncationNote = "部分较长审查意见已截断，可切换完整版查看原文";
        }
        lines.push(`  - 原文：${ex.text.replace(/\n+/g, "\n    ")}`);
        if (th.url) {
          lines.push(`  - 线程链接：${cleanTrack(th.url, tracker)}`);
        }
      }
      if (threads.length > cap) {
        lines.push(`- （其余 ${threads.length - cap} 条意见在精简版已省略，切换完整版可展开）`);
      }

      if (includeBoundaries !== false) {
        appendBoundaryLines(lines, ctx.governance, detail, tracker);
      }

      lines.push(
        "",
        "【复测验收条件】",
        `- 逐条核实上述 ${count} 条审查意见涉及的代码定位、边界与测试覆盖，并在对应 PR 线程回复或解决。`,
      );
      return { text: lines.join("\n"), redacted: tracker.redacted, truncationNote: tracker.truncationNote };
    },
  );
}

/** 21. 多工作树事前任务目录重叠预警交接单 */
export function buildScopeOverlapHandoff(
  ctx: ProjectHandoffContext,
  overlaps: ScopeOverlapWarning[],
): AgentHandoffPack {
  return makePack(
    {
      id: `scope-overlap:${overlaps.length}:${overlaps.map(o => o.worktreeIds.join("-")).join("|")}`,
      kind: "scope_overlap",
      title: `任务目录范围重叠报告（${overlaps.length} 组）`,
      subtitle: subtitleOf(ctx),
      summaryLine: `${overlaps.length} 组并行工作树的允许修改路径存在交集`,
      supportsBoundariesToggle: Boolean(ctx.governance),
    },
    ({ detail, includeBoundaries }) => {
      const tracker: RenderTracker = { redacted: false };
      const lines = buildContextHeader(ctx, "多工作树任务目录重叠观测", [
        `重叠组数：${overlaps.length} 组（基于各工作树已冻结的 TaskContract 允许路径推导）`,
      ]);

      lines.push("", "【观测到的目录边界交集】");
      for (const item of overlaps.slice(0, detail === "full" ? 25 : 8)) {
        const pairLabel = item.branches.join(" ↔ ");
        const titles = item.taskTitles.filter(Boolean).map(t => cleanTrack(t, tracker)).join(" / ");
        lines.push(`- 工作树组合：\`${cleanTrack(pairLabel, tracker)}\`${titles ? `（任务：${titles}）` : ""}`);
        lines.push(`  - 交集路径模式：${item.overlappingPatterns.map(p => `\`${cleanTrack(p, tracker)}\``).join("、")}`);
      }

      if (includeBoundaries !== false) {
        appendBoundaryLines(lines, ctx.governance, detail, tracker);
      }

      lines.push(
        "",
        "【复测验收条件】",
        "- 明确上述交集目录的独占归属或串行顺序后，重新在 Helm「Git 与工作树」确认事前范围重叠预警清零。",
      );
      return { text: lines.join("\n"), redacted: tracker.redacted };
    },
  );
}
