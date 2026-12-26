import type {
  ActionBoardSnapshot,
  CleanArtifactItemRequest,
  GitCommitDetail,
  GitFileDiff,
  GitState,
  GithubProjectState,
  ProjectBridge,
  ProjectCollaborationState,
  ProjectDocContent,
  ProjectEntry,
  ProjectOverview,
  ProjectTimelineState,
  StorageScanResult,
} from "./project-host";
import { registerDemoProjectBridge } from "./project-host";
import type {
  AgentCheckReport,
  CustomCheckRule,
  EvidenceLedgerEntry,
  GateTier,
  GovernanceBudgetPolicy,
  ProjectGovernanceState,
  ProtectedPathsPolicy,
  TaskContract,
  TaskContractInput,
} from "./governance-host";
import type {
  AgentMcpStatus,
  AntiBluffFlag,
  BuiltinSkillSummary,
  CliShimStatus,
  CompareSessionSpec,
  ContextHealthSummary,
  CustomViewSpec,
  HandoffBundle,
  HandoffSections,
  LessonEntry,
  MemoryAutopsySummary,
  MemorySamplePoint,
  PerfAutopsyRun,
  PerfEvidenceCard,
  PerfEvidenceVerdict,
  PerfMetricDelta,
  ResolvedCustomView,
  ReviewSession,
  SkillSyncTarget,
  StyleConfigState,
  StyleProfile,
  VisualGatePolicy,
  VisualRedlineRuleMeta,
  WorkspaceItem,
} from "./mesh-host";
import { isInteractiveDemoMode } from "./demo-mode";

let cachedDemoProjectBridge: ProjectBridge | null = null;

export function getDemoProjectBridge(): ProjectBridge | null {
  if (!isInteractiveDemoMode()) return null;
  if (cachedDemoProjectBridge) return cachedDemoProjectBridge;

  const now = new Date().toISOString();
  let demoMeshRev = 1;
  let demoSessions: ReviewSession[] = [
    {
      sessionId: "rev-demo-fe01",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      worktreePath: "C:\\Users\\demo\\work\\helm",
      branch: "main",
      profile: "frontend",
      playbookId: "review-frontend-visual",
      title: "前端界面与动效审查",
      goal: "核对多视口排版、悬停稳定性与深浅色对比度",
      status: "awaiting_reverify",
      currentRound: 2,
      maxRounds: 4,
      subjectSha: "52f8ab6",
      dirtyFingerprint: "demo-fp",
      stale: false,
      counts: { p0: 0, p1: 0, p2: 1, p3: 0, openBlocking: 0, reopened: 0, regression: 0, verifiedClosed: 2 },
      rounds: [{
        round: 2,
        openedAt: now,
        submittedAt: now,
        reviewerAgent: "claude",
        subjectSha: "52f8ab6",
        dirtyFingerprint: "demo-fp",
        findings: [
          { id: "F1-01", severity: "P1", dimension: "hover-clip", file: "ui/src/kit/charts/common.tsx", line: 252, viewport: "1440x900", theme: "light", title: "费用走势右侧悬浮读数贴边折行", observed: "折成 2 行且首行被裁切", expected: "单行同步测量不折行", status: "verified_closed", rootCauseFix: "使用同步宽度测量并锁死单行显示" },
          { id: "F1-02", severity: "P1", dimension: "ui-surface", file: "ui/src/pages/projects/governance-tab-views.tsx", line: 700, viewport: "1440x900", theme: "light", title: "代码检查需处理列表粉底大框突兀", observed: "大块红底与页面节奏不统一", expected: "采用透明底极细分隔线列表", status: "verified_closed", rootCauseFix: "统一为原生极细分隔线行" },
          { id: "F2-01", severity: "P2", dimension: "typography", file: "ui/src/pages/projects/agent-board.tsx", line: 120, viewport: "1280x800", theme: "dark", title: "窄桌面模式次要标签间距可微调", observed: "略松散", expected: "与标题左缘平齐", status: "open" },
        ],
        verifiedScope: ["1440×900 浅色/深色实渲染", "1280×800 窄桌面交互验收"],
        unverifiedScope: [],
        domAudits: [{ docOverflowX: 0, offscreenCount: 0, clippedCount: 0, layoutTransitionCount: 0, tinyTextCount: 0, smallTargetCount: 0, brokenImageCount: 0, overlapCount: 0, nonTabularNumCount: 0, viewport: "1440x900", theme: "light" }],
        screenshots: [],
        receipts: [],
        summary: "两项主要界面问题已复验闭环",
      }],
      createdAt: now,
      updatedAt: now,
    },
  ];
  let demoWorkspaceItems: WorkspaceItem[] = [
    {
      id: "dec-demo-01",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.board",
      slot: "main",
      kind: "decision",
      title: "规范库弹窗切换为宽幅双栏阅读",
      summary: "旧窄弹窗上下切分过挤，建议改用 960px 宽双栏阅读器展示完整规范正文。",
      status: "pending_human",
      priority: "p1",
      sourceAgent: "claude",
      tags: ["视觉", "弹窗"],
      pinned: true,
      order: 0,
      decision: {
        question: "是否采用宽幅双栏阅读器作为规范库与样式预览默认布局？",
        context: "左侧 240px 轻列表导航，右侧完整排版阅读，避免任何文字截断。",
        options: [
          { id: "wide-split", label: "采用 960px 宽双栏阅读器", summary: "阅读完整、层次清晰", recommended: true },
          { id: "drawer", label: "保持右侧窄抽屉", summary: "宽度受限，长文需频繁滚动", recommended: false },
        ],
      },
      blocks: [],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "pln-demo-01",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.board",
      slot: "main",
      kind: "plan",
      title: "v0.1.10 体验打磨与协同工作台升级",
      summary: "去重三页入口、修复首次引导触发并补齐宽幅阅读与拍板体验。",
      status: "active",
      priority: "p1",
      sourceAgent: "antigravity",
      tags: ["计划", "v0.1.10"],
      pinned: false,
      order: 1,
      plan: {
        steps: [
          { id: "st-1", title: "打通外部 Agent 与看板的双向读写同步", done: true, ownerAgent: "antigravity" },
          { id: "st-2", title: "补齐宽幅双栏阅读器、拍板与自定义风格面板", done: true, ownerAgent: "antigravity" },
          { id: "st-3", title: "完成深浅色多视口实渲染验收", done: false, ownerAgent: "claude" },
        ],
      },
      blocks: [],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "cns-demo-01",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.board",
      slot: "main",
      kind: "consensus",
      title: "Helm 界面视觉与文案共识",
      summary: "克制留白、禁止容器套容器、界面文案说人话。",
      status: "active",
      priority: "info",
      sourceAgent: "claude",
      tags: ["设计共识"],
      pinned: false,
      order: 2,
      consensus: {
        domain: "视觉与文案",
        rules: [
          "禁止无意义装饰性小字与容器套容器",
          "二级信息按需展开，不一次性平铺技术路径",
          "动态数字始终使用 tabular-nums，悬停零抖动",
        ],
        tokens: [
          { name: "控件圆角", value: "8px", previewKind: "radius" },
          { name: "面板圆角", value: "16px", previewKind: "radius" },
          { name: "微反馈阻尼", value: "0.18s · bounce 0", previewKind: "motion" },
          { name: "正文行高", value: "1.55", previewKind: "font" },
        ],
      },
      blocks: [],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "fnd-demo-gov",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.governance",
      slot: "main",
      kind: "finding",
      title: "宽屏卡片标题在 1280px 下可缩短 1 个词避免折行",
      summary: "由外部 Agent 在代码检查阶段发现的细节优化项。",
      status: "active",
      priority: "p2",
      sourceAgent: "codex",
      tags: ["视觉"],
      pinned: false,
      order: 0,
      finding: {
        category: "排版",
        file: "ui/src/pages/projects/governance-tab.tsx",
        line: 820,
        observed: "极窄工具栏下右侧按钮接近换行",
        expected: "单行稳定排布",
        suggestedFix: "精简次要按钮文案为 2-4 字",
      },
      blocks: [],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "fnd-demo-git-01",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.git",
      slot: "main",
      kind: "finding",
      title: "合并并行分支前建议先核对变更边界",
      summary: "feat/onboarding-v4 与主工作树改动了相邻会话桥接模块，建议合并前查看 diff。",
      status: "active",
      priority: "p2",
      sourceAgent: "codex",
      tags: ["工作树"],
      pinned: false,
      order: 0,
      finding: {
        category: "并行变更",
        file: "design/desktop-reference/sessions-host.js",
        line: 1,
        observed: "并行分支有 1 处已暂存改动尚未合并",
        expected: "合并前通过代码检查确认无冲突",
        suggestedFix: "点击工作树行「看变更」复核差异",
      },
      blocks: [],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "blk-demo-storage",
      projectId: "demo-proj-helm",
      projectName: "helm",
      worktreeId: "wt-main-demo-proj-helm",
      targetPage: "projects.storage",
      slot: "main",
      kind: "custom_block",
      title: "Agent 空间体检摘要",
      summary: "识别到 2 处 9 天未动的构建缓存，可安全释放约 580 MB。",
      status: "active",
      priority: "info",
      sourceAgent: "codex",
      tags: ["空间体检"],
      pinned: false,
      order: 0,
      blocks: [
        {
          type: "metrics",
          items: [
            { label: "建议优先清理", value: "580 MB", tone: "ok" },
            { label: "源码影响", value: "零影响", tone: "neutral" },
            { label: "预计重建耗时", value: "< 40s", tone: "neutral" },
          ],
        },
        {
          type: "actions",
          items: [
            { label: "查看代码检查", intent: "navigate_page", value: "projects.governance", variant: "secondary" },
          ],
        },
      ],
      createdAt: now,
      updatedAt: now,
    },
  ];
  let demoStyleConfig: StyleConfigState = {
    global: {
      mode: "native",
      accent: "native",
      density: "comfortable",
      radius: "native",
      surfaceStyle: "native",
      customBlockStyle: "native_hairline",
      label: "Helm 原生",
      updatedAt: now,
    },
    projects: {},
    proposals: [
      {
        id: "sty-demo-01",
        projectId: "demo-proj-helm",
        title: "极简高密工作台",
        rationale: "收紧列表行距并切换为纯极细分割线面板，适合高频排查问题",
        sourceAgent: "claude",
        profile: {
          mode: "custom",
          accent: "cobalt",
          density: "compact",
          radius: "crisp",
          surfaceStyle: "hairline",
          customBlockStyle: "native_hairline",
          label: "极简高密工作台",
          updatedAt: now,
        },
        status: "pending",
        createdAt: now,
      },
    ],
  };
  const hourAgo = new Date(Date.now() - 3600000).toISOString();

  let projects: ProjectEntry[] = [
    {
      id: "demo-proj-helm",
      name: "helm",
      root: "C:\\Users\\demo\\work\\helm",
      commonDir: "C:\\Users\\demo\\work\\helm\\.git",
      source: "session",
      isGit: true,
      branch: "main",
      worktreeCount: 2,
      dirtyCount: 3,
      conflictCount: 0,
      ahead: 2,
      behind: 0,
      remoteRepo: "ydan120980-source/helm",
      worktreePaths: ["C:\\Users\\demo\\work\\helm", "C:\\Users\\demo\\work\\helm-onboarding"],
      latestSessionAt: now,
    },
    {
      id: "demo-proj-docs",
      name: "docs-site",
      root: "D:\\repos\\docs-site",
      commonDir: "D:\\repos\\docs-site\\.git",
      source: "session",
      isGit: true,
      branch: "main",
      worktreeCount: 1,
      dirtyCount: 0,
      conflictCount: 0,
      ahead: 0,
      behind: 0,
      remoteRepo: null,
      worktreePaths: ["D:\\repos\\docs-site"],
      latestSessionAt: hourAgo,
    },
  ];

  let trustedMap: Record<string, boolean> = { "demo-proj-helm": true, "demo-proj-docs": true };
  let policyMap: Record<string, ProtectedPathsPolicy> = {
    "demo-proj-helm": { version: 1, protectedPaths: [".github/workflows/**", "package-lock.json", "src-tauri/tauri.conf.json"], allowProtectedEdits: false, maxDiagnosticsInPrompt: 20 },
    "demo-proj-docs": { version: 1, protectedPaths: [".github/**"], allowProtectedEdits: false, maxDiagnosticsInPrompt: 20 },
  };
  let contractMap: Record<string, TaskContract | null> = {
    "demo-proj-helm": {
      schemaVersion: "TaskContractV1",
      taskId: "task-onboarding-v4",
      title: "首次引导与交互示例重构",
      goal: "让首次引导在单一弹窗内连续完成 3 步，并让示例预览具备真实可点击交互。",
      stage: "implement",
      baseSha: "acfcba7",
      allowedPaths: ["ui/src/pages/quota/**", "ui/src/pages/sources/**", "design/desktop-reference/**"],
      forbiddenPaths: ["src-tauri/tauri.conf.json"],
      acceptance: [
        { id: "ac-1", text: "首次引导 3 步在同一弹窗内无缝切换", checked: true },
        { id: "ac-2", text: "示例模式可点击打开会话阅读器与项目页", checked: true },
        { id: "ac-3", text: "全量类型检查与单元测试通过", checked: false },
      ],
      contractDigest: "demo-digest-v4",
      createdAt: hourAgo,
      updatedAt: now,
    },
    "demo-proj-docs": null,
  };
  let budgetMap: Record<string, GovernanceBudgetPolicy> = {
    "demo-proj-helm": { enabled: true, maxConsecutiveFailures: 3, maxSessionCostUsd: 10, maxDailyCostUsd: 40 },
    "demo-proj-docs": { enabled: false, maxConsecutiveFailures: 3, maxSessionCostUsd: 5, maxDailyCostUsd: 20 },
  };
  let ignoredToolsMap: Record<string, string[]> = { "demo-proj-helm": [], "demo-proj-docs": [] };
  let cleanedPaths = new Set<string>();

  const makeRun = (projectId: string, tier: GateTier): EvidenceLedgerEntry => {
    const isHelm = projectId === "demo-proj-helm";
    return {
      runId: "demo-run-" + projectId + "-" + tier,
      projectId,
      worktreeId: "wt-main-" + projectId,
      worktreePath: projects.find(p => p.id === projectId)?.root ?? "C:\\Users\\demo\\work\\helm",
      branch: "main",
      headSha: "acfcba74",
      dirtyFingerprint: "demo-clean",
      contractId: contractMap[projectId]?.taskId ?? null,
      contractDigest: contractMap[projectId]?.contractDigest ?? null,
      tier,
      overallStatus: isHelm ? "partial" : "pass",
      verdictLabel: isHelm ? "本机环境受限" : "全部通过",
      coverage: isHelm
        ? { executed: 5, applicable: 6, missing: 1, passed: 4, failed: 0, envBlocked: 1, blocked: 0, coveragePct: 83 }
        : { executed: 4, applicable: 4, missing: 0, passed: 4, failed: 0, envBlocked: 0, blocked: 0, coveragePct: 100 },
      protectedViolations: [],
      checks: isHelm
        ? [
            { id: "builtin-boundary", name: "改动边界与受保护文件", layer: "L1", tier: "quick", status: "pass", exitCode: 0, durationMs: 120, summary: "未越界修改受保护文件", diagnostics: [], commandPreview: "helm-governance builtin-boundary", rawOutput: "OK", truncated: false },
            { id: "builtin-ui-visual-audit", name: "前端视觉与动效静态红线", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 45, summary: "8/8 视觉红线通过", diagnostics: [], commandPreview: "helm-governance builtin-ui-visual-audit", rawOutput: "OK", truncated: false },
            { id: "typecheck", name: "TypeScript 类型检查", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 2140, summary: "0 错误", diagnostics: [], commandPreview: "npm run typecheck:ui", rawOutput: "tsc -p ui/tsconfig.json\n✓ 0 errors", truncated: false },
            { id: "eslint", name: "ESLint 代码规范", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 1680, summary: "0 警告 · 0 错误", diagnostics: [], commandPreview: "npm run lint", rawOutput: "eslint passed cleanly", truncated: false },
            { id: "unit-tests", name: "项目测试套件", layer: "L3", tier: "pre_commit", status: "fail", failureKind: "environment_blocked", exitCode: 1, durationMs: 3920, summary: "14 项测试受本机 PowerShell 执行策略限制未能运行（并非代码缺陷）", diagnostics: [], commandPreview: "npm test", rawOutput: "SecurityError: PowerShell execution policy blocks unsigned local test script", truncated: false },
            { id: "gitleaks", name: "密钥与凭据防泄露", layer: "L1", tier: "quick", status: "not_run", exitCode: null, durationMs: 0, summary: "本机未安装 gitleaks（不计为通过）", diagnostics: [], commandPreview: "gitleaks detect", rawOutput: "", truncated: false },
          ]
        : [
            { id: "typecheck", name: "TypeScript 类型检查", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 2140, summary: "0 错误", diagnostics: [], commandPreview: "npm run typecheck:ui", rawOutput: "tsc -p ui/tsconfig.json\n✓ 0 errors", truncated: false },
            { id: "eslint", name: "ESLint 代码规范", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 1680, summary: "0 警告 · 0 错误", diagnostics: [], commandPreview: "npm run lint", rawOutput: "eslint passed cleanly", truncated: false },
            { id: "unit-tests", name: "核心单元测试", layer: "L3", tier: "pre_commit", status: "pass", exitCode: 0, durationMs: 3920, summary: "76 / 76 通过", diagnostics: [], commandPreview: "npm test", rawOutput: "76 passing (3.9s)", truncated: false },
            { id: "audit-runtime", name: "运行时模块审计", layer: "L4", tier: "full", status: "pass", exitCode: 0, durationMs: 840, summary: "213 模块全部可达", diagnostics: [], commandPreview: "npm run audit:runtime", rawOutput: "audit:runtime OK", truncated: false },
          ],
      fixPrompt: "",
      startedAt: hourAgo,
      finishedAt: now,
      durationMs: 8580,
    };
  };

  let demoCustomCheckRules: Record<string, CustomCheckRule[]> = {
    "demo-proj-helm": [
      {
        id: "rule-copy-consistency",
        name: "术语与文案一致性检查",
        layer: "L2",
        tier: "pre_commit",
        command: "node scripts/m1/check-copy.mjs",
        cwdRel: null,
        timeoutSec: 30,
        description: "核对界面文案不含过时产品名与英文技术黑话",
        registeredBy: "project_config",
        source: "project_config",
        enabled: true,
        trusted: true,
        updatedAt: now,
      },
      {
        id: "rule-bundle-budget",
        name: "前端首屏包体预算门禁",
        layer: "L4",
        tier: "full",
        command: "node scripts/m1/check-bundle-budget.mjs",
        cwdRel: null,
        timeoutSec: 45,
        description: "Claude 建议新增：防止主入口打包超过 600 KB",
        registeredBy: "claude",
        source: "agent_registered",
        enabled: true,
        trusted: false,
        updatedAt: now,
      },
    ],
    "demo-proj-docs": [],
  };

  let demoAgentCheckReports: Record<string, AgentCheckReport[]> = {
    "demo-proj-helm": [
      {
        id: "rep-demo-contrast",
        projectId: "demo-proj-helm",
        worktreeId: "wt-main-demo-proj-helm",
        name: "深色态视觉对比度巡检",
        layer: "L4",
        status: "fail",
        summary: "检测到 1 处深色辅助按钮对比度略低于 4.5:1，建议调亮次级文字变量",
        diagnostics: [
          {
            toolId: "agent-contrast-audit",
            layer: "L4",
            file: "design/desktop-reference/tokens.css",
            line: 248,
            column: 3,
            severity: "warning",
            ruleId: "contrast-aa",
            message: "深色态 --muted 在 #12151a 背景下对比度为 4.1:1",
          },
        ],
        sourceAgent: "claude",
        headSha: "acfcba74",
        stale: false,
        suggestedAction: "将深色 --muted 提亮至 #9aa5b4 并重跑深色截图验收",
        resolved: false,
        reportedAt: now,
      },
    ],
    "demo-proj-docs": [],
  };

  const demoResolvedStorageFindings = new Set<string>();
  const demoDeletedStorageRules = new Set<string>();
  let demoHealthSignals: { id: string; projectId?: string | null; dedupeKey: string; category: string; severity: string; title: string; summary: string; acked: boolean; resolved: boolean; updatedAt: string }[] = [
    {
      id: "sig-demo-01",
      projectId: "demo-proj-helm",
      dedupeKey: "governance:env_blocked:demo-proj-helm",
      category: "governance",
      severity: "p1",
      title: "本机策略拦截了 14 项签名脚本测试",
      summary: "代码检查均无缺陷，仅宿主机 PowerShell 策略拦截未签名测试夹具。",
      acked: false,
      resolved: false,
      updatedAt: now,
    },
  ];

  const latestRuns: Record<string, EvidenceLedgerEntry> = {
    "demo-proj-helm": makeRun("demo-proj-helm", "quick"),
    "demo-proj-docs": makeRun("demo-proj-docs", "quick"),
  };

  function makeGovernance(projectId: string): ProjectGovernanceState {
    const proj = projects.find(p => p.id === projectId) ?? projects[0];
    const latest = latestRuns[projectId] ?? makeRun(projectId, "quick");
    return {
      projectId: proj.id,
      worktreeId: "wt-main-" + proj.id,
      worktreePath: proj.root,
      branch: proj.branch ?? "main",
      headSha: "acfcba74",
      dirtyFingerprint: "demo-clean",
      doctor: {
        projectId: proj.id,
        worktreePath: proj.root,
        stacks: ["TypeScript", "React", "Rust"],
        docs: { hasReviewMd: true, reviewMdPath: "REVIEW.md", hasAgentsMd: true, agentsMdPath: "AGENTS.md", hasPolicyFile: true, policyPath: ".helm/policy.json", hasAllowFile: false, hasLefthookConfig: true, lefthookPath: "lefthook.yml" },
        tools: [
          { id: "typecheck", name: "TypeScript (tsc)", layer: "L2", tier: "quick", applicable: true, installed: true, version: "5.9.3", installHint: "", reason: "检测到 ui/tsconfig.json" },
          { id: "eslint", name: "ESLint", layer: "L2", tier: "quick", applicable: true, installed: true, version: "10.8.0", installHint: "", reason: "检测到 eslint.config.js" },
          { id: "unit-tests", name: "Node Test Runner", layer: "L3", tier: "pre_commit", applicable: true, installed: true, version: "22.15", installHint: "", reason: "检测到 tests/ 目录" },
          { id: "audit-runtime", name: "Runtime Audit", layer: "L4", tier: "full", applicable: true, installed: true, version: "1.0", installHint: "", reason: "检测到 scripts/m1/audit-runtime.js" },
        ],
        applicableCount: 4,
        installedCount: 4,
        scannedAt: now,
      },
      policy: policyMap[proj.id] ?? policyMap["demo-proj-helm"],
      contract: contractMap[proj.id] ?? null,
      liveViolations: [],
      approvedViolations: [],
      staleApprovals: [],
      ignoredTools: ignoredToolsMap[proj.id] ?? [],
      latestRun: latest,
      recentRuns: [latest],
      latestMatchesHead: true,
      running: false,
      trusted: trustedMap[proj.id] ?? true,
      hooks: {
        state: "synced",
        lefthookInstalled: true,
        lefthookVersion: "1.11.0",
        configExists: true,
        configPath: "lefthook.yml",
        gitHookInstalled: true,
        managedByHelm: true,
        supportsHashApproval: true,
        previewYaml: "pre-commit:\n  commands:\n    lint:\n      run: npm run lint\n",
        summary: "本地提交前钩子已同步",
      },
      budgetPolicy: budgetMap[proj.id] ?? budgetMap["demo-proj-helm"],
      circuitBreaker: { level: "normal", consecutiveFailures: 0, threshold: 3, repeatedErrorFingerprints: [], message: "连续通过，无需熔断" },
      customRules: (demoCustomCheckRules[proj.id] ?? []).map(r => ({ ...r })),
      agentReports: (demoAgentCheckReports[proj.id] ?? []).map(r => ({ ...r })),
    };
  }

  const docsContentByProject: Record<string, Record<string, string>> = {
    "demo-proj-helm": {
      "README.md": "# Helm\n\n本地优先的 AI 编程 Agent 用量统计、额度看板与项目工作台。\n\n## 核心能力\n- **多 Agent 统计**：自动聚合 Codex、Claude Code、Antigravity、Cursor、DeepSeek 等本机日志。\n- **实时额度追踪**：同屏查看各账号剩余额度与恢复倒计时。\n- **项目工作台**：统一管理 Git 工作树、代码检查与构建产物清理。\n",
      "AGENTS.md": "# 项目协作规范（示例）\n\n- 只做目标需要的改动，保持界面克制与一致。\n- 交付前运行类型检查与单元测试。\n",
      "REVIEW.md": "# 代码评审标准（示例）\n\n1. 不引入未核实的兼容层或冗余开关。\n2. 保持前后端契约一致，禁止把未报告字段伪造为 0。\n",
    },
    "demo-proj-docs": {
      "README.md": "# docs-site\n\nHelm 产品文档、快速开始指南与更新日志站点（示例项目）。\n\n## 目录结构\n- **docs/guide/**：安装说明、首次引导与额度连接手册。\n- **docs/reference/**：数据口径与自定义日志格式说明。\n- **tests/**：文档死链检查与导航回归测试。\n",
      "AGENTS.md": "# docs-site 协作规范（示例）\n\n- 文档文案保持通俗直白，与界面术语完全一致。\n- 修改章节结构后同步运行链接校验脚本。\n",
      "REVIEW.md": "# 文档评审标准（示例）\n\n1. 所有命令与配置示例须在真实环境验证。\n2. 删除重复解释，每段只表达一个重点。\n",
    },
  };
  let nextDemoProjectId = 3;

  function makeStorage(scope: "project" | "all", projectId?: string | null): StorageScanResult {
    const allItems = [
      { id: "art-1", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: "target/debug", fullPath: "C:\\Users\\demo\\work\\helm\\target\\debug", name: "target/debug", category: "build" as const, ecosystem: "Rust / Cargo", sizeBytes: 486 * 1024 * 1024, fileCount: 1420, lastModifiedMs: Date.now() - 9 * 86400000, idleDays: 9, inUse: false, inUseReason: null, truncated: false, origin: "builtin" as const },
      { id: "art-2", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: "ui/dist", fullPath: "C:\\Users\\demo\\work\\helm\\ui\\dist", name: "ui/dist", category: "output" as const, ecosystem: "Vite", sizeBytes: 18 * 1024 * 1024, fileCount: 42, lastModifiedMs: Date.now() - 1 * 86400000, idleDays: 1, inUse: false, inUseReason: null, truncated: false, origin: "builtin" as const },
      { id: "art-agent-1", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: "artifacts/stale-snapshots", fullPath: "C:\\Users\\demo\\work\\helm\\artifacts\\stale-snapshots", name: "artifacts/stale-snapshots", category: "cache" as const, ecosystem: "Agent 发现", sizeBytes: 142 * 1024 * 1024, fileCount: 284, lastModifiedMs: Date.now() - 14 * 86400000, idleDays: 14, inUse: false, inUseReason: null, truncated: false, origin: "agent_finding" as const, sourceAgent: "codex", reason: "Codex 深扫发现 14 天未动的临时视觉对比快照，可安全释放", findingId: "sf-demo-01" },
      { id: "art-rule-1", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: ".vite-cache-old", fullPath: "C:\\Users\\demo\\work\\helm\\.vite-cache-old", name: ".vite-cache-old", category: "cache" as const, ecosystem: "自定义规则", sizeBytes: 64 * 1024 * 1024, fileCount: 118, lastModifiedMs: Date.now() - 11 * 86400000, idleDays: 11, inUse: false, inUseReason: null, truncated: false, origin: "custom_rule" as const, sourceAgent: "claude", reason: "由 .helm/storage.json 自定义规则识别" },
      { id: "art-3", projectId: "demo-proj-docs", worktreeId: "wt-main-demo-proj-docs", relPath: ".astro/cache", fullPath: "D:\\repos\\docs-site\\.astro\\cache", name: ".astro/cache", category: "cache" as const, ecosystem: "Node", sizeBytes: 94 * 1024 * 1024, fileCount: 310, lastModifiedMs: Date.now() - 12 * 86400000, idleDays: 12, inUse: false, inUseReason: null, truncated: false, origin: "builtin" as const },
    ].filter(item =>
      !cleanedPaths.has(item.projectId + ":" + item.relPath) &&
      !(item.findingId && demoResolvedStorageFindings.has(item.findingId)) &&
      !(item.id === "art-rule-1" && demoDeletedStorageRules.has("rule-vite-cache"))
    );

    const filtered = scope === "project" && projectId ? allItems.filter(a => a.projectId === projectId) : allItems;
    const totalBytes = filtered.reduce((n, a) => n + a.sizeBytes, 0);
    const groups = projects
      .filter(p => scope === "all" || !projectId || p.id === projectId)
      .map(p => {
        const arts = filtered.filter(a => a.projectId === p.id);
        const bytes = arts.reduce((n, a) => n + a.sizeBytes, 0);
        return { projectId: p.id, projectName: p.name, worktreeId: "wt-main-" + p.id, worktreeName: p.name, worktreePath: p.root, branch: p.branch, isMain: true, totalBytes: bytes, reclaimableBytes: bytes, artifacts: arts };
      });
    return {
      scope,
      scannedProjects: groups.length,
      scannedWorktrees: groups.length,
      totalBytes,
      reclaimableBytes: totalBytes,
      staleBuildBytes: filtered.filter(a => a.idleDays >= 7).reduce((n, a) => n + a.sizeBytes, 0),
      inUseBytes: 0,
      groups,
      sharedCaches: [
        { id: "npm-cache", label: "npm 全局缓存", kind: "package", status: "active", path: "C:\\Users\\demo\\AppData\\Local\\npm-cache", sizeBytes: 312 * 1024 * 1024, truncated: false, hint: "可执行 npm cache verify 清理" },
      ],
      truncated: false,
      scannedAt: now,
    };
  }

  let demoAgents: AgentMcpStatus[] = [
    { agent: "antigravity", label: "Antigravity", scope: "user", installed: true, mcpConnected: true, health: "connected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: false, hookConnected: false, canAutoConnect: true, configPath: "~/.gemini/config/mcp_config.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.gemini/config/mcp_config.json" },
    { agent: "claude", label: "Claude Code", scope: "project", installed: true, mcpConnected: true, health: "connected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: true, hookConnected: true, hookLabel: "写受保护文件前拦截，回合结束同步进度", hookConfigPath: ".claude/settings.local.json", canAutoConnect: true, configPath: ".mcp.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: ".mcp.json" },
    { agent: "codex", label: "Codex", scope: "user", installed: true, mcpConnected: true, health: "connected", format: "toml_codex", customPath: false, customAgent: false, hookSupported: true, hookConnected: false, hookLabel: "写受保护文件前拦截，回合结束同步进度", hookConfigPath: ".codex/hooks.json", canAutoConnect: true, configPath: "~/.codex/config.toml", manualSnippet: '[mcp_servers.helm]\ncommand = "helm.exe"\nargs = ["--mcp-server"]', note: "~/.codex/config.toml" },
    { agent: "cursor", label: "Cursor", scope: "user", installed: true, mcpConnected: false, health: "disconnected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: true, hookConnected: false, hookLabel: "改文件后核查边界，回合结束同步进度", hookConfigPath: ".cursor/hooks.json", canAutoConnect: true, configPath: "~/.cursor/mcp.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.cursor/mcp.json" },
    { agent: "opencode", label: "OpenCode", scope: "user", installed: true, mcpConnected: false, health: "disconnected", format: "json_mcp_local", customPath: false, customAgent: false, hookSupported: false, hookConnected: false, canAutoConnect: true, configPath: "~/.config/opencode/opencode.jsonc", manualSnippet: '{"mcp":{"helm":{"type":"local","command":["helm.exe","--mcp-server"],"enabled":true}}}', note: "~/.config/opencode/opencode.jsonc" },
    { agent: "gemini", label: "Gemini CLI", scope: "user", installed: true, mcpConnected: false, health: "disconnected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: true, hookConnected: false, hookLabel: "写受保护文件前拦截，回合结束同步进度", hookConfigPath: ".gemini/settings.json", canAutoConnect: true, configPath: "~/.gemini/settings.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.gemini/settings.json" },
    { agent: "qoder", label: "Qoder", scope: "user", installed: true, mcpConnected: false, health: "disconnected", format: "json_mcp_servers_stdio", customPath: false, customAgent: false, hookSupported: true, hookConnected: false, hookLabel: "写受保护文件前拦截，回合结束同步进度", hookConfigPath: ".qoder/settings.local.json", canAutoConnect: true, configPath: "~/.qoder-cn/settings.json", manualSnippet: '{"mcpServers":{"helm":{"type":"stdio","command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.qoder-cn/settings.json" },
    { agent: "copilot", label: "GitHub Copilot", scope: "user", installed: true, mcpConnected: false, health: "disconnected", format: "json_copilot_local", customPath: false, customAgent: false, hookSupported: false, hookConnected: false, canAutoConnect: true, configPath: "~/.copilot/mcp-config.json", manualSnippet: '{"mcpServers":{"helm":{"type":"local","command":"helm.exe","args":["--mcp-server"],"tools":["*"]}}}', note: "~/.copilot/mcp-config.json" },
    { agent: "qwen", label: "Qwen Code", scope: "user", installed: false, mcpConnected: false, health: "disconnected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: false, hookConnected: false, canAutoConnect: true, configPath: "~/.qwen/settings.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.qwen/settings.json" },
    { agent: "kimi", label: "Kimi", scope: "user", installed: false, mcpConnected: false, health: "disconnected", format: "json_mcp_servers", customPath: false, customAgent: false, hookSupported: false, hookConnected: false, canAutoConnect: true, configPath: "~/.kimi-code/mcp.json", manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}', note: "~/.kimi-code/mcp.json" },
  ];

  const demoBuiltinSkills: BuiltinSkillSummary[] = [
    { id: "helm-workspace", title: "Helm 工作台与治理协作", summary: "用 helm CLI 或 MCP 查契约、发计划/待拍板决策、跑检查并记错题本。", mcpUri: "helm://skills/helm-workspace", sha256: "demo-sha-1" },
    { id: "helm-view-builder", title: "Helm 自定义工作面构建器", summary: "把需求转为合法声明式 CustomViewSpec 与可选风格提案并热刷新呈现。", mcpUri: "helm://skills/helm-view-builder", sha256: "demo-sha-2" },
    { id: "helm-handoff", title: "Helm 上下文健康检查与无损交接", summary: "上下文偏高或换工具前查健康度并生成高信噪比交接包。", mcpUri: "helm://skills/helm-handoff", sha256: "demo-sha-3" },
    { id: "helm-alchemy", title: "Helm 经验炼丹与复盘提炼", summary: "从历史会话与审查账本提炼项目错题本、剧本或自定义工作面。", mcpUri: "helm://skills/helm-alchemy", sha256: "demo-sha-4" },
  ];

  let demoSkillTargets: SkillSyncTarget[] = [
    {
      targetId: "shared-agents",
      label: "Antigravity · Codex（共享目录）",
      agentIds: ["antigravity", "codex"],
      skillsDir: "~/.agents/skills",
      detected: true,
      sharedNamespace: true,
      syncedCount: 2,
      outdatedCount: 0,
      missingCount: 2,
      modifiedCount: 0,
      skills: [
        { id: "helm-workspace", title: "Helm 工作台与治理协作", status: "synced", path: "~/.agents/skills/helm-workspace/SKILL.md" },
        { id: "helm-view-builder", title: "Helm 自定义工作面构建器", status: "synced", path: "~/.agents/skills/helm-view-builder/SKILL.md" },
        { id: "helm-handoff", title: "Helm 上下文健康检查与无损交接", status: "missing", path: "~/.agents/skills/helm-handoff/SKILL.md" },
        { id: "helm-alchemy", title: "Helm 经验炼丹与复盘提炼", status: "missing", path: "~/.agents/skills/helm-alchemy/SKILL.md" },
      ],
    },
    {
      targetId: "claude",
      label: "Claude Code",
      agentIds: ["claude"],
      skillsDir: "~/.claude/skills",
      detected: true,
      sharedNamespace: false,
      syncedCount: 0,
      outdatedCount: 0,
      missingCount: 4,
      modifiedCount: 0,
      skills: demoBuiltinSkills.map(s => ({ id: s.id, title: s.title, status: "missing" as const, path: `~/.claude/skills/${s.id}/SKILL.md` })),
    },
  ];

  let demoCliShim: CliShimStatus = {
    installed: false,
    upToDate: false,
    shimPath: "%LOCALAPPDATA%/Helm/bin/helm.cmd",
    binDir: "%LOCALAPPDATA%/Helm/bin",
    binaryPath: "helm.exe",
    directCommand: '"helm.exe" --cli status',
  };

  let demoCustomViews: ResolvedCustomView[] = [
    {
      view: {
        id: "demo-release-pulse",
        title: "发版前体检面板",
        description: "由 Claude Code 生成的声明式工作面，汇总工作树改动与检查进度",
        icon: "shield-check",
        scope: "project",
        projectId: "demo-proj-helm",
        sourceAgent: "claude",
        pinned: true,
        pendingConfirm: true,
        imported: true,
        untrusted: false,
        mount: { kind: "standalone_tab" },
        refresh: { mode: "interval", intervalSec: 60 },
        dataSources: [{ id: "ds-1", source: "governance_status", title: "门禁概览" }],
        blocks: [],
        createdAt: now,
        updatedAt: now,
      },
      resolvedAt: now,
      resolvedBlocks: [
        {
          type: "metrics",
          title: "发版前门禁概览",
          items: [
            { label: "受保护路径规则", value: "8 条", tone: "neutral" },
            { label: "活跃工作树", value: "2 个", tone: "accent" },
            { label: "待拍板决定", value: "1 项", tone: "warn" },
          ],
        },
        {
          type: "progress_list",
          title: "一期里程碑推进度",
          items: [
            { label: "P1-A 轻量 CLI 与技能包", valueLabel: "100%", percent: 100, tone: "ok" },
            { label: "P1-B 自定义工作面", valueLabel: "100%", percent: 100, tone: "ok" },
            { label: "P1-C 上下文健康与交接", valueLabel: "85%", percent: 85, tone: "accent" },
          ],
        },
        {
          type: "callout",
          title: "自动刷新说明",
          body: "窗口失焦或最小化时自动暂停定时刷新，零后台 CPU 占用。",
          tone: "neutral",
        },
      ],
      bindingData: {},
    },
  ];

  let demoProjectViewTemplates: CustomViewSpec[] = [];

  let demoLessons: LessonEntry[] = [
    {
      id: "demo-les-ui-1",
      scope: "project",
      projectId: "demo-proj-helm",
      category: "ui",
      triggerPaths: ["ui/src/kit/", "ui/src/theme/"],
      symptom: "在 kit 组件中散写 transition 字面量会被设计守卫拦截",
      rule: "所有弹簧参数必须集中在 ui/src/design/motion.ts 定义后再引用",
      sourceAgent: "claude",
      sourceSession: null,
      hitCount: 3,
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "demo-les-ctx-1",
      scope: "global",
      projectId: null,
      category: "context",
      triggerPaths: [],
      symptom: "单会话连续读入多张全屏截图会击穿缓存并拉高首字耗时",
      rule: "批量截图或视觉巡检一律委派只读子代理，仅回传精简文本结论",
      sourceAgent: "antigravity",
      sourceSession: null,
      hitCount: 5,
      createdAt: now,
      updatedAt: now,
    },
  ];

  let demoVisualGatePolicy: VisualGatePolicy = {
    mode: "blocking",
    stopHookEnabled: true,
    autoRecordLesson: true,
    disabledRules: [],
    ignorePaths: [],
    updatedAt: now,
  };

  const demoVisualGateRules: VisualRedlineRuleMeta[] = [
    { id: "motion-no-transition-all", title: "禁止全属性过渡", category: "motion", blockingByDefault: true, summary: "必须显式限定合成层属性，禁止过渡全部属性。" },
    { id: "motion-layout-property", title: "禁止过渡布局几何属性", category: "motion", blockingByDefault: true, summary: "禁止对 width/height/top/left/margin/padding 做过渡，改用 transform/opacity。" },
    { id: "css-named-container", title: "容器查询必须具名", category: "ui", blockingByDefault: true, summary: "声明 container-type 须紧邻声明 container-name。" },
    { id: "a11y-outline-none-no-ring", title: "禁止去焦点环且无替代态", category: "ui", blockingByDefault: true, summary: "移除默认 outline 时必须提供可见 focus-visible 焦点替代样式。" },
    { id: "typography-unified-stack", title: "禁止硬编码旧系统字体", category: "ui", blockingByDefault: false, summary: "复用设计系统统一字体变量，禁止写死 Arial/SimSun。" },
    { id: "ui-inline-style-color", title: "组件内联硬编码色值", category: "ui", blockingByDefault: false, summary: "避免内联十六进制色值，浅深色自动复用主题变量。" },
    { id: "css-important-abuse", title: "谨慎新增 !important", category: "ui", blockingByDefault: false, summary: "通过层级与选择器解决样式优先级，守住样式债预算。" },
    { id: "motion-keyframes-no-reduced", title: "动效缺少减弱动效降级", category: "motion", blockingByDefault: false, summary: "包含关键帧动画的样式需配套 prefers-reduced-motion 降级。" },
  ];

  let demoCompareSessions: CompareSessionSpec[] = [
    {
      id: "demo-cmp-1",
      projectId: "demo-proj-helm",
      title: "Agent Hub 改前/改后体验对比（沙盒演示）",
      beforeLabel: "改前旧版",
      afterLabel: "改后精修版",
      beforeUrl: null,
      afterUrl: null,
      viewportPreset: "desktop_1440",
      layoutMode: "split",
      playbackRate: 1,
      syncScroll: true,
      syncClick: true,
      sourceAgent: "claude",
      createdAt: now,
      updatedAt: now,
    },
  ];

  const analyzeDemoMemory = (samples: MemorySamplePoint[]): MemoryAutopsySummary | null => {
    if (!samples.length) return null;
    const pts = [...samples].sort((a, b) => a.elapsedSec - b.elapsedSec);
    const startMb = pts[0].rssMb;
    const endMb = pts[pts.length - 1].rssMb;
    const peakMb = pts.reduce((m, p) => Math.max(m, p.rssMb), startMb);
    const durationSec = Math.max(0, pts[pts.length - 1].elapsedSec - pts[0].elapsedSec);
    if (pts.length < 3 || durationSec < 5) {
      return {
        sampleCount: pts.length,
        durationSec: Math.round(durationSec * 10) / 10,
        startMb,
        endMb,
        peakMb,
        slopeMbPerHour: null,
        verdict: "unknown",
        summary: `仅采集 ${pts.length} 个内存点（跨度 ${durationSec.toFixed(1)}s），样本不足以判定是否泄漏`,
      };
    }
    const n = pts.length;
    const mx = pts.reduce((s, p) => s + p.elapsedSec, 0) / n;
    const my = pts.reduce((s, p) => s + p.rssMb, 0) / n;
    let num = 0;
    let den = 0;
    for (const p of pts) {
      num += (p.elapsedSec - mx) * (p.rssMb - my);
      den += (p.elapsedSec - mx) * (p.elapsedSec - mx);
    }
    const slope = den > 1e-9 ? Math.round(((num / den) * 3600) * 10) / 10 : 0;
    const net = endMb - startMb;
    if (slope >= 15 && net >= 1.5) {
      return {
        sampleCount: n,
        durationSec: Math.round(durationSec * 10) / 10,
        startMb,
        endMb,
        peakMb,
        slopeMbPerHour: slope,
        verdict: "leaking",
        summary: `稳态内存持续爬坡 +${slope.toFixed(1)} MB/h（${startMb.toFixed(1)} → ${endMb.toFixed(1)} MB，峰值 ${peakMb.toFixed(1)} MB），疑似未释放缓存/监听器泄漏`,
      };
    }
    if (slope >= 5 && net >= 0.8) {
      return {
        sampleCount: n,
        durationSec: Math.round(durationSec * 10) / 10,
        startMb,
        endMb,
        peakMb,
        slopeMbPerHour: slope,
        verdict: "watch",
        summary: `内存缓慢抬升 +${slope.toFixed(1)} MB/h（${startMb.toFixed(1)} → ${endMb.toFixed(1)} MB），建议延长采样确认`,
      };
    }
    return {
      sampleCount: n,
      durationSec: Math.round(durationSec * 10) / 10,
      startMb,
      endMb,
      peakMb,
      slopeMbPerHour: slope,
      verdict: "stable",
      summary: `稳态内存平稳（${startMb.toFixed(1)} → ${endMb.toFixed(1)} MB，斜率 ${slope >= 0 ? "+" : ""}${slope.toFixed(1)} MB/h），未见持续爬坡泄漏`,
    };
  };

  const demoLeakSamples: MemorySamplePoint[] = [
    { elapsedSec: 0, rssMb: 182.4 },
    { elapsedSec: 60, rssMb: 185.1 },
    { elapsedSec: 120, rssMb: 188.6 },
    { elapsedSec: 180, rssMb: 192.4 },
    { elapsedSec: 240, rssMb: 196.2 },
    { elapsedSec: 300, rssMb: 200.5 },
  ];
  const demoStableSamples: MemorySamplePoint[] = [
    { elapsedSec: 0, rssMb: 146.2 },
    { elapsedSec: 60, rssMb: 147.8 },
    { elapsedSec: 120, rssMb: 146.9 },
    { elapsedSec: 180, rssMb: 147.1 },
    { elapsedSec: 240, rssMb: 146.7 },
    { elapsedSec: 300, rssMb: 146.5 },
  ];

  let demoPerfRuns: PerfAutopsyRun[] = [
    {
      id: "demo-perf-board-before",
      projectId: "demo-proj-helm",
      groupKey: "board-and-sessions-flow",
      title: "看板与会话详情全链路（改前基线）",
      domain: "fullstack",
      phase: "before",
      provenance: "measured",
      branch: "main",
      commitSha: "6393b30f",
      sourceAgent: "helm-probe",
      urlOrCommand: "http://127.0.0.1:4173/api/board-snapshot",
      notes: "改前包含未缓存的重复重渲染与全量列表同步扫描",
      frontend: {
        avgFps: 44.2,
        p5Fps: 29.5,
        droppedFrames: 14,
        longTaskCount: 5,
        maxLongTaskMs: 148.4,
        totalBlockingTimeMs: 312.0,
        clsScore: 0.142,
        inpMs: 186.0,
        domMutationsPerSec: 164.0,
        jsHeapMb: 94.6,
        jsHeapDeltaMb: null,
      },
      backend: {
        targetLabel: "GET /api/board-snapshot",
        sampleCount: 15,
        p50Ms: 68.4,
        p95Ms: 142.0,
        p99Ms: 198.2,
        maxMs: 214.0,
        errorRatePct: 0,
        throughputRps: 14.2,
        payloadBytes: 84200,
        dbQueryCount: 12,
        nPlusOneCount: 1,
        ioWaitMs: 41.2,
      },
      memorySamples: demoStableSamples,
      memorySummary: analyzeDemoMemory(demoStableSamples),
      hotspots: [
        {
          name: "AgentBoard -> renderSeatList",
          kind: "rerender",
          location: "ui/src/pages/projects/agent-board.tsx:418",
          count: 18,
          avgMs: 34.2,
          maxMs: 148.4,
          impactSummary: "每次状态刷新触发全量席位列表重排",
        },
      ],
      createdAt: "2026-12-26T07:10:00Z",
      updatedAt: "2026-12-26T07:10:00Z",
    },
    {
      id: "demo-perf-board-after",
      projectId: "demo-proj-helm",
      groupKey: "board-and-sessions-flow",
      title: "看板与会话详情全链路（改后新版本）",
      domain: "fullstack",
      phase: "after",
      provenance: "measured",
      branch: "feat/perf-autopsy",
      commitSha: "working-tree",
      sourceAgent: "helm-probe",
      urlOrCommand: "http://127.0.0.1:4173/api/board-snapshot",
      notes: "前端帧率恢复满帧，但后端会话列表聚合触发 N+1 且稳态 RSS 持续爬坡",
      frontend: {
        avgFps: 59.4,
        p5Fps: 55.2,
        droppedFrames: 1,
        longTaskCount: 0,
        maxLongTaskMs: 18.2,
        totalBlockingTimeMs: 0,
        clsScore: 0.008,
        inpMs: 36.0,
        domMutationsPerSec: 22.0,
        jsHeapMb: 71.2,
        jsHeapDeltaMb: null,
      },
      backend: {
        targetLabel: "GET /api/board-snapshot",
        sampleCount: 15,
        p50Ms: 92.5,
        p95Ms: 248.6,
        p99Ms: 318.0,
        maxMs: 344.2,
        errorRatePct: 0,
        throughputRps: 9.8,
        payloadBytes: 91600,
        dbQueryCount: 44,
        nPlusOneCount: 4,
        ioWaitMs: 112.4,
      },
      memorySamples: demoLeakSamples,
      memorySummary: analyzeDemoMemory(demoLeakSamples),
      hotspots: [
        {
          name: "collect_session_summaries (N+1 逐条扫描)",
          kind: "n_plus_one",
          location: "src-tauri/src/project_host.rs:312",
          count: 44,
          avgMs: 5.4,
          maxMs: 68.2,
          impactSummary: "每次看板轮询对每个工作树重复打开 JSONL，引发 p95 飙升与缓存未释放",
        },
        {
          name: "parsed_git_cache 未按上限淘汰",
          kind: "memory_leak",
          location: "src-tauri/src/reader.rs:198",
          count: 6,
          avgMs: null,
          maxMs: null,
          impactSummary: "5 分钟稳态压测 RSS 净增 +18.1 MB，未见回落",
        },
      ],
      createdAt: now,
      updatedAt: now,
    },
    {
      id: "demo-perf-git-before",
      projectId: "demo-proj-helm",
      groupKey: "git-worktree-status",
      title: "工作树 Git 状态接口（改前基线）",
      domain: "backend",
      phase: "before",
      provenance: "measured",
      branch: "main",
      commitSha: "5e670d27",
      sourceAgent: "helm-probe",
      urlOrCommand: "http://127.0.0.1:4173/api/git-state",
      frontend: null,
      backend: {
        targetLabel: "GET /api/git-state",
        sampleCount: 20,
        p50Ms: 118.0,
        p95Ms: 186.4,
        p99Ms: 230.0,
        maxMs: 254.0,
        errorRatePct: 0,
        throughputRps: 8.4,
        payloadBytes: 42100,
        dbQueryCount: 8,
        nPlusOneCount: 0,
        ioWaitMs: 84.0,
      },
      memorySamples: demoStableSamples,
      memorySummary: analyzeDemoMemory(demoStableSamples),
      hotspots: [],
      createdAt: "2026-12-26T06:00:00Z",
      updatedAt: "2026-12-26T06:00:00Z",
    },
    {
      id: "demo-perf-git-after",
      projectId: "demo-proj-helm",
      groupKey: "git-worktree-status",
      title: "工作树 Git 状态接口（改后缓存优化）",
      domain: "backend",
      phase: "after",
      provenance: "measured",
      branch: "main",
      commitSha: "6393b30f",
      sourceAgent: "helm-probe",
      urlOrCommand: "http://127.0.0.1:4173/api/git-state",
      frontend: null,
      backend: {
        targetLabel: "GET /api/git-state",
        sampleCount: 20,
        p50Ms: 28.6,
        p95Ms: 46.2,
        p99Ms: 58.4,
        maxMs: 64.1,
        errorRatePct: 0,
        throughputRps: 33.8,
        payloadBytes: 38900,
        dbQueryCount: 2,
        nPlusOneCount: 0,
        ioWaitMs: 14.2,
      },
      memorySamples: demoStableSamples,
      memorySummary: analyzeDemoMemory(demoStableSamples),
      hotspots: [],
      createdAt: "2026-12-26T07:45:00Z",
      updatedAt: "2026-12-26T07:45:00Z",
    },
  ];

  const buildDemoPerfCards = (runs: PerfAutopsyRun[]): PerfEvidenceCard[] => {
    const groups = new Map<string, PerfAutopsyRun[]>();
    for (const r of runs) {
      const k = `${r.projectId}::${r.groupKey}`;
      const arr = groups.get(k) ?? [];
      arr.push(r);
      groups.set(k, arr);
    }
    const cards: PerfEvidenceCard[] = [];
    for (const list of groups.values()) {
      const sorted = [...list].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
      const beforeRuns = sorted.filter(r => r.phase === "before" || r.phase === "baseline");
      const afterRuns = sorted.filter(r => r.phase === "after" || r.phase === "spot");
      const before = beforeRuns[0] ?? null;
      const after = afterRuns[0] ?? sorted[0] ?? null;
      const primary = after ?? before;
      if (!primary) continue;

      const bf = beforeRuns.find(r => r.frontend)?.frontend ?? null;
      const af = afterRuns.find(r => r.frontend)?.frontend ?? null;
      const bb = beforeRuns.find(r => r.backend)?.backend ?? null;
      const ab = afterRuns.find(r => r.backend)?.backend ?? null;

      const deltas: PerfMetricDelta[] = [];
      const pushDelta = (
        id: string,
        label: string,
        unit: string,
        bv: number | null | undefined,
        av: number | null | undefined,
        lowerIsBetter: boolean,
      ) => {
        if (bv == null && av == null) return;
        let deltaPct: number | null = null;
        let status: PerfMetricDelta["status"] = "unknown";
        if (bv != null && av != null) {
          if (Math.abs(bv) > 1e-6) {
            deltaPct = Math.round(((av - bv) / Math.abs(bv)) * 1000) / 10;
            const improved = lowerIsBetter ? deltaPct <= -8 : deltaPct >= 8;
            const regressed = lowerIsBetter ? deltaPct >= 10 : deltaPct <= -10;
            status = improved ? "improved" : regressed ? "regressed" : "neutral";
          } else if (Math.abs(av - bv) <= 1e-6) {
            deltaPct = 0;
            status = "neutral";
          } else {
            status = lowerIsBetter ? (av > bv ? "regressed" : "improved") : (av > bv ? "improved" : "regressed");
          }
        }
        deltas.push({ id, label, unit, before: bv ?? null, after: av ?? null, deltaPct, lowerIsBetter, status });
      };

      pushDelta("avg_fps", "平均帧率", "fps", bf?.avgFps, af?.avgFps, false);
      pushDelta("max_long_task_ms", "最长卡顿任务", "ms", bf?.maxLongTaskMs, af?.maxLongTaskMs, true);
      pushDelta("cls_score", "布局抖动 CLS", "", bf?.clsScore, af?.clsScore, true);
      pushDelta("p50_ms", "接口 p50 耗时", "ms", bb?.p50Ms, ab?.p50Ms, true);
      pushDelta("p95_ms", "接口 p95 尾延迟", "ms", bb?.p95Ms, ab?.p95Ms, true);
      pushDelta("db_query_count", "单次查库/IO 次数", "次", bb?.dbQueryCount, ab?.dbQueryCount, true);
      pushDelta("error_rate_pct", "接口错误率", "%", bb?.errorRatePct, ab?.errorRatePct, true);

      const flags: AntiBluffFlag[] = [];
      if (!before) {
        flags.push({
          id: "missing_before_baseline",
          severity: "warn",
          title: "缺少改前基线实测",
          detail: "目前仅有单侧实测，尚不能证明「比改前更快」，请补测改前基线后再验收。",
        });
      }
      const hasSynthetic = sorted.some(r => r.provenance === "synthetic");
      if (hasSynthetic) {
        flags.push({
          id: "synthetic_data",
          severity: "warn",
          title: "包含合成演示样本",
          detail: "该组包含合成样本，不能作为线上提速结论，请用本地接口压测或真浏览器采样替代。",
        });
      }
      if (ab?.sampleCount != null && ab.sampleCount < 5) {
        flags.push({
          id: "low_sample_count",
          severity: "warn",
          title: `压测样本偏少（仅 ${ab.sampleCount} 次）`,
          detail: "建议单次至少 10 次压测，避免冷启动偶发抖动掩盖真实尾延迟。",
        });
      }
      if (ab?.errorRatePct != null && ab.errorRatePct > 0 && (ab.errorRatePct >= 1 || ab.errorRatePct > (bb?.errorRatePct ?? 0))) {
        flags.push({
          id: "backend-error-rate",
          severity: "critical",
          title: `后端接口存在 ${ab.errorRatePct.toFixed(1)}% 报错失败`,
          detail: "快失败或 5xx 报错绝不等于性能优化；请先消除接口错误后再复测延迟。",
        });
      }
      if (ab?.nPlusOneCount && ab.nPlusOneCount > 0) {
        flags.push({
          id: "backend_n_plus_one",
          severity: "critical",
          title: `检测到 ${ab.nPlusOneCount} 处 N+1 重复查询`,
          detail: "数据量增大时接口耗时将线性恶化，应合并为批量查询或缓存索引。",
        });
      }
      const mem = afterRuns.find(r => r.memorySummary)?.memorySummary ?? beforeRuns.find(r => r.memorySummary)?.memorySummary ?? null;
      if (mem?.verdict === "leaking") {
        flags.push({
          id: "memory_leak_slope",
          severity: "critical",
          title: `稳态内存持续爬坡 +${(mem.slopeMbPerHour ?? 0).toFixed(1)} MB/h`,
          detail: mem.summary,
        });
      } else if (mem?.verdict === "watch") {
        flags.push({
          id: "memory_watch",
          severity: "warn",
          title: `内存缓慢抬升 +${(mem.slopeMbPerHour ?? 0).toFixed(1)} MB/h`,
          detail: mem.summary,
        });
      }
      const improvedCount = deltas.filter(d => d.status === "improved").length;
      const regressedCount = deltas.filter(d => d.status === "regressed").length;
      if (regressedCount > 0) {
        flags.push({
          id: "metric_regression",
          severity: "critical",
          title: `${regressedCount} 项核心指标不升反降`,
          detail: deltas
            .filter(d => d.status === "regressed")
            .map(d => `${d.label} ${d.before ?? "未知"}→${d.after ?? "未知"}${d.unit}`)
            .join("；"),
        });
      }

      let verdict: PerfEvidenceVerdict = "insufficient_evidence";
      let headline = "证据尚不足以判定提速";
      if (flags.some(f => f.severity === "critical") || regressedCount > 0) {
        verdict = "regressed";
        headline = mem?.verdict === "leaking"
          ? "存在性能回退与内存爬坡风险（禁止宣称已优化）"
          : "实测存在核心指标回退或 N+1 隐患";
      } else if (!before || deltas.length === 0 || hasSynthetic) {
        verdict = "insufficient_evidence";
        headline = hasSynthetic
          ? "包含合成演示样本，需以本机实测替代后方可签发提速结论"
          : "已记录单侧实测，补齐改前基线即可签发提速证据";
      } else if (improvedCount > 0 && flags.length === 0) {
        verdict = "verified_faster";
        headline = `实测提速成立（${improvedCount} 项核心指标显著改善，内存平稳）`;
      } else {
        verdict = "mixed";
        headline = "部分指标改善，但仍有待确认风险项";
      }

      const plainSummary =
        verdict === "verified_faster"
          ? "改后在真实样本下响应更快、尾延迟收敛且未见内存泄漏，可直接放行交付。"
          : verdict === "regressed"
            ? "虽然局部画面更顺滑，但实测暴露出接口尾延迟反升、重复 IO 或稳态内存爬坡，必须先由 Agent 定向修复并复测。"
            : verdict === "mixed"
              ? "局部指标有所改善，但仍存在警告项，建议补测或清理隐患后再验收。"
              : "尚缺改前与改后成对实测，请先在同一条路径上跑完改前基线与改后实测。";

      const hotspots = [...(after?.hotspots ?? []), ...(before?.hotspots ?? [])].slice(0, 6);
      const promptLines = [
        `请根据 Helm 性能验尸台实测证据卡（groupKey: \`${primary.groupKey}\`，判定：${verdict}）进行针对性优化并复测：`,
        `- 结论：${headline}`,
        ...deltas.map(d => `- ${d.label}：改前 ${d.before ?? "未知"}${d.unit} → 改后 ${d.after ?? "未知"}${d.unit}（${d.status}）`),
        ...flags.map(f => `- [${f.severity.toUpperCase()}] ${f.title}：${f.detail}`),
        ...hotspots.slice(0, 3).map(h => `- 热点 ${h.name}${h.location ? ` (${h.location})` : ""}：${h.impactSummary}`),
      ];

      cards.push({
        groupKey: primary.groupKey,
        projectId: primary.projectId,
        title: primary.title.replace(/（改[前后][^）]*）/, ""),
        domain: primary.domain,
        verdict,
        headline,
        plainSummary,
        beforeRunId: before?.id ?? null,
        afterRunId: after?.id ?? null,
        beforeProvenance: before?.provenance ?? null,
        afterProvenance: after?.provenance ?? null,
        deltas,
        antiBluffFlags: flags,
        memorySummary: mem,
        topHotspots: hotspots,
        agentFixPrompt: promptLines.join("\n"),
        updatedAt: primary.updatedAt,
      });
    }
    return cards.sort((a, b) => b.updatedAt.localeCompare(a.updatedAt));
  };

  const demoContextHealth: ContextHealthSummary = {
    hours: 24,
    totalSessions: 3,
    criticalCount: 1,
    compactSoonCount: 1,
    watchCount: 0,
    cacheDropCount: 1,
    items: [
      {
        sessionKey: "codex:demo-cache-drop",
        agent: "codex",
        sessionId: "demo-cache-drop",
        title: "重构并发工作树与缓存策略",
        cwd: "E:/demo/helm",
        projectName: "helm",
        model: "gpt-5.2",
        updatedAt: now,
        turnCount: 18,
        latestContextTokens: 292_000,
        contextWindowLimit: 400_000,
        occupancyPct: 73.0,
        cacheHitRatio: 0.14,
        cacheDropAlert: true,
        cacheDropDetail: "缓存命中率由 86% 骤降至 14%，疑似发生上下文击穿或中途改换系统提示/模型",
        level: "critical",
      },
      {
        sessionKey: "claude:demo-high-occ",
        agent: "claude",
        sessionId: "demo-high-occ",
        title: "打磨 Agent Hub 动效与对比度",
        cwd: "E:/demo/helm",
        projectName: "helm",
        model: "claude-sonnet-4-5",
        updatedAt: now,
        turnCount: 24,
        latestContextTokens: 162_000,
        contextWindowLimit: 200_000,
        occupancyPct: 81.0,
        cacheHitRatio: 0.89,
        cacheDropAlert: false,
        cacheDropDetail: null,
        level: "compact_soon",
      },
      {
        sessionKey: "opencode:demo-unknown-limit",
        agent: "opencode",
        sessionId: "demo-unknown-limit",
        title: "本地微调模型实验",
        cwd: "E:/demo/helm",
        projectName: "helm",
        model: "local-custom-coder-32b",
        updatedAt: now,
        turnCount: 7,
        latestContextTokens: 48_500,
        contextWindowLimit: null,
        occupancyPct: null,
        cacheHitRatio: null,
        cacheDropAlert: false,
        cacheDropDetail: null,
        level: "unknown",
      },
    ],
  };

  cachedDemoProjectBridge = {
    async list() { return { ok: true, projects: [...projects] }; },
    async add() {
      const seq = nextDemoProjectId++;
      const id = "demo-proj-" + seq;
      const next: ProjectEntry = { id, name: "demo-workspace-" + seq, root: "C:\\Users\\demo\\work\\demo-workspace-" + seq, commonDir: null, source: "manual", isGit: true, branch: "main", worktreeCount: 1, dirtyCount: 0, conflictCount: 0, ahead: 0, behind: 0, remoteRepo: null, worktreePaths: [], latestSessionAt: now };
      projects = [...projects, next];
      return { ok: true, projectId: id, projects: [...projects] };
    },
    async remove(projectId: string) {
      projects = projects.filter(p => p.id !== projectId);
      return { ok: true, projects: [...projects] };
    },
    async overview(projectId: string): Promise<{ ok: true; overview: ProjectOverview }> {
      const proj = projects.find(p => p.id === projectId) ?? projects[0];
      return {
        ok: true,
        overview: {
          projectId: proj.id,
          name: proj.name,
          root: proj.root,
          description: proj.name === "helm" ? "本地 AI Agent 用量统计、额度看板与项目工作台（示例项目）" : "产品文档与指南站点（示例项目）",
          stack: [
            { name: "TypeScript", category: "language", version: "5.9", source: "package.json" },
            { name: "React", category: "framework", version: "19.2", source: "package.json" },
            { name: "Vite", category: "build", version: "7.3", source: "package.json" },
            ...(proj.name === "helm" ? [{ name: "Rust / Tauri", category: "runtime" as const, version: "2.12", source: "Cargo.toml" }] : []),
          ],
          languages: [{ name: "TypeScript", files: 84, share: 0.62 }, { name: "JavaScript", files: 28, share: 0.21 }, { name: "Rust", files: 23, share: 0.17 }],
          tree: [
            { name: "ui", path: "ui", kind: "dir", fileCount: 84, children: [{ name: "src", path: "ui/src", kind: "dir", fileCount: 78 }] },
            { name: "src", path: "src", kind: "dir", fileCount: 32 },
            { name: "README.md", path: "README.md", kind: "file" },
            { name: "AGENTS.md", path: "AGENTS.md", kind: "file" },
            { name: "REVIEW.md", path: "REVIEW.md", kind: "file" },
          ],
          docs: [
            { path: "README.md", name: "README.md", category: "readme", sizeBytes: 420, mtimeMs: Date.now() },
            { path: "AGENTS.md", name: "AGENTS.md", category: "guide", sizeBytes: 240, mtimeMs: Date.now() },
            { path: "REVIEW.md", name: "REVIEW.md", category: "guide", sizeBytes: 260, mtimeMs: Date.now() },
          ],
          plans: [],
          tests: [{ runner: "node:test", command: "npm test", scriptName: "test", testFilesCount: 18, detectedResults: [] }],
          totalFiles: 135,
          scannedAt: now,
        },
      };
    },
    async readDoc(projectId: string, relPath: string): Promise<{ ok: true; doc: ProjectDocContent }> {
      const proj = projects.find(p => p.id === projectId);
      const text = docsContentByProject[projectId]?.[relPath] ?? `# ${proj?.name ?? relPath}\n\n${relPath} 示例文档预览内容。`;
      return { ok: true, doc: { path: relPath, name: relPath.split("/").pop() ?? relPath, content: text, truncated: false, sizeBytes: text.length } };
    },
    async readFile(projectId: string, relPath: string): Promise<{ ok: true; file: ProjectDocContent }> {
      const proj = projects.find(p => p.id === projectId);
      const text = docsContentByProject[projectId]?.[relPath] ?? `// ${proj?.name ?? "demo"} / ${relPath}（示例源码预览）\nexport const demo = true;\n`;
      return { ok: true, file: { path: relPath, name: relPath.split("/").pop() ?? relPath, content: text, truncated: false, sizeBytes: text.length } };
    },
    async gitState(projectId: string, opts?: { worktreeId?: string | null }): Promise<{ ok: true; git: GitState }> {
      const proj = projects.find(p => p.id === projectId) ?? projects[0];
      const wtId = "wt-main-" + proj.id;
      const worktrees: GitState["worktrees"] = [
        { id: wtId, path: proj.root, name: proj.name, branch: "main", head: "acfcba74", detached: false, isMain: true, locked: false, prunable: false, dirtyFiles: proj.name === "helm" ? ["ui/src/pages/quota/guide.tsx", "ui/src/pages/quota/connections.tsx"] : [], stagedCount: 0, unstagedCount: proj.name === "helm" ? 2 : 0, untrackedCount: 0, unmergedFiles: [], ahead: proj.ahead, behind: 0, baseChangedFiles: [] },
        ...(proj.name === "helm" ? [{ id: "wt-feat-onboarding", path: "C:\\Users\\demo\\work\\helm-onboarding", name: "helm-onboarding", branch: "feat/onboarding-v4", head: "92f1e04b", detached: false, isMain: false, locked: false, prunable: false, dirtyFiles: ["design/desktop-reference/sessions-host.js"], stagedCount: 1, unstagedCount: 0, untrackedCount: 0, unmergedFiles: [], ahead: 1, behind: 0, baseChangedFiles: ["design/desktop-reference/sessions-host.js"] }] : []),
      ];
      const activeWorktreeId =
        opts?.worktreeId && worktrees.some(w => w.id === opts.worktreeId) ? opts.worktreeId : wtId;
      return {
        ok: true,
        git: {
          isGit: true,
          projectId: proj.id,
          activeWorktreeId,
          baseBranch: "main",
          remoteUrl: proj.remoteRepo ? `https://github.com/${proj.remoteRepo}.git` : null,
          remoteRepo: proj.remoteRepo,
          worktrees,
          conflicts: [],
          branches: [
            { name: "main", shortName: "main", remote: false, current: true, head: "acfcba74", upstream: "origin/main", ahead: proj.ahead, behind: 0, worktreeId: wtId, lastCommitAt: now },
            ...(proj.name === "helm" ? [{ name: "feat/onboarding-v4", shortName: "feat/onboarding-v4", remote: false, current: false, head: "92f1e04b", upstream: null, ahead: 1, behind: 0, worktreeId: "wt-feat-onboarding", lastCommitAt: hourAgo }] : []),
          ],
          tags: [{ name: "v0.1.8", head: "acfcba74", date: hourAgo }],
          stashes: [],
          changes: proj.name === "helm"
            ? [
                { path: "ui/src/pages/quota/guide.tsx", status: "edit", staged: false, unstaged: true, added: 184, removed: 32 },
                { path: "ui/src/pages/quota/connections.tsx", status: "edit", staged: false, unstaged: true, added: 96, removed: 44 },
              ]
            : [],
          commits: [
            { hash: "acfcba74091234567890", shortHash: "acfcba7", parents: ["7c4e21a0912345678901"], author: "ydan1209", email: "demo@helm.local", date: now, subject: "feat: 重构首次引导三步连续体验与交互示例", refs: [{ kind: "head", label: "main" }, { kind: "remote", label: "origin/main" }], lane: 0, lanesBefore: 1, lanesAfter: 1, edges: [{ from: 0, to: 0, color: 0, kind: "straight" }], color: 0 },
            { hash: "7c4e21a0912345678901", shortHash: "7c4e21a", parents: ["4a1b98c0912345678902"], author: "ydan1209", email: "demo@helm.local", date: hourAgo, subject: "fix: 消除全站文案黑话与硬 Bug", refs: [{ kind: "tag", label: "v0.1.8" }], lane: 0, lanesBefore: 1, lanesAfter: 1, edges: [{ from: 0, to: 0, color: 0, kind: "straight" }], color: 0 },
          ],
          fetchedAt: now,
        },
      };
    },
    async gitCommit(_projectId: string, hash: string): Promise<{ ok: true; detail: GitCommitDetail }> {
      return {
        ok: true,
        detail: {
          hash,
          shortHash: hash.slice(0, 7),
          parents: ["7c4e21a"],
          author: "ydan1209",
          date: now,
          subject: "feat: 重构首次引导三步连续体验与交互示例",
          body: "单容器 3 步过渡 + 浏览器示例交互引擎。",
          refs: ["main"],
          files: [{ path: "ui/src/pages/quota/guide.tsx", status: "edit", added: 184, removed: 32 }],
          diff: "--- a/ui/src/pages/quota/guide.tsx\n+++ b/ui/src/pages/quota/guide.tsx\n@@ -12,3 +12,6 @@\n-  return <Sheet open={!away} title=\"连接你的 Agent\">\n+  return <Sheet open={!away} title={title}>\n",
          truncated: false,
        },
      };
    },
    async gitDiff(_projectId: string, filePath: string): Promise<{ ok: true; diff: GitFileDiff }> {
      return {
        ok: true,
        diff: {
          path: filePath,
          truncated: false,
          diff: `--- a/${filePath}\n+++ b/${filePath}\n@@ -12,4 +12,7 @@\n-  return <Sheet open={!away} title="连接你的 Agent">\n+  return <Sheet open={!away} title={title}>\n+    {/* 单容器 3 步平滑切换 */}\n+    <StepIndicator step={step} />\n`,
        },
      };
    },
    async gitFetch() { return { ok: true, message: "示例模式：已同步远端状态" }; },
    async worktreeCreate(_projectId, req) { return { ok: true, worktreePath: "C:\\Users\\demo\\work\\" + req.branch.replace(/[^a-z0-9-]/gi, "-") }; },
    async worktreeRemove() { return { ok: true }; },
    async githubState(projectId: string): Promise<{ ok: true; github: GithubProjectState }> {
      const proj = projects.find(p => p.id === projectId) ?? projects[0];
      return {
        ok: true,
        github: {
          available: false,
          authSource: "none",
          login: null,
          remoteRepo: proj.remoteRepo,
          repoInfo: null,
          myCommits: [],
          pullRequests: [],
          issues: [],
          error: null,
          fetchedAt: now,
        },
      };
    },
    async githubCreatePr(_projectId, _req) { return { ok: true, url: "https://github.com/ydan120980-source/helm/pull/43", number: 43 }; },
    async collaborationState(projectId: string): Promise<ProjectCollaborationState> {
      const proj = projects.find(p => p.id === projectId) ?? projects[0];
      return {
        ok: true,
        projectId,
        revision: 1,
        seats: [
          {
            projectId,
            projectName: proj.name,
            worktreeId: "wt-main-" + projectId,
            worktreeName: "main",
            worktreePath: proj.root,
            branch: "main",
            isMain: true,
            status: "working",
            boardLane: "working",
            statusLabel: "进行中",
            statusDetail: "活跃开发中",
            targetTab: "git",
            taskTitle: contractMap[projectId]?.title ?? null,
            allowedPaths: contractMap[projectId]?.allowedPaths ?? [],
            primaryAgent: "codex",
            activeAgents: ["codex", "antigravity"],
            prNumber: null,
            prState: null,
            prUrl: null,
            ciFailedCount: 0,
            ciPendingCount: 0,
            ciPassedCount: 3,
            unresolvedReviewCount: 0,
            conflictCount: 0,
            scopeOverlapCount: 0,
            dirtyCount: projectId === "demo-proj-helm" ? 2 : 0,
            ahead: 2,
            behind: 0,
            governanceStatus: "pass",
            governanceTripped: false,
            cleanupReady: false,
            totalTokens: 1_840_000,
            estimatedCostUsd: 3.42,
            updatedAt: now,
          },
        ],
        contracts: [],
        scopeOverlaps: [],
        commitAttributions: [],
        worktreeCosts: {},
        prCosts: {},
        governanceHistory: [],
        fetchedAt: now,
      };
    },
    async timeline(projectId: string): Promise<ProjectTimelineState> {
      return {
        ok: true,
        projectId,
        events: [{ seq: 1, projectId, worktreeId: "wt-main-" + projectId, branch: "main", prNumber: null, kind: "governance_run", severity: "good", actor: "codex", title: "快速自检全部通过（4 / 4）", detail: "耗时 8.6s", refSha: "acfcba7", tokens: 0, costUsd: 0, dedupeKey: "demo-ev-1", createdAt: now }],
        commits: [],
        summary: { totalTokens: 1_840_000, estimatedCostUsd: 3.42, commitCount: 2, attributedCount: 2, primaryAgent: "codex", eventCount: 1 },
        revision: 1,
      };
    },
    async boardSnapshot(scopeProjectId?: string | null): Promise<ActionBoardSnapshot> {
      const seat = {
        projectId: "demo-proj-helm",
        projectName: "helm",
        worktreeId: "wt-main-demo-proj-helm",
        worktreeName: "helm",
        worktreePath: "C:\\Users\\demo\\work\\helm",
        branch: "main",
        isMain: true,
        status: "working" as const,
        boardLane: "working" as const,
        statusLabel: "进行中",
        statusDetail: "2 处本地改动",
        targetTab: "git" as const,
        taskTitle: "首次引导与交互示例重构",
        allowedPaths: ["ui/src/pages/quota/**"],
        primaryAgent: "codex",
        activeAgents: ["codex", "antigravity"],
        prNumber: null,
        prState: null,
        prUrl: null,
        ciFailedCount: 0,
        ciPendingCount: 0,
        ciPassedCount: 3,
        unresolvedReviewCount: 0,
        conflictCount: 0,
        scopeOverlapCount: 0,
        dirtyCount: 2,
        ahead: 2,
        behind: 0,
        governanceStatus: "pass",
        governanceTripped: false,
        cleanupReady: false,
        totalTokens: 1_840_000,
        estimatedCostUsd: 3.42,
        updatedAt: now,
      };
      const readySeat = { ...seat, projectId: "demo-proj-docs", projectName: "docs-site", worktreeId: "wt-main-demo-proj-docs", worktreeName: "docs-site", worktreePath: "D:\\repos\\docs-site", status: "ready" as const, boardLane: "ready" as const, statusLabel: "已就绪", statusDetail: "工作树干净", dirtyCount: 0, ahead: 0, taskTitle: "文档站检索优化", primaryAgent: "claude", activeAgents: ["claude"] };
      const allSeats = scopeProjectId ? [seat, readySeat].filter(s => s.projectId === scopeProjectId) : [seat, readySeat];
      const working = allSeats.filter(s => s.status === "working");
      const ready = allSeats.filter(s => s.status === "ready");
      return {
        ok: true,
        scopeProjectId: scopeProjectId ?? null,
        lanes: { working, needsYou: [], inReview: [], ready },
        counts: { working: working.length, needsYou: 0, inReview: 0, ready: ready.length, total: allSeats.length },
        projects: projects.map(p => ({ id: p.id, name: p.name, seatCount: 1 })),
        revision: 1,
        fetchedAt: now,
      };
    },
    async storageInspect(opts) {
      return { ok: true, storage: makeStorage(opts?.scope ?? "project", opts?.projectId) };
    },
    async storageClean(items: CleanArtifactItemRequest[]) {
      let freed = 0;
      const before = makeStorage("all");
      const allArts = before.groups.flatMap(g => g.artifacts);
      const results = items.map(req => {
        const match = allArts.find(a => a.projectId === req.projectId && a.relPath === req.relPath);
        cleanedPaths.add(req.projectId + ":" + req.relPath);
        const bytes = match?.sizeBytes ?? 0;
        freed += bytes;
        return { projectId: req.projectId, worktreeId: req.worktreeId, relPath: req.relPath, status: "deleted" as const, freedBytes: bytes, message: null };
      });
      return { ok: true, result: { deletedCount: results.length, skippedCount: 0, failedCount: 0, freedBytes: freed, items: results } };
    },
    async storageFindingResolve(_projectId: string, findingId: string, resolved: boolean) {
      if (resolved) demoResolvedStorageFindings.add(findingId);
      else demoResolvedStorageFindings.delete(findingId);
      demoMeshRev += 1;
      return { ok: true, finding: { id: findingId, resolved } };
    },
    async storageRuleDelete(_projectId: string, ruleId: string) {
      demoDeletedStorageRules.add(ruleId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async governanceState(projectId: string) { return { ok: true, state: makeGovernance(projectId) }; },
    async governanceRun(projectId: string, opts) {
      const run = makeRun(projectId, opts?.tier ?? "quick");
      latestRuns[projectId] = run;
      return { ok: true, run, state: makeGovernance(projectId) };
    },
    async governanceCancel() { return { ok: true, canceled: true }; },
    async governanceSetTrust(projectId: string, trusted: boolean) {
      trustedMap[projectId] = trusted;
      return { ok: true, trusted, state: makeGovernance(projectId) };
    },
    async governanceSaveContract(projectId: string, input: TaskContractInput) {
      const contract: TaskContract = {
        schemaVersion: "TaskContractV1",
        taskId: input.taskId || "task-" + Date.now(),
        title: input.title,
        goal: input.goal,
        stage: input.stage ?? "implement",
        baseSha: input.baseSha ?? "acfcba7",
        allowedPaths: input.allowedPaths ?? [],
        forbiddenPaths: input.forbiddenPaths ?? [],
        acceptance: input.acceptance ?? [],
        contractDigest: "demo-" + Date.now(),
        createdAt: now,
        updatedAt: now,
      };
      contractMap[projectId] = contract;
      return { ok: true, contract, state: makeGovernance(projectId) };
    },
    async governanceClearContract(projectId: string) {
      contractMap[projectId] = null;
      return { ok: true, state: makeGovernance(projectId) };
    },
    async governanceSavePolicy(projectId: string, policy: ProtectedPathsPolicy) {
      policyMap[projectId] = policy;
      return { ok: true, policy, state: makeGovernance(projectId) };
    },
    async governanceSaveBudget(projectId: string, budget: GovernanceBudgetPolicy) {
      budgetMap[projectId] = budget;
      return { ok: true, budget, state: makeGovernance(projectId) };
    },
    async governanceSetToolIgnored(projectId: string, toolId: string, ignored: boolean) {
      const prev = new Set(ignoredToolsMap[projectId] ?? []);
      if (ignored) prev.add(toolId); else prev.delete(toolId);
      ignoredToolsMap[projectId] = [...prev];
      return { ok: true, ignoredTools: ignoredToolsMap[projectId], state: makeGovernance(projectId) };
    },
    async governanceResetBreaker(projectId: string) {
      const cur = budgetMap[projectId] ?? { enabled: true, maxConsecutiveFailures: 3, maxSessionCostUsd: 15, maxDailyCostUsd: 50 };
      budgetMap[projectId] = { ...cur, breakerResetAt: new Date().toISOString() };
      return { ok: true, budget: budgetMap[projectId], state: makeGovernance(projectId) };
    },
    async governanceCustomRuleTrust(projectId: string, ruleId: string, trusted: boolean, options) {
      const list = demoCustomCheckRules[projectId] ?? [];
      let updated: CustomCheckRule | null = null;
      demoCustomCheckRules[projectId] = list.map(rule => {
        if (rule.id !== ruleId) return rule;
        updated = {
          ...rule,
          trusted,
          enabled: options?.enabled ?? rule.enabled,
          updatedAt: new Date().toISOString(),
        };
        return updated;
      });
      demoMeshRev += 1;
      if (!updated) return { ok: false, error: "CUSTOM_RULE_NOT_FOUND" };
      return { ok: true, rule: updated, state: makeGovernance(projectId) };
    },
    async governanceCustomRuleDelete(projectId: string, ruleId: string) {
      const prev = demoCustomCheckRules[projectId] ?? [];
      demoCustomCheckRules[projectId] = prev.filter(r => r.id !== ruleId);
      demoMeshRev += 1;
      return { ok: true, removed: demoCustomCheckRules[projectId].length < prev.length, state: makeGovernance(projectId) };
    },
    async governanceAgentReportResolve(projectId: string, reportId: string, resolved: boolean) {
      const list = demoAgentCheckReports[projectId] ?? [];
      let updated: AgentCheckReport | null = null;
      demoAgentCheckReports[projectId] = list.map(rep => {
        if (rep.id !== reportId) return rep;
        updated = { ...rep, resolved };
        return updated;
      });
      demoMeshRev += 1;
      return { ok: true, report: updated, state: makeGovernance(projectId) };
    },
    async meshSnapshot(projectId?: string | null, focusProjectId?: string | null) {
      const hasProject = Boolean(focusProjectId ?? projectId);
      const scopedAgents = demoAgents.map(a =>
        a.scope === "project" && !hasProject
          ? { ...a, mcpConnected: false, hookConnected: false, canAutoConnect: false, health: "disconnected" as const }
          : { ...a },
      );
      return {
        ok: true,
        mcpBinary: "C:/Program Files/Helm/helm.exe",
        agents: scopedAgents,
        sessions: [...demoSessions],
        activities: [
          { id: "act-1", timestamp: now, source: "mcp", agent: "claude", action: "workspace_upsert", summary: "发布待拍板「规范库弹窗切换为宽幅双栏阅读」", projectId: "demo-proj-helm", sessionId: "dec-demo-01", tone: "warn" },
          { id: "act-2", timestamp: now, source: "mcp", agent: "antigravity", action: "workspace_upsert", summary: "更新计划「v0.1.10 体验打磨与全量扩展基座」", projectId: "demo-proj-helm", sessionId: "pln-demo-01", tone: "neutral" },
        ],
        playbooks: [
          { id: "review-frontend-visual", title: "前端界面与动效精审", category: "visual", description: "多视口深浅色实渲染、悬停稳定性与排版一致性审查", builtin: true, mcpUri: "helm://playbooks/review-frontend-visual", tags: ["frontend", "motion", "apple"], content: "# 前端界面与动效精审\n\n## 核心关注\n- 多视口（1440×900 / 1280×800）深浅色完整实渲染，零横向溢出与裁切。\n- 悬停与状态切换保持零跳动，数字列使用等宽 `tabular-nums`。\n- 界面克制留白，杜绝容器套容器与多余装饰性小字。\n- 每次修复连带清扫同类组件，避免单点补丁。" },
          { id: "review-release", title: "发版全量独立终审", category: "review", description: "生产构建、回归测试、文案一致性与发版签核清单", builtin: true, mcpUri: "helm://playbooks/review-release", tags: ["release", "signoff"], content: "# 发版全量独立终审\n\n## 核验要点\n1. 对最终构建产物与安装包执行全套测试与烟雾验证。\n2. 核对版本号、更新日志与界面可见文案零过时。\n3. 确认回滚路径与自动更新签名完整可用。" },
          { id: "vibe-hygiene-cleanup", title: "代码体检与过期产物瘦身", category: "cleanup", description: "盘点代码风险与长期未动的构建缓存，两步安全清理", builtin: true, mcpUri: "helm://playbooks/vibe-hygiene-cleanup", tags: ["cleanup"], content: "# 代码体检与过期产物瘦身\n\n## 两步安全清理\n1. 先扫描并展示超过 7 天未动的构建缓存与依赖目录体积。\n2. 跳过源码目录与当前占用进程，经确认后再执行释放。" },
          { id: "ui-motion-reference", title: "界面动效与字体设计参考", category: "visual", description: "临界阻尼弹簧参数、字号字距与零跳动交互参考", builtin: true, mcpUri: "helm://visual/apple-motion-rubric", tags: ["apple-design", "spring"], content: "# 界面动效与字体设计参考\n\n- 常规状态切换使用临界阻尼（bounce = 0），干脆利落。\n- 仅当手势携带速度时才允许轻微回弹。\n- 只驱动合成层属性（transform / opacity），不在布局属性上过渡。" },
        ],
        playbooksDir: "%APPDATA%/dev.quotadock.reader/usage/playbooks",
        builtinSkills: demoBuiltinSkills,
        skillTargets: demoSkillTargets.map(t => ({ ...t, skills: t.skills.map(s => ({ ...s })) })),
        cliShim: { ...demoCliShim },
        workspaceItems: [...demoWorkspaceItems],
        customViews: demoCustomViews.map(v => ({ ...v, view: { ...v.view } })),
        projectViewTemplates: demoProjectViewTemplates.map(t => ({ ...t })),
        lessons: demoLessons.map(l => ({ ...l })),
        compareSessions: demoCompareSessions.map(s => ({ ...s })),
        visualGatePolicy: { ...demoVisualGatePolicy },
        visualGateRules: demoVisualGateRules,
        perfRuns: demoPerfRuns.map(r => ({ ...r })),
        perfEvidenceCards: buildDemoPerfCards(demoPerfRuns),
        contextHealth: { ...demoContextHealth, items: demoContextHealth.items.map(i => ({ ...i })) },
        styleConfig: { ...demoStyleConfig, projects: { ...demoStyleConfig.projects }, proposals: [...demoStyleConfig.proposals] },
        revision: String(demoMeshRev),
        orphanCargo: { count: 0, bytes: 0 },
        visualRubric: { markdown: "# Helm UI & Motion Reference", domProbeJs: "(() => ({ docOverflowX: 0 }))();" },
      };
    },
    async meshConnectMcp(agent: string, connect: boolean) {
      demoAgents = demoAgents.map(a =>
        a.agent === agent
          ? {
              ...a,
              mcpConnected: connect,
              health: connect ? "connected" : "disconnected",
              healthDetail: null,
              shadowConfigPath: null,
            }
          : a,
      );
      demoMeshRev++;
      const hit = demoAgents.find(a => a.agent === agent);
      return { ok: true, configPath: hit?.configPath ?? ".mcp.json", agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshConnectHooks(agent: string, _projectId: string, connect: boolean) {
      demoAgents = demoAgents.map(a => (a.agent === agent ? { ...a, hookConnected: connect } : a));
      demoMeshRev++;
      return { ok: true, connected: connect, agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshPickMcpConfig(agent: string) {
      const nextPath = `C:\\Users\\demo\\custom\\${agent}-mcp.json`;
      demoAgents = demoAgents.map(a =>
        a.agent === agent ? { ...a, configPath: nextPath, customPath: true, canAutoConnect: true } : a,
      );
      demoMeshRev++;
      return { ok: true, configPath: nextPath, agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshResetMcpConfigOverride(agent: string) {
      demoAgents = demoAgents.map(a => (a.agent === agent ? { ...a, customPath: false } : a));
      demoMeshRev++;
      return { ok: true, agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshPickCustomAgentFile() {
      return { ok: true, path: "C:\\Users\\demo\\.codeium\\windsurf\\mcp_config.json" };
    },
    async meshUpsertCustomAgent(label: string, configPath: string, format) {
      const id = `custom-${label.toLowerCase().replace(/[^a-z0-9]+/g, "-")}`;
      const next: AgentMcpStatus = {
        agent: id,
        label,
        scope: "user",
        installed: true,
        mcpConnected: false,
        health: "disconnected",
        format,
        customPath: true,
        customAgent: true,
        hookSupported: false,
        hookConnected: false,
        canAutoConnect: true,
        configPath,
        manualSnippet: '{"mcpServers":{"helm":{"command":"helm.exe","args":["--mcp-server"]}}}',
        note: configPath,
      };
      demoAgents = [...demoAgents.filter(a => a.agent !== id), next];
      demoMeshRev++;
      return { ok: true, agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshRemoveCustomAgent(agent: string) {
      demoAgents = demoAgents.filter(a => a.agent !== agent);
      demoMeshRev++;
      return { ok: true, agents: demoAgents.map(a => ({ ...a })) };
    },
    async meshOpenReview(projectId: string, opts) {
      const s: ReviewSession = {
        sessionId: "rev-demo-" + Date.now(),
        projectId,
        projectName: "helm",
        worktreeId: opts?.worktreeId ?? "wt-main-demo-proj-helm",
        worktreePath: "C:\\Users\\demo\\work\\helm",
        branch: "main",
        profile: opts?.profile ?? "frontend",
        playbookId: opts?.playbookId ?? "review-frontend-visual",
        title: opts?.title ?? "前端界面与动效精审",
        goal: opts?.goal ?? "独立只读审查",
        status: "waiting_for_agent",
        currentRound: 1,
        maxRounds: 4,
        subjectSha: "52f8ab6",
        dirtyFingerprint: "demo-fp",
        stale: false,
        counts: { p0: 0, p1: 0, p2: 0, p3: 0, openBlocking: 0, reopened: 0, regression: 0, verifiedClosed: 0 },
        rounds: [{ round: 1, openedAt: now, dirtyFingerprint: "demo-fp", findings: [], verifiedScope: [], unverifiedScope: [], domAudits: [], screenshots: [], receipts: [] }],
        createdAt: now,
        updatedAt: now,
      };
      demoSessions = [s, ...demoSessions];
      demoMeshRev += 1;
      return {
        ok: true,
        session: s,
        directive: { title: "审查协同指令", shortPrompt: `请通过 Helm MCP 接手会话 ${s.sessionId}`, sessionId: s.sessionId, playbookUri: `helm://playbooks/${s.playbookId}` },
      };
    },
    async meshCancelReview(_projectId: string, sessionId: string, reason?: string | null) {
      let target: ReviewSession | null = null;
      demoSessions = demoSessions.map(s => {
        if (s.sessionId !== sessionId) return s;
        target = { ...s, status: "cancelled", escalationReason: reason ?? "已取消", updatedAt: new Date().toISOString() };
        return target;
      });
      demoMeshRev += 1;
      return target ? { ok: true, session: target } : { ok: false, error: "REVIEW_SESSION_NOT_FOUND" };
    },
    async meshDeleteReview(_projectId: string, sessionId: string) {
      demoSessions = demoSessions.filter(s => s.sessionId !== sessionId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async meshCleanupDirective(projectId: string) {
      return { ok: true, directive: { title: "空间清理指令", shortPrompt: `请调用 helm_scan_stale_artifacts(project_id="${projectId}")`, playbookUri: "helm://playbooks/vibe-hygiene-cleanup" } };
    },
    async meshCleanOrphanCargo() { return { ok: true, deleted: 0, freedBytes: 0 }; },
    async meshOpenPlaybooksDir() { return { ok: true, path: "%APPDATA%/dev.quotadock.reader/usage/playbooks" }; },
    async meshScorecardEvaluate() {
      return { ok: true, evaluation: { mode: "standard", allowCodeEdits: true, requiresIndependentReviewer: true, requiresRollbackPlan: false, recommendedProfile: "frontend", blockers: [], recommendations: ["推荐标准审查流程"] } };
    },
    async meshLaunchAgentTerminal() { return { ok: true, message: "示例模式不拉起终端" }; },
    async meshRevision() { return { ok: true, revision: String(demoMeshRev) }; },
    async meshWorkspaceList(opts) {
      const items = demoWorkspaceItems.filter(it => {
        if (opts?.projectId && it.projectId !== opts.projectId) return false;
        if (opts?.targetPage && it.targetPage !== opts.targetPage) return false;
        if (opts?.kind && it.kind !== opts.kind) return false;
        return true;
      });
      return { ok: true, items };
    },
    async meshWorkspaceUpsert(projectId, payload) {
      const ts = new Date().toISOString();
      const item: WorkspaceItem = {
        id: payload.id ?? ("ws-" + Date.now()),
        projectId,
        projectName: "helm",
        targetPage: payload.targetPage ?? "projects.board",
        slot: payload.slot ?? "main",
        kind: payload.kind,
        title: payload.title,
        summary: payload.summary ?? null,
        status: payload.status ?? (payload.kind === "decision" ? "pending_human" : "active"),
        priority: payload.priority ?? "info",
        sourceAgent: payload.sourceAgent ?? "user",
        tags: payload.tags ?? [],
        pinned: Boolean(payload.pinned),
        order: payload.order ?? 0,
        finding: payload.finding ?? null,
        plan: payload.plan ?? null,
        decision: payload.decision ?? null,
        consensus: payload.consensus ?? null,
        todo: payload.todo ?? null,
        blocks: payload.blocks ?? [],
        createdAt: ts,
        updatedAt: ts,
      };
      demoWorkspaceItems = [item, ...demoWorkspaceItems.filter(x => x.id !== item.id)];
      demoMeshRev += 1;
      return { ok: true, item };
    },
    async meshWorkspaceRespond(_projectId, itemId, opts) {
      let updated: WorkspaceItem | null = null;
      const ts = new Date().toISOString();
      demoWorkspaceItems = demoWorkspaceItems.map(it => {
        if (it.id !== itemId) return it;
        if (opts.action === "decision") {
          updated = {
            ...it,
            status: opts.status ?? "approved",
            decision: {
              ...(it.decision ?? { options: [] }),
              chosenOptionId: opts.chosenOptionId ?? it.decision?.chosenOptionId ?? null,
              userNote: opts.userNote ?? it.decision?.userNote ?? null,
              decidedAt: ts,
            },
            updatedAt: ts,
          };
          return updated;
        }
        if (opts.action === "toggle_step" && opts.stepId) {
          const nextPlan = it.plan
            ? { ...it.plan, steps: it.plan.steps.map(s => (s.id === opts.stepId ? { ...s, done: Boolean(opts.done) } : s)) }
            : it.plan;
          const nextTodo = it.todo
            ? { ...it.todo, checklist: it.todo.checklist.map(c => (c.id === opts.stepId ? { ...c, done: Boolean(opts.done) } : c)) }
            : it.todo;
          const allDone =
            (nextPlan ? nextPlan.steps.length > 0 && nextPlan.steps.every(s => s.done) : true) &&
            (nextTodo ? nextTodo.checklist.length > 0 && nextTodo.checklist.every(c => c.done) : true);
          updated = { ...it, plan: nextPlan, todo: nextTodo, status: allDone ? "completed" : "active", updatedAt: ts };
          return updated;
        }
        updated = { ...it, status: opts.status ?? "resolved", updatedAt: ts };
        return updated;
      });
      demoMeshRev += 1;
      return updated ? { ok: true, item: updated } : { ok: false, error: "WORKSPACE_ITEM_NOT_FOUND" };
    },
    async meshWorkspaceDelete(_projectId, itemId) {
      demoWorkspaceItems = demoWorkspaceItems.filter(it => it.id !== itemId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async meshStyleGet() {
      return { ok: true, styleConfig: demoStyleConfig };
    },
    async meshStyleSet(profile: StyleProfile, projectId?: string | null) {
      if (projectId) {
        demoStyleConfig = { ...demoStyleConfig, projects: { ...demoStyleConfig.projects, [projectId]: profile } };
      } else {
        demoStyleConfig = { ...demoStyleConfig, global: profile };
      }
      demoMeshRev += 1;
      return { ok: true, styleConfig: demoStyleConfig };
    },
    async meshStyleReset(projectId?: string | null) {
      if (projectId) {
        const next = { ...demoStyleConfig.projects };
        delete next[projectId];
        demoStyleConfig = { ...demoStyleConfig, projects: next };
      } else {
        demoStyleConfig = { ...demoStyleConfig, global: { mode: "native", accent: "native", density: "comfortable", radius: "native", surfaceStyle: "native", customBlockStyle: "native_hairline", label: "Helm 原生" } };
      }
      demoMeshRev += 1;
      return { ok: true, styleConfig: demoStyleConfig };
    },
    async meshStyleApplyProposal(proposalId: string, apply: boolean, projectId?: string | null) {
      const target = demoStyleConfig.proposals.find(p => p.id === proposalId);
      demoStyleConfig = {
        ...demoStyleConfig,
        proposals: demoStyleConfig.proposals.map(p => (p.id === proposalId ? { ...p, status: apply ? "applied" : "dismissed" } : p)),
      };
      if (apply && target) {
        if (projectId) demoStyleConfig.projects[projectId] = target.profile;
        else demoStyleConfig.global = target.profile;
      }
      demoMeshRev += 1;
      return { ok: true, styleConfig: demoStyleConfig };
    },
    async meshSyncSkills(targetId: string, options?: { projectId?: string | null; forceOverwrite?: boolean }) {
      const force = Boolean(options?.forceOverwrite);
      const written: string[] = [];
      const unchanged: string[] = [];
      const skippedModified: string[] = [];
      demoSkillTargets = demoSkillTargets.map(t => {
        if (t.targetId !== targetId) return t;
        const nextSkills = t.skills.map(s => {
          if (s.status === "synced") {
            unchanged.push(s.id);
            return s;
          }
          if (s.status === "modified_locally" && !force) {
            skippedModified.push(s.id);
            return s;
          }
          written.push(s.id);
          return { ...s, status: "synced" as const };
        });
        return {
          ...t,
          skills: nextSkills,
          syncedCount: nextSkills.filter(s => s.status === "synced").length,
          outdatedCount: nextSkills.filter(s => s.status === "outdated").length,
          missingCount: nextSkills.filter(s => s.status === "missing").length,
          modifiedCount: nextSkills.filter(s => s.status === "modified_locally").length,
        };
      });
      demoMeshRev += 1;
      const hit = demoSkillTargets.find(t => t.targetId === targetId);
      return {
        ok: true,
        report: {
          targetId,
          skillsDir: hit?.skillsDir ?? "~/.agents/skills",
          written,
          unchanged,
          skippedModified,
          backups: force && written.length > 0 ? ["~/.helm/backups/skill.bak"] : [],
          errors: [],
        },
        skillTargets: demoSkillTargets.map(t => ({ ...t, skills: t.skills.map(s => ({ ...s })) })),
      };
    },
    async meshInstallCliShim() {
      demoCliShim = { ...demoCliShim, installed: true, upToDate: true };
      demoMeshRev += 1;
      return { ok: true, cliShim: { ...demoCliShim } };
    },
    async meshViewResolve(viewId: string) {
      const hit = demoCustomViews.find(v => v.view.id === viewId);
      if (!hit) return { ok: false, error: "VIEW_NOT_FOUND" };
      const updated = { ...hit, resolvedAt: new Date().toISOString() };
      demoCustomViews = demoCustomViews.map(v => (v.view.id === viewId ? updated : v));
      return { ok: true, resolved: updated };
    },
    async meshViewConfirm(viewId: string, pin?: boolean | null) {
      let found: CustomViewSpec | null = null;
      demoCustomViews = demoCustomViews.map(item => {
        if (item.view.id !== viewId) return item;
        const nextView = {
          ...item.view,
          pendingConfirm: false,
          pinned: typeof pin === "boolean" ? pin : item.view.pinned,
          updatedAt: new Date().toISOString(),
        };
        found = nextView;
        return { ...item, view: nextView };
      });
      demoMeshRev += 1;
      return found ? { ok: true, view: found } : { ok: false, error: "VIEW_NOT_FOUND" };
    },
    async meshViewPin(viewId: string, pinned: boolean) {
      let found: CustomViewSpec | null = null;
      demoCustomViews = demoCustomViews.map(item => {
        if (item.view.id !== viewId) return item;
        const nextView = { ...item.view, pinned, updatedAt: new Date().toISOString() };
        found = nextView;
        return { ...item, view: nextView };
      });
      demoMeshRev += 1;
      return found ? { ok: true, view: found } : { ok: false, error: "VIEW_NOT_FOUND" };
    },
    async meshViewDelete(viewId: string) {
      demoCustomViews = demoCustomViews.filter(v => v.view.id !== viewId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async meshViewImportTemplate(_projectId: string, templateId: string) {
      const tpl = demoProjectViewTemplates.find(t => t.id === templateId);
      if (!tpl) return { ok: false, error: "VIEW_TEMPLATE_NOT_FOUND" };
      const next: ResolvedCustomView = {
        view: { ...tpl, imported: true, untrusted: false, pendingConfirm: false },
        resolvedAt: new Date().toISOString(),
        resolvedBlocks: tpl.blocks,
        bindingData: {},
      };
      demoProjectViewTemplates = demoProjectViewTemplates.filter(t => t.id !== templateId);
      demoCustomViews = [next, ...demoCustomViews];
      demoMeshRev += 1;
      return { ok: true, resolved: next };
    },
    async meshContextHealth(options) {
      const items = demoContextHealth.items.filter(
        it => !options?.agent || it.agent === options.agent,
      );
      return {
        ok: true,
        summary: {
          ...demoContextHealth,
          totalSessions: items.length,
          criticalCount: items.filter(i => i.level === "critical").length,
          compactSoonCount: items.filter(i => i.level === "compact_soon").length,
          watchCount: items.filter(i => i.level === "watch").length,
          cacheDropCount: items.filter(i => i.cacheDropAlert).length,
          items,
        },
      };
    },
    async meshSessionBloat(sessionKey: string) {
      const hit = demoContextHealth.items.find(i => i.sessionKey === sessionKey);
      return {
        ok: true,
        report: {
          sessionKey,
          agent: hit?.agent ?? "claude",
          title: hit?.title ?? sessionKey,
          model: hit?.model ?? null,
          transcriptAvailable: true,
          totalChars: 142_000,
          categories: [
            { category: "tool_output", label: "工具/命令输出", chars: 64_000, pct: 45.1, itemCount: 12 },
            { category: "file_read", label: "文件读取", chars: 42_000, pct: 29.6, itemCount: 19 },
            { category: "conversation", label: "对话文本", chars: 22_000, pct: 15.5, itemCount: 16 },
            { category: "reasoning", label: "推理/思考", chars: 11_000, pct: 7.7, itemCount: 9 },
            { category: "media", label: "图片/附件", chars: 3_000, pct: 2.1, itemCount: 1 },
          ],
          topHeavy: [
            { index: 14, category: "tool_output", label: "工具/命令输出", summary: "run_command: cargo test 输出日志", chars: 28_400, pct: 20.0 },
            { index: 9, category: "file_read", label: "文件读取", summary: "read_file: src-tauri/src/mcp_server.rs", chars: 18_200, pct: 12.8 },
            { index: 11, category: "tool_output", label: "工具/命令输出", summary: "run_command: npm run verify 详细日志", chars: 14_600, pct: 10.3 },
          ],
          fallbackNote: null,
        },
      };
    },
    async meshHandoffBuild(projectId: string, options) {
      const proj = projects.find(p => p.id === projectId) ?? projects[0];
      const sec: HandoffSections = {
        includeContract: options?.sections?.includeContract ?? true,
        includeDecisions: options?.sections?.includeDecisions ?? true,
        includePlansAndFindings: options?.sections?.includePlansAndFindings ?? true,
        includeWorktreeDiff: options?.sections?.includeWorktreeDiff ?? true,
        includeLessons: options?.sections?.includeLessons ?? true,
        includeSessionSummary: options?.sections?.includeSessionSummary ?? true,
      };
      const lines: string[] = [
        `# Helm 无损交接包 · ${proj?.name ?? "helm"}`,
        "",
        `- **项目路径**：\`${proj?.root ?? "E:/demo/helm"}\``,
        `- **工作树 / 分支**：\`${options?.worktreeId ?? "main"}\` / \`${proj?.branch ?? "main"}\``,
      ];
      if (options?.targetAgent) {
        lines.push(`- **目标接手 Agent**：\`${options.targetAgent}\``);
      }
      lines.push("");
      if (sec.includeContract) {
        lines.push("## 1. 任务契约与边界");
        lines.push("- **目标**：完成 Helm 一期体验底座与无损跨 Agent 交接闭环");
        lines.push("- **验收**：核心测试全绿、多视口浅深色视觉复核通过");
        lines.push("");
      }
      if (sec.includeDecisions) {
        lines.push("## 2. 决策与视觉风格共识");
        lines.push("- **已拍板**：自定义工作面仅使用白名单内置数据源与 Helm Kit 声明式块");
        lines.push("- **待拍板**：确认本项目是否默认开启回合结束视觉红线硬拦截");
        lines.push("");
      }
      if (sec.includePlansAndFindings) {
        lines.push("## 3. 进行中计划、待办与发现");
        lines.push("- **计划**：体验对比台与视觉红线硬门禁已完成全栈验收，准备推进下一阶段");
        lines.push("");
      }
      if (sec.includeWorktreeDiff) {
        lines.push("## 4. 当前工作树实时差异");
        lines.push("- `M` `src-tauri/src/cli.rs`");
        lines.push("- `M` `crates/usage-engine/src/context_health.rs`");
        lines.push("");
      }
      if (sec.includeLessons && demoLessons.length > 0) {
        lines.push("## 5. 项目防踩坑红线（错题本）");
        for (const l of demoLessons) {
          lines.push(`- **[${l.category}]** ${l.symptom} → **必须遵守**：${l.rule}`);
        }
        lines.push("");
      }
      if (sec.includeSessionSummary) {
        lines.push("## 6. 源会话精简摘要（<= 1500 字）");
        lines.push(
          options?.sessionKey
            ? `- 关联会话 \`${options.sessionKey}\`：已完成体验对比台与视觉红线硬门禁闭环核验，等待下阶段推进。`
            : "- 最近意图：完成核心能力交付并确保交接包不含密钥与冗余原文。",
        );
        lines.push("");
      }
      lines.push("---");
      lines.push("> 接手后可直接运行 `helm --cli status` 或调用 Helm MCP 工具读取最新状态。");

      const customMd = options?.markdownOverride?.trim();
      const md = customMd ? customMd : lines.join("\n");
      const bundle: HandoffBundle = {
        projectId,
        projectName: proj?.name ?? "helm",
        projectRoot: proj?.root ?? "E:/demo/helm",
        worktreeId: options?.worktreeId ?? "main",
        branch: proj?.branch ?? "main",
        headSha: "9f76b8af",
        targetAgent: options?.targetAgent ?? null,
        generatedAt: new Date().toISOString(),
        sections: sec,
        counts: {
          hasContract: sec.includeContract,
          decisions: sec.includeDecisions ? 1 : 0,
          pendingDecisions: sec.includeDecisions ? 1 : 0,
          plansAndTodos: sec.includePlansAndFindings ? 1 : 0,
          openFindings: 0,
          consensusRules: sec.includeDecisions ? 1 : 0,
          dirtyFiles: sec.includeWorktreeDiff ? 2 : 0,
          lessons: sec.includeLessons ? demoLessons.length : 0,
          hasSessionSummary: sec.includeSessionSummary,
        },
        charCount: md.length,
        estimatedTokens: Math.ceil(md.length / 2.2),
        markdown: md,
        writtenPath: options?.writeFile ? `${proj?.root ?? "E:/demo/helm"}/.helm/latest-handoff.md` : null,
      };
      return { ok: true, bundle };
    },
    async meshLessonAdd(input) {
      const ts = new Date().toISOString();
      const entry: LessonEntry = {
        id: `demo-les-${Date.now()}`,
        scope: input.scope ?? (input.projectId ? "project" : "global"),
        projectId: input.scope === "global" ? null : (input.projectId ?? null),
        category: input.category,
        triggerPaths: input.triggerPaths ?? [],
        symptom: input.symptom,
        rule: input.rule,
        sourceAgent: input.sourceAgent ?? "user",
        sourceSession: input.sourceSession ?? null,
        hitCount: 0,
        createdAt: ts,
        updatedAt: ts,
      };
      demoLessons = [entry, ...demoLessons];
      demoMeshRev += 1;
      return { ok: true, lesson: entry };
    },
    async meshLessonDelete(lessonId: string) {
      demoLessons = demoLessons.filter(l => l.id !== lessonId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async meshVisualGateGet(_projectId: string) {
      return {
        ok: true,
        policy: demoVisualGatePolicy,
        rules: demoVisualGateRules,
        scan: {
          id: "builtin-ui-visual-audit",
          name: "前端视觉与动效静态红线",
          layer: "L3",
          tier: "quick",
          status: "pass",
          failureKind: null,
          exitCode: 0,
          durationMs: 12,
          summary:
            demoVisualGatePolicy.mode === "blocking"
              ? "已扫描 4 个前端改动文件，未发现阻断级视觉/动效红线问题（硬门禁已开启）"
              : "已扫描 4 个前端改动文件，未发现视觉/动效静态红线问题（提示模式）",
          diagnostics: [],
          commandPreview: "helm-governance builtin-ui-visual-audit",
          rawOutput: null,
          truncated: false,
        },
      };
    },
    async meshVisualGateSet(_projectId: string, patch) {
      demoVisualGatePolicy = {
        ...demoVisualGatePolicy,
        mode: patch.mode ?? demoVisualGatePolicy.mode,
        stopHookEnabled: patch.stopHookEnabled ?? demoVisualGatePolicy.stopHookEnabled,
        autoRecordLesson: patch.autoRecordLesson ?? demoVisualGatePolicy.autoRecordLesson,
        disabledRules: patch.disabledRules ?? demoVisualGatePolicy.disabledRules,
        ignorePaths: patch.ignorePaths ?? demoVisualGatePolicy.ignorePaths,
        updatedAt: new Date().toISOString(),
      };
      demoMeshRev += 1;
      return { ok: true, policy: demoVisualGatePolicy };
    },
    async meshCompareList(projectId?: string | null) {
      const list = projectId
        ? demoCompareSessions.filter(s => s.projectId === projectId)
        : demoCompareSessions;
      return { ok: true, sessions: list };
    },
    async meshCompareUpsert(input) {
      const validateLoopback = (raw?: string | null): boolean => {
        const t = (raw ?? "").trim();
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
      };
      if (!validateLoopback(input.beforeUrl) || !validateLoopback(input.afterUrl)) {
        return { ok: false, error: "PREVIEW_URL_NON_LOOPBACK_REJECTED" };
      }
      const ts = new Date().toISOString();
      const id = input.id?.trim() || `demo-cmp-${Date.now()}`;
      const existing = demoCompareSessions.find(s => s.id === id);
      const next: CompareSessionSpec = {
        id,
        projectId: input.projectId,
        title: input.title?.trim() || existing?.title || "改前 / 改后体验对比",
        beforeLabel: input.beforeLabel?.trim() || existing?.beforeLabel || "改前基线",
        afterLabel: input.afterLabel?.trim() || existing?.afterLabel || "改后新版本",
        beforeUrl: input.beforeUrl !== undefined ? (input.beforeUrl?.trim() || null) : (existing?.beforeUrl ?? null),
        afterUrl: input.afterUrl !== undefined ? (input.afterUrl?.trim() || null) : (existing?.afterUrl ?? null),
        viewportPreset: input.viewportPreset ?? existing?.viewportPreset ?? "desktop_1440",
        layoutMode: input.layoutMode ?? existing?.layoutMode ?? "split",
        playbackRate: input.playbackRate ?? existing?.playbackRate ?? 1,
        syncScroll: input.syncScroll ?? existing?.syncScroll ?? true,
        syncClick: input.syncClick ?? existing?.syncClick ?? true,
        sourceAgent: existing?.sourceAgent ?? "user",
        createdAt: existing?.createdAt ?? ts,
        updatedAt: ts,
      };
      demoCompareSessions = [next, ...demoCompareSessions.filter(s => s.id !== id)];
      demoMeshRev += 1;
      return { ok: true, session: next };
    },
    async meshCompareDelete(sessionId: string) {
      demoCompareSessions = demoCompareSessions.filter(s => s.id !== sessionId);
      demoMeshRev += 1;
      return { ok: true, removed: true };
    },
    async meshCompareBridgePrepare(beforeUrl?: string | null, afterUrl?: string | null) {
      const validateLoopback = (raw?: string | null): string | null => {
        const t = (raw ?? "").trim();
        if (!t) return "";
        if (t.length > 512 || /[\s\x00-\x1f\x7f]/.test(t)) return null;
        try {
          const u = new URL(t);
          if (u.protocol !== "http:" && u.protocol !== "https:") return null;
          if (u.username || u.password) return null;
          const h = u.hostname.toLowerCase();
          if (h !== "127.0.0.1" && h !== "localhost" && h !== "[::1]" && h !== "::1") return null;
          if (u.port) {
            const p = Number(u.port);
            if (!Number.isInteger(p) || p < 1 || p > 65535) return null;
          }
          return t;
        } catch {
          return null;
        }
      };
      const cleanBefore = validateLoopback(beforeUrl);
      const cleanAfter = validateLoopback(afterUrl);
      if (cleanBefore === null || cleanAfter === null) {
        return { ok: false, error: "PREVIEW_URL_NON_LOOPBACK_REJECTED" };
      }
      const dark = typeof document !== "undefined" && document.body.classList.contains("dark") ? "dark" : "light";
      const base = typeof window !== "undefined" ? window.location.origin : "";
      return {
        ok: true,
        bridge: {
          origin: base,
          beforeOrigin: cleanBefore ? new URL(cleanBefore).origin : base,
          afterOrigin: cleanAfter ? new URL(cleanAfter).origin : base,
          beforeIframeUrl: cleanBefore || `${base}/compare-sandbox.html?side=before&theme=${dark}`,
          afterIframeUrl: cleanAfter || `${base}/compare-sandbox.html?side=after&theme=${dark}`,
          beforeMode: cleanBefore ? "direct" : "sandbox",
          afterMode: cleanAfter ? "direct" : "sandbox",
        },
      };
    },
    async meshVisualAnnotate(input) {
      const ts = new Date().toISOString();
      let lesson: LessonEntry | null = null;
      if (input.recordLesson) {
        lesson = {
          id: `demo-les-vis-${Date.now()}`,
          scope: "project",
          projectId: input.projectId,
          category: input.animationTimestampMs != null ? "motion" : "ui",
          triggerPaths: input.componentStack?.slice(0, 1) ?? [],
          symptom: input.note,
          rule: input.lessonRule?.trim() || input.expected?.trim() || `避免出现：${input.note}`,
          sourceAgent: "compare-studio",
          sourceSession: input.sessionId ?? null,
          hitCount: 0,
          createdAt: ts,
          updatedAt: ts,
        };
        demoLessons = [lesson, ...demoLessons];
      }
      const finding: WorkspaceItem = {
        id: `demo-find-vis-${Date.now()}`,
        projectId: input.projectId,
        projectName: projects.find(p => p.id === input.projectId)?.name ?? "helm",
        worktreeId: input.worktreeId ?? null,
        targetPage: "projects.board",
        slot: "main",
        kind: "finding",
        title: input.title?.trim() || `${input.componentStack?.[0] ? `<${input.componentStack[0]}> ` : ""}${input.note}`,
        summary: input.note,
        status: "active",
        priority: "p1",
        sourceAgent: "compare-studio",
        sessionRef: input.sessionId ?? null,
        tags: ["visual-annotation", input.animationTimestampMs != null ? "motion" : "ui"],
        pinned: false,
        order: 0,
        finding: {
          category: input.animationTimestampMs != null ? "motion" : "ui",
          observed: input.computedSummary ? `${input.note}\n[实测样式] ${input.computedSummary}` : input.note,
          expected: input.expected ?? null,
          selector: input.selector ?? null,
          componentStack: input.componentStack ?? [],
          viewport: input.viewport ?? null,
          beforeAfterRef: input.beforeAfterRef ?? input.sessionId ?? null,
          animationTimestampMs: input.animationTimestampMs ?? null,
          playbackRate: input.playbackRate ?? null,
          promotedLessonId: lesson?.id ?? null,
        },
        blocks: [],
        createdAt: ts,
        updatedAt: ts,
      };
      demoWorkspaceItems = [finding, ...demoWorkspaceItems];
      demoMeshRev += 1;
      const promptParts = [
        `请根据我在 Helm 体验对比台点选标记的视觉问题进行精准修复（Finding ID: \`${finding.id}\`）：`,
        `- 问题描述：${input.note}`,
        input.expected ? `- 期望表现：${input.expected}` : "",
        input.selector ? `- DOM 选择器：\`${input.selector}\`` : "",
        input.componentStack?.length ? `- 组件层级：\`${input.componentStack.join(" > ")}\`` : "",
        input.viewport ? `- 视口与主题：${input.viewport}` : "",
        input.animationTimestampMs != null ? `- 动效定格时刻：${input.animationTimestampMs}ms（倍速 ${input.playbackRate ?? 1}x）` : "",
      ].filter(Boolean);
      return { ok: true, result: { finding, lesson, agentPrompt: promptParts.join("\n") } };
    },
    async meshFindingPromoteLesson(projectId: string, itemId: string, options) {
      const ts = new Date().toISOString();
      const target = demoWorkspaceItems.find(i => i.id === itemId);
      if (!target) return { ok: false, error: `WORKSPACE_ITEM_NOT_FOUND:${itemId}` };
      const lesson: LessonEntry = {
        id: `demo-les-prom-${Date.now()}`,
        scope: "project",
        projectId,
        category: options?.category ?? (target.finding?.animationTimestampMs != null ? "motion" : "ui"),
        triggerPaths: target.finding?.file ? [target.finding.file] : (target.finding?.componentStack?.slice(0, 1) ?? []),
        symptom: target.finding?.observed || target.title,
        rule: options?.rule?.trim() || target.finding?.expected || `避免再次出现：${target.title}`,
        sourceAgent: target.sourceAgent,
        sourceSession: target.sessionRef ?? null,
        hitCount: 0,
        createdAt: ts,
        updatedAt: ts,
      };
      demoLessons = [lesson, ...demoLessons];
      const updated: WorkspaceItem = {
        ...target,
        finding: { ...(target.finding ?? {}), promotedLessonId: lesson.id },
        updatedAt: ts,
      };
      demoWorkspaceItems = demoWorkspaceItems.map(i => (i.id === itemId ? updated : i));
      demoMeshRev += 1;
      return { ok: true, finding: updated, lesson };
    },
    async meshPerfList(projectId?: string | null) {
      const runs = projectId
        ? demoPerfRuns.filter(r => r.projectId === projectId)
        : demoPerfRuns;
      return { ok: true, runs: runs.map(r => ({ ...r })), evidenceCards: buildDemoPerfCards(runs) };
    },
    async meshPerfRecord(input) {
      const ts = new Date().toISOString();
      const id = input.id?.trim() || `demo-perf-${Date.now()}`;
      const title = input.title?.trim() || "性能验尸实测样本";
      const slug = title.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
      const groupKey = input.groupKey?.trim() || (slug ? `perf-${slug}` : `perf-${Date.now()}`);
      const samples = input.memorySamples ?? [];
      const run: PerfAutopsyRun = {
        id,
        projectId: input.projectId,
        groupKey,
        title,
        domain: input.domain ?? (input.frontend && input.backend ? "fullstack" : input.frontend ? "frontend" : "backend"),
        phase: input.phase ?? "after",
        provenance: input.provenance ?? "measured",
        branch: input.branch ?? "main",
        commitSha: input.commitSha ?? null,
        sourceAgent: input.sourceAgent?.trim() || "helm-probe",
        urlOrCommand: input.urlOrCommand ?? null,
        notes: input.notes ?? null,
        frontend: input.frontend ?? null,
        backend: input.backend ?? null,
        memorySamples: samples,
        memorySummary: analyzeDemoMemory(samples),
        hotspots: input.hotspots ?? [],
        createdAt: ts,
        updatedAt: ts,
      };
      demoPerfRuns = [run, ...demoPerfRuns.filter(r => r.id !== id)].slice(0, 48);
      demoMeshRev += 1;
      const scoped = demoPerfRuns.filter(r => r.projectId === input.projectId);
      return { ok: true, run, evidenceCards: buildDemoPerfCards(scoped) };
    },
    async meshPerfProbeHttp(input) {
      const raw = (input.url ?? "").trim();
      let parsed: URL;
      try {
        parsed = new URL(raw);
      } catch {
        return { ok: false, error: "PERF_PROBE_URL_INVALID" };
      }
      const host = parsed.hostname.toLowerCase();
      if (
        parsed.protocol !== "http:" ||
        Boolean(parsed.username || parsed.password) ||
        (host !== "127.0.0.1" && host !== "localhost" && host !== "[::1]" && host !== "::1")
      ) {
        return { ok: false, error: "PERF_PROBE_NON_LOOPBACK_REJECTED" };
      }
      const sampleCount = Math.max(3, Math.min(30, Math.round(input.runs ?? 10)));
      const phase = input.phase ?? "after";
      const isBefore = phase === "before" || phase === "baseline";
      const groupKey = input.groupKey?.trim() || `http-${parsed.pathname.replace(/[^a-z0-9]+/gi, "-").replace(/^-|-$/g, "") || "root"}`;
      const ts = new Date().toISOString();
      const run: PerfAutopsyRun = {
        id: `demo-perf-http-${Date.now()}`,
        projectId: input.projectId,
        groupKey,
        title: input.title?.trim() || `本地接口实测 · ${parsed.pathname || "/"}`,
        domain: "backend",
        phase,
        provenance: "measured",
        branch: "main",
        commitSha: null,
        sourceAgent: "helm-probe",
        urlOrCommand: raw,
        notes: `Demo 环回压测 ${sampleCount} 次（1 次预热 + ${sampleCount} 次采样）`,
        frontend: null,
        backend: {
          targetLabel: `GET ${parsed.pathname || "/"}`,
          sampleCount,
          p50Ms: isBefore ? 94.2 : 31.4,
          p95Ms: isBefore ? 168.5 : 49.8,
          p99Ms: isBefore ? 210.0 : 62.1,
          maxMs: isBefore ? 228.4 : 68.5,
          errorRatePct: 0,
          throughputRps: isBefore ? 10.6 : 31.2,
          payloadBytes: 28400,
          dbQueryCount: null,
          nPlusOneCount: null,
          ioWaitMs: null,
        },
        memorySamples: [],
        memorySummary: null,
        hotspots: [],
        createdAt: ts,
        updatedAt: ts,
      };
      demoPerfRuns = [run, ...demoPerfRuns].slice(0, 48);
      demoMeshRev += 1;
      const scoped = demoPerfRuns.filter(r => r.projectId === input.projectId);
      return { ok: true, run, evidenceCards: buildDemoPerfCards(scoped) };
    },
    async meshPerfDelete(runId: string) {
      const beforeLen = demoPerfRuns.length;
      demoPerfRuns = demoPerfRuns.filter(r => r.id !== runId);
      demoMeshRev += 1;
      return { ok: true, removed: demoPerfRuns.length < beforeLen };
    },
    async meshPerfDispatchFinding(projectId: string, groupKey: string, options) {
      const cards = buildDemoPerfCards(demoPerfRuns.filter(r => r.projectId === projectId));
      const card = cards.find(c => c.groupKey === groupKey);
      if (!card) return { ok: false, error: `PERF_EVIDENCE_NOT_FOUND:${groupKey}` };
      const ts = new Date().toISOString();
      let lesson: LessonEntry | null = null;
      if (options?.recordLesson) {
        lesson = {
          id: `demo-les-perf-${Date.now()}`,
          scope: "project",
          projectId,
          category: card.domain === "frontend" ? "ui" : "backend",
          triggerPaths: card.topHotspots.map(h => h.location).filter((x): x is string => Boolean(x)).slice(0, 2),
          symptom: `${card.title}：${card.headline}`,
          rule: card.antiBluffFlags[0]?.detail || card.plainSummary,
          sourceAgent: "perf-autopsy",
          sourceSession: groupKey,
          hitCount: 0,
          createdAt: ts,
          updatedAt: ts,
        };
        demoLessons = [lesson, ...demoLessons];
      }
      const finding: WorkspaceItem = {
        id: `demo-find-perf-${Date.now()}`,
        projectId,
        projectName: projects.find(p => p.id === projectId)?.name ?? "helm",
        worktreeId: null,
        targetPage: "projects.board",
        slot: "main",
        kind: "finding",
        title: `性能验尸整改：${card.title}`,
        summary: card.headline,
        status: "active",
        priority: card.verdict === "regressed" ? "p0" : "p1",
        sourceAgent: "perf-autopsy",
        sessionRef: groupKey,
        tags: ["perf-autopsy", card.domain, card.verdict],
        pinned: card.verdict === "regressed",
        order: 0,
        finding: {
          category: card.domain === "frontend" ? "ui" : "backend",
          observed: card.plainSummary,
          expected: "改后实测所有关键指标优于基线且稳态内存斜率 < 5 MB/h",
          file: card.topHotspots[0]?.location ?? null,
          promotedLessonId: lesson?.id ?? null,
        },
        blocks: [],
        createdAt: ts,
        updatedAt: ts,
      };
      demoWorkspaceItems = [finding, ...demoWorkspaceItems];
      demoMeshRev += 1;
      return { ok: true, result: { finding, lesson, agentPrompt: card.agentFixPrompt } };
    },
    async meshSignalsList(options) {
      const list = demoHealthSignals.filter(sig => {
        if (options?.projectId && sig.projectId && sig.projectId !== options.projectId) return false;
        if (!options?.includeResolved && sig.resolved) return false;
        return true;
      });
      const unreadCount = list.filter(s => !s.acked && !s.resolved).length;
      return { ok: true, revision: demoMeshRev, unreadCount, signals: list.map(s => ({ ...s })) };
    },
    async meshSignalsAck(signalId: string, options) {
      let updated = null;
      demoHealthSignals = demoHealthSignals.map(sig => {
        if (sig.id !== signalId) return sig;
        updated = {
          ...sig,
          acked: options?.acked ?? sig.acked,
          resolved: options?.resolved ?? sig.resolved,
          updatedAt: new Date().toISOString(),
        };
        return updated;
      });
      demoMeshRev += 1;
      return updated ? { ok: true, signal: updated } : { ok: false, error: "SIGNAL_NOT_FOUND" };
    },
    async meshReportUiFault(input) {
      const ts = new Date().toISOString();
      const existing = demoHealthSignals.find(s => s.dedupeKey === input.dedupeKey && !s.resolved);
      if (existing) {
        existing.summary = input.summary;
        existing.updatedAt = ts;
      } else {
        demoHealthSignals = [
          {
            id: `sig-ui-${Date.now()}`,
            projectId: null,
            dedupeKey: input.dedupeKey,
            category: "ui_fault",
            severity: input.severity ?? "p1",
            title: input.title,
            summary: input.summary,
            acked: false,
            resolved: false,
            updatedAt: ts,
          },
          ...demoHealthSignals,
        ];
      }
      demoMeshRev += 1;
      return { ok: true, revision: demoMeshRev };
    },
    async openFolder() {
      window.usageData?.toast("示例模式不唤起系统资源管理器。");
      return { ok: true };
    },
    async openUrl() { return { ok: true }; },
  };

  return cachedDemoProjectBridge;
}

registerDemoProjectBridge(getDemoProjectBridge);
