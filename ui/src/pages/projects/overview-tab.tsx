import { useEffect, useMemo, useState } from "react";
import { IconCheck, IconFileText, IconFolder, IconRefresh } from "@tabler/icons-react";
import { Banner, Button, CopyButton, EmptyState, FileMark, Marquee, Markdown, SearchField, SideRow, SplitPane, StackBar, SubTabs, TreeChevron, type ChartTone } from "@ui/kit";
import { getProjectBridge, projectErrorMessage, type ProjectDirNode, type ProjectDocContent, type ProjectDocEntry, type ProjectEntry, type ProjectOverview, type ProjectStackItem } from "@ui/data";

type OverviewSubTab = "docs" | "stack" | "plans";

const OVERVIEW_SUBTABS: { id: OverviewSubTab; label: string }[] = [
  { id: "docs", label: "文档与 README" },
  { id: "stack", label: "架构与技术栈" },
  { id: "plans", label: "计划与测试" },
];

const CATEGORY_TITLES: Record<ProjectStackItem["category"], string> = {
  language: "编程语言",
  framework: "应用框架",
  ui: "UI 与样式库",
  runtime: "运行平台",
  build: "构建与工程化",
  test: "测试框架",
};

const CATEGORY_ORDER: ProjectStackItem["category"][] = ["language", "framework", "ui", "runtime", "build", "test"];

const DOC_CATEGORY_LABELS: Record<string, string> = {
  readme: "README",
  guide: "规范",
  plan: "计划 / 报告",
  changelog: "变更日志",
  doc: "文档",
};

function TreeItem({
  node,
  level,
  expanded,
  onToggle,
}: {
  node: ProjectDirNode;
  level: number;
  expanded: Set<string>;
  onToggle: (path: string) => void;
}) {
  const isDir = node.kind === "dir";
  const isOpen = expanded.has(node.path);
  return (
    <>
      <SideRow
        level={level}
        expanded={isDir ? isOpen : undefined}
        onClick={isDir ? () => onToggle(node.path) : undefined}
        lead={
          isDir ? (
            <span className="flex items-center gap-1">
              <TreeChevron open={isOpen} />
              <IconFolder size={14} className="text-muted-foreground" aria-hidden="true" />
            </span>
          ) : (
            <FileMark path={node.path} size={14} />
          )
        }
        tail={isDir && typeof node.fileCount === "number" ? String(node.fileCount) : undefined}
        title={node.path}
      >
        <Marquee text={node.name} />
      </SideRow>
      {isDir && isOpen && node.children?.length
        ? node.children.map(child => (
            <TreeItem
              key={child.path}
              node={child}
              level={level + 1}
              expanded={expanded}
              onToggle={onToggle}
            />
          ))
        : null}
    </>
  );
}

export function OverviewTab({
  project,
  overview,
  loading,
  error,
  onRefresh,
  onOpenGit,
}: {
  project: ProjectEntry;
  overview: ProjectOverview | null;
  loading: boolean;
  error: string;
  onRefresh: () => void;
  onOpenGit: () => void;
}) {
  const bridge = getProjectBridge();
  const [subTab, setSubTab] = useState<OverviewSubTab>("docs");
  const [expandedDirs, setExpandedDirs] = useState<Set<string>>(() => new Set(["src", "ui", "crates"]));
  const [docQuery, setDocQuery] = useState("");
  const [selectedDocPath, setSelectedDocPath] = useState<string | null>(null);
  const [docContent, setDocContent] = useState<ProjectDocContent | null>(null);
  const [docLoading, setDocLoading] = useState(false);
  const [docError, setDocError] = useState("");

  useEffect(() => {
    setSelectedDocPath(null);
    setDocContent(null);
    setDocError("");
    setDocQuery("");
    setSubTab("docs");
  }, [project.id]);

  useEffect(() => {
    if (!overview?.docs?.length) return;
    if (selectedDocPath && overview.docs.some(d => d.path === selectedDocPath)) return;
    const preferred =
      overview.docs.find(d => d.category === "readme") ??
      overview.docs.find(d => d.category === "guide") ??
      overview.docs[0];
    if (preferred) setSelectedDocPath(preferred.path);
  }, [overview, selectedDocPath]);

  useEffect(() => {
    if (!bridge || !selectedDocPath) return;
    let cancelled = false;
    setDocLoading(true);
    setDocError("");
    void bridge.readDoc(project.id, selectedDocPath).then(reply => {
      if (cancelled) return;
      setDocLoading(false);
      if (reply.ok) {
        setDocContent(reply.doc);
      } else {
        setDocContent(null);
        setDocError(projectErrorMessage(reply.error));
      }
    });
    return () => { cancelled = true; };
  }, [bridge, project.id, selectedDocPath]);

  const groupedStack = useMemo(() => {
    if (!overview) return [];
    return CATEGORY_ORDER.map(cat => ({
      category: cat,
      title: CATEGORY_TITLES[cat],
      items: overview.stack.filter(item => item.category === cat),
    })).filter(group => group.items.length > 0);
  }, [overview]);

  const filteredDocs = useMemo(() => {
    if (!overview) return [];
    const q = docQuery.trim().toLowerCase();
    return q
      ? overview.docs.filter(d => d.path.toLowerCase().includes(q) || d.name.toLowerCase().includes(q))
      : overview.docs;
  }, [overview, docQuery]);

  const docGroups = useMemo(() => {
    const groups: { title: string; items: ProjectDocEntry[] }[] = [
      { title: "README 与规范", items: filteredDocs.filter(d => d.category === "readme" || d.category === "guide") },
      { title: "计划与报告", items: filteredDocs.filter(d => d.category === "plan" || d.category === "changelog") },
      { title: "其他文档", items: filteredDocs.filter(d => d.category === "doc") },
    ];
    return groups.filter(g => g.items.length > 0);
  }, [filteredDocs]);

  const toggleDir = (path: string) => {
    setExpandedDirs(prev => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const openMarkdownDoc = (docPath: string) => {
    setSelectedDocPath(docPath);
    setSubTab("docs");
  };

  if (error) {
    return (
      <div className="pj-pane-scroll p-4" data-project-overview={project.id}>
        <Banner
          tone="error"
          title="无法加载项目详情"
          action={<Button variant="secondary" size="compact" onClick={onRefresh}>{"重试"}</Button>}
        >
          {error}
        </Banner>
      </div>
    );
  }

  if (loading && !overview) {
    return (
      <div className="pj-skeleton" data-project-overview={project.id} aria-busy="true">
        <div className="pj-skeleton-bar" />
        <div className="pj-skeleton-grid">
          <div className="pj-skeleton-block" />
          <div className="pj-skeleton-block" />
        </div>
        <span className="text-caption text-muted-foreground">{"正在扫描项目架构、技术栈、计划与文档…"}</span>
      </div>
    );
  }

  if (!overview) {
    return (
      <div className="pj-pane-scroll p-4" data-project-overview={project.id}>
        <EmptyState message="选择一个项目查看架构与文档详情。" />
      </div>
    );
  }

  const detectedReports = overview.tests[0]?.detectedResults ?? [];
  const subTabIndex = Math.max(0, OVERVIEW_SUBTABS.findIndex(t => t.id === subTab));
  const topLanguages = overview.languages.slice(0, 6);
  const langSegments = topLanguages.map((lang, idx) => ({
    key: lang.name,
    value: Math.max(0.01, lang.share),
    tone: `model:${(idx % 6) as 0 | 1 | 2 | 3 | 4 | 5}` as ChartTone,
    label: `${lang.name} ${Math.round(lang.share * 100)}%`,
  }));

  return (
    <div className="pj-subpage" data-project-overview={project.id}>
      <div className="pj-strip">
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-3">
          <div className="flex min-w-0 flex-1 items-center gap-2.5">
            <h2 className="shrink-0 text-subtitle font-semibold text-foreground">{overview.name}</h2>
            <span className="shrink-0 text-caption text-muted-foreground tabular-nums">
              {overview.totalFiles.toLocaleString() + " 个文件"}
            </span>
            <span aria-hidden="true" className="text-muted-foreground">·</span>
            <code className="min-w-0 max-w-md rounded-lg bg-surface-1 px-2 py-0.5 font-mono text-micro text-muted-foreground" title={overview.root}>
              <Marquee text={overview.root} />
            </code>
            <CopyButton
              label="复制路径"
              size="compact"
              onCopy={async () => {
                if (window.usageBridge?.copyText) {
                  await window.usageBridge.copyText(overview.root);
                  return true;
                }
                return false;
              }}
            />
          </div>
          <div className="flex shrink-0 items-center gap-2">
            <SubTabs
              idPrefix="overview-subtabs"
              value={subTabIndex}
              onChange={idx => setSubTab(OVERVIEW_SUBTABS[idx]?.id ?? "docs")}
              items={OVERVIEW_SUBTABS.map(t => t.label)}
            />
            {project.isGit ? (
              <Button variant="ghost" size="compact" onClick={onOpenGit}>
                {project.branch ? `Git · ${project.branch}` : "Git 树"}
              </Button>
            ) : null}
            <Button variant="secondary" size="compact" leadingIcon={IconRefresh} loading={loading} onClick={onRefresh}>
              {"重新扫描"}
            </Button>
          </div>
        </div>

        {topLanguages.length ? (
          <div className="flex flex-col gap-1.5">
            <StackBar
              height={4}
              variant="cost-hero"
              aria-label="项目代码语言分布"
              segments={langSegments}
            />
            <div className="flex min-w-0 flex-wrap items-center justify-between gap-2 text-micro text-muted-foreground">
              <div className="flex min-w-0 flex-wrap items-center gap-3">
                {topLanguages.map((lang, idx) => (
                  <span key={lang.name} className="inline-flex items-center gap-1.5 tabular-nums">
                    <span className={"pj-lang-dot pj-lang-dot-" + (idx % 6)} aria-hidden="true" />
                    <span className="font-medium text-foreground">{lang.name}</span>
                    <span>{Math.round(lang.share * 100) + "%"}</span>
                  </span>
                ))}
              </div>
              {overview.stack.length ? (
                <button
                  type="button"
                  className="pj-pill pj-pill-neutral pj-pill-wide min-w-0 shrink cursor-pointer"
                  onClick={() => setSubTab("stack")}
                  title={overview.stack.map(s => s.name).join(" · ")}
                >
                  <span className="truncate">
                    {overview.stack.slice(0, 3).map(s => s.name).join(" · ")}
                    {overview.stack.length > 3 ? ` 等 ${overview.stack.length} 项技术栈` : ""}
                  </span>
                </button>
              ) : null}
            </div>
          </div>
        ) : null}
      </div>

      <div className="pj-subpage-body">
        {subTab === "docs" ? (
          overview.docs.length ? (
            <SplitPane
              direction="horizontal"
              initialSize={264}
              minFirst={200}
              minSecond={320}
              storageKey="qd.projects.ov.docs.v1"
              ariaLabel="调整文档目录与正文宽度"
              first={
                <div className="pj-pane">
                  <div className="pj-pane-bar">
                    <SearchField
                      value={docQuery}
                      onChange={setDocQuery}
                      placeholder="过滤 README / .md…"
                      variant="filled"
                      aria-label="过滤项目 Markdown 文档"
                    />
                  </div>
                  <div className="pj-pane-scroll px-2 py-1.5">
                    {docGroups.map(group => (
                      <div key={group.title} className="mb-2 flex flex-col gap-0.5">
                        <span className="px-2 py-1 text-micro font-semibold text-muted-foreground">
                          {group.title + " (" + group.items.length + ")"}
                        </span>
                        {group.items.map(doc => (
                          <SideRow
                            key={doc.path}
                            selected={selectedDocPath === doc.path}
                            onClick={() => setSelectedDocPath(doc.path)}
                            lead={<FileMark path={doc.path} size={14} />}
                            tail={DOC_CATEGORY_LABELS[doc.category]}
                            title={doc.path}
                          >
                            <Marquee text={doc.path} />
                          </SideRow>
                        ))}
                      </div>
                    ))}
                    {!filteredDocs.length ? <EmptyState message="没有匹配的文档。" /> : null}
                  </div>
                </div>
              }
              second={
                <div className="pj-pane">
                  <div className="pj-subbar">
                    <span className="flex min-w-0 flex-1 items-center gap-2 font-mono text-caption text-foreground">
                      <IconFileText size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                      <Marquee text={docContent?.path ?? selectedDocPath ?? "Markdown 文档"} className="min-w-0 flex-1" />
                    </span>
                    {docContent ? (
                      <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                        {Math.max(1, Math.round(docContent.sizeBytes / 1024)) + " KB"}
                        {docContent.truncated ? " · 已截断至 512 KB" : ""}
                      </span>
                    ) : null}
                  </div>
                  <div className="pj-pane-scroll p-4">
                    {docLoading ? (
                      <EmptyState message="正在读取文档…" />
                    ) : docError ? (
                      <Banner tone="error">{docError}</Banner>
                    ) : docContent ? (
                      <Markdown
                        text={docContent.content}
                        onLink={url => void bridge?.openUrl(url)}
                      />
                    ) : (
                      <EmptyState message="从左侧选择一篇 README 或计划文档开始阅读。" />
                    )}
                  </div>
                </div>
              }
            />
          ) : (
            <div className="pj-pane-scroll p-4">
              <EmptyState message="此项目目录未发现 Markdown 文档。" />
            </div>
          )
        ) : null}

        {subTab === "stack" ? (
          <SplitPane
            direction="horizontal"
            initialSize={360}
            minFirst={240}
            minSecond={280}
            storageKey="qd.projects.ov.stack.v1"
            ariaLabel="调整技术栈与目录树宽度"
            first={
              <div className="pj-pane">
                <div className="pj-subbar">
                  <span className="text-caption font-semibold text-foreground">{"技术栈与 UI 库"}</span>
                  <span className="text-micro text-muted-foreground tabular-nums">{overview.stack.length + " 项识别"}</span>
                </div>
                <div className="pj-pane-scroll p-3">
                  {overview.description ? (
                    <p className="mb-3 rounded-lg bg-surface-2 p-2.5 text-caption text-foreground">
                      {overview.description}
                    </p>
                  ) : null}
                  {groupedStack.length ? (
                    <div className="flex flex-col gap-3">
                      {groupedStack.map(group => (
                        <div key={group.category} className="flex flex-col gap-1.5">
                          <span className="text-micro font-medium text-muted-foreground">{group.title}</span>
                          <div className="flex flex-wrap gap-1.5">
                            {group.items.map(item => (
                              <span
                                key={item.category + ":" + item.name}
                                className="pj-stack-chip"
                                title={"来源：" + item.source}
                              >
                                <span className="font-medium text-foreground">{item.name}</span>
                                {item.version ? <code className="font-mono text-micro text-muted-foreground">{item.version}</code> : null}
                              </span>
                            ))}
                          </div>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="未识别到已知 package.json / Cargo.toml 依赖。" />
                  )}
                </div>
              </div>
            }
            second={
              <div className="pj-pane">
                <div className="pj-subbar">
                  <span className="text-caption font-semibold text-foreground">{"架构与目录树"}</span>
                  <span className="text-micro text-muted-foreground">{"前 3 层目录概览"}</span>
                </div>
                <div className="pj-pane-scroll p-2" role="tree" aria-label="项目目录结构">
                  {overview.tree.length ? (
                    overview.tree.map(node => (
                      <TreeItem
                        key={node.path}
                        node={node}
                        level={0}
                        expanded={expandedDirs}
                        onToggle={toggleDir}
                      />
                    ))
                  ) : (
                    <EmptyState message="目录为空或无法读取。" />
                  )}
                </div>
              </div>
            }
          />
        ) : null}

        {subTab === "plans" ? (
          <SplitPane
            direction="horizontal"
            initialSize={0.5}
            minFirst={240}
            minSecond={260}
            storageKey="qd.projects.ov.plans.v1"
            ariaLabel="调整计划文档与测试套件宽度"
            first={
              <div className="pj-pane">
                <div className="pj-subbar">
                  <span className="text-caption font-semibold text-foreground">{"项目计划与规范文档"}</span>
                  <span className="text-micro text-muted-foreground tabular-nums">{overview.plans.length + " 篇"}</span>
                </div>
                <div className="pj-pane-scroll p-2">
                  {overview.plans.length ? (
                    <div className="flex flex-col gap-0.5">
                      {overview.plans.slice(0, 60).map(plan => (
                        <SideRow
                          key={plan.path}
                          selected={selectedDocPath === plan.path}
                          onClick={() => openMarkdownDoc(plan.path)}
                          lead={<FileMark path={plan.path} size={14} />}
                          tail={DOC_CATEGORY_LABELS[plan.category] ?? plan.category}
                          title={plan.path}
                        >
                          <Marquee text={plan.path} />
                        </SideRow>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="未扫描到单独的 PLAN / AUDIT / AGENTS Markdown 文件。" />
                  )}
                </div>
              </div>
            }
            second={
              <div className="pj-pane">
                <div className="pj-subbar">
                  <span className="text-caption font-semibold text-foreground">{"测试套件与审计报告"}</span>
                  <span className="text-micro text-muted-foreground tabular-nums">{overview.tests.length + " 个脚本入口"}</span>
                </div>
                <div className="pj-pane-scroll flex flex-col gap-3 p-3">
                  {overview.tests.length ? (
                    <div className="flex flex-col gap-1.5">
                      {overview.tests.map(suite => (
                        <div key={suite.scriptName} className="pj-test-row">
                          <div className="flex min-w-0 items-center justify-between gap-2">
                            <span className="flex min-w-0 items-center gap-1.5">
                              <IconCheck size={14} className="shrink-0 text-success" aria-hidden="true" />
                              <strong className="truncate text-caption font-semibold text-foreground">{suite.scriptName}</strong>
                            </span>
                            <span className="pj-pill pj-pill-neutral shrink-0">{suite.runner}</span>
                          </div>
                          <code className="block min-w-0 font-mono text-micro text-muted-foreground" title={suite.command}>
                            <Marquee text={suite.command} />
                          </code>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="未在根清单中发现测试脚本。" />
                  )}

                  {detectedReports.length ? (
                    <div className="flex flex-col gap-1 pt-2">
                      <span className="px-1 text-micro font-semibold text-muted-foreground">
                        {"检测到的测试与审计报告 (" + detectedReports.length + ")"}
                      </span>
                      {detectedReports.map(res => (
                        <SideRow
                          key={res.path}
                          selected={selectedDocPath === res.path}
                          onClick={() => openMarkdownDoc(res.path)}
                          lead={<FileMark path={res.path} size={14} />}
                          below={<Marquee text={res.path} className="font-mono text-micro text-muted-foreground" />}
                          title={res.path}
                        >
                          <Marquee text={res.name} />
                        </SideRow>
                      ))}
                    </div>
                  ) : null}
                </div>
              </div>
            }
          />
        ) : null}
      </div>
    </div>
  );
}
