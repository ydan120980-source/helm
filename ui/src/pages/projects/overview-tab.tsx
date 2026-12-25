import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { IconChevronDown, IconChevronUp, IconFileText, IconFolder, IconListTree, IconRefresh, IconSearch, IconTerminal2, IconX } from "@tabler/icons-react";
import { Banner, Button, CodeBlock, Collapse, CopyButton, EmptyState, FileMark, IconButton, Marquee, Markdown, OpenWithMenu, SearchField, Sheet, SidePanel, SideRow, SplitPane, StackBar, SubTabs, TabPanel, TreeChevron, extractMarkdownHeadings, toast, type ChartTone } from "@ui/kit";
import { getProjectBridge, projectErrorMessage, useViewActive, type GitState, type ProjectCollaborationState, type ProjectDirNode, type ProjectDocContent, type ProjectDocEntry, type ProjectEntry, type ProjectGovernanceState, type ProjectOverview, type ProjectStackItem } from "@ui/data";
import { GovernanceOverviewHint } from "./governance-panels";
import {
  buildOverviewDocHandoff,
  buildOverviewTestSuiteHandoff,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton, AgentHandoffIconButton } from "./agent-handoff-ui";
import { PageAgentSurface } from "./page-agent-surface";

const DOC_CACHE_TTL_MS = 15_000;

type OverviewSubTab = "docs" | "stack" | "plans";

const OVERVIEW_SUBTABS: { id: OverviewSubTab; label: string }[] = [
  { id: "docs", label: "文档与 README" },
  { id: "stack", label: "技术栈与目录" },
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

function resolveDocRelativePath(baseDocPath: string | null, href: string): string | null {
  const cleanHref = href.split(/[?#]/)[0]?.trim().replaceAll("\\", "/") ?? "";
  if (!cleanHref) return null;
  const baseDir = baseDocPath?.includes("/") ? baseDocPath.slice(0, baseDocPath.lastIndexOf("/")) : "";
  const combined = cleanHref.startsWith("/") ? cleanHref.slice(1) : (baseDir ? `${baseDir}/${cleanHref}` : cleanHref);
  const stack: string[] = [];
  for (const seg of combined.split("/")) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (!stack.length) return null;
      stack.pop();
    } else {
      stack.push(seg);
    }
  }
  return stack.length ? stack.join("/") : null;
}

function TreeItem({
  node,
  level,
  expanded,
  onToggle,
  onSelectFile,
  onOpenFileWith,
}: {
  node: ProjectDirNode;
  level: number;
  expanded: Set<string>;
  onToggle: (path: string) => void;
  onSelectFile: (path: string) => void;
  onOpenFileWith: (appId: string, path: string) => void;
}) {
  const isDir = node.kind === "dir";
  const isOpen = expanded.has(node.path);
  return (
    <>
      <SideRow
        level={level}
        expanded={isDir ? isOpen : undefined}
        onClick={isDir ? () => onToggle(node.path) : () => onSelectFile(node.path)}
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
        actions={!isDir ? <OpenWithMenu iconOnly targetKind="file" title={"打开方式：" + node.name} onOpen={appId => onOpenFileWith(appId, node.path)} /> : undefined}
        title={node.path}
      >
        <span className="block truncate">{node.name}</span>
      </SideRow>
      <Collapse open={Boolean(isDir && isOpen && node.children?.length)} id={"pj-tree-" + node.path}>
        {node.children?.map(child => (
          <TreeItem
            key={child.path}
            node={child}
            level={level + 1}
            expanded={expanded}
            onToggle={onToggle}
            onSelectFile={onSelectFile}
            onOpenFileWith={onOpenFileWith}
          />
        ))}
      </Collapse>
    </>
  );
}

export function OverviewTab({
  project,
  git = null,
  overview,
  loading,
  error,
  worktreeId = null,
  governance = null,
  collaboration = null,
  governanceRunning = false,
  focusDocSignal = null,
  onConsumeFocusDoc,
  onOpenGovernance,
  onOpenGithub,
  onOpenStorage,
  onRefresh,
  onOpenGit,
}: {
  project: ProjectEntry;
  git?: GitState | null;
  overview: ProjectOverview | null;
  loading: boolean;
  error: string;
  worktreeId?: string | null;
  governance?: ProjectGovernanceState | null;
  collaboration?: ProjectCollaborationState | null;
  governanceRunning?: boolean;
  focusDocSignal?: { projectId: string; path: string; seq: number } | null;
  onConsumeFocusDoc?: () => void;
  onOpenGovernance?: () => void;
  onOpenGithub?: () => void;
  onOpenStorage?: () => void;
  onRefresh: () => void;
  onOpenGit: () => void;
}) {
  const active = useViewActive("projects");
  const bridge = getProjectBridge();
  const handoffCtx: ProjectHandoffContext = useMemo(
    () => ({ project, git, overview, governance }),
    [project, git, overview, governance],
  );
  const [subTab, setSubTab] = useState<OverviewSubTab>("docs");
  const [expandedDirs, setExpandedDirs] = useState<Set<string>>(() => new Set(["src", "ui", "crates"]));
  const initialFocusPath = focusDocSignal?.projectId === project.id ? focusDocSignal.path : null;
  const [docQuery, setDocQuery] = useState("");
  const [selectedDocPath, setSelectedDocPath] = useState<string | null>(() => initialFocusPath);
  const [docContent, setDocContent] = useState<ProjectDocContent | null>(null);
  const [docLoading, setDocLoading] = useState(false);
  const [docError, setDocError] = useState("");
  const [docFindOpen, setDocFindOpen] = useState(false);
  const [docFindQuery, setDocFindQuery] = useState("");
  const [docFindIdx, setDocFindIdx] = useState(0);
  const [docFindCount, setDocFindCount] = useState(0);
  const [tocOpen, setTocOpen] = useState(false);
  const [activeHeadingId, setActiveHeadingId] = useState<string | null>(null);
  const docScrollRef = useRef<HTMLDivElement>(null);
  const docCacheRef = useRef(new Map<string, { doc: ProjectDocContent; at: number }>());
  const pendingFocusDocRef = useRef<string | null>(initialFocusPath);
  const prevProjectIdRef = useRef(project.id);
  const [docReloadTick, setDocReloadTick] = useState(0);
  const [previewPath, setPreviewPath] = useState<string | null>(null);
  const [previewFile, setPreviewFile] = useState<ProjectDocContent | null>(null);
  const [previewLoading, setPreviewLoading] = useState(false);
  const [previewError, setPreviewError] = useState("");

  useEffect(() => {
    if (prevProjectIdRef.current === project.id) return;
    prevProjectIdRef.current = project.id;
    pendingFocusDocRef.current = null;
    setSelectedDocPath(null);
    setDocContent(null);
    setDocError("");
    setDocQuery("");
    setDocFindOpen(false);
    setDocFindQuery("");
    setPreviewPath(null);
    setPreviewFile(null);
    setPreviewError("");
    setSubTab("docs");
  }, [project.id]);

  useEffect(() => {
    if (!focusDocSignal || focusDocSignal.projectId !== project.id) return;
    pendingFocusDocRef.current = focusDocSignal.path;
    setSelectedDocPath(focusDocSignal.path);
    setSubTab("docs");
    onConsumeFocusDoc?.();
  }, [focusDocSignal, project.id, onConsumeFocusDoc]);

  useEffect(() => {
    if (!overview?.docs?.length) return;
    if (pendingFocusDocRef.current) {
      if (selectedDocPath === pendingFocusDocRef.current && overview.docs.some(d => d.path === selectedDocPath)) {
        pendingFocusDocRef.current = null;
      }
      return;
    }
    if (selectedDocPath && overview.docs.some(d => d.path === selectedDocPath)) {
      return;
    }
    const preferred =
      overview.docs.find(d => d.category === "readme") ??
      overview.docs.find(d => d.category === "guide") ??
      overview.docs[0];
    if (preferred) setSelectedDocPath(preferred.path);
  }, [overview, selectedDocPath]);

  useEffect(() => {
    if (!active || !bridge || !selectedDocPath) return;
    const cacheKey = `${project.id}:${selectedDocPath}`;
    const cached = docCacheRef.current.get(cacheKey);
    const now = Date.now();
    if (cached) {
      setDocContent(cached.doc);
      setDocLoading(false);
      setDocError("");
      if (now - cached.at < DOC_CACHE_TTL_MS) {
        return;
      }
    }
    let cancelled = false;
    if (!cached) {
      setDocLoading(true);
      setDocError("");
    }
    void bridge.readDoc(project.id, selectedDocPath).then(reply => {
      if (cancelled) return;
      setDocLoading(false);
      if (reply.ok) {
        docCacheRef.current.set(cacheKey, { doc: reply.doc, at: Date.now() });
        if (docCacheRef.current.size > 40) {
          const oldest = docCacheRef.current.keys().next().value;
          if (oldest !== undefined) docCacheRef.current.delete(oldest);
        }
        if (
          !cached ||
          reply.doc.content !== cached.doc.content ||
          reply.doc.sizeBytes !== cached.doc.sizeBytes ||
          reply.doc.truncated !== cached.doc.truncated
        ) {
          setDocContent(reply.doc);
        }
      } else if (!cached) {
        if (pendingFocusDocRef.current === selectedDocPath) {
          pendingFocusDocRef.current = null;
        }
        setDocContent(null);
        setDocError(projectErrorMessage(reply.error));
      }
    });
    return () => { cancelled = true; };
  }, [active, bridge, project.id, selectedDocPath, docReloadTick]);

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

  const openFileWith = useCallback(async (appId: string, relPath: string, line?: number | null) => {
    if (!bridge?.openWith) {
      if (appId === "explorer") void bridge?.openFolder(project.id);
      else toast.show("请在桌面端中使用本机编辑器打开方式", { tone: "warn" });
      return;
    }
    const reply = await bridge.openWith(project.id, appId, { relPath, worktreeId, line: line ?? null });
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error, "无法使用该方式打开文件"), { tone: "warn" });
    }
  }, [bridge, project.id, worktreeId]);

  const openTreeFile = useCallback((relPath: string) => {
    if (/\.(md|mdx|txt)$/i.test(relPath)) {
      setSelectedDocPath(relPath);
      setSubTab("docs");
      return;
    }
    if (!bridge?.readFile) {
      toast.show("当前预览环境暂不支持代码预览", { tone: "warn" });
      return;
    }
    setPreviewPath(relPath);
    setPreviewFile(null);
    setPreviewError("");
    setPreviewLoading(true);
    void bridge.readFile(project.id, relPath).then(reply => {
      setPreviewLoading(false);
      if (reply.ok) setPreviewFile(reply.file);
      else setPreviewError(reply.error === "PROJECT_BINARY_FILE" ? "这是二进制文件，请直接通过外部程序打开。" : projectErrorMessage(reply.error));
    });
  }, [bridge, project.id]);

  const copyCode = useCallback(async (text: string) => {
    if (window.usageBridge?.copyText) {
      await window.usageBridge.copyText(text);
      toast.show("已复制代码");
      return true;
    }
    return false;
  }, []);

  const resolveLocalImage = useCallback(async (src: string): Promise<string | null> => {
    if (!bridge?.readImage) return null;
    const reply = await bridge.readImage(project.id, selectedDocPath, src);
    return reply.ok ? reply.image.dataUrl : null;
  }, [bridge, project.id, selectedDocPath]);

  const handleRelativeLink = useCallback((href: string) => {
    const resolved = resolveDocRelativePath(selectedDocPath, href);
    if (!resolved) return;
    if (/\.(md|mdx|txt)$/i.test(resolved)) {
      setSelectedDocPath(resolved);
    } else {
      openTreeFile(resolved);
    }
  }, [selectedDocPath, openTreeFile]);

  const openExternalLink = useCallback((url: string) => {
    void bridge?.openUrl(url);
  }, [bridge]);

  const docHeadings = useMemo(
    () => (docContent?.content ? extractMarkdownHeadings(docContent.content) : []),
    [docContent?.content],
  );

  const findNeedle = docFindOpen ? docFindQuery.trim().toLowerCase() : "";
  useEffect(() => {
    if (!findNeedle || !docScrollRef.current) {
      setDocFindCount(0);
      setDocFindIdx(0);
      return;
    }
    const raf = requestAnimationFrame(() => {
      const marks = docScrollRef.current?.querySelectorAll<HTMLElement>("[data-find-mark]");
      const count = marks?.length ?? 0;
      setDocFindCount(count);
      setDocFindIdx(0);
    });
    return () => cancelAnimationFrame(raf);
  }, [findNeedle, docContent?.path]);

  useEffect(() => {
    const container = docScrollRef.current;
    if (!container) return;
    const marks = container.querySelectorAll<HTMLElement>("[data-find-mark]");
    if (!findNeedle || !marks.length) {
      marks.forEach(el => el.removeAttribute("data-find-current"));
      return;
    }
    const active = Math.max(0, Math.min(docFindIdx, marks.length - 1));
    marks.forEach((el, i) => {
      if (i === active) el.setAttribute("data-find-current", "true");
      else el.removeAttribute("data-find-current");
    });
    marks[active]?.scrollIntoView({ block: "center", behavior: "smooth" });
  }, [findNeedle, docContent?.path, docFindIdx, docFindCount]);

  const jumpDocFind = (delta: number) => {
    if (!docFindCount) return;
    setDocFindIdx(prev => (prev + delta + docFindCount) % docFindCount);
  };

  const jumpHeading = (id: string) => {
    setActiveHeadingId(id);
    const el = docScrollRef.current?.querySelector<HTMLElement>(`[id="${id}"]`);
    el?.scrollIntoView({ block: "start", behavior: document.body.getAttribute("data-motion") === "full" ? "smooth" : "auto" });
  };

  useEffect(() => {
    if (!tocOpen || docHeadings.length <= 1) {
      setActiveHeadingId(null);
      return;
    }
    setActiveHeadingId(prev => (prev && docHeadings.some(h => h.id === prev) ? prev : docHeadings[0]?.id ?? null));
    const scroller = docScrollRef.current;
    if (!scroller) return;
    const onScroll = () => {
      const top = scroller.getBoundingClientRect().top + 28;
      let current = docHeadings[0]?.id ?? null;
      for (const h of docHeadings) {
        const el = scroller.querySelector<HTMLElement>(`[id="${h.id}"]`);
        if (el && el.getBoundingClientRect().top <= top) current = h.id;
      }
      setActiveHeadingId(current);
    };
    scroller.addEventListener("scroll", onScroll, { passive: true });
    return () => scroller.removeEventListener("scroll", onScroll);
  }, [tocOpen, docHeadings]);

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
        <span className="text-caption text-muted-foreground">{"正在扫描项目信息…"}</span>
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
  const langSegments = topLanguages.map((lang, idx) => {
    const share = Number.isFinite(lang.share) ? Math.max(0, Math.min(1, lang.share)) : 0;
    return {
      key: lang.name,
      value: Math.max(0.01, share),
      tone: `model:${(idx % 6) as 0 | 1 | 2 | 3 | 4 | 5}` as ChartTone,
      label: `${lang.name} ${Math.round(share * 100)}%`,
    };
  });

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
            <code className="min-w-0 max-w-xl truncate rounded-lg bg-surface-1 px-2 py-0.5 font-mono text-micro text-muted-foreground" title={overview.root}>
              {overview.root}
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
          <div className="flex min-w-0 flex-wrap items-center gap-2">
            <SubTabs
              idPrefix="overview-subtabs"
              value={subTabIndex}
              onChange={idx => setSubTab(OVERVIEW_SUBTABS[idx]?.id ?? "docs")}
              items={OVERVIEW_SUBTABS.map(t => t.label)}
            />
            {project.isGit ? (
              <Button variant="ghost" size="compact" onClick={onOpenGit}>
                <span className="max-w-36 truncate">{project.branch ? `Git · ${project.branch}` : "Git 树"}</span>
              </Button>
            ) : null}
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconRefresh}
              loading={loading}
              onClick={() => {
                const prefix = `${project.id}:`;
                for (const key of [...docCacheRef.current.keys()]) {
                  if (key.startsWith(prefix)) docCacheRef.current.delete(key);
                }
                setDocReloadTick(v => v + 1);
                onRefresh();
              }}
            >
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
                {topLanguages.map((lang, idx) => {
                  const pct = Number.isFinite(lang.share) ? Math.round(Math.max(0, Math.min(1, lang.share)) * 100) : 0;
                  return (
                    <span key={lang.name} className="inline-flex items-center gap-1.5 tabular-nums">
                      <span className={"pj-lang-dot pj-lang-dot-" + (idx % 6)} aria-hidden="true" />
                      <span className="font-medium text-foreground">{lang.name}</span>
                      <span>{pct + "%"}</span>
                    </span>
                  );
                })}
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

        {(() => {
          const seats = collaboration?.seats ?? [];
          const conflictSeats = seats.filter(s => s.conflictCount > 0 || s.scopeOverlapCount > 0).length;
          const ciOrReviewSeats = seats.filter(s => s.ciFailedCount > 0 || s.unresolvedReviewCount > 0).length;
          const cleanupSeats = seats.filter(s => s.cleanupReady).length;
          const govBlockedSeats = seats.filter(s => s.governanceStatus === "blocked" || s.governanceStatus === "fail" || s.governanceTripped).length;
          if (!conflictSeats && !ciOrReviewSeats && !cleanupSeats && !govBlockedSeats) return null;
          return (
            <div className="pj-overview-collab-strip" data-overview-collab-strip>
              <span className="text-micro font-medium text-muted-foreground">{"当前并行待办"}</span>
              <div className="flex flex-wrap items-center gap-3">
                {conflictSeats > 0 ? (
                  <button type="button" className="pj-inline-link pj-st-err" onClick={onOpenGit}>
                    {`${conflictSeats} 个工作树有冲突/重叠 →`}
                  </button>
                ) : null}
                {govBlockedSeats > 0 && onOpenGovernance ? (
                  <button type="button" className="pj-inline-link pj-st-err" onClick={onOpenGovernance}>
                    {`${govBlockedSeats} 个工作树检查受阻 →`}
                  </button>
                ) : null}
                {ciOrReviewSeats > 0 && onOpenGithub ? (
                  <button type="button" className="pj-inline-link pj-st-warn" onClick={onOpenGithub}>
                    {`${ciOrReviewSeats} 个 PR 待处理 CI / 审查 →`}
                  </button>
                ) : null}
                {cleanupSeats > 0 && onOpenStorage ? (
                  <button type="button" className="pj-inline-link pj-st-ok" onClick={onOpenStorage}>
                    {`${cleanupSeats} 个已合并工作树可清理 →`}
                  </button>
                ) : null}
              </div>
            </div>
          );
        })()}
      </div>

      <TabPanel panelKey={subTab} className="pj-subpage-body">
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
                            <span className="block truncate">{doc.path}</span>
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
                    <span className="flex min-w-28 flex-1 items-center gap-2 font-mono text-caption text-foreground">
                      <IconFileText size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                      <span className="min-w-0 flex-1 truncate" title={docContent?.path ?? selectedDocPath ?? "Markdown 文档"}>
                        {docContent?.path ?? selectedDocPath ?? "Markdown 文档"}
                      </span>
                    </span>
                    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                      {docContent ? (
                        <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                          {Math.max(1, Math.round(docContent.sizeBytes / 1024)) + " KB"}
                          {docContent.truncated ? " · 已截断至 512 KB" : ""}
                        </span>
                      ) : null}
                      {docContent ? (
                        <IconButton
                          icon={IconSearch}
                          size="compact"
                          label={docFindOpen ? "关闭文内搜索" : "在文档中查找"}
                          onClick={() => {
                            setDocFindOpen(open => !open);
                            if (docFindOpen) setDocFindQuery("");
                          }}
                        />
                      ) : null}
                      {docHeadings.length > 1 ? (
                        <Button
                          variant={tocOpen ? "secondary" : "ghost"}
                          size="compact"
                          leadingIcon={IconListTree}
                          onClick={() => setTocOpen(open => !open)}
                        >
                          {"目录"}
                        </Button>
                      ) : null}
                      {selectedDocPath ? (
                        <>
                          <AgentHandoffButton
                            variant="ghost"
                            label="交接文档"
                            copiedLabel="已复制"
                            withPreview
                            previewIconOnly
                            handoffTag="overview-doc"
                            getPack={() => {
                              const entry =
                                overview.docs.find(d => d.path === selectedDocPath) ??
                                overview.plans.find(d => d.path === selectedDocPath) ?? {
                                  path: selectedDocPath,
                                  name: selectedDocPath.split("/").pop() || selectedDocPath,
                                  category: "doc" as const,
                                  sizeBytes: docContent?.sizeBytes ?? 0,
                                };
                              return buildOverviewDocHandoff(handoffCtx, entry, docContent);
                            }}
                          />
                          <OpenWithMenu
                            targetKind="file"
                            onOpen={appId => openFileWith(appId, selectedDocPath)}
                          />
                        </>
                      ) : null}
                    </div>
                  </div>
                  <Collapse open={docFindOpen} id="pj-doc-find-bar" aria-label="文档内查找">
                    <div className="pj-pane-bar flex items-center gap-2" data-doc-find-bar>
                      <div className="min-w-0 flex-1">
                        <SearchField
                          value={docFindQuery}
                          onChange={setDocFindQuery}
                          placeholder="在当前文档中查找关键词…"
                          variant="filled"
                          aria-label="在当前文档中查找"
                        />
                      </div>
                      <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                        {findNeedle ? (docFindCount ? `${docFindIdx + 1} / ${docFindCount}` : "无匹配") : ""}
                      </span>
                      <IconButton icon={IconChevronUp} size="compact" label="上一个匹配" disabled={!docFindCount} onClick={() => jumpDocFind(-1)} />
                      <IconButton icon={IconChevronDown} size="compact" label="下一个匹配" disabled={!docFindCount} onClick={() => jumpDocFind(1)} />
                      <IconButton icon={IconX} size="compact" label="关闭查找" onClick={() => { setDocFindOpen(false); setDocFindQuery(""); }} />
                    </div>
                  </Collapse>
                  <div className="flex min-h-0 flex-1 overflow-hidden">
                    <div ref={docScrollRef} className="pj-pane-scroll min-w-0 flex-1 p-4">
                      {docLoading ? (
                        <EmptyState message="正在读取文档…" />
                      ) : docError ? (
                        <Banner tone="error">{docError}</Banner>
                      ) : docContent ? (
                        <Markdown
                          text={docContent.content}
                          query={findNeedle}
                          resolveLocalImage={resolveLocalImage}
                          localImageKey={`${project.id}:${docContent.path}`}
                          headingIds={tocOpen}
                          onCopyCode={copyCode}
                          onRelativeLink={handleRelativeLink}
                          onLink={openExternalLink}
                        />
                      ) : (
                        <EmptyState message="从左侧选择一篇 README 或计划文档开始阅读。" />
                      )}
                    </div>
                    <SidePanel open={tocOpen && docHeadings.length > 1} className="pj-doc-toc">
                      <aside className="pj-doc-toc-inner" aria-label="文档目录大纲" data-doc-toc>
                        <div className="px-3 py-2 text-micro font-semibold text-muted-foreground">{"目录大纲"}</div>
                        <div className="pj-pane-scroll flex flex-col gap-0.5 px-1.5 pb-3">
                          {docHeadings.map(h => (
                            <SideRow
                              key={h.id}
                              level={Math.max(0, Math.min(3, h.level - 1))}
                              selected={activeHeadingId === h.id}
                              onClick={() => jumpHeading(h.id)}
                              title={h.text}
                            >
                              <span className="block truncate">{h.text}</span>
                            </SideRow>
                          ))}
                        </div>
                      </aside>
                    </SidePanel>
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
                    <EmptyState message="未识别到依赖配置。" />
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
                        onSelectFile={openTreeFile}
                        onOpenFileWith={openFileWith}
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
                          actions={<OpenWithMenu iconOnly targetKind="file" title={"打开方式：" + plan.name} onOpen={appId => openFileWith(appId, plan.path)} />}
                          title={plan.path}
                        >
                          <span className="block truncate">{plan.path}</span>
                        </SideRow>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="未发现计划或规范文档。" />
                  )}
                </div>
              </div>
            }
            second={
              <div className="pj-pane">
                <div className="pj-subbar">
                  <span className="text-caption font-semibold text-foreground">{"测试与报告"}</span>
                  <span className="text-micro text-muted-foreground tabular-nums">{overview.tests.length + " 个脚本入口"}</span>
                </div>
                <div className="pj-pane-scroll flex flex-col gap-3 p-3">
                  {onOpenGovernance ? (
                    <GovernanceOverviewHint
                      state={governance}
                      running={governanceRunning}
                      onOpenGovernance={onOpenGovernance}
                    />
                  ) : null}
                  {overview.tests.length ? (
                    <div className="flex flex-col gap-1.5">
                      {overview.tests.map(suite => (
                        <div key={suite.scriptName} className="pj-test-row">
                          <div className="flex min-w-0 items-center justify-between gap-2">
                            <span className="flex min-w-0 items-center gap-1.5">
                              <IconTerminal2 size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                              <strong className="truncate text-caption font-semibold text-foreground">{suite.scriptName}</strong>
                            </span>
                            <div className="flex shrink-0 items-center gap-1.5">
                              <span className="pj-pill pj-pill-neutral shrink-0">{suite.runner}</span>
                              <AgentHandoffIconButton
                                label={`交接测试脚本「${suite.scriptName}」给 Agent 执行核验`}
                                handoffTag={`overview-test-${suite.scriptName}`}
                                getPack={() => buildOverviewTestSuiteHandoff(handoffCtx, suite)}
                              />
                            </div>
                          </div>
                          <code className="block min-w-0 truncate font-mono text-micro text-muted-foreground" title={suite.command}>
                            {suite.command}
                          </code>
                        </div>
                      ))}
                    </div>
                  ) : (
                    <EmptyState message="未发现测试脚本。" />
                  )}

                  {detectedReports.length ? (
                    <div className="flex flex-col gap-1 pt-2">
                      <span className="px-1 text-micro font-semibold text-muted-foreground">
                        {"测试与报告 (" + detectedReports.length + ")"}
                      </span>
                      {detectedReports.map(res => (
                        <SideRow
                          key={res.path}
                          selected={selectedDocPath === res.path}
                          onClick={() => openMarkdownDoc(res.path)}
                          lead={<FileMark path={res.path} size={14} />}
                          below={<span className="block truncate font-mono text-micro text-muted-foreground">{res.path}</span>}
                          actions={<OpenWithMenu iconOnly targetKind="file" title={"打开方式：" + res.name} onOpen={appId => openFileWith(appId, res.path)} />}
                          title={res.path}
                        >
                          <span className="block truncate">{res.name}</span>
                        </SideRow>
                      ))}
                    </div>
                  ) : null}
                </div>
              </div>
            }
          />
        ) : null}
      </TabPanel>
      <PageAgentSurface page="projects.overview" projectId={project?.id ?? null} className="pj-page-surface-dock mx-3 mb-3 rounded-xl border border-border/50 bg-card px-4 py-3" />
      <Sheet
        open={Boolean(previewPath)}
        onOpenChange={open => { if (!open) setPreviewPath(null); }}
        size="lg"
        scrollable
        title={previewFile?.name ?? previewPath?.split("/").pop() ?? "文件预览"}
        subtitle={previewPath ?? undefined}
        footer={previewPath ? (
          <div className="flex w-full items-center justify-between gap-2">
            {previewFile ? (
              <CopyButton
                size="compact"
                label="复制内容"
                onCopy={() => copyCode(previewFile.content)}
              />
            ) : <span />}
            <OpenWithMenu targetKind="file" onOpen={appId => openFileWith(appId, previewPath)} />
          </div>
        ) : undefined}
      >
        {previewLoading ? (
          <EmptyState message="正在读取文件内容…" />
        ) : previewError ? (
          <Banner tone="warn">{previewError}</Banner>
        ) : previewFile ? (
          <div className="flex flex-col gap-2">
            {previewFile.truncated ? (
              <span className="text-micro text-muted-foreground">{"文件较大，当前仅预览前 256 KB，完整查看请点击右下角外部编辑器打开。"}</span>
            ) : null}
            <CodeBlock text={previewFile.content} aria-label={previewFile.path} />
          </div>
        ) : null}
      </Sheet>
    </div>
  );
}
