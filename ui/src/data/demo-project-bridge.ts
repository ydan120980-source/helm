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
  ReviewSession,
  StyleConfigState,
  StyleProfile,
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

  const makeRun = (projectId: string, tier: GateTier): EvidenceLedgerEntry => ({
    runId: "demo-run-" + Date.now(),
    projectId,
    worktreeId: "wt-main-" + projectId,
    worktreePath: projects.find(p => p.id === projectId)?.root ?? "C:\\Users\\demo\\work\\helm",
    branch: "main",
    headSha: "acfcba74",
    dirtyFingerprint: "demo-clean",
    contractId: contractMap[projectId]?.taskId ?? null,
    contractDigest: contractMap[projectId]?.contractDigest ?? null,
    tier,
    overallStatus: "pass",
    verdictLabel: "全部通过",
    coverage: { executed: 4, applicable: 4, missing: 0, passed: 4, failed: 0, blocked: 0, coveragePct: 100 },
    protectedViolations: [],
    checks: [
      { id: "typecheck", name: "TypeScript 类型检查", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 2140, summary: "0 错误", diagnostics: [], commandPreview: "npm run typecheck:ui", rawOutput: "tsc -p ui/tsconfig.json\n✓ 0 errors", truncated: false },
      { id: "eslint", name: "ESLint 代码规范", layer: "L2", tier: "quick", status: "pass", exitCode: 0, durationMs: 1680, summary: "0 警告 · 0 错误", diagnostics: [], commandPreview: "npm run lint", rawOutput: "eslint passed cleanly", truncated: false },
      { id: "unit-tests", name: "核心单元测试", layer: "L3", tier: "pre_commit", status: "pass", exitCode: 0, durationMs: 3920, summary: "76 / 76 通过", diagnostics: [], commandPreview: "npm test", rawOutput: "76 passing (3.9s)", truncated: false },
      { id: "audit-runtime", name: "运行时模块审计", layer: "L4", tier: "full", status: "pass", exitCode: 0, durationMs: 840, summary: "213 模块全部可达", diagnostics: [], commandPreview: "npm run audit:runtime", rawOutput: "audit:runtime OK", truncated: false },
    ],
    fixPrompt: "",
    startedAt: hourAgo,
    finishedAt: now,
    durationMs: 8580,
  });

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
      { id: "art-1", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: "target/debug", fullPath: "C:\\Users\\demo\\work\\helm\\target\\debug", name: "target/debug", category: "build" as const, ecosystem: "Rust / Cargo", sizeBytes: 486 * 1024 * 1024, fileCount: 1420, lastModifiedMs: Date.now() - 9 * 86400000, idleDays: 9, inUse: false, inUseReason: null, truncated: false },
      { id: "art-2", projectId: "demo-proj-helm", worktreeId: "wt-main-demo-proj-helm", relPath: "ui/dist", fullPath: "C:\\Users\\demo\\work\\helm\\ui\\dist", name: "ui/dist", category: "output" as const, ecosystem: "Vite", sizeBytes: 18 * 1024 * 1024, fileCount: 42, lastModifiedMs: Date.now() - 1 * 86400000, idleDays: 1, inUse: false, inUseReason: null, truncated: false },
      { id: "art-3", projectId: "demo-proj-docs", worktreeId: "wt-main-demo-proj-docs", relPath: ".astro/cache", fullPath: "D:\\repos\\docs-site\\.astro\\cache", name: ".astro/cache", category: "cache" as const, ecosystem: "Node", sizeBytes: 94 * 1024 * 1024, fileCount: 310, lastModifiedMs: Date.now() - 12 * 86400000, idleDays: 12, inUse: false, inUseReason: null, truncated: false },
    ].filter(item => !cleanedPaths.has(item.projectId + ":" + item.relPath));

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
    async meshSnapshot() {
      return {
        ok: true,
        mcpBinary: "C:/Program Files/Helm/helm.exe",
        agents: demoAgents.map(a => ({ ...a })),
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
        workspaceItems: [...demoWorkspaceItems],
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
    async openFolder() {
      window.usageData?.toast("示例模式不唤起系统资源管理器。");
      return { ok: true };
    },
    async openUrl() { return { ok: true }; },
  };

  return cachedDemoProjectBridge;
}

registerDemoProjectBridge(getDemoProjectBridge);
