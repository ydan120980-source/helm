import { useEffect, useState } from "react";
import {
  IconCheck,
  IconCopy,
  IconFolderOpen,
  IconPlayerPlay,
  IconRefresh,
} from "@tabler/icons-react";
import {
  Button,
  Disclosure,
  EmptyState,
  HairlineRow,
  HairlineSection,
  InspectorModal,
  Markdown,
  Segmented,
  SpringPhysicsTrack,
  TokenSwatchBoard,
  type InspectorNavItem,
  type SpringDemoPreset,
} from "@ui/kit";
import type { PlaybookEntry, StyleConfigState, StyleProfile } from "@ui/data";
import { copyPlainText } from "./governance-panels";

type LibTab = "playbooks" | "visual" | "style";

const CATEGORY_LABELS: Record<string, string> = {
  visual: "前端视觉",
  review: "专项审查",
  cleanup: "空间瘦身",
  workflow: "工作流",
};

const SPRING_PRESETS: {
  id: SpringDemoPreset;
  name: string;
  params: string;
  note: string;
}[] = [
  { id: "micro", name: "微反馈（按压与切换）", params: "0.18s · bounce 0", note: "即时响应，无多余回弹" },
  { id: "state", name: "常规状态（弹窗与折叠）", params: "0.30s · bounce 0", note: "临界阻尼，干脆利落" },
  { id: "gesture", name: "手势抽屉与拖拽", params: "0.34s · bounce 0.18", note: "仅手势带速度时轻度过冲" },
  { id: "layout", name: "大区域布局切换", params: "0.38s · bounce 0", note: "仅动画合成层属性，不触发布局重排" },
];

const TYPO_TOKENS = [
  { name: "大标题 >= 32px", value: "字距 -0.02em · 行高 1.15", previewKind: "font", note: "核心数字与页面主标题" },
  { name: "正文 14–16px", value: "字距 0 · 行高 1.55", previewKind: "font", note: "段落与说明内容" },
  { name: "辅助信息 11–13px", value: "字距 +0.01em · 行高 1.38", previewKind: "font", note: "标签、时间与元信息" },
  { name: "动态数值", value: "tabular-nums", previewKind: "font", note: "悬停与刷新零左右抖动" },
];

const VISUAL_RULES = [
  "禁止无意义的装饰性小字、宣传口号和容器套容器。",
  "悬停与筛选保持零行高跳动，数字与图例预留稳定槽位。",
  "二级内容与技术路径默认折叠，把阅读空间留给核心结果。",
  "同心圆角与透明极细分隔线统一全站层次，兼容深浅双色。",
];

const ACCENT_CHOICES = [
  { value: "native", label: "Helm 原生" },
  { value: "cobalt", label: "冷静蓝" },
  { value: "emerald", label: "自然绿" },
  { value: "amber", label: "暖琥珀" },
  { value: "violet", label: "深紫" },
  { value: "graphite", label: "石墨灰" },
];

const DEFAULT_STYLE: StyleProfile = {
  mode: "native",
  accent: "native",
  density: "comfortable",
  radius: "native",
  surfaceStyle: "native",
  customBlockStyle: "native_hairline",
  label: "Helm 原生",
};

export function PlaybookLibrarySheet({
  open,
  onOpenChange,
  initialTab = "playbooks",
  playbooks,
  playbooksDir,
  domProbeJs,
  styleConfig,
  activeProjectId,
  onOpenPlaybooksDir,
  onStartPlaybookReview,
  onSaveStyle,
  onResetStyle,
  onResolveStyleProposal,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  initialTab?: LibTab;
  playbooks: PlaybookEntry[];
  playbooksDir: string;
  domProbeJs: string;
  styleConfig?: StyleConfigState | null;
  activeProjectId?: string | null;
  onOpenPlaybooksDir: () => void;
  onStartPlaybookReview: (playbook: PlaybookEntry) => void;
  onSaveStyle?: (profile: StyleProfile, projectId?: string | null) => Promise<void>;
  onResetStyle?: (projectId?: string | null) => Promise<void>;
  onResolveStyleProposal?: (proposalId: string, apply: boolean, projectId?: string | null) => Promise<void>;
}) {
  const [tab, setTab] = useState<LibTab>(initialTab);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [springTicks, setSpringTicks] = useState<Record<string, boolean>>({});
  const [styleScope, setStyleScope] = useState<"global" | "project">("global");
  const [savingStyle, setSavingStyle] = useState(false);

  useEffect(() => {
    if (open) setTab(initialTab);
  }, [open, initialTab]);

  useEffect(() => {
    if (!activeProjectId && styleScope === "project") {
      setStyleScope("global");
    }
  }, [activeProjectId, styleScope]);

  const selected = playbooks.find(p => p.id === selectedId) ?? playbooks[0] ?? null;

  const renderedMarkdown = (() => {
    if (!selected) return "";
    const lines = selected.content.split(/\r?\n/);
    if (lines[0]?.trim().startsWith("# ")) {
      const h1 = lines[0].trim().slice(2).trim();
      if (h1 === selected.title.trim()) {
        return lines.slice(1).join("\n").trimStart();
      }
    }
    return selected.content;
  })();

  const currentProfile: StyleProfile =
    styleScope === "project" && activeProjectId && styleConfig?.projects?.[activeProjectId]
      ? styleConfig.projects[activeProjectId]
      : styleConfig?.global ?? DEFAULT_STYLE;

  const pendingProposals = (styleConfig?.proposals ?? []).filter(p => p.status === "pending");

  const navItems: InspectorNavItem[] | undefined =
    tab === "playbooks"
      ? playbooks.map(pb => ({
          id: pb.id,
          label: pb.title,
          badge: pb.builtin ? (CATEGORY_LABELS[pb.category] ?? pb.category) : "自定义",
        }))
      : undefined;

  const updateProfileField = async (patch: Partial<StyleProfile>) => {
    if (!onSaveStyle) return;
    setSavingStyle(true);
    try {
      const next: StyleProfile = {
        ...currentProfile,
        ...patch,
        mode: "custom",
      };
      await onSaveStyle(next, styleScope === "project" ? activeProjectId : null);
    } finally {
      setSavingStyle(false);
    }
  };

  return (
    <InspectorModal
      open={open}
      onOpenChange={onOpenChange}
      title="规范与界面风格"
      navLabel="审查规范目录"
      navItems={navItems}
      activeNavId={selected?.id ?? null}
      onSelectNav={setSelectedId}
      navFooter={
        tab === "playbooks" ? (
          <Button
            variant="ghost"
            size="compact"
            leadingIcon={IconFolderOpen}
            onClick={onOpenPlaybooksDir}
          >
            {"导入本地规范"}
          </Button>
        ) : undefined
      }
      toolbar={
        <>
          <Segmented
            size="compact"
            value={tab}
            onChange={v => setTab(v as LibTab)}
            aria-label="切换阅读分区"
            items={[
              { value: "playbooks", label: `审查规范 (${playbooks.length})` },
              { value: "visual", label: "视觉与动效参考" },
              {
                value: "style",
                label: "界面风格",
                count: pendingProposals.length > 0 ? String(pendingProposals.length) : undefined,
              },
            ]}
          />
          {tab === "visual" ? (
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconCopy}
              onClick={() => void copyPlainText(domProbeJs, "已复制页面结构检测脚本")}
            >
              {"复制检测脚本"}
            </Button>
          ) : tab === "style" && onResetStyle ? (
            <Button
              variant="ghost"
              size="compact"
              leadingIcon={IconRefresh}
              disabled={savingStyle}
              onClick={() => void onResetStyle(styleScope === "project" ? activeProjectId : null)}
            >
              {"恢复 Helm 原生"}
            </Button>
          ) : null}
        </>
      }
    >
      {tab === "playbooks" ? (
        selected ? (
          <div className="flex flex-col gap-4 pb-6" data-playbook-library-sheet>
            <div className="flex flex-wrap items-start justify-between gap-3 border-b border-border pb-3">
              <div className="min-w-0 flex-1">
                <h3 className="text-subtitle font-semibold text-foreground">{selected.title}</h3>
                {selected.description ? (
                  <p className="mt-1 text-caption text-muted-foreground">{selected.description}</p>
                ) : null}
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                <Button
                  variant="ghost"
                  size="compact"
                  leadingIcon={IconCopy}
                  onClick={() =>
                    void copyPlainText(
                      `请读取 Helm 规范 ${selected.mcpUri} 并按其中标准执行审查。`,
                      "已复制规范引用",
                    )
                  }
                >
                  {"复制引用"}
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
                  {"按此规范审查"}
                </Button>
              </div>
            </div>

            <div className="min-w-0 text-body leading-relaxed text-foreground">
              <Markdown text={renderedMarkdown} />
            </div>

            <div className="pt-2">
              <Disclosure flush summary="技术路径与本地扩展">
                <div className="flex flex-col gap-1.5 pt-2 text-micro text-muted-foreground">
                  <span className="font-mono">{`资源标识：${selected.mcpUri}`}</span>
                  {playbooksDir ? (
                    <span className="font-mono">{`本地规范目录：${playbooksDir}`}</span>
                  ) : null}
                </div>
              </Disclosure>
            </div>
          </div>
        ) : (
          <EmptyState message="暂无可用审查规范。" />
        )
      ) : tab === "visual" ? (
        <div className="flex flex-col gap-6 pb-6" data-visual-reference-tab>
          <HairlineSection title="物理阻尼参考" meta="点击体验手感">
            <div className="flex flex-col gap-2 pt-1">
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
          </HairlineSection>

          <HairlineSection title="字体与视觉准绳">
            <div className="pt-1">
              <TokenSwatchBoard tokens={TYPO_TOKENS} rules={VISUAL_RULES} />
            </div>
          </HairlineSection>
        </div>
      ) : (
        <div className="flex flex-col gap-6 pb-6" data-style-profile-tab>
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h3 className="text-subtitle font-semibold text-foreground">
                {currentProfile.mode === "native" ? "当前：Helm 原生风格" : `当前：自定义风格（${currentProfile.label || "已定制"}）`}
              </h3>
              <p className="mt-0.5 text-caption text-muted-foreground">
                {"默认严格遵循 Helm 原生界面与组件规范；也可以按项目或全局微调强调色、密度与圆角。"}
              </p>
            </div>
            {activeProjectId ? (
              <Segmented
                size="compact"
                value={styleScope}
                onChange={v => setStyleScope(v as "global" | "project")}
                aria-label="风格作用域"
                items={[
                  { value: "global", label: "全局默认" },
                  { value: "project", label: "仅当前项目" },
                ]}
              />
            ) : null}
          </div>

          {pendingProposals.length > 0 && onResolveStyleProposal ? (
            <HairlineSection title="Agent 风格建议" count={pendingProposals.length}>
              {pendingProposals.map(prop => (
                <HairlineRow
                  key={prop.id}
                  title={prop.title}
                  subtitle={prop.rationale ?? undefined}
                  meta={`来自 ${prop.sourceAgent}${prop.projectId ? " · 项目建议" : " · 全局建议"}`}
                  trailing={
                    <>
                      <Button
                        variant="primary"
                        size="compact"
                        leadingIcon={IconCheck}
                        onClick={() =>
                          void onResolveStyleProposal(
                            prop.id,
                            true,
                            styleScope === "project" ? activeProjectId : null,
                          )
                        }
                      >
                        {"应用"}
                      </Button>
                      <Button
                        variant="ghost"
                        size="compact"
                        onClick={() => void onResolveStyleProposal(prop.id, false, null)}
                      >
                        {"忽略"}
                      </Button>
                    </>
                  }
                />
              ))}
            </HairlineSection>
          ) : null}

          <HairlineSection title="风格参数">
            {(() => {
              const isCustomHex =
                !ACCENT_CHOICES.some(a => a.value === currentProfile.accent) &&
                /^#[0-9a-fA-F]{6}$/.test(currentProfile.accent);
              const accentItems = isCustomHex
                ? [...ACCENT_CHOICES, { value: currentProfile.accent, label: currentProfile.accent.toUpperCase() }]
                : ACCENT_CHOICES;
              const accentVal = accentItems.some(a => a.value === currentProfile.accent)
                ? currentProfile.accent
                : "native";
              return (
                <HairlineRow
                  title="强调色"
                  subtitle={isCustomHex ? `当前使用自定义色值 ${currentProfile.accent}` : undefined}
                  trailing={
                    <Segmented
                      size="compact"
                      value={accentVal}
                      onChange={v => void updateProfileField({ accent: v })}
                      aria-label="选择强调色"
                      items={accentItems}
                    />
                  }
                />
              );
            })()}
            <HairlineRow
              title="信息密度"
              trailing={
                <Segmented
                  size="compact"
                  value={currentProfile.density}
                  onChange={v => void updateProfileField({ density: v as StyleProfile["density"] })}
                  aria-label="选择信息密度"
                  items={[
                    { value: "comfortable", label: "舒适" },
                    { value: "compact", label: "紧凑" },
                  ]}
                />
              }
            />
            <HairlineRow
              title="圆角风格"
              trailing={
                <Segmented
                  size="compact"
                  value={currentProfile.radius}
                  onChange={v => void updateProfileField({ radius: v as StyleProfile["radius"] })}
                  aria-label="选择圆角风格"
                  items={[
                    { value: "native", label: "原生" },
                    { value: "crisp", label: "利落" },
                    { value: "soft", label: "柔和" },
                  ]}
                />
              }
            />
            <HairlineRow
              title="面板层次"
              trailing={
                <Segmented
                  size="compact"
                  value={currentProfile.surfaceStyle}
                  onChange={v => void updateProfileField({ surfaceStyle: v as StyleProfile["surfaceStyle"] })}
                  aria-label="选择面板层次"
                  items={[
                    { value: "native", label: "柔雾阴影" },
                    { value: "hairline", label: "极细线条" },
                  ]}
                />
              }
            />
            <HairlineRow
              title="扩展块呈现"
              trailing={
                <Segmented
                  size="compact"
                  value={currentProfile.customBlockStyle}
                  onChange={v => void updateProfileField({ customBlockStyle: v as StyleProfile["customBlockStyle"] })}
                  aria-label="选择扩展块呈现方式"
                  items={[
                    { value: "native_hairline", label: "原生分隔" },
                    { value: "native_card", label: "轻量卡片" },
                    { value: "minimal_inline", label: "极简内联" },
                  ]}
                />
              }
            />
          </HairlineSection>
        </div>
      )}
    </InspectorModal>
  );
}
