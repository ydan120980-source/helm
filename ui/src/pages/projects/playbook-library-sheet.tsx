import { useState } from "react";
import {
  IconBook,
  IconCopy,
  IconFolderOpen,
  IconPlayerPlay,
  IconSparkles,
} from "@tabler/icons-react";
import { Button, EmptyState, Segmented, Sheet, SpringPhysicsTrack, toast, type SpringDemoPreset } from "@ui/kit";
import type { PlaybookEntry } from "@ui/data";
import { copyPlainText } from "./governance-panels";

type LibTab = "playbooks" | "visual";

const CATEGORY_LABELS: Record<string, string> = {
  visual: "前端视觉与动效",
  review: "专项审查闭环",
  cleanup: "过期产物瘦身",
  workflow: "工程工作流",
};

const SPRING_PRESETS: {
  id: SpringDemoPreset;
  name: string;
  params: string;
  note: string;
}[] = [
  {
    id: "micro",
    name: "微反馈（按压 / 开关 / 分段）",
    params: "damping 1.0 (bounce 0) · 0.18s",
    note: "pointerdown 100ms 内即时响应，无多余回弹",
  },
  {
    id: "state",
    name: "常规 UI 状态（弹窗 / Tab / 折叠）",
    params: "damping 1.0 (bounce 0) · 0.30s",
    note: "临界阻尼干脆利落，严禁无故弹簧震荡",
  },
  {
    id: "gesture",
    name: "手势甩动（抽屉 / Sheet / 拖拽）",
    params: "damping 0.82 (bounce 0.18) · 0.34s",
    note: "仅当携带真实手势速度时允许克制轻度过冲",
  },
  {
    id: "layout",
    name: "大布局重排（分栏 / 看板切换）",
    params: "damping 1.0 (bounce 0) · 0.38s",
    note: "仅驱动 transform / opacity 合成层，禁止全属性过渡",
  },
];

const TYPO_RULES = [
  { scale: "大标题 >= 32px", tracking: "-0.02 ~ -0.03em", leading: "1.08 – 1.25", use: "主数字 / 页面主标题" },
  { scale: "正文 14–16px", tracking: "0 ~ -0.005em", leading: "1.45 – 1.65", use: "段落 / 说明 / 对话内容" },
  { scale: "微标签 11–13px", tracking: "+0.01 ~ +0.03em", leading: "1.30 – 1.45", use: "徽章 / 时间 / 表格次要信息" },
  { scale: "动态数值与金额", tracking: "tabular-nums", leading: "固定槽位", use: "悬停数字更新零左右跳动" },
];

export function PlaybookLibrarySheet({
  open,
  onOpenChange,
  playbooks,
  playbooksDir,
  domProbeJs,
  onOpenPlaybooksDir,
  onStartPlaybookReview,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  playbooks: PlaybookEntry[];
  playbooksDir: string;
  domProbeJs: string;
  onOpenPlaybooksDir: () => void;
  onStartPlaybookReview: (playbook: PlaybookEntry) => void;
}) {
  const [tab, setTab] = useState<LibTab>("playbooks");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [springTicks, setSpringTicks] = useState<Record<string, boolean>>({});

  const selected = playbooks.find(p => p.id === selectedId) ?? playbooks[0] ?? null;

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      scrollable
      title="审查剧本与前端视觉规范库"
      description="内置独立终审、Vibe Coding 清理与 Apple 级前端红线；放入本机目录的社区 .md 规范会自动热加载为 MCP 资源。"
    >
      <div className="flex flex-col gap-4" data-playbook-library-sheet>
        <div className="flex flex-wrap items-center justify-between gap-2">
          <Segmented
            size="compact"
            value={tab}
            onChange={v => setTab(v as LibTab)}
            aria-label="切换规范库子页"
            items={[
              { value: "playbooks", label: `审查剧本 (${playbooks.length})` },
              { value: "visual", label: "前端 UI · Motion · 字体速查" },
            ]}
          />
          {tab === "playbooks" ? (
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconFolderOpen}
              onClick={onOpenPlaybooksDir}
            >
              {"打开剧本目录（导入社区 .md）"}
            </Button>
          ) : (
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconCopy}
              onClick={() =>
                void copyPlainText(domProbeJs, "已复制 dom-audit.js（8 项实渲染 DOM 量化探针脚本）")
              }
            >
              {"复制 DOM 量化探针"}
            </Button>
          )}
        </div>

        {tab === "playbooks" ? (
          playbooks.length === 0 ? (
            <EmptyState message="暂无可用审查剧本。" />
          ) : (
            <div className="flex flex-col gap-4">
              <div className="pj-mesh-pb-grid">
                {playbooks.map(pb => {
                  const active = selected?.id === pb.id;
                  return (
                    <button
                      key={pb.id}
                      type="button"
                      className="pj-mesh-pb-card"
                      data-active={active ? "true" : undefined}
                      onClick={() => setSelectedId(pb.id)}
                    >
                      <div className="flex flex-col gap-1">
                        <span className="line-clamp-2 text-caption font-semibold text-foreground">{pb.title}</span>
                        <div className="flex items-center gap-1.5">
                          <span className="pj-pill pj-pill-neutral shrink-0">
                            {pb.builtin ? (CATEGORY_LABELS[pb.category] ?? pb.category) : "社区/自定义"}
                          </span>
                        </div>
                      </div>
                      <p className="mt-1.5 line-clamp-2 text-micro text-muted-foreground">{pb.description}</p>
                      <code className="mt-2 block truncate font-mono text-micro text-muted-foreground" title={pb.mcpUri}>{pb.mcpUri}</code>
                    </button>
                  );
                })}
              </div>

              {selected ? (
                <div className="pj-mesh-pb-preview">
                  <div className="flex flex-col gap-1.5 pb-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex min-w-0 flex-1 items-center gap-2">
                        <IconBook size={15} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                        <strong className="min-w-0 truncate text-caption font-semibold text-foreground">
                          {selected.title}
                        </strong>
                      </div>
                      <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                        <Button
                          variant="ghost"
                          size="compact"
                          leadingIcon={IconCopy}
                          onClick={() =>
                            void copyPlainText(
                              `请读取 Helm MCP 资源 \`${selected.mcpUri}\` 并按其中的审查与验收规范执行。`,
                              `已复制 ${selected.mcpUri} 引用指令`,
                            )
                          }
                        >
                          {"复制 MCP 引用"}
                        </Button>
                        <Button
                          variant="primary"
                          size="compact"
                          leadingIcon={IconPlayerPlay}
                          onClick={() => {
                            onOpenChange(false);
                            onStartPlaybookReview(selected);
                          }}
                        >
                          {"用此剧本发起审查"}
                        </Button>
                      </div>
                    </div>
                    <code className="block truncate font-mono text-micro text-muted-foreground" title={selected.mcpUri}>
                      {`MCP Resource：${selected.mcpUri}`}
                    </code>
                  </div>
                  <pre className="pj-handoff-preview max-h-72">{selected.content}</pre>
                </div>
              ) : null}

              <p className="text-micro text-muted-foreground" title={playbooksDir}>
                {"社区扩展：点击上方「打开剧本目录」放入 GitHub / 社区收藏的 Markdown 规范，所有已连接 Helm MCP 的 Agent 立即可读。"}
              </p>
            </div>
          )
        ) : (
          <div className="flex flex-col gap-5" data-visual-reference-tab>
            {/* Interactive Spring Physics Comparison */}
            <div className="flex flex-col gap-2">
              <div className="flex items-center gap-2">
                <IconSparkles size={15} className="text-muted-foreground" aria-hidden="true" />
                <span className="text-caption font-semibold text-foreground">
                  {"物理弹簧参数速查（点击滑块体验阻尼质感）"}
                </span>
              </div>
              <div className="flex flex-col gap-2">
                {SPRING_PRESETS.map(p => {
                  const toggled = Boolean(springTicks[p.id]);
                  return (
                    <button
                      key={p.id}
                      type="button"
                      className="pj-mesh-spring-row"
                      onClick={() => setSpringTicks(prev => ({ ...prev, [p.id]: !prev[p.id] }))}
                    >
                      <div className="min-w-0 flex-1 text-left">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-caption font-medium text-foreground">{p.name}</span>
                          <code className="font-mono text-micro text-muted-foreground">{p.params}</code>
                        </div>
                        <span className="text-micro text-muted-foreground">{p.note}</span>
                      </div>
                      <SpringPhysicsTrack preset={p.id} toggled={toggled} />
                    </button>
                  );
                })}
              </div>
            </div>

            {/* Typography & Anti-Layout-Shift Matrix */}
            <div className="flex flex-col gap-2">
              <span className="text-caption font-semibold text-foreground">{"字体清晰度与字距行高对照"}</span>
              <div className="pj-mesh-typo-grid">
                {TYPO_RULES.map(r => (
                  <div key={r.scale} className="pj-mesh-scope-box">
                    <span className="text-caption font-semibold text-foreground">{r.scale}</span>
                    <div className="mt-1 flex flex-wrap gap-x-3 gap-y-0.5 font-mono text-micro text-muted-foreground">
                      <span>{`字距 ${r.tracking}`}</span>
                      <span>{`行高 ${r.leading}`}</span>
                    </div>
                    <span className="mt-1 block text-micro text-muted-foreground">{r.use}</span>
                  </div>
                ))}
              </div>
            </div>

            {/* Surface & Hover Anti-Slop Redlines */}
            <div className="pj-mesh-scope-box">
              <span className="text-caption font-semibold text-foreground">{"高频视觉红线（前端精审必查）"}</span>
              <ul className="mt-2 flex flex-col gap-1.5 text-micro text-muted-foreground">
                <li>{"1. 悬停零跳动：图例使用固定槽位网格，悬浮胶囊加 whitespace-nowrap + 同步测量，严禁行高/行数跳变或右边界裁切。"}</li>
                <li>{"2. 同心圆角与克制分层：innerRadius = max(0, outerRadius - padding)；列表采用透明底 + 极细 hairline 分隔，禁脏色块大框套框。"}</li>
                <li>{"3. 具名容器查询：凡声明 container-type 必须配 container-name，杜绝窄卡片误匹配外层视口。"}</li>
                <li>{"4. 全视口实测：每次视觉改动必过 1440×900 / 1280×800 × 深浅色 × dom-audit.js 8 项零异常 + 截图目测。"}</li>
              </ul>
              <div className="mt-3 flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconCopy}
                  onClick={() => {
                    void copyPlainText(
                      "请读取 Helm MCP 的 `helm://visual/apple-motion-rubric` 与 `helm://visual/dom-audit.js`，对照其中全部视觉/动效/字体/悬停红线审计当前界面并回报问题。",
                      "已复制前端视觉红线分享指令",
                    );
                  }}
                >
                  {"复制前端红线给 Agent"}
                </Button>
                <Button
                  variant="ghost"
                  size="compact"
                  onClick={() => toast.show("可在看板一键发起「前端 UI & Motion 精审」自动跑完整闭环")}
                >
                  {"MCP 资源：helm://visual/apple-motion-rubric"}
                </Button>
              </div>
            </div>
          </div>
        )}
      </div>
    </Sheet>
  );
}
