import { useCallback, useEffect, useMemo, useState } from "react";
import {
  IconBook,
  IconBookmark,
  IconBookmarkFilled,
  IconBrandGithub,
  IconCode,
  IconCopy,
  IconDownload,
  IconExternalLink,
  IconFolder,
  IconGitFork,
  IconLayoutSidebarLeftCollapse,
  IconLayoutSidebarLeftExpand,
  IconSearch,
  IconStar,
  IconX,
} from "@tabler/icons-react";
import {
  Appear,
  Badge,
  Banner,
  Button,
  CodeBlock,
  CopyButton,
  EmptyState,
  FileMark,
  IconButton,
  Marquee,
  Markdown,
  SearchField,
  Segmented,
  Select,
  SideRow,
  SplitPane,
  StackBar,
  SubTabs,
  TreeChevron,
  toast,
  type ChartTone,
} from "@ui/kit";
import {
  githubActions,
  githubMessage,
  useGithub,
  type GithubRemoteFile,
  type GithubRemoteRepoInspect,
  type GithubRemoteTreeNode,
  type GithubSearchRepoItem,
  type GithubSearchReposResult,
} from "@ui/data/github-host";
import { projectNavigation } from "@ui/data";

type SearchSort = "best" | "stars" | "updated";
type DetailTab = "readme" | "files";

const SORT_ITEMS: { value: SearchSort; label: string }[] = [
  { value: "best", label: "相关度" },
  { value: "stars", label: "Star 最多" },
  { value: "updated", label: "最近更新" },
];

const LANGUAGE_OPTIONS: { value: string; label: string }[] = [
  { value: "all", label: "全部语言" },
  { value: "TypeScript", label: "TypeScript" },
  { value: "JavaScript", label: "JavaScript" },
  { value: "Rust", label: "Rust" },
  { value: "Python", label: "Python" },
  { value: "Go", label: "Go" },
  { value: "C++", label: "C++" },
  { value: "C", label: "C" },
  { value: "C#", label: "C#" },
  { value: "Java", label: "Java" },
  { value: "Swift", label: "Swift" },
  { value: "Kotlin", label: "Kotlin" },
  { value: "Dart", label: "Dart" },
  { value: "Vue", label: "Vue" },
  { value: "Shell", label: "Shell" },
  { value: "PHP", label: "PHP" },
  { value: "Ruby", label: "Ruby" },
  { value: "Zig", label: "Zig" },
  { value: "HTML", label: "HTML / CSS" },
];

const BOOKMARKS_KEY = "qd.github.explore.bookmarks.v1";
const HISTORY_KEY = "qd.github.explore.history.v1";

// Session-scoped in-memory caches so revisiting repos or toggling filters is instant (0ms).
const INSPECT_CACHE = new Map<string, GithubRemoteRepoInspect>();
const SEARCH_CACHE = new Map<string, GithubSearchReposResult>();

interface SavedBookmark {
  fullName: string;
  description: string | null;
  language: string | null;
  stars: number;
}

function loadJsonStorage<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
}

function saveJsonStorage(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Ignore storage quota issues.
  }
}

function formatCompactCount(n: number): string {
  if (n >= 1e6) return (n / 1e6).toFixed(1) + "M";
  if (n >= 1e3) return (n / 1e3).toFixed(1) + "k";
  return String(n);
}

function formatDate(iso: string | null): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

function filterTreeNodes(nodes: GithubRemoteTreeNode[], needle: string): GithubRemoteTreeNode[] {
  if (!needle) return nodes;
  const q = needle.toLowerCase();
  const out: GithubRemoteTreeNode[] = [];
  for (const node of nodes) {
    if (node.kind === "dir") {
      const children = filterTreeNodes(node.children ?? [], q);
      if (children.length > 0 || node.name.toLowerCase().includes(q) || node.path.toLowerCase().includes(q)) {
        out.push({ ...node, children });
      }
    } else if (node.name.toLowerCase().includes(q) || node.path.toLowerCase().includes(q)) {
      out.push(node);
    }
  }
  return out;
}

function RemoteTreeItem({
  node,
  level,
  expanded,
  forceOpen,
  selectedPath,
  onToggle,
  onSelectFile,
}: {
  node: GithubRemoteTreeNode;
  level: number;
  expanded: Set<string>;
  forceOpen: boolean;
  selectedPath: string | null;
  onToggle: (path: string) => void;
  onSelectFile: (path: string) => void;
}) {
  const isDir = node.kind === "dir";
  const isOpen = forceOpen || expanded.has(node.path);
  return (
    <>
      <SideRow
        level={level}
        expanded={isDir ? isOpen : undefined}
        selected={!isDir && selectedPath === node.path}
        onClick={() => (isDir ? onToggle(node.path) : onSelectFile(node.path))}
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
        tail={isDir && typeof node.fileCount === "number" && node.fileCount > 0 ? String(node.fileCount) : undefined}
        title={node.path}
      >
        <Marquee text={node.name} />
      </SideRow>
      {isDir && isOpen && node.children?.length
        ? node.children.map(child => (
            <RemoteTreeItem
              key={child.path}
              node={child}
              level={level + 1}
              expanded={expanded}
              forceOpen={forceOpen}
              selectedPath={selectedPath}
              onToggle={onToggle}
              onSelectFile={onSelectFile}
            />
          ))
        : null}
    </>
  );
}

async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}

export function GithubExploreTab() {
  const { state: ghAccount } = useGithub();
  const ghConnected = ghAccount.connection.status === "connected";

  const [query, setQuery] = useState("");
  const [submittedQuery, setSubmittedQuery] = useState("");
  const [sort, setSort] = useState<SearchSort>("best");
  const [langFilter, setLangFilter] = useState("all");
  const [searching, setSearching] = useState(false);
  const [searchError, setSearchError] = useState<string | null>(null);
  const [totalCount, setTotalCount] = useState<number | null>(null);
  const [items, setItems] = useState<GithubSearchRepoItem[]>([]);
  const [resultsOpen, setResultsOpen] = useState(true);

  const [bookmarks, setBookmarks] = useState<SavedBookmark[]>(() => loadJsonStorage<SavedBookmark[]>(BOOKMARKS_KEY, []));
  const [history, setHistory] = useState<string[]>(() => loadJsonStorage<string[]>(HISTORY_KEY, []));

  const [selectedFullName, setSelectedFullName] = useState<string | null>(null);
  const [inspect, setInspect] = useState<GithubRemoteRepoInspect | null>(null);
  const [inspectLoading, setInspectLoading] = useState(false);
  const [inspectError, setInspectError] = useState<string | null>(null);

  const [detailTab, setDetailTab] = useState<DetailTab>("readme");
  const [treeQuery, setTreeQuery] = useState("");
  const [expandedDirs, setExpandedDirs] = useState<Set<string>>(() => new Set());
  const [selectedFilePath, setSelectedFilePath] = useState<string | null>(null);
  const [remoteFile, setRemoteFile] = useState<GithubRemoteFile | null>(null);
  const [fileLoading, setFileLoading] = useState(false);
  const [fileError, setFileError] = useState<string | null>(null);
  const [cloning, setCloning] = useState(false);

  const recordHistory = useCallback((term: string) => {
    const clean = term.trim();
    if (!clean) return;
    setHistory(prev => {
      const next = [clean, ...prev.filter(x => x.toLowerCase() !== clean.toLowerCase())].slice(0, 8);
      saveJsonStorage(HISTORY_KEY, next);
      return next;
    });
  }, []);

  const runSearch = useCallback(async (rawQuery: string, nextSort: SearchSort, nextLang: string) => {
    const trimmed = rawQuery.trim();
    const hasLang = nextLang !== "all";
    if (!trimmed && !hasLang) return;
    // Allow direct GitHub URL or owner/repo paste to open immediately
    const ghUrlMatch = /^https?:\/\/github\.com\/([A-Za-z0-9-]+\/[A-Za-z0-9._-]+)(?:\/.*)?$/i.exec(trimmed);
    const directSlug = ghUrlMatch ? ghUrlMatch[1].replace(/\.git$/i, "") : /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/.test(trimmed) ? trimmed : null;
    if (directSlug && !hasLang) {
      setSubmittedQuery(directSlug);
      setSearchError(null);
      setItems([]);
      setTotalCount(1);
      setSelectedFullName(directSlug);
      setResultsOpen(false);
      recordHistory(directSlug);
      return;
    }

    const effectiveQuery = trimmed
      ? hasLang && !/\blanguage:/i.test(trimmed)
        ? `${trimmed} language:${nextLang}`
        : trimmed
      : `stars:>1000 language:${nextLang}`;
    const cacheKey = `${effectiveQuery}::${nextSort}`;

    setSubmittedQuery(trimmed || `language:${nextLang}`);
    if (trimmed) recordHistory(trimmed);
    setSearchError(null);
    setResultsOpen(true);

    const cached = SEARCH_CACHE.get(cacheKey);
    if (cached) {
      setItems(cached.items);
      setTotalCount(cached.totalCount);
      if (cached.items.length > 0) {
        setSelectedFullName(prev =>
          prev && cached.items.some(item => item.fullName === prev) ? prev : cached.items[0].fullName,
        );
      }
      return;
    }

    setSearching(true);
    const res = await githubActions.searchRepos(effectiveQuery, nextSort, 1);
    setSearching(false);
    if (!res.ok) {
      setSearchError(githubMessage(res.error));
      return;
    }
    SEARCH_CACHE.set(cacheKey, res.result);
    setItems(res.result.items);
    setTotalCount(res.result.totalCount);
    if (res.result.items.length > 0) {
      setSelectedFullName(prev =>
        prev && res.result.items.some(item => item.fullName === prev) ? prev : res.result.items[0].fullName,
      );
    } else {
      setSelectedFullName(null);
      setInspect(null);
    }
  }, [recordHistory]);

  useEffect(() => {
    if (!selectedFullName) {
      setInspect(null);
      setInspectError(null);
      setSelectedFilePath(null);
      setRemoteFile(null);
      return;
    }
    let cancelled = false;
    setSelectedFilePath(null);
    setRemoteFile(null);
    setFileError(null);
    setTreeQuery("");
    setExpandedDirs(new Set());
    setDetailTab("readme");

    const cached = INSPECT_CACHE.get(selectedFullName);
    if (cached) {
      setInspect(cached);
      setInspectLoading(false);
      setInspectError(null);
      return;
    }

    setInspectLoading(true);
    setInspectError(null);
    void githubActions.inspectRemoteRepo(selectedFullName).then(res => {
      if (cancelled) return;
      setInspectLoading(false);
      if (!res.ok) {
        setInspectError(githubMessage(res.error));
        return;
      }
      INSPECT_CACHE.set(selectedFullName, res.repo);
      setInspect(res.repo);
    });
    return () => {
      cancelled = true;
    };
  }, [selectedFullName]);

  const openRemoteFile = async (path: string) => {
    if (!inspect) return;
    setDetailTab("files");
    setSelectedFilePath(path);
    setFileLoading(true);
    setFileError(null);
    const res = await githubActions.remoteFile(inspect.fullName, path);
    setFileLoading(false);
    if (!res.ok) {
      setRemoteFile(null);
      setFileError(githubMessage(res.error));
      return;
    }
    setRemoteFile(res.file);
  };

  const toggleDir = (path: string) => {
    setExpandedDirs(prev => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const toggleBookmark = (entry: SavedBookmark) => {
    setBookmarks(prev => {
      const exists = prev.some(b => b.fullName === entry.fullName);
      const next = exists ? prev.filter(b => b.fullName !== entry.fullName) : [entry, ...prev].slice(0, 12);
      saveJsonStorage(BOOKMARKS_KEY, next);
      toast.show(exists ? `已取消收藏 ${entry.fullName}` : `已收藏 ${entry.fullName}`);
      return next;
    });
  };

  const handleImportLocal = async () => {
    if (!inspect || cloning) return;
    setCloning(true);
    const res = await projectNavigation.cloneGithubProject(inspect.fullName);
    setCloning(false);
    if (!res.ok) {
      toast.show(res.error ?? "导入仓库失败");
      return;
    }
    if (res.canceled) return;
    toast.show(res.alreadyExisted ? `已打开本地已有仓库 ${inspect.fullName}` : `已导入 ${inspect.fullName} 到本地`);
  };

  const handleCopyClone = async () => {
    if (!inspect) return false;
    const ok = await copyText(`git clone https://github.com/${inspect.fullName}.git`);
    if (ok) toast.show("已复制 git clone 命令");
    return ok;
  };

  const isBookmarked = Boolean(inspect && bookmarks.some(b => b.fullName === inspect.fullName));
  const filteredTree = useMemo(
    () => (inspect ? filterTreeNodes(inspect.tree, treeQuery.trim()) : []),
    [inspect, treeQuery],
  );

  const langSegments = (inspect?.languages ?? []).slice(0, 6).map((lang, idx) => ({
    key: lang.name,
    value: lang.share,
    tone: `model:${(idx % 6) as 0 | 1 | 2 | 3 | 4 | 5}` as ChartTone,
    label: `${lang.name} ${Math.round(lang.share * 100)}%`,
  }));

  const isMarkdownFile = Boolean(selectedFilePath && /\.(md|mdx|markdown)$/i.test(selectedFilePath));
  const hasWorkspace = Boolean(submittedQuery || items.length || selectedFullName);
  const rawImageBase = inspect ? `https://raw.githubusercontent.com/${inspect.fullName}/${inspect.defaultBranch}` : undefined;

  const renderDetailPane = () => (
    <div className="flex h-full min-h-0 min-w-0 flex-col bg-card" data-github-explore-detail>
      {inspectLoading && !inspect ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <EmptyState message="正在读取仓库结构与 README…" />
        </div>
      ) : inspectError ? (
        <div className="p-4">
          <Banner tone="error">{inspectError}</Banner>
        </div>
      ) : !inspect ? (
        <div className="flex flex-1 items-center justify-center p-6">
          <EmptyState message="选择一个仓库即可查看简介、语言分布与源码结构。" />
        </div>
      ) : (
        <Appear key={inspect.fullName} className="flex h-full min-h-0 min-w-0 flex-col">
          {/* Clean Repository Header Strip (restored from v0.1.9-preview.12) */}
          <div className="pj-strip flex flex-col gap-2">
            <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
              <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
                <h2 className="truncate text-subtitle font-semibold text-foreground">{inspect.fullName}</h2>
                {inspect.private ? <Badge tone="neutral">{"私有"}</Badge> : null}
                {inspect.archived ? <Badge tone="warn">{"已归档"}</Badge> : null}
                {inspect.license ? <Badge tone="neutral">{inspect.license}</Badge> : null}
                {inspectLoading ? <span className="text-micro text-muted-foreground">{"刷新中…"}</span> : null}
              </div>
              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                <IconButton
                  icon={isBookmarked ? IconBookmarkFilled : IconBookmark}
                  size="compact"
                  label={isBookmarked ? "取消收藏仓库" : "收藏此仓库"}
                  onClick={() =>
                    toggleBookmark({
                      fullName: inspect.fullName,
                      description: inspect.description,
                      language: inspect.languages[0]?.name ?? null,
                      stars: inspect.stargazersCount,
                    })
                  }
                />
                <CopyButton
                  size="compact"
                  label="复制 Clone 命令"
                  onCopy={handleCopyClone}
                />
                <IconButton
                  icon={IconExternalLink}
                  size="compact"
                  label="在浏览器打开 GitHub 仓库"
                  onClick={() => void githubActions.open(inspect.htmlUrl)}
                />
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconDownload}
                  loading={cloning}
                  onClick={() => void handleImportLocal()}
                >
                  {"导入到本地"}
                </Button>
              </div>
            </div>

            {inspect.description ? (
              <p className="text-caption text-muted-foreground">{inspect.description}</p>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 text-micro text-muted-foreground tabular-nums">
              <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                <span className="inline-flex items-center gap-1 text-foreground">
                  <IconStar size={13} aria-hidden="true" />
                  <span>{inspect.stargazersCount.toLocaleString()}</span>
                </span>
                <span className="inline-flex items-center gap-1">
                  <IconGitFork size={13} aria-hidden="true" />
                  <span>{inspect.forksCount.toLocaleString()}</span>
                </span>
                <span>{"分支 " + inspect.defaultBranch}</span>
                <span>{inspect.totalTreeEntries.toLocaleString() + " 条目"}</span>
                {inspect.pushedAt ? <span>{"更新于 " + formatDate(inspect.pushedAt)}</span> : null}
              </div>
              {inspect.stackHints.length > 0 ? (
                <span className="text-micro text-muted-foreground">
                  {inspect.stackHints.join(" · ")}
                </span>
              ) : null}
            </div>

            {langSegments.length > 0 ? (
              <div className="flex flex-col gap-1.5">
                <StackBar segments={langSegments} height={6} aria-label="仓库语言构成" />
                <div className="flex flex-wrap gap-x-3 gap-y-1 text-micro text-muted-foreground tabular-nums">
                  {inspect.languages.slice(0, 6).map((lang, idx) => (
                    <span key={lang.name} className="inline-flex items-center gap-1.5">
                      <span className={`pj-lang-dot pj-lang-dot-${idx % 6}`} aria-hidden="true" />
                      <span className="text-foreground">{lang.name}</span>
                      <span>{Math.round(lang.share * 100) + "%"}</span>
                    </span>
                  ))}
                </div>
              </div>
            ) : null}

            <div className="flex flex-wrap items-center justify-between gap-2 pt-0.5">
              <SubTabs
                value={detailTab === "files" ? 1 : 0}
                onChange={idx => {
                  const next: DetailTab = idx === 1 ? "files" : "readme";
                  setDetailTab(next);
                  if (next === "files" && items.length > 1) {
                    setResultsOpen(false);
                  }
                }}
                items={[
                  "README 概览",
                  `目录与源码 (${inspect.totalTreeEntries.toLocaleString()})`,
                ]}
                idPrefix="github-explore-mode"
              />
              {detailTab === "files" && selectedFilePath ? (
                <div className="flex min-w-0 items-center gap-1.5 text-micro text-muted-foreground">
                  <code className="max-w-64 truncate font-mono text-foreground" title={selectedFilePath}>
                    {selectedFilePath}
                  </code>
                  <IconButton
                    icon={IconCopy}
                    size="compact"
                    label="复制文件路径"
                    onClick={() => void copyText(selectedFilePath).then(ok => { if (ok) toast.show("已复制文件路径"); })}
                  />
                  <IconButton
                    icon={IconExternalLink}
                    size="compact"
                    label="在 GitHub 打开该文件"
                    onClick={() =>
                      void githubActions.open(
                        `${inspect.htmlUrl}/blob/${encodeURIComponent(inspect.defaultBranch)}/${selectedFilePath}`,
                      )
                    }
                  />
                </div>
              ) : null}
            </div>
          </div>

          {/* Scrollable Content Area: flex-col guarantees .pj-pane-scroll always scrolls smoothly */}
          <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
            {detailTab === "readme" ? (
              <div className="pj-pane-scroll px-6 py-5" data-github-explore-readme>
                <div className="mx-auto max-w-4xl">
                  {inspect.readme ? (
                    <Markdown
                      text={inspect.readme}
                      allowRemoteImages
                      imageBaseUrl={rawImageBase}
                      onLink={url => void githubActions.open(url)}
                      onCopyCode={async text => {
                        const ok = await copyText(text);
                        if (ok) toast.show("已复制代码");
                        return ok;
                      }}
                    />
                  ) : (
                    <EmptyState
                      message="该仓库没有 README，可切换到「目录与源码」直接预览文件。"
                      action={
                        <Button variant="secondary" size="compact" leadingIcon={IconCode} onClick={() => setDetailTab("files")}>
                          {"查看目录与源码"}
                        </Button>
                      }
                    />
                  )}
                </div>
              </div>
            ) : (
              <SplitPane
                direction="horizontal"
                initialSize={248}
                minFirst={196}
                minSecond={320}
                storageKey="qd.projects.explore.tree.v2"
                ariaLabel="调整远程仓库目录树与源码阅读宽度"
                first={
                  <div className="flex h-full min-h-0 flex-col bg-surface-1">
                    <div className="p-2 pb-1.5">
                      <SearchField
                        variant="filled"
                        value={treeQuery}
                        onChange={setTreeQuery}
                        placeholder="过滤目录或文件名…"
                        aria-label="过滤远程仓库目录树"
                      />
                    </div>
                    <div className="pj-pane-scroll flex flex-col gap-0.5 px-2 pb-2.5">
                      {inspect.truncatedTree ? (
                        <div className="px-2 pb-1 text-micro text-muted-foreground">
                          {"显示前 500 个条目"}
                        </div>
                      ) : null}
                      {filteredTree.length ? (
                        filteredTree.map(node => (
                          <RemoteTreeItem
                            key={node.path}
                            node={node}
                            level={0}
                            expanded={expandedDirs}
                            forceOpen={Boolean(treeQuery.trim())}
                            selectedPath={selectedFilePath}
                            onToggle={toggleDir}
                            onSelectFile={path => void openRemoteFile(path)}
                          />
                        ))
                      ) : (
                        <EmptyState message={treeQuery.trim() ? "没有匹配的文件。" : "仓库暂未返回目录树。"} />
                      )}
                    </div>
                  </div>
                }
                second={
                  <div className="pj-pane-scroll p-4">
                    {!selectedFilePath ? (
                      <EmptyState
                        message="从左侧目录树选择任意文件即可在线阅读源码或配置。"
                        action={
                          inspect.readme ? (
                            <Button variant="ghost" size="compact" leadingIcon={IconBook} onClick={() => setDetailTab("readme")}>
                              {"返回 README 概览"}
                            </Button>
                          ) : null
                        }
                      />
                    ) : fileLoading ? (
                      <EmptyState message="正在读取远程文件内容…" />
                    ) : fileError ? (
                      <Banner tone="error">{fileError}</Banner>
                    ) : remoteFile ? (
                      <div className="flex flex-col gap-3">
                        <div className="flex items-center justify-between gap-2">
                          <code className="truncate font-mono text-caption text-foreground">{remoteFile.path}</code>
                          <div className="flex shrink-0 items-center gap-1.5">
                            <CopyButton
                              size="compact"
                              label="复制内容"
                              onCopy={async () => {
                                const ok = await copyText(remoteFile.content);
                                if (ok) toast.show("已复制文件内容");
                                return ok;
                              }}
                            />
                            <Button
                              variant="ghost"
                              size="compact"
                              onClick={() => setDetailTab("readme")}
                            >
                              {"README"}
                            </Button>
                          </div>
                        </div>
                        {isMarkdownFile ? (
                          <Markdown
                            text={remoteFile.content}
                            allowRemoteImages
                            imageBaseUrl={rawImageBase}
                            onLink={url => void githubActions.open(url)}
                            onCopyCode={copyText}
                          />
                        ) : (
                          <CodeBlock text={remoteFile.content} aria-label={remoteFile.path} />
                        )}
                      </div>
                    ) : null}
                  </div>
                }
              />
            )}
          </div>
        </Appear>
      )}
    </div>
  );

  return (
    <div className="pj-subpage" data-project-github-explore>
      {/* Clean Search Strip: Language Select uses size="compact" with natural width so it NEVER overlaps Sort */}
      <div className="pj-strip flex flex-col gap-2">
        <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            {items.length > 0 ? (
              <IconButton
                icon={resultsOpen ? IconLayoutSidebarLeftCollapse : IconLayoutSidebarLeftExpand}
                size="compact"
                label={resultsOpen ? "收起搜索结果列表" : "展开搜索结果列表"}
                onClick={() => setResultsOpen(open => !open)}
              />
            ) : null}
            <div
              className="min-w-44 flex-1 max-w-xl"
              onKeyDown={e => {
                if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                  e.preventDefault();
                  void runSearch(query, sort, langFilter);
                }
              }}
            >
              <SearchField
                variant="filled"
                value={query}
                onChange={setQuery}
                placeholder="搜索 GitHub 项目，或粘贴 owner/repo / 仓库链接后回车…"
                aria-label="搜索 GitHub 远程仓库"
              />
            </div>
            <div className="shrink-0" data-github-explore-lang>
              <Select
                size="compact"
                aria-label="按编程语言筛选"
                value={langFilter}
                onChange={next => {
                  setLangFilter(next);
                  const hasLang = next !== "all";
                  if (query.trim() || submittedQuery || hasLang) {
                    void runSearch(query.trim() || (submittedQuery.startsWith("language:") ? "" : submittedQuery), sort, next);
                  }
                }}
                options={LANGUAGE_OPTIONS}
              />
            </div>
            <Button
              variant="primary"
              size="compact"
              leadingIcon={IconSearch}
              loading={searching}
              disabled={!query.trim() && langFilter === "all"}
              onClick={() => void runSearch(query, sort, langFilter)}
            >
              {"搜索"}
            </Button>
          </div>
          <div className="flex shrink-0 flex-wrap items-center gap-2" data-github-explore-sort>
            <Segmented
              size="compact"
              value={sort}
              onChange={next => {
                setSort(next);
                if (submittedQuery || langFilter !== "all") {
                  void runSearch(query.trim() || (submittedQuery.startsWith("language:") ? "" : submittedQuery), next, langFilter);
                }
              }}
              items={SORT_ITEMS}
              aria-label="搜索结果排序"
            />
            {!ghConnected ? (
              <Button
                variant="ghost"
                size="compact"
                onClick={() => window.settingsUi?.openSection("account")}
              >
                {"连接 GitHub"}
              </Button>
            ) : null}
          </div>
        </div>
        {searchError ? <Banner tone="error">{searchError}</Banner> : null}
      </div>

      {/* Main Content Area */}
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {!hasWorkspace ? (
          <div className="pj-pane-scroll flex flex-col items-center justify-center gap-5 p-8 text-center">
            <div className="flex flex-col items-center gap-2">
              <IconBrandGithub size={28} className="text-muted-foreground" aria-hidden="true" />
              <h2 className="text-subtitle font-semibold text-foreground">{"远程探索 GitHub 项目"}</h2>
              <p className="max-w-md text-caption text-muted-foreground">
                {"输入关键词、选择编程语言或直接粘贴 owner/repo，即可查看图文 README、语言分布与源码结构，确认后一键克隆导入本地。"}
              </p>
            </div>
            {history.length > 0 ? (
              <div className="flex max-w-lg flex-wrap items-center justify-center gap-1.5 text-micro text-muted-foreground" data-github-explore-history>
                <span>{"最近搜索："}</span>
                {history.map(h => (
                  <button
                    key={h}
                    type="button"
                    onClick={() => {
                      setQuery(h);
                      void runSearch(h, sort, langFilter);
                    }}
                    className="pj-chip-btn rounded-lg bg-surface-1 px-2 py-0.5 text-foreground"
                  >
                    {h}
                  </button>
                ))}
              </div>
            ) : null}
            {bookmarks.length > 0 ? (
              <div className="flex w-full max-w-xl flex-col gap-2 pt-2 text-left">
                <div className="text-micro font-semibold text-muted-foreground">{"已收藏仓库"}</div>
                <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                  {bookmarks.map(b => (
                    <div
                      key={b.fullName}
                      className="flex min-w-0 items-center justify-between gap-2 rounded-xl bg-surface-1 px-3 py-2 text-caption"
                    >
                      <button
                        type="button"
                        onClick={() => {
                          setSelectedFullName(b.fullName);
                          setResultsOpen(false);
                        }}
                        className="flex min-w-0 flex-1 cursor-pointer flex-col text-left outline-none"
                      >
                        <span className="truncate font-medium text-foreground">{b.fullName}</span>
                        <span className="truncate text-micro text-muted-foreground tabular-nums">
                          {[b.language, `★ ${formatCompactCount(b.stars)}`, b.description].filter(Boolean).join(" · ")}
                        </span>
                      </button>
                      <IconButton
                        icon={IconX}
                        size="compact"
                        label={`移除收藏 ${b.fullName}`}
                        onClick={() => toggleBookmark(b)}
                      />
                    </div>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
        ) : resultsOpen && items.length > 0 ? (
          <SplitPane
            direction="horizontal"
            initialSize={252}
            minFirst={204}
            minSecond={440}
            storageKey="qd.projects.explore.list.v2"
            ariaLabel="调整远程搜索结果列表与项目详情宽度"
            first={
              <div className="pj-pane-scroll flex flex-col gap-1.5 bg-surface-1 p-2" data-github-explore-results>
                <div className="flex items-center justify-between px-1.5 text-micro text-muted-foreground tabular-nums">
                  <span>{totalCount !== null ? `找到 ${totalCount.toLocaleString()} 个` : "搜索结果"}</span>
                  <span>{`前 ${items.length} 个`}</span>
                </div>
                <div className="flex flex-col gap-0.5" role="listbox" aria-label="GitHub 搜索结果">
                  {items.map(repo => (
                    <SideRow
                      key={repo.fullName}
                      selected={selectedFullName === repo.fullName}
                      onClick={() => setSelectedFullName(repo.fullName)}
                      tail={"★ " + formatCompactCount(repo.stargazersCount)}
                      below={
                        <span className="flex min-w-0 flex-col gap-0.5 pt-0.5">
                          {repo.description ? (
                            <span className="line-clamp-2 text-micro text-muted-foreground">{repo.description}</span>
                          ) : null}
                          <span className="flex items-center gap-2 text-micro text-muted-foreground tabular-nums">
                            {repo.language ? <span>{repo.language}</span> : null}
                            {repo.license ? <span>{repo.license}</span> : null}
                            {repo.pushedAt ? <span>{formatDate(repo.pushedAt)}</span> : null}
                          </span>
                        </span>
                      }
                      title={repo.fullName}
                    >
                      <Marquee text={repo.fullName} className="font-medium" />
                    </SideRow>
                  ))}
                </div>
              </div>
            }
            second={renderDetailPane()}
          />
        ) : searching && !inspect ? (
          <div className="flex h-full items-center justify-center p-6">
            <EmptyState message="正在搜索 GitHub 仓库…" />
          </div>
        ) : !items.length && !selectedFullName ? (
          <div className="flex h-full items-center justify-center p-6">
            <EmptyState message="没有匹配的仓库，请尝试更宽泛的关键词或直接输入 owner/repo。" />
          </div>
        ) : (
          renderDetailPane()
        )}
      </div>
    </div>
  );
}
