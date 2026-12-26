import type {
  CheckRunResult,
  EvidenceLedgerEntry,
  GateTier,
  GitState,
  GovernanceLayer,
  HookSyncStatus,
  ProjectGovernanceState,
  ProjectOverview,
  ToolDoctorEntry,
} from "@ui/data";

export type GovernanceTone = "ok" | "warn" | "error" | "neutral" | "running";

export interface TierMeta {
  tier: GateTier;
  label: string;
  eta: string;
  when: string;
  subtitle: string;
}

export const TIER_ORDER: GateTier[] = ["quick", "pre_commit", "full"];

export const TIER_META: Record<GateTier, TierMeta> = {
  quick: {
    tier: "quick",
    label: "快速自检",
    eta: "几秒",
    when: "每次改完随手跑",
    subtitle: "核对越界、循环依赖、密钥与代码规范",
  },
  pre_commit: {
    tier: "pre_commit",
    label: "提交前检查",
    eta: "几十秒",
    when: "git commit 前跑",
    subtitle: "追加类型检查与项目单元测试",
  },
  full: {
    tier: "full",
    label: "合并前全量",
    eta: "较耗时",
    when: "提 PR / 合并前跑",
    subtitle: "追加死代码、依赖漏洞与界面回归",
  },
};

const LAYER_CATEGORY: Record<GovernanceLayer, string> = {
  L1: "规范",
  L2: "架构",
  L3: "代码质量",
  L4: "测试",
  L5: "安全",
  L6: "边界防线",
};

interface CheckMeta {
  title: string;
  toolTag?: string;
  category: string;
  purpose: string;
}

const CHECK_META_BY_ID: Record<string, CheckMeta> = {
  "protected-paths": {
    title: "改动边界与受保护文件",
    category: "边界防线",
    purpose: "核对当前改动是否触碰受保护文件或超出任务允许范围",
  },
  "builtin-cycle-scan": {
    title: "模块循环依赖检查",
    category: "架构",
    purpose: "扫描 TS/JS 与 Rust 内部是否存在模块互相引用死环",
  },
  "builtin-ui-visual-audit": {
    title: "前端视觉与动效静态红线",
    category: "界面视觉",
    purpose: "毫秒级扫描改动样式中的全属性过渡、布局属性动效、无名容器查询与字体混用",
  },
  gitleaks: {
    title: "密钥与凭据防泄露",
    toolTag: "Gitleaks",
    category: "安全",
    purpose: "拦截误写入代码的 API Key、Token 与私钥",
  },
  "deslop-please": {
    title: "代码结构健康度",
    toolTag: "deslop-please",
    category: "架构",
    purpose: "抓出 AI 容易写出的浅包装、内部泄漏与脆弱测试",
  },
  biome: {
    title: "JS/TS 代码规范",
    toolTag: "Biome",
    category: "代码质量",
    purpose: "高速检查语法错误、格式问题与常见异味",
  },
  eslint: {
    title: "JS/TS 静态检查",
    toolTag: "ESLint",
    category: "代码质量",
    purpose: "按仓库规则检查逻辑隐患与代码规范违规",
  },
  ruff: {
    title: "Python 代码检查",
    toolTag: "Ruff",
    category: "代码质量",
    purpose: "高速检查 Python 语法与 lint 规范问题",
  },
  tsc: {
    title: "TypeScript 类型检查",
    toolTag: "tsc",
    category: "类型",
    purpose: "验证整个前端工程的 TypeScript 类型定义是否自洽",
  },
  clippy: {
    title: "Rust 静态检查",
    toolTag: "Clippy",
    category: "代码质量",
    purpose: "捕获 Rust 代码中的潜在缺陷与不安全写法",
  },
  "project-tests-vitest": {
    title: "增量单元测试",
    toolTag: "Vitest",
    category: "测试",
    purpose: "针对本次变更文件自动运行关联单元测试",
  },
  "project-tests-npm": {
    title: "项目测试套件",
    toolTag: "npm test",
    category: "测试",
    purpose: "运行 package.json 声明的测试脚本验证回归",
  },
  "project-tests-rust": {
    title: "Rust 单元测试",
    toolTag: "Cargo Test",
    category: "测试",
    purpose: "执行 Rust 单元测试，与 JS 测试独立运行互不屏蔽",
  },
  "project-tests-python": {
    title: "Python 单元测试",
    toolTag: "Pytest",
    category: "测试",
    purpose: "优先使用 pytest，未安装时自动回退 unittest",
  },
  lefthook: {
    title: "终端提交自动拦截",
    toolTag: "Lefthook",
    category: "边界防线",
    purpose: "在命令行 git commit 时自动拦截受保护改动与低级错误",
  },
  knip: {
    title: "未用文件与死导出扫描",
    toolTag: "Knip",
    category: "代码质量",
    purpose: "找出 AI 反复改写后遗留的无用文件、死导出与冗余依赖",
  },
  "cargo-machete": {
    title: "Rust 冗余依赖扫描",
    toolTag: "cargo-machete",
    category: "代码质量",
    purpose: "不触发编译快速识别 Cargo.toml 中未引用的依赖",
  },
  "cargo-deny": {
    title: "Rust 供应链与协议审计",
    toolTag: "cargo-deny",
    category: "安全",
    purpose: "核查 RustSec 安全漏洞通告、禁用包与开源协议风险",
  },
  trivy: {
    title: "全栈依赖漏洞审计",
    toolTag: "Trivy",
    category: "安全",
    purpose: "合并前扫描高危/严重依赖漏洞 (CVE) 与配置安全风险",
  },
  playwright: {
    title: "端到端界面回归",
    toolTag: "Playwright",
    category: "测试",
    purpose: "在真实浏览器中验证核心交互路径是否回归",
  },
};

export function getCheckDisplay(
  id: string,
  fallbackName: string,
  layer: GovernanceLayer,
  fallbackPurpose?: string,
): CheckMeta {
  const known = CHECK_META_BY_ID[id];
  if (known) return known;
  return {
    title: fallbackName,
    category: LAYER_CATEGORY[layer] ?? "检查",
    purpose: fallbackPurpose ?? "",
  };
}

export const HUMAN_VIOLATION_LABELS: Record<string, string> = {
  protected_path: "受保护文件",
  forbidden_path: "禁止修改路径",
  outside_allowed_paths: "超出本次允许范围",
};

export function cleanPlainText(raw: string): string {
  return raw
    .replace(/检查通过（退出码\s*0）/g, "检查通过，未发现违规问题")
    .replace(/\s*Tier\s*[123]\b/gi, "")
    .replace(/（\s*）|\(\s*\)/g, "")
    .replaceAll("受保护路径或合同越界范围", "受保护文件或任务限定范围")
    .replaceAll("受保护治理路径", "受保护文件")
    .replaceAll("合同边界守卫", "任务范围检查")
    .replaceAll("合同禁止路径", "禁止修改路径")
    .replaceAll("任务合同", "任务范围")
    .replaceAll("证据台账", "检查记录")
    .trim();
}

export function cleanCheckSummary(check: CheckRunResult, tool?: ToolDoctorEntry | null): string {
  if (check.status === "not_run") {
    const purpose = getCheckDisplay(check.id, check.name, check.layer, tool?.reason).purpose;
    return purpose
      ? `本机未安装，已跳过（不计为通过）。用途：${purpose}`
      : "本机未安装该工具，本次已跳过（不计为通过）。";
  }
  return cleanPlainText(check.summary);
}

export function isEnvBlockedCheck(check: CheckRunResult): boolean {
  return (
    check.failureKind === "environment_blocked" ||
    (check.status === "fail" && /PowerShell\s*执行策略|环境受限/.test(check.summary))
  );
}

export function hasBuiltinVisualAudit(
  doctor: ProjectGovernanceState["doctor"] | null | undefined,
): boolean {
  if (!doctor) return false;
  const hasFrontendStack = (doctor.stacks ?? []).some(s =>
    /^(js|ts|javascript|typescript|node|react|vue|svelte|frontend|web)$/i.test(s.trim()),
  );
  if (hasFrontendStack) return true;
  return (doctor.tools ?? []).some(t => t.applicable && (t.id === "eslint" || t.id === "tsc"));
}

export function countBuiltinChecks(
  doctor: ProjectGovernanceState["doctor"] | null | undefined,
): number {
  return hasBuiltinVisualAudit(doctor) ? 3 : 2;
}

export function formatWorktreeGatePill(run: EvidenceLedgerEntry): string {
  const { passed, failed, blocked, applicable } = run.coverage;
  const envBlocked = run.coverage.envBlocked ?? (run.checks ?? []).filter(isEnvBlockedCheck).length;
  const realFailed = Math.max(0, failed - (run.coverage.envBlocked === undefined ? envBlocked : 0));
  if (blocked > 0) return `拦截 ${blocked}`;
  if (realFailed > 0) return `失败 ${realFailed}`;
  if (envBlocked > 0) return `环境受限 ${envBlocked}`;
  if (run.overallStatus === "partial") return `已检 ${passed}/${applicable}`;
  if (run.overallStatus === "pass") return "检查通过";
  return "未检查";
}

export function extractInstallHint(check: CheckRunResult, tool?: ToolDoctorEntry | null): string | null {
  if (tool?.installHint) return tool.installHint;
  const match = check.summary.match(/安装提示[:：]\s*([^）)]+)/);
  return match ? match[1].trim() : null;
}

export function isToolInTier(toolTier: GateTier, targetTier: GateTier): boolean {
  if (targetTier === "quick") return toolTier === "quick";
  if (targetTier === "pre_commit") return toolTier === "quick" || toolTier === "pre_commit";
  return true;
}

export function tierReadinessCounts(
  doctor: ProjectGovernanceState["doctor"] | null | undefined,
  tier: GateTier,
  ignoredTools?: readonly string[] | null,
  trustedCustomCount = 0,
): {
  ready: number;
  total: number;
  missing: number;
} {
  const builtin = countBuiltinChecks(doctor) + Math.max(0, trustedCustomCount);
  if (!doctor) return { ready: builtin, total: builtin, missing: 0 };
  const ignored = new Set(ignoredTools ?? []);
  // Lefthook is a git-hook tool, not a gate check executed during tier runs.
  // Ignored external tools are excluded from the missing denominator and never counted as passed/ready.
  const external = doctor.tools.filter(
    t => t.applicable && t.id !== "lefthook" && !ignored.has(t.id) && isToolInTier(t.tier, tier),
  );
  const installedExt = external.filter(t => t.installed).length;
  const total = builtin + external.length;
  const ready = builtin + installedExt;
  return { ready, total, missing: Math.max(0, total - ready) };
}

export interface ToolReadinessBreakdown {
  builtin: number;
  trustedCustom: number;
  extInstalled: number;
  extApplicable: number;
  extIgnored: number;
  extMissing: number;
  totalReady: number;
  totalApplicable: number;
}

export function summarizeToolReadiness(
  doctor: ProjectGovernanceState["doctor"] | null | undefined,
  ignoredTools?: readonly string[] | null,
  trustedCustomCount = 0,
): ToolReadinessBreakdown {
  const builtin = countBuiltinChecks(doctor);
  const trustedCustom = Math.max(0, trustedCustomCount);
  const baseTotal = builtin + trustedCustom;
  if (!doctor) {
    return {
      builtin,
      trustedCustom,
      extInstalled: 0,
      extApplicable: 0,
      extIgnored: 0,
      extMissing: 0,
      totalReady: baseTotal,
      totalApplicable: baseTotal,
    };
  }
  const ignored = new Set(ignoredTools ?? []);
  // Exclude `lefthook` (git-hook tool, shown in its own group and not part of tier check totals)
  // so `extApplicable` matches `tierReadinessCounts(doctor, "full", ignoredTools).total - builtin`.
  const applicable = doctor.tools.filter(t => t.applicable && t.id !== "lefthook");
  const active = applicable.filter(t => !ignored.has(t.id));
  const extIgnored = applicable.length - active.length;
  const extInstalled = active.filter(t => t.installed).length;
  const extApplicable = active.length;
  const extMissing = Math.max(0, extApplicable - extInstalled);
  return {
    builtin,
    trustedCustom,
    extInstalled,
    extApplicable,
    extIgnored,
    extMissing,
    totalReady: baseTotal + extInstalled,
    totalApplicable: baseTotal + extApplicable,
  };
}

export function formatRunFreshness(
  finishedAt: string | null | undefined,
  matchesHead: boolean,
  nowMs = Date.now(),
): { label: string; tone: "ok" | "warn" } {
  if (!matchesHead) {
    return { label: "工作区已变动 · 建议重检", tone: "warn" };
  }
  if (!finishedAt) {
    return { label: "匹配当前代码", tone: "ok" };
  }
  const ts = Date.parse(finishedAt);
  if (Number.isNaN(ts)) {
    return { label: "匹配当前代码", tone: "ok" };
  }
  const diffMin = Math.max(0, Math.floor((nowMs - ts) / 60_000));
  if (diffMin < 5) {
    return { label: "刚刚检查 · 匹配当前代码", tone: "ok" };
  }
  if (diffMin < 60) {
    return { label: `${diffMin} 分钟前检查 · 此后无变动`, tone: "ok" };
  }
  const diffHours = Math.floor(diffMin / 60);
  if (diffHours < 24) {
    return { label: `${diffHours} 小时前检查 · 此后无变动`, tone: "ok" };
  }
  const diffDays = Math.floor(diffHours / 24);
  return { label: `${diffDays} 天前检查 · 此后无变动`, tone: "ok" };
}

export function formatClockTime(iso: string | null | undefined, nowMs = Date.now()): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  const now = new Date(nowMs);
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const sameYear = d.getFullYear() === now.getFullYear();
  const sameDay = sameYear && d.getMonth() === now.getMonth() && d.getDate() === now.getDate();
  if (sameDay) return `今天 ${hh}:${mm}`;
  const yest = new Date(nowMs - 86_400_000);
  const isYesterday =
    d.getFullYear() === yest.getFullYear() &&
    d.getMonth() === yest.getMonth() &&
    d.getDate() === yest.getDate();
  if (isYesterday) return `昨天 ${hh}:${mm}`;
  return `${d.getMonth() + 1}/${d.getDate()} ${hh}:${mm}`;
}

export interface GovernanceSummaryView {
  tone: GovernanceTone;
  headline: string;
  subline: string;
  nextStep: string;
  topbarLabel: string;
  railTail: string;
  railTone: GovernanceTone;
  primaryAction: "stop" | "copy_fix" | "run_quick" | "rerun_quick";
}

export function summarizeGovernanceState(
  state: ProjectGovernanceState | null,
  running: boolean,
  inspectedRun?: EvidenceLedgerEntry | null,
  error?: string | null,
): GovernanceSummaryView {
  if (running) {
    return {
      tone: "running",
      headline: "正在检查…",
      subline: "正在运行改动边界与代码检查。",
      nextStep: "可等待完成或点击右上角停止。",
      topbarLabel: "检查中…",
      railTail: "检查中",
      railTone: "running",
      primaryAction: "stop",
    };
  }

  if (!state && error) {
    return {
      tone: "error",
      headline: "无法读取检查状态",
      subline: error,
      nextStep: "点击「重试」或检查当前工作区目录是否可访问。",
      topbarLabel: "读取失败",
      railTail: "读取失败",
      railTone: "error",
      primaryAction: "run_quick",
    };
  }

  if (!state) {
    return {
      tone: "neutral",
      headline: "正在读取检查状态…",
      subline: "扫描检查工具、规则与历史记录。",
      nextStep: "稍候即可运行快速自检。",
      topbarLabel: "代码检查",
      railTail: "",
      railTone: "neutral",
      primaryAction: "run_quick",
    };
  }

  const liveViolations = state.liveViolations.length;
  const breakerTripped = state.circuitBreaker?.level === "tripped";
  const latest = inspectedRun ?? state.latestRun ?? null;
  const isViewingLatest = !inspectedRun || inspectedRun.runId === state.latestRun?.runId;

  if (liveViolations > 0 && isViewingLatest) {
    return {
      tone: "error",
      headline: `检测到 ${liveViolations} 处越界或受保护改动`,
      subline: "改动触碰了受保护文件或超出任务范围，需先确认还原或放行。",
      nextStep: "点击下方文件查看 Diff，确认后还原或放行。",
      topbarLabel: `越界 ${liveViolations} 处`,
      railTail: `${liveViolations} 越界`,
      railTone: "error",
      primaryAction: latest?.fixPrompt ? "copy_fix" : "rerun_quick",
    };
  }

  if (breakerTripped && isViewingLatest) {
    return {
      tone: "error",
      headline: `已连续失败 ${state.circuitBreaker.consecutiveFailures} 次，建议暂停重试`,
      subline: cleanPlainText(state.circuitBreaker.message) || "同一问题多次未修通，继续盲目重试会消耗大量额度。",
      nextStep: "可一键复制熔断交接单（含重复报错点）交由新会话 Agent 或人工核查根因。",
      topbarLabel: `熔断 ${state.circuitBreaker.consecutiveFailures} 次`,
      railTail: "熔断",
      railTone: "error",
      primaryAction: latest?.fixPrompt ? "copy_fix" : "rerun_quick",
    };
  }

  if (!latest) {
    const quickReady = tierReadinessCounts(state.doctor, "quick", state.ignoredTools);
    return {
      tone: "neutral",
      headline: "尚未运行代码检查",
      subline: `已有 ${quickReady.ready}/${quickReady.total} 项快速检查就绪。`,
      nextStep: "点「快速自检」花几秒检查当前改动。",
      topbarLabel: "待自检",
      railTail: "待自检",
      railTone: "neutral",
      primaryAction: "run_quick",
    };
  }

  const { passed, failed, blocked, missing, applicable } = latest.coverage;
  const envBlocked = latest.coverage.envBlocked ?? (latest.checks ?? []).filter(isEnvBlockedCheck).length;
  const realFailed = Math.max(0, failed - (latest.coverage.envBlocked === undefined ? envBlocked : 0));
  const issueCount = realFailed + blocked;
  const staleSuffix = isViewingLatest && !state.latestMatchesHead ? "（基于旧提交，当前代码已变更，建议重检）" : "";

  if (blocked > 0) {
    return {
      tone: "error",
      headline: `${blocked} 项检查被拦截${realFailed > 0 ? `，另有 ${realFailed} 项失败` : ""}`,
      subline: `已执行 ${passed + issueCount + envBlocked}/${applicable} 项检查${missing > 0 ? `（${missing} 项缺工具跳过）` : ""}${staleSuffix}。`,
      nextStep: "优先核查下方阻断项，或复制检测报告交接给 Agent。",
      topbarLabel: `受阻 ${issueCount} 项`,
      railTail: `${issueCount} 问题`,
      railTone: "error",
      primaryAction: latest.fixPrompt ? "copy_fix" : "rerun_quick",
    };
  }

  if (realFailed > 0) {
    return {
      tone: "error",
      headline: `发现 ${realFailed} 项问题需要修复`,
      subline: `本次共执行 ${passed + realFailed + envBlocked}/${applicable} 项：${passed} 项通过、${realFailed} 项失败${envBlocked > 0 ? `、${envBlocked} 项本机环境受限` : ""}${missing > 0 ? `、${missing} 项缺工具跳过` : ""}${staleSuffix}。`,
      nextStep: "点「复制检测报告」将原始报错定位与约束边界交接给 Agent 排查。",
      topbarLabel: `发现 ${realFailed} 问题`,
      railTail: `${realFailed} 问题`,
      railTone: "error",
      primaryAction: latest.fixPrompt ? "copy_fix" : "rerun_quick",
    };
  }

  if (envBlocked > 0) {
    return {
      tone: "warn",
      headline: `本机环境受限（${envBlocked} 项未完整运行）`,
      subline: `本次已通过 ${passed} 项，无代码缺陷；另有 ${envBlocked} 项受宿主机系统策略或本地环境限制未完整运行${missing > 0 ? `、${missing} 项缺工具跳过` : ""}${staleSuffix}。`,
      nextStep: isViewingLatest && !state.latestMatchesHead
        ? "当前代码已变更，建议点击「快速自检」重检，或按下方环境提示核对本机策略。"
        : "此类限制并非代码写坏，也不计入连续失败熔断；可点下方受限项查看环境原因。",
      topbarLabel: `环境受限 ${envBlocked} 项`,
      railTail: `${envBlocked} 受限`,
      railTone: "warn",
      primaryAction: "rerun_quick",
    };
  }

  if (isViewingLatest && !state.latestMatchesHead) {
    return {
      tone: "warn",
      headline: "代码有新改动，上次检查已过期",
      subline: `上次检查（${TIER_META[latest.tier].label}）已检 ${passed} 项全部通过${missing > 0 ? `，另有 ${missing} 项缺工具跳过` : ""}，之后文件有变动。`,
      nextStep: "点击「快速自检」重新核对最新改动。",
      topbarLabel: "有改动 · 待重检",
      railTail: "待重检",
      railTone: "warn",
      primaryAction: "rerun_quick",
    };
  }

  const approvedCount = isViewingLatest ? (state.approvedViolations?.length ?? 0) : 0;
  const approvedSuffix = approvedCount > 0 ? `（含 ${approvedCount} 处已人工批准放行）` : "";

  if (missing > 0) {
    return {
      tone: "warn",
      headline: `已检 ${passed} 项全部通过`,
      subline: `当前代码未发现错误${approvedSuffix}；另有 ${missing} 项因本机未装工具跳过（不计为通过）。`,
      nextStep: "如需补齐密钥防泄露或架构检查，可在下方「未装工具」行复制安装命令，或标记为本项目忽略。",
      topbarLabel: `通过 ${passed}/${applicable}`,
      railTail: `${passed}/${applicable}`,
      railTone: "warn",
      primaryAction: "rerun_quick",
    };
  }

  return {
    tone: "ok",
    headline: `全部 ${passed} 项检查通过`,
    subline: `${TIER_META[latest.tier].label}已匹配当前代码${approvedSuffix}，可放心提交或发起 PR。`,
    nextStep: latest.tier === "quick" ? "提交前建议运行「提交前检查」核对类型与测试。" : "本次检查结果已同步至 PR 面板。",
    topbarLabel: `检查通过 ${passed}/${applicable}`,
    railTail: "通过",
    railTone: "ok",
    primaryAction: "rerun_quick",
  };
}

export function summarizeHookStatus(hooks: HookSyncStatus | null | undefined): {
  label: string;
  tone: GovernanceTone;
  detail: string;
} {
  if (!hooks || hooks.state === "not_git") {
    return { label: "非 Git 目录", tone: "neutral", detail: "当前目录不是 Git 仓库，无需配置提交钩子。" };
  }
  switch (hooks.state) {
    case "synced":
      return {
        label: "已开启生效",
        tone: "ok",
        detail: "在命令行或外部 Agent 执行 git commit 时，将自动拦截越界修改与基础违规。",
      };
    case "config_only":
      return {
        label: "待激活",
        tone: "warn",
        detail: "仓库已有 lefthook.yml 配置，点击同步即可激活到当前 Git 钩子。",
      };
    case "custom_hooks":
      return {
        label: "仓库已有自定义钩子",
        tone: "neutral",
        detail: "检测到现有自定义 Hook 配置，可预览后按需合并或覆盖。",
      };
    case "not_configured":
    default:
      return {
        label: "未开启",
        tone: "neutral",
        detail: "开启后，终端直接 git commit 时也会自动受 Helm 规则把关。",
      };
  }
}

export interface PathScopePreset {
  id: string;
  label: string;
  globs: string[];
}

export function inferPathPresets(git: GitState | null, overview: ProjectOverview | null): PathScopePreset[] {
  const presets: PathScopePreset[] = [];

  // 1. Infer from currently modified files in active worktree
  if (git?.changes?.length) {
    const dirs = new Set<string>();
    for (const ch of git.changes) {
      const normalized = ch.path.replaceAll("\\", "/").replace(/^\/+/, "");
      const parts = normalized.split("/").filter(Boolean);
      if (parts.length >= 2) {
        dirs.add(`${parts[0]}/${parts[1]}/**`);
      } else if (parts.length === 1) {
        dirs.add(parts[0]);
      }
      if (dirs.size >= 5) break;
    }
    if (dirs.size > 0) {
      presets.push({
        id: "dirty",
        label: `按当前改动目录 (${dirs.size})`,
        globs: [...dirs],
      });
    }
  }

  // 2. Common top-level source directories from project tree
  const topDirs = new Set(
    (overview?.tree ?? [])
      .filter(n => n.kind === "dir")
      .map(n => n.name),
  );
  const candidates: { dir: string; label: string; glob: string }[] = [
    { dir: "ui", label: "仅前端 ui/**", glob: "ui/**" },
    { dir: "src", label: "仅源码 src/**", glob: "src/**" },
    { dir: "crates", label: "仅 Rust crates/**", glob: "crates/**" },
    { dir: "src-tauri", label: "仅桌面端 src-tauri/**", glob: "src-tauri/**" },
    { dir: "tests", label: "仅测试 tests/**", glob: "tests/**" },
    { dir: "docs", label: "仅文档 docs/**", glob: "docs/**" },
  ];
  for (const c of candidates) {
    if (topDirs.has(c.dir)) {
      presets.push({ id: `dir:${c.dir}`, label: c.label, globs: [c.glob] });
    }
  }

  return presets.slice(0, 5);
}

export function buildInstallAllCommand(tools: ToolDoctorEntry[]): string {
  const unique = new Set<string>();
  for (const t of tools) {
    if (t.applicable && !t.installed && t.installHint?.trim()) {
      unique.add(t.installHint.trim());
    }
  }
  return [...unique].join("\n");
}
