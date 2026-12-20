import type {
  AgentInventory,
  AgentItem,
  AgentRepairPlan,
  AgentRestoreRecord,
  AgentsState,
  AgentUseRow,
  UsageBridge,
} from "@ui/data";

export function isInteractiveDemoMode(): boolean {
  if (typeof window === "undefined") return false;
  const w = window as unknown as {
    usageBridge?: unknown;
    projectBridge?: unknown;
    quotaBridge?: unknown;
    usageTransport?: unknown;
    __TAURI__?: unknown;
    previewUsage?: { schemaVersion?: string };
  };
  if (w.usageBridge || w.projectBridge || w.quotaBridge || w.usageTransport || w.__TAURI__) return false;
  return (
    new URLSearchParams(window.location.search).has("demo") ||
    w.previewUsage?.schemaVersion !== "LocalUsagePreviewV1"
  );
}

let cachedDemoAgentBridge: UsageBridge | null = null;

export function getDemoAgentBridge(): UsageBridge | null {
  if (!isInteractiveDemoMode()) return null;
  if (cachedDemoAgentBridge) return cachedDemoAgentBridge;

  const now = new Date().toISOString();
  const texts: Record<string, string> = {
    "demo-inst-agents": "# AGENTS.md\n\n- 保持界面克制，遵循现有设计体系\n- 所有改动须通过类型检查与单元测试\n- 本地数据仅读取不改写原文件\n",
    "demo-inst-claude": "# CLAUDE.md\n\n- 默认使用中文汇报，结论先行\n- 不引入多余开关与兼容层\n",
  };

  let items: AgentItem[] = [
    {
      id: "demo-mcp-agy",
      agent: "antigravity",
      kind: "mcp",
      name: "agy-fast",
      scope: "user",
      project: null,
      file: "~/.gemini/antigravity/mcp_config.json",
      openable: true,
      enabled: true,
      health: "ok",
      problems: [],
      details: [
        { label: "连接方式", value: "stdio" },
        { label: "命令", value: "node mcp-server.mjs" },
      ],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-mcp-devtools-1",
      agent: "claude",
      kind: "mcp",
      name: "chrome-devtools",
      scope: "user",
      project: null,
      file: "~/.claude/settings.json",
      openable: true,
      enabled: true,
      health: "warn",
      problems: [
        {
          level: "warn",
          text: "与 Codex 全局配置重复声明同名服务",
          fix: "停用其中一处即可避免重复启动",
          remedy: "stop",
        },
      ],
      details: [
        { label: "连接方式", value: "stdio" },
        { label: "命令", value: "npx chrome-devtools-mcp" },
      ],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-mcp-devtools-2",
      agent: "codex",
      kind: "mcp",
      name: "chrome-devtools",
      scope: "user",
      project: null,
      file: "~/.codex/config.toml",
      openable: true,
      enabled: true,
      health: "ok",
      problems: [],
      details: [
        { label: "连接方式", value: "stdio" },
        { label: "命令", value: "npx chrome-devtools-mcp" },
      ],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-mcp-legacy",
      agent: "cursor",
      kind: "mcp",
      name: "legacy-filesystem",
      scope: "project",
      project: "helm",
      file: "C:\\Users\\demo\\work\\helm\\.cursor\\mcp.json",
      openable: true,
      enabled: false,
      health: "ok",
      problems: [],
      details: [
        { label: "连接方式", value: "stdio" },
        { label: "命令", value: "npx @modelcontextprotocol/server-filesystem" },
      ],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-skill-apple",
      agent: "antigravity",
      kind: "skill",
      name: "apple-design",
      scope: "user",
      project: null,
      file: "~/.agents/skills/apple-design/SKILL.md",
      openable: true,
      enabled: true,
      health: "ok",
      problems: [],
      details: [{ label: "描述", value: "Apple 交互动效与层次视觉指南" }],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-skill-review",
      agent: "claude",
      kind: "skill",
      name: "review-loop-frontend",
      scope: "user",
      project: null,
      file: "~/.agents/skills/review-loop-frontend/SKILL.md",
      openable: true,
      enabled: true,
      health: "ok",
      problems: [],
      details: [{ label: "描述", value: "独立前端审查与复验闭环" }],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-hook-lint",
      agent: "codex",
      kind: "hook",
      name: "pre-commit-lint",
      scope: "project",
      project: "helm",
      file: "C:\\Users\\demo\\work\\helm\\.codex\\hooks.json",
      openable: true,
      enabled: true,
      health: "warn",
      problems: [
        {
          level: "warn",
          text: "脚本路径 scripts/old-lint.js 不存在",
          fix: "停用此 Hook 或更新脚本路径",
          remedy: "stop",
        },
      ],
      details: [
        { label: "类型", value: "PreToolUse" },
        { label: "命令", value: "node scripts/old-lint.js" },
      ],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-plugin-figma",
      agent: "antigravity",
      kind: "plugin",
      name: "figma",
      scope: "user",
      project: null,
      file: "~/.gemini/config/plugins/figma/plugin.json",
      openable: true,
      enabled: true,
      health: "ok",
      problems: [],
      details: [{ label: "版本", value: "1.4.2" }],
      updatedAt: now,
      actions: ["toggle"],
    },
    {
      id: "demo-inst-agents",
      agent: "codex",
      kind: "instruction",
      name: "AGENTS.md",
      scope: "project",
      project: "helm",
      file: "C:\\Users\\demo\\work\\helm\\AGENTS.md",
      openable: true,
      enabled: null,
      health: "ok",
      problems: [],
      details: [{ label: "大小", value: "1.2 KB" }],
      updatedAt: now,
      actions: ["read"],
    },
    {
      id: "demo-inst-claude",
      agent: "claude",
      kind: "instruction",
      name: "CLAUDE.md",
      scope: "project",
      project: "helm",
      file: "C:\\Users\\demo\\work\\helm\\CLAUDE.md",
      openable: true,
      enabled: null,
      health: "ok",
      problems: [],
      details: [{ label: "大小", value: "0.6 KB" }],
      updatedAt: now,
      actions: ["read"],
    },
  ];

  let nextProjectId = 3;
  let projects = [
    { id: 1, name: "helm" },
    { id: 2, name: "docs-site" },
  ];

  type UndoEntry = { record: AgentRestoreRecord; undo: () => void };
  let history: UndoEntry[] = [
    {
      record: {
        id: "demo-rec-1",
        at: new Date(Date.now() - 2 * 3600000).toISOString(),
        summary: "停用 legacy-filesystem MCP",
        files: [".cursor/mcp.json"],
        restorable: true,
      },
      undo: () => {
        items = items.map(it => (it.id === "demo-mcp-legacy" ? { ...it, enabled: true } : it));
      },
    },
  ];

  let checkedAt: string | null = now;
  let repaired = 0;
  let lastRepairUndo: (() => void) | null = null;
  const pendingMap = new Map<string, { summary: string; apply: () => void }>();

  const makeInventory = (): AgentInventory => ({
    schemaVersion: "AgentInventoryV1",
    agents: [
      { id: "antigravity", name: "Antigravity", found: true, writable: true },
      { id: "codex", name: "Codex", found: true, writable: true },
      { id: "claude", name: "Claude Code", found: true, writable: true },
      { id: "cursor", name: "Cursor", found: true, writable: true },
    ],
    items: items.map(it => ({ ...it })),
    notes: [],
    truncated: false,
  });

  const makeState = (): AgentsState => ({
    busy: false,
    error: null,
    checkedAt,
    inventory: checkedAt ? makeInventory() : null,
    repaired,
    projects: [...projects],
  });

  const makePlan = (): AgentRepairPlan => ({
    rows: items
      .filter(it => it.enabled !== false && it.problems.some(p => p.remedy === "stop"))
      .map(it => ({
        id: it.id,
        name: it.name,
        agent: it.agent,
        kind: it.kind,
        file: it.file,
        text: it.problems[0]?.text ?? "配置需要停用",
        chosen: true,
      })),
    manual: [],
  });

  const demoUseRows: AgentUseRow[] = [
    { agent: "antigravity", kind: "mcp", name: "agy-fast", calls: 148, sessions: 16, last: now },
    { agent: "claude", kind: "mcp", name: "chrome-devtools", calls: 23, sessions: 5, last: now },
    { agent: "codex", kind: "mcp", name: "chrome-devtools", calls: 14, sessions: 3, last: now },
    { agent: "antigravity", kind: "skill", name: "apple-design", calls: 19, sessions: 4, last: now },
    { agent: "claude", kind: "skill", name: "review-loop-frontend", calls: 12, sessions: 3, last: now },
    { agent: "antigravity", kind: "plugin", name: "figma", calls: 8, sessions: 2, last: now },
  ];

  cachedDemoAgentBridge = {
    async agents(action: string, payload?: unknown) {
      if (action === "state") return makeState();
      if (action === "check") {
        checkedAt = new Date().toISOString();
        return makeState();
      }
      if (action === "plan") return makePlan();
      if (action === "history") return { records: history.map(h => h.record) };
      if (action === "addProject") {
        const nextId = nextProjectId++;
        projects = [...projects, { id: nextId, name: "demo-app-" + nextId }];
        return makeState();
      }
      if (action === "removeProject") {
        projects = projects.filter(p => p.id !== Number(payload));
        return makeState();
      }
      if (action === "locate") {
        const req = (payload || {}) as { id?: string; action?: string };
        const found = items.find(i => i.id === req.id);
        if (req.action === "copy" && found) {
          try { await navigator.clipboard?.writeText(found.file); } catch { /* noop */ }
        }
        window.usageData?.toast(req.action === "copy" ? "已复制示例路径" : "示例模式不打开外部应用，路径：" + (found?.file ?? ""));
        return { ok: true };
      }
      if (action === "instruction") {
        const id = String(payload ?? "");
        const item = items.find(i => i.id === id);
        if (!item) return { error: "INVENTORY_ITEM_UNKNOWN" };
        return { id: item.id, name: item.name, text: texts[id] ?? "# " + item.name + "\n", revision: "demo-rev-1" };
      }
      if (action === "preview") {
        const req = (payload || {}) as { id: string; action: string; enabled?: boolean; text?: string; to?: string };
        const target = items.find(i => i.id === req.id);
        if (!target) return { error: "INVENTORY_ITEM_UNKNOWN" };
        const previewId = "prev-" + Date.now();
        if (req.action === "copy") {
          const destAgent = String(req.to || "codex");
          const summary = `将 ${target.name} 复制到 ${destAgent}（示例改动）`;
          const copyId = `demo-copy-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
          pendingMap.set(previewId, {
            summary,
            apply: () => {
              const copied: AgentItem = { ...target, id: copyId, agent: destAgent, updatedAt: new Date().toISOString() };
              items = [...items, copied];
              history = [
                {
                  record: { id: "rec-" + Date.now(), at: new Date().toISOString(), summary, files: [copied.file], restorable: true },
                  undo: () => { items = items.filter(it => it.id !== copyId); },
                },
                ...history,
              ];
            },
          });
          return { preview: { id: previewId, summary, normalization: false } };
        }
        if (req.action === "toggle") {
          const nextEnabled = Boolean(req.enabled);
          const prevEnabled = target.enabled;
          const summary = (nextEnabled ? "启用 " : "停用 ") + target.name + "（示例改动）";
          pendingMap.set(previewId, {
            summary,
            apply: () => {
              items = items.map(it => (it.id === target.id ? { ...it, enabled: nextEnabled } : it));
              history = [
                {
                  record: { id: "rec-" + Date.now(), at: new Date().toISOString(), summary, files: [target.file], restorable: true },
                  undo: () => { items = items.map(it => (it.id === target.id ? { ...it, enabled: prevEnabled } : it)); },
                },
                ...history,
              ];
            },
          });
          return { preview: { id: previewId, summary, normalization: false } };
        }
        if (req.action === "text") {
          const prevText = texts[target.id] ?? "";
          const nextText = String(req.text ?? "");
          const summary = "更新指令文件 " + target.name + "（示例改动）";
          pendingMap.set(previewId, {
            summary,
            apply: () => {
              texts[target.id] = nextText;
              history = [
                {
                  record: { id: "rec-" + Date.now(), at: new Date().toISOString(), summary, files: [target.file], restorable: true },
                  undo: () => { texts[target.id] = prevText; },
                },
                ...history,
              ];
            },
          });
          return { preview: { id: previewId, summary, normalization: false } };
        }
        return { error: "INVENTORY_ACTION_UNSUPPORTED" };
      }
      if (action === "apply") {
        const op = pendingMap.get(String(payload ?? ""));
        if (!op) return { error: "CONFIG_PREVIEW_STALE" };
        op.apply();
        pendingMap.delete(String(payload ?? ""));
        return makeState();
      }
      if (action === "repair") {
        const ids = Array.isArray(payload) ? (payload as string[]) : makePlan().rows.map(r => r.id);
        const snapshot = items.map(it => ({ ...it }));
        items = items.map(it => (ids.includes(it.id) ? { ...it, enabled: false } : it));
        repaired = ids.length;
        lastRepairUndo = () => { items = snapshot; repaired = 0; };
        history = [
          {
            record: { id: "rec-" + Date.now(), at: new Date().toISOString(), summary: `一键处理 ${ids.length} 项异常配置`, files: ids.map(id => snapshot.find(i => i.id === id)?.file ?? id), restorable: true },
            undo: () => { items = snapshot; },
          },
          ...history,
        ];
        return { ...makeState(), failed: [] };
      }
      if (action === "undoRepair") {
        lastRepairUndo?.();
        lastRepairUndo = null;
        return { ...makeState(), left: 0 };
      }
      if (action === "restore") {
        const targetId = String(payload ?? "");
        const entry = history.find(h => h.record.id === targetId);
        if (!entry || !entry.record.restorable) return { error: "CONFIG_UNDO_UNAVAILABLE" };
        entry.undo();
        entry.record.restorable = false;
        return { records: history.map(h => h.record) };
      }
      return makeState();
    },
    async agentUse() {
      return { rows: demoUseRows, searched: 18, total: 18, next: null };
    },
  } as unknown as UsageBridge;

  return cachedDemoAgentBridge;
}
