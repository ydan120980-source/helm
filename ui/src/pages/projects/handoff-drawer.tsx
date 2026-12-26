import { useCallback, useEffect, useState } from "react";
import {
  IconCopy,
  IconFileExport,
  IconRefresh,
  IconSend,
  IconTerminal2,
} from "@tabler/icons-react";
import {
  Button,
  DeclarativeSurfaceRenderer,
  Select,
  Sheet,
  Switch,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type HandoffBundle,
  type HandoffSections,
  type SessionBloatReport,
  type SurfaceBlock,
} from "@ui/data";
import { copyPlainText } from "./governance-panels";

const DEFAULT_SECTIONS: HandoffSections = {
  includeContract: true,
  includeDecisions: true,
  includePlansAndFindings: true,
  includeWorktreeDiff: true,
  includeLessons: true,
  includeSessionSummary: true,
};

const TARGET_AGENT_OPTIONS = [
  { value: "any", label: "通用交接包（不限定目标工具）" },
  { value: "claude", label: "Claude Code" },
  { value: "codex", label: "Codex" },
  { value: "opencode", label: "OpenCode" },
  { value: "gemini", label: "Gemini CLI" },
  { value: "antigravity", label: "Antigravity" },
  { value: "qoder", label: "Qoder" },
];

export function HandoffBundleSheet({
  open,
  onOpenChange,
  projectId,
  projectName,
  worktreeId,
  sessionKey,
  sessionTitle,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  projectId: string | null;
  projectName?: string | null;
  worktreeId?: string | null;
  sessionKey?: string | null;
  sessionTitle?: string | null;
}) {
  const bridge = getProjectBridge();
  const [sections, setSections] = useState<HandoffSections>(DEFAULT_SECTIONS);
  const [targetAgent, setTargetAgent] = useState<string>("any");
  const [bundle, setBundle] = useState<HandoffBundle | null>(null);
  const [draftMarkdown, setDraftMarkdown] = useState("");
  const [loading, setLoading] = useState(false);
  const [writing, setWriting] = useState(false);
  const [launching, setLaunching] = useState(false);

  const generate = useCallback(
    async (opts?: { writeFile?: boolean; markdownOverride?: string | null }) => {
      if (!bridge?.meshHandoffBuild || !projectId) return;
      if (opts?.writeFile) setWriting(true);
      else setLoading(true);
      try {
        const res = await bridge.meshHandoffBuild(projectId, {
          worktreeId: worktreeId ?? null,
          sessionKey: sessionKey ?? null,
          targetAgent: targetAgent && targetAgent !== "any" ? targetAgent : null,
          sections,
          writeFile: Boolean(opts?.writeFile),
          markdownOverride: opts?.markdownOverride ?? null,
        });
        if (res.ok) {
          setBundle(res.bundle);
          setDraftMarkdown(res.bundle.markdown);
          if (opts?.writeFile && res.bundle.writtenPath) {
            toast.show("已写入 .helm/latest-handoff.md");
          }
        } else {
          toast.show("生成交接包失败，请重试", { tone: "warn" });
        }
      } finally {
        setLoading(false);
        setWriting(false);
      }
    },
    [bridge, projectId, worktreeId, sessionKey, targetAgent, sections],
  );

  useEffect(() => {
    if (open && projectId) {
      void generate();
    }
  }, [open, projectId, generate]);

  const toggleSection = (key: keyof HandoffSections) => {
    setSections(prev => ({ ...prev, [key]: !prev[key] }));
  };

  const handleLaunchTarget = async () => {
    if (!bridge?.meshLaunchAgentTerminal || !projectId || !targetAgent || targetAgent === "any") return;
    setLaunching(true);
    try {
      await copyPlainText(draftMarkdown, "已复制交接包并启动目标 Agent 终端");
      const res = await bridge.meshLaunchAgentTerminal(projectId, targetAgent, {
        worktreeId: worktreeId ?? null,
      });
      if (!res.ok) {
        toast.show("启动终端失败，交接包已复制到剪贴板", { tone: "warn" });
      }
    } finally {
      setLaunching(false);
    }
  };

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      scrollable
      title={projectName ? `生成无损交接包 · ${projectName}` : "生成无损交接包"}
      description="仅聚合高信噪比契约、决策、工作树改动与项目错题红线，自动遮蔽密钥，不倾倒整段冗长对话。"
    >
      <div className="flex flex-col gap-3 pb-2" data-handoff-sheet>
        {sessionTitle ? (
          <div className="rounded-xl border border-border/50 bg-surface-2 px-3 py-2 text-micro text-muted-foreground dark:bg-surface-5">
            {`已关联源会话：${sessionTitle}（摘要严格截断 <= 1500 字）`}
          </div>
        ) : null}

        <div className="grid grid-cols-1 gap-2 rounded-xl border border-border/50 bg-surface-2/60 p-3 sm:grid-cols-2 dark:bg-surface-5/50">
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"任务契约与验收进度"}</span>
            <Switch
              checked={sections.includeContract}
              onChange={() => toggleSection("includeContract")}
              label="包含任务契约与验收进度"
              labelHidden
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"已拍板/待拍板决策与风格共识"}</span>
            <Switch
              checked={sections.includeDecisions}
              onChange={() => toggleSection("includeDecisions")}
              label="包含决策与风格共识"
              labelHidden
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"进行中计划、待办与发现"}</span>
            <Switch
              checked={sections.includePlansAndFindings}
              onChange={() => toggleSection("includePlansAndFindings")}
              label="包含计划待办与发现"
              labelHidden
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"当前工作树实时差异"}</span>
            <Switch
              checked={sections.includeWorktreeDiff}
              onChange={() => toggleSection("includeWorktreeDiff")}
              label="包含工作树实时差异"
              labelHidden
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"项目防踩坑红线（错题本）"}</span>
            <Switch
              checked={sections.includeLessons}
              onChange={() => toggleSection("includeLessons")}
              label="包含项目错题本"
              labelHidden
            />
          </div>
          <div className="flex items-center justify-between gap-2 text-caption text-foreground">
            <span>{"源会话精简摘要（<=1500 字）"}</span>
            <Switch
              checked={sections.includeSessionSummary}
              onChange={() => toggleSection("includeSessionSummary")}
              label="包含源会话精简摘要"
              labelHidden
            />
          </div>
        </div>

        <div className="flex flex-wrap items-end justify-between gap-2">
          <div className="min-w-0 flex-1">
            <span className="mb-1 block text-micro text-muted-foreground">{"目标接手 Agent"}</span>
            <Select
              value={targetAgent}
              onChange={setTargetAgent}
              options={TARGET_AGENT_OPTIONS}
              size="default"
              aria-label="选择目标接手 Agent"
            />
          </div>
          <Button
            variant="ghost"
            size="compact"
            leadingIcon={IconRefresh}
            loading={loading}
            onClick={() => void generate()}
          >
            {"重新聚合"}
          </Button>
        </div>

        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2 text-micro text-muted-foreground">
            <span>{"交接包正文（可直接微调后复制）"}</span>
            {bundle ? (
              <span className="tabular-nums">
                {`${draftMarkdown.length} 字 · 约 ${Math.ceil(draftMarkdown.length / 2.2)} tok`}
              </span>
            ) : null}
          </div>
          <textarea
            className="min-h-64 w-full rounded-xl border border-border/60 bg-surface-1 p-3 font-mono text-micro leading-relaxed text-foreground"
            value={draftMarkdown}
            onChange={e => setDraftMarkdown(e.target.value)}
            placeholder={loading ? "正在聚合当前工作区权威状态…" : "等待生成交接包内容"}
            aria-label="交接包 Markdown 正文"
          />
          {bundle?.writtenPath ? (
            <p className="font-mono text-micro text-muted-foreground">
              {`已落盘：${bundle.writtenPath}`}
            </p>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center justify-end gap-2 border-t border-border/40 pt-3">
          <Button
            variant="secondary"
            size="compact"
            leadingIcon={IconFileExport}
            loading={writing}
            disabled={!projectId || !draftMarkdown.trim()}
            onClick={() => void generate({ writeFile: true, markdownOverride: draftMarkdown })}
          >
            {"写入 .helm/latest-handoff.md"}
          </Button>
          {targetAgent && targetAgent !== "any" && targetAgent !== "antigravity" && bridge?.meshLaunchAgentTerminal ? (
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconTerminal2}
              loading={launching}
              disabled={!projectId || !draftMarkdown.trim()}
              onClick={() => void handleLaunchTarget()}
            >
              {"复制并拉起目标终端"}
            </Button>
          ) : null}
          <Button
            variant="primary"
            size="compact"
            leadingIcon={IconCopy}
            disabled={!draftMarkdown.trim()}
            onClick={() => void copyPlainText(draftMarkdown, "已复制无损交接包")}
          >
            {"一键复制交接包"}
          </Button>
        </div>
      </div>
    </Sheet>
  );
}

export function SessionBloatSheet({
  open,
  onOpenChange,
  sessionKey,
  onStartHandoff,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  sessionKey: string | null;
  onStartHandoff?: (sessionKey: string, title: string) => void;
}) {
  const bridge = getProjectBridge();
  const [report, setReport] = useState<SessionBloatReport | null>(null);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!open || !sessionKey || !bridge?.meshSessionBloat) return;
    let alive = true;
    setLoading(true);
    void bridge
      .meshSessionBloat(sessionKey)
      .then(res => {
        if (!alive) return;
        if (res.ok) setReport(res.report);
        else setReport(null);
      })
      .finally(() => {
        if (alive) setLoading(false);
      });
    return () => {
      alive = false;
    };
  }, [open, sessionKey, bridge]);

  const blocks: SurfaceBlock[] = [];
  if (report) {
    if (!report.transcriptAvailable) {
      blocks.push({
        type: "callout",
        title: "仅展示账本健康指标",
        body:
          report.fallbackNote ??
          "当前会话原文暂不可读，请直接按账本上下文占用与缓存命中率判断是否需要交接。",
        tone: "neutral",
      });
    } else {
      blocks.push({
        type: "progress_list",
        title: "5 类上下文膨胀构成",
        items: report.categories.map((c, idx) => ({
          label: c.label,
          valueLabel: `${c.pct.toFixed(1)}% · ${(c.chars / 1000).toFixed(1)}K 字 (${c.itemCount} 条)`,
          percent: c.pct,
          tone: idx === 0 && c.pct >= 40 ? "warn" : "neutral",
        })),
      });
      if (report.topHeavy.length > 0) {
        blocks.push({
          type: "list",
          title: "最重 Top 3 热点回合 / 工具调用",
          items: report.topHeavy.map(t => ({
            title: `#${t.index} · ${t.summary}`,
            badge: t.label,
            meta: `${t.pct.toFixed(1)}% · ${(t.chars / 1000).toFixed(1)}K 字`,
            tone: t.pct >= 25 ? "warn" : "neutral",
          })),
        });
      }
    }
  }

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      scrollable
      title={report ? `上下文膨胀归因 · ${report.title}` : "上下文膨胀归因"}
      description="按需扫描单条会话的对话与工具输出构成，快速定位是谁吃光了上下文。"
    >
      <div className="flex flex-col gap-3 pb-2" data-session-bloat-sheet>
        {loading ? (
          <p className="py-4 text-caption text-muted-foreground">{"正在分析该会话的上下文占用构成…"}</p>
        ) : report ? (
          <>
            <DeclarativeSurfaceRenderer blocks={blocks} />
            {onStartHandoff ? (
              <div className="flex justify-end border-t border-border/40 pt-3">
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconSend}
                  onClick={() => {
                    onOpenChange(false);
                    onStartHandoff(report.sessionKey, report.title);
                  }}
                >
                  {"基于此会话生成无损交接包"}
                </Button>
              </div>
            ) : null}
          </>
        ) : (
          <p className="py-4 text-caption text-muted-foreground">{"未找到该会话的膨胀分析数据。"}</p>
        )}
      </div>
    </Sheet>
  );
}
