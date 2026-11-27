import { Activity as ReactActivity, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconAlertTriangle,
  IconChartBar,
  IconChevronDown,
  IconFileCode,
  IconFileText,
  IconFolder,
  IconGitBranch,
  IconGitCommit,
  IconGitFork,
  IconGitMerge,
  IconPlus,
  IconRefresh,
  IconSearch,
  IconTrash,
} from "@tabler/icons-react";
import {
  AgentMark,
  Banner,
  Button,
  Disclosure,
  EmptyState,
  Form,
  IconButton,
  Marquee,
  SearchField,
  Select,
  Sheet,
  SideRow,
  SplitPane,
  TextField,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  normalizePathKey,
  projectErrorMessage,
  projectNavigation,
  useProjectSelection,
  useSessionsHost,
  type GitState,
  type ProjectOverview,
} from "@ui/data";
import { usePageStages } from "@ui/data/page-stages";
import { useGithub } from "@ui/data/github-host";
import { OverviewTab } from "./overview-tab";
import { GitTab, type GitSubView } from "./git-tab";
import { GithubTab } from "./github-tab";
import { GithubExploreTab } from "./github-explore";
import { SessionsBudgetTab } from "./sessions-budget-tab";

function matchWorktreeSessions(wtPath: string, sessions: readonly { cwd: string | null; agent: string }[]) {
  const key = normalizePathKey(wtPath);
  if (!key) return [];
  return sessions.filter(s => {
    const sk = normalizePathKey(s.cwd);
    return Boolean(sk) && (sk === key || sk.startsWith(key + "/"));
  });
}

export function ProjectsPage() {
  const { active } = usePageStages("projects", 1);
  const bridge = getProjectBridge();
  const sel = useProjectSelection();
  const { state: ghAccount } = useGithub();
  const sessionsHost = useSessionsHost();
  const allSessions = (sessionsHost.get().all ?? sessionsHost.get().list)?.sessions ?? [];

  const [switcherOpen, setSwitcherOpen] = useState(false);
  const [projectQuery, setProjectQuery] = useState("");
  const [railQuery, setRailQuery] = useState("");
  const switcherRef = useRef<HTMLDivElement>(null);

  const [overview, setOverview] = useState<ProjectOverview | null>(null);
  const [overviewLoading, setOverviewLoading] = useState(false);
  const [overviewError, setOverviewError] = useState("");

  const [git, setGit] = useState<GitState | null>(null);
  const [gitLoading, setGitLoading] = useState(false);
  const [gitError, setGitError] = useState("");
  const [gitSubView, setGitSubView] = useState<GitSubView>("graph");
  const [worktreeId, setWorktreeId] = useState<string | null>(null);
  const [branchFilter, setBranchFilter] = useState<string | null>(null);
  const [gitQuery, setGitQuery] = useState("");
  const [fetching, setFetching] = useState(false);

  const [createWtOpen, setCreateWtOpen] = useState(false);
  const [newBranch, setNewBranch] = useState("");
  const [newBaseBranch, setNewBaseBranch] = useState("");
  const [newDirSuffix, setNewDirSuffix] = useState("");
  const [creatingWt, setCreatingWt] = useState(false);

  const wtRef = useRef(worktreeId);
  wtRef.current = worktreeId;
  const branchRef = useRef(branchFilter);
  branchRef.current = branchFilter;
  const queryRef = useRef(gitQuery);
  queryRef.current = gitQuery;
  const loadSeqRef = useRef(0);
  const prevProjectIdRef = useRef<string | null>(null);
  const projectCacheRef = useRef(new Map<string, { overview: ProjectOverview | null; git: GitState | null }>());

  useEffect(() => {
    if (!active) return;
    void sessionsHost.ensure("all");
    void projectNavigation.refreshList();
  }, [active, sessionsHost]);

  useEffect(() => {
    if (!active) setSwitcherOpen(false);
  }, [active]);

  useEffect(() => {
    if (!switcherOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!switcherRef.current?.contains(e.target as Node)) setSwitcherOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setSwitcherOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [switcherOpen]);

  const selectedProject = useMemo(
    () => sel.projects.find(p => p.id === sel.selectedId) ?? sel.projects[0] ?? null,
    [sel.projects, sel.selectedId],
  );

  const loadOverviewOnly = useCallback(async (projectId: string) => {
    if (!bridge) return;
    setOverviewLoading(true);
    setOverviewError("");
    const ovReply = await bridge.overview(projectId);
    setOverviewLoading(false);
    if (ovReply.ok) {
      setOverview(ovReply.overview);
      const prev = projectCacheRef.current.get(projectId);
      projectCacheRef.current.set(projectId, { overview: ovReply.overview, git: prev?.git ?? null });
    } else {
      setOverviewError(projectErrorMessage(ovReply.error));
    }
  }, [bridge]);

  const loadGitOnly = useCallback(async (
    projectId: string,
    opts?: { wtId?: string | null; br?: string | null; q?: string },
  ) => {
    if (!bridge) return;
    const nextWt = opts && "wtId" in opts ? (opts.wtId ?? null) : wtRef.current;
    const nextBr = opts && "br" in opts ? (opts.br ?? null) : branchRef.current;
    const nextQ = opts && "q" in opts ? (opts.q ?? "") : queryRef.current;
    setGitLoading(true);
    setGitError("");
    const reply = await bridge.gitState(projectId, {
      worktreeId: nextWt,
      branch: nextBr,
      query: nextQ || null,
      limit: 120,
    });
    setGitLoading(false);
    if (!reply.ok) {
      setGitError(projectErrorMessage(reply.error));
      return;
    }
    setGit(reply.git);
    projectNavigation.setActiveGit(reply.git);
    const prev = projectCacheRef.current.get(projectId);
    projectCacheRef.current.set(projectId, { overview: prev?.overview ?? null, git: reply.git });
    if (reply.git.activeWorktreeId && nextWt !== reply.git.activeWorktreeId) {
      setWorktreeId(reply.git.activeWorktreeId);
    }
    if (reply.git.baseBranch) {
      setNewBaseBranch(prevBr => prevBr || reply.git.baseBranch || "");
    }
  }, [bridge]);

  const selectedProjectId = selectedProject?.id ?? null;

  useEffect(() => {
    if (!active || !selectedProjectId || !bridge) return;
    const reqSeq = ++loadSeqRef.current;
    const isSwitch = prevProjectIdRef.current !== selectedProjectId;
    prevProjectIdRef.current = selectedProjectId;

    const initialWt = sel.focusWorktreeId ?? (isSwitch ? null : wtRef.current);
    if (isSwitch || sel.focusWorktreeId) {
      setWorktreeId(initialWt);
      setBranchFilter(null);
      setGitQuery("");
      setNewBaseBranch("");
    }
    if (sel.focusCommitHash) setGitSubView("graph");

    if (isSwitch) {
      const cached = projectCacheRef.current.get(selectedProjectId);
      setOverview(cached?.overview ?? null);
      setGit(cached?.git ?? null);
      if (cached?.git) projectNavigation.setActiveGit(cached.git);
    }
    setOverviewError("");
    setOverviewLoading(true);
    setGitError("");
    setGitLoading(true);

    void bridge.overview(selectedProjectId).then(ovReply => {
      if (loadSeqRef.current !== reqSeq) return;
      setOverviewLoading(false);
      if (ovReply.ok) {
        setOverview(ovReply.overview);
        const prevCache = projectCacheRef.current.get(selectedProjectId);
        projectCacheRef.current.set(selectedProjectId, {
          overview: ovReply.overview,
          git: prevCache?.git ?? null,
        });
      } else {
        if (isSwitch) setOverview(null);
        setOverviewError(projectErrorMessage(ovReply.error));
      }
    });

    void bridge.gitState(selectedProjectId, { worktreeId: initialWt, limit: 120 }).then(gitReply => {
      if (loadSeqRef.current !== reqSeq) return;
      setGitLoading(false);
      if (gitReply.ok) {
        setGit(gitReply.git);
        projectNavigation.setActiveGit(gitReply.git);
        if (gitReply.git.activeWorktreeId) setWorktreeId(gitReply.git.activeWorktreeId);
        if (gitReply.git.baseBranch) setNewBaseBranch(gitReply.git.baseBranch);
        const prevCache = projectCacheRef.current.get(selectedProjectId);
        projectCacheRef.current.set(selectedProjectId, {
          overview: prevCache?.overview ?? null,
          git: gitReply.git,
        });
      } else {
        if (isSwitch) {
          setGit(null);
          projectNavigation.setActiveGit(null);
        }
        setGitError(projectErrorMessage(gitReply.error));
      }
    });
  }, [active, selectedProjectId, sel.seq, sel.focusWorktreeId, sel.focusCommitHash, bridge]);

  const filteredProjects = useMemo(() => {
    const q = projectQuery.trim().toLowerCase();
    if (!q) return sel.projects;
    return sel.projects.filter(p =>
      p.name.toLowerCase().includes(q) ||
      p.root.toLowerCase().includes(q) ||
      (p.branch ?? "").toLowerCase().includes(q) ||
      (p.remoteRepo ?? "").toLowerCase().includes(q),
    );
  }, [sel.projects, projectQuery]);

  const agentsForProject = useCallback((worktreePaths: string[]) => {
    const roots = worktreePaths.map(normalizePathKey).filter(Boolean);
    if (!roots.length) return [];
    const seen = new Set<string>();
    for (const s of allSessions) {
      const ck = normalizePathKey(s.cwd);
      if (ck && roots.some(r => ck === r || ck.startsWith(r + "/"))) {
        seen.add(s.agent);
      }
    }
    return [...seen].slice(0, 4);
  }, [allSessions]);

  const activeWorktree = useMemo(
    () => git?.worktrees.find(w => w.id === (worktreeId ?? git.activeWorktreeId)) ?? git?.worktrees[0] ?? null,
    [git, worktreeId],
  );

  const railNeedle = railQuery.trim().toLowerCase();
  const visibleWorktrees = useMemo(() => {
    const list = git?.worktrees ?? [];
    if (!railNeedle) return list;
    return list.filter(w => w.name.toLowerCase().includes(railNeedle) || (w.branch ?? "").toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const localBranches = useMemo(() => {
    const list = (git?.branches ?? []).filter(b => !b.remote);
    if (!railNeedle) return list;
    return list.filter(b => b.shortName.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const remoteBranches = useMemo(() => {
    const list = (git?.branches ?? []).filter(b => b.remote);
    if (!railNeedle) return list;
    return list.filter(b => b.shortName.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const visibleTags = useMemo(() => {
    const list = git?.tags ?? [];
    if (!railNeedle) return list;
    return list.filter(t => t.name.toLowerCase().includes(railNeedle));
  }, [git, railNeedle]);

  const conflictCount = git?.conflicts.length ?? selectedProject?.conflictCount ?? 0;
  const dirtyCount = git?.changes.length ?? selectedProject?.dirtyCount ?? 0;

  const handleFetch = async () => {
    if (!bridge || !selectedProject) return;
    setFetching(true);
    const reply = await bridge.gitFetch(selectedProject.id);
    setFetching(false);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    toast.show("已同步远程仓库状态");
    await loadGitOnly(selectedProject.id);
  };

  const handleCreateWorktree = async () => {
    if (!bridge || !selectedProject || !newBranch.trim()) return;
    setCreatingWt(true);
    const reply = await bridge.worktreeCreate(selectedProject.id, {
      branch: newBranch.trim(),
      baseBranch: newBaseBranch || git?.baseBranch || null,
      dirName: newDirSuffix.trim() || null,
    });
    setCreatingWt(false);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    toast.show("已创建工作树：" + reply.worktreePath);
    setCreateWtOpen(false);
    setNewBranch("");
    setNewDirSuffix("");
    await loadGitOnly(selectedProject.id);
    void projectNavigation.refreshList();
  };

  const openGitView = (view: GitSubView) => {
    setGitSubView(view);
    projectNavigation.setTab("git");
  };

  const navItems: {
    key: string;
    label: string;
    selected: boolean;
    icon: typeof IconFileText;
    tail?: string;
    onClick: () => void;
  }[] = [
    {
      key: "explore",
      label: "搜索 GitHub 项目",
      selected: sel.tab === "explore",
      icon: IconSearch,
      onClick: () => projectNavigation.setTab("explore"),
    },
    {
      key: "overview",
      label: "概览与文档",
      selected: sel.tab === "overview",
      icon: IconFileText,
      tail: overview ? String(overview.docs.length) : undefined,
      onClick: () => projectNavigation.setTab("overview"),
    },
    {
      key: "graph",
      label: "Commit 树",
      selected: sel.tab === "git" && gitSubView === "graph",
      icon: IconGitCommit,
      tail: git?.isGit ? String(git.commits.length) : undefined,
      onClick: () => openGitView("graph"),
    },
    {
      key: "changes",
      label: "工作区变更",
      selected: sel.tab === "git" && gitSubView === "changes",
      icon: IconFileCode,
      tail: git?.isGit ? String(dirtyCount) : undefined,
      onClick: () => openGitView("changes"),
    },
    {
      key: "worktrees",
      label: "Worktree 与冲突",
      selected: sel.tab === "git" && gitSubView === "worktrees",
      icon: IconGitFork,
      tail: git?.isGit ? (conflictCount ? `${git.worktrees.length} · ⚠${conflictCount}` : String(git.worktrees.length)) : undefined,
      onClick: () => openGitView("worktrees"),
    },
    {
      key: "github",
      label: "GitHub",
      selected: sel.tab === "github",
      icon: IconGitMerge,
      tail: ghAccount.connection.status === "connected" && ghAccount.repoCatalog ? String(ghAccount.repoCatalog.length) : undefined,
      onClick: () => projectNavigation.setTab("github"),
    },
    {
      key: "sessions",
      label: "会话与预算",
      selected: sel.tab === "sessions",
      icon: IconChartBar,
      onClick: () => projectNavigation.setTab("sessions"),
    },
  ];

  const reloadSelectedGit = async (opts?: { wtId?: string | null; br?: string | null; q?: string }) => {
    if (!selectedProject) return;
    await loadGitOnly(selectedProject.id, opts);
  };

  return (
    <ReactActivity mode={active ? "visible" : "hidden"}>
      <div className="pj-workbench" data-projects-page>
        <header className="pj-topbar" aria-label="项目工作台工具栏">
          <div className="flex min-w-0 flex-1 items-center gap-2">
            <div ref={switcherRef} className="relative min-w-0 shrink-0">
              <button
                type="button"
                className="pj-switcher-trigger"
                aria-expanded={switcherOpen}
                aria-haspopup="listbox"
                data-project-switcher
                onClick={() => setSwitcherOpen(open => !open)}
                title={selectedProject?.root ?? "选择或添加本地项目"}
              >
                {conflictCount > 0 ? (
                  <IconAlertTriangle size={14} className="shrink-0 text-destructive" aria-hidden="true" />
                ) : (
                  <IconGitFork size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                )}
                <span className="min-w-0 truncate font-semibold text-foreground">
                  {selectedProject ? selectedProject.name : sel.loading ? "发现项目中…" : "选择项目"}
                </span>
                {selectedProject && selectedProject.worktreeCount > 1 ? (
                  <span className="pj-pill pj-pill-neutral shrink-0">{"WT " + selectedProject.worktreeCount}</span>
                ) : null}
                <IconChevronDown size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
              </button>

              {switcherOpen ? (
                <div className="pj-switcher-panel" role="dialog" aria-label="切换本地项目">
                  <div className="p-2">
                    <SearchField
                      value={projectQuery}
                      onChange={setProjectQuery}
                      placeholder="筛选项目 / 分支 / 路径…"
                      variant="filled"
                      aria-label="筛选项目"
                    />
                  </div>
                  <div className="pj-switcher-list" data-project-sidebar-list role="listbox" aria-label="项目列表">
                    {filteredProjects.map(project => {
                      const isSelected = selectedProject?.id === project.id;
                      const agents = agentsForProject([project.root, ...project.worktreePaths]);
                      return (
                        <SideRow
                          key={project.id}
                          selected={isSelected}
                          onClick={() => {
                            projectNavigation.selectProject(project.id);
                            setSwitcherOpen(false);
                          }}
                          attributes={{ "data-project-nav": project.id }}
                          lead={
                            project.conflictCount > 0 ? (
                              <IconAlertTriangle size={14} className="text-destructive" aria-label={project.conflictCount + " 项冲突风险"} />
                            ) : (
                              <IconGitFork size={14} className="text-muted-foreground" aria-hidden="true" />
                            )
                          }
                          tail={project.worktreeCount > 1 ? `WT ${project.worktreeCount}` : project.dirtyCount ? `${project.dirtyCount}改` : undefined}
                           below={
                            <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-micro text-muted-foreground">
                              <Marquee text={project.branch || (project.isGit ? "Git" : "目录")} className="min-w-0 flex-1" />
                              {agents.map(ag => <AgentMark key={ag} agent={ag} variant="icon" size={16} />)}
                            </span>
                          }
                          actions={
                            <span className="flex items-center gap-0.5">
                              <IconButton
                                icon={IconFolder}
                                label={"打开 " + project.name + " 目录"}
                                size="compact"
                                onClick={() => void bridge?.openFolder(project.id)}
                              />
                              {project.source !== "session" ? (
                                <IconButton
                                  icon={IconTrash}
                                  label={"从列表移除 " + project.name}
                                  size="compact"
                                  onClick={() => void projectNavigation.removeProject(project.id)}
                                />
                              ) : null}
                            </span>
                          }
                          title={project.root}
                        >
                          <Marquee text={project.name} className="font-medium" />
                        </SideRow>
                      );
                    })}
                    {!filteredProjects.length ? <EmptyState message="没有匹配的项目。" /> : null}
                  </div>
                  <div className="flex items-center justify-between gap-2 bg-surface-1 px-2.5 py-2">
                    <Button
                      variant="secondary"
                      size="compact"
                      leadingIcon={IconPlus}
                      disabled={!bridge}
                      onClick={() => {
                        setSwitcherOpen(false);
                        void projectNavigation.addProject();
                      }}
                    >
                      {"添加本地项目"}
                    </Button>
                    <div className="flex items-center gap-1.5">
                      <span className="text-micro text-muted-foreground tabular-nums">{sel.projects.length + " 个项目"}</span>
                      <Button
                        variant="ghost"
                        size="compact"
                        leadingIcon={IconRefresh}
                        onClick={() => void projectNavigation.refreshList()}
                      >
                        {"重新发现"}
                      </Button>
                    </div>
                  </div>
                </div>
              ) : null}
            </div>

            {selectedProject?.isGit && git?.worktrees?.length ? (
              <div className="pj-wt-select min-w-0">
                <Select
                  size="compact"
                  aria-label="选择活动 Worktree"
                  value={activeWorktree?.id ?? git.worktrees[0].id}
                  onChange={nextId => {
                    setWorktreeId(nextId);
                    void loadGitOnly(selectedProject.id, { wtId: nextId });
                  }}
                  options={git.worktrees.map(wt => ({
                    value: wt.id,
                    label: `${wt.name}${wt.branch ? ` (${wt.branch})` : " (detached)"}${wt.dirtyFiles.length ? ` · ${wt.dirtyFiles.length}改` : ""}`,
                  }))}
                />
              </div>
            ) : null}

            {selectedProject?.isGit && activeWorktree && (activeWorktree.ahead > 0 || activeWorktree.behind > 0) ? (
              <span className="pj-pill pj-pill-neutral pj-top-extra shrink-0 tabular-nums">
                {"↑" + activeWorktree.ahead + " ↓" + activeWorktree.behind}
              </span>
            ) : null}

            {selectedProject?.isGit && conflictCount > 0 ? (
              <button
                type="button"
                data-project-conflict-pill
                className="pj-pill pj-pill-error shrink-0 cursor-pointer"
                onClick={() => openGitView("worktrees")}
                title="查看多 Agent Worktree 冲突检测矩阵"
              >
                <IconAlertTriangle size={12} aria-hidden="true" />
                <span>{conflictCount + " 冲突"}</span>
              </button>
            ) : null}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            {selectedProject?.isGit ? (
              <>
                <Button
                  variant="secondary"
                  size="compact"
                  leadingIcon={IconRefresh}
                  loading={fetching}
                  onClick={() => void handleFetch()}
                >
                  {"Fetch"}
                </Button>
                <Button
                  variant="primary"
                  size="compact"
                  leadingIcon={IconPlus}
                  onClick={() => setCreateWtOpen(true)}
                >
                  <span className="pj-wt-btn-label">{"新建 Worktree"}</span>
                </Button>
              </>
            ) : (
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconPlus}
                disabled={!bridge}
                onClick={() => void projectNavigation.addProject()}
              >
                {"添加项目"}
              </Button>
            )}
            {selectedProject ? (
              <IconButton
                icon={IconFolder}
                label={"打开 " + selectedProject.name + " 目录"}
                size="compact"
                onClick={() => void bridge?.openFolder(selectedProject.id, activeWorktree?.id)}
              />
            ) : null}
            <span className="shrink-0">
              <IconButton
                icon={IconRefresh}
                label="刷新项目列表"
                size="compact"
                loading={sel.loading}
                onClick={() => void projectNavigation.refreshList()}
              />
            </span>
          </div>
        </header>

        {sel.error ? (
          <div className="px-3 pt-2">
            <Banner tone="error">{sel.error}</Banner>
          </div>
        ) : null}

        <div className="pj-workbench-body">
          <SplitPane
            direction="horizontal"
            initialSize={244}
            minFirst={204}
            minSecond={440}
            storageKey="qd.projects.rail.v1"
            ariaLabel="调整左侧项目导航与工作区宽度"
            first={
              <aside className="pj-rail overflow-hidden" aria-label="项目功能与分支导航" data-projects-rail>
                <div className="pj-nav-list shrink-0" role="tablist" aria-label="项目工作台视图">
                  {navItems.map(item => {
                    const Icon = item.icon;
                    return (
                      <button
                        key={item.key}
                        type="button"
                        role="tab"
                        aria-selected={item.selected}
                        data-selected={item.selected ? "true" : undefined}
                        className="pj-nav-item"
                        onClick={item.onClick}
                      >
                        <Icon size={15} className="shrink-0" aria-hidden="true" />
                        <span className="min-w-0 flex-1 truncate text-left">{item.label}</span>
                        {item.tail ? (
                          <span className="shrink-0 font-mono text-micro text-muted-foreground tabular-nums">{item.tail}</span>
                        ) : null}
                      </button>
                    );
                  })}
                </div>

                {selectedProject?.isGit && !git && gitLoading ? (
                  <div className="pj-skeleton" aria-busy="true" aria-label="正在加载 Worktree 与分支列表">
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-bar" />
                  </div>
                ) : null}

                {selectedProject?.isGit && git?.isGit ? (
                  <div className="pj-rail-git min-h-0 flex-1 overflow-y-auto overflow-x-hidden overscroll-contain" data-projects-rail-git>
                    <div className="pj-rail-search">
                      <SearchField
                        value={railQuery}
                        onChange={setRailQuery}
                        placeholder="筛选 Worktree / 分支…"
                        variant="filled"
                        aria-label="筛选分支与工作树"
                      />
                    </div>

                    <Disclosure
                      defaultOpen
                      summary={<span className="text-micro font-semibold text-muted-foreground">{"并行 Worktrees (" + visibleWorktrees.length + ")"}</span>}
                    >
                      <div className="flex flex-col gap-0.5">
                        {visibleWorktrees.map(wt => {
                          const wtSessions = matchWorktreeSessions(wt.path, allSessions);
                          const uniqueAgents = [...new Set(wtSessions.map(s => s.agent))].slice(0, 3);
                          const wtConflict = git.conflicts.some(c => c.worktreeIds.includes(wt.id));
                          return (
                            <SideRow
                              key={wt.id}
                              selected={activeWorktree?.id === wt.id}
                              onClick={() => {
                                setWorktreeId(wt.id);
                                if (sel.tab !== "git") projectNavigation.setTab("git");
                                void loadGitOnly(selectedProject.id, { wtId: wt.id });
                              }}
                              lead={<IconGitFork size={13} className={wtConflict ? "text-destructive" : "text-muted-foreground"} aria-hidden="true" />}
                              tail={wt.dirtyFiles.length ? String(wt.dirtyFiles.length) : undefined}
                                below={
                                  <span className="flex min-w-0 items-center gap-1.5 pt-0.5 text-micro text-muted-foreground">
                                    <span className="min-w-0 flex-1 truncate" title={wt.branch || "(detached)"}>{wt.branch || "(detached)"}</span>
                                    {uniqueAgents.length ? (
                                      <span className="flex shrink-0 items-center gap-0.5">
                                        {uniqueAgents.map(ag => (
                                          <AgentMark key={ag} agent={ag} variant="icon" size={16} />
                                        ))}
                                      </span>
                                    ) : null}
                                  </span>
                                }
                                title={wt.path}
                              >
                                <span className="block truncate">{wt.isMain ? `${wt.name} (主)` : wt.name}</span>
                              </SideRow>
                          );
                        })}
                      </div>
                    </Disclosure>

                    <Disclosure
                      defaultOpen
                      summary={<span className="text-micro font-semibold text-muted-foreground">{"本地分支 (" + localBranches.length + ")"}</span>}
                    >
                      <div className="flex flex-col gap-0.5">
                        <SideRow
                          selected={branchFilter === null}
                          onClick={() => {
                            setBranchFilter(null);
                            openGitView("graph");
                            void loadGitOnly(selectedProject.id, { br: null });
                          }}
                        >
                          {"全部分支"}
                        </SideRow>
                        {localBranches.map(br => (
                          <SideRow
                            key={br.name}
                            selected={branchFilter === br.shortName}
                            onClick={() => {
                              setBranchFilter(br.shortName);
                              openGitView("graph");
                              void loadGitOnly(selectedProject.id, { br: br.shortName });
                            }}
                            lead={<IconGitBranch size={13} aria-hidden="true" />}
                            tail={br.ahead || br.behind ? `↑${br.ahead}↓${br.behind}` : undefined}
                            title={br.shortName}
                          >
                            <Marquee text={br.shortName} />
                          </SideRow>
                        ))}
                      </div>
                    </Disclosure>

                    {remoteBranches.length ? (
                      <Disclosure summary={<span className="text-micro font-semibold text-muted-foreground">{"远程分支 (" + remoteBranches.length + ")"}</span>}>
                        <div className="flex flex-col gap-0.5">
                          {remoteBranches.slice(0, 40).map(br => (
                            <SideRow
                              key={br.name}
                              selected={branchFilter === br.shortName}
                              onClick={() => {
                                setBranchFilter(br.shortName);
                                openGitView("graph");
                                void loadGitOnly(selectedProject.id, { br: br.shortName });
                              }}
                              title={br.shortName}
                            >
                              <Marquee text={br.shortName} />
                            </SideRow>
                          ))}
                        </div>
                      </Disclosure>
                    ) : null}

                    {visibleTags.length ? (
                      <Disclosure summary={<span className="text-micro font-semibold text-muted-foreground">{"Tags (" + visibleTags.length + ")"}</span>}>
                        <div className="flex flex-col gap-0.5">
                          {visibleTags.slice(0, 30).map(t => (
                            <SideRow
                              key={t.name}
                              selected={branchFilter === t.name}
                              onClick={() => {
                                setBranchFilter(t.name);
                                openGitView("graph");
                                void loadGitOnly(selectedProject.id, { br: t.name });
                              }}
                              title={t.name}
                            >
                              <Marquee text={t.name} />
                            </SideRow>
                          ))}
                        </div>
                      </Disclosure>
                    ) : null}
                  </div>
                ) : null}
              </aside>
            }
            second={
              <div className="pj-workspace">
                {sel.tab === "explore" ? (
                  <GithubExploreTab />
                ) : sel.tab === "sessions" ? (
                  <SessionsBudgetTab project={selectedProject} git={git} />
                ) : sel.tab === "github" ? (
                  <GithubTab
                    project={selectedProject}
                    git={git}
                    onJumpCommit={sha => {
                      if (!selectedProject) return;
                      setGitSubView("graph");
                      projectNavigation.focusProject({
                        projectId: selectedProject.id,
                        tab: "git",
                        commitHash: sha,
                      });
                    }}
                  />
                ) : sel.loading && !selectedProject ? (
                  <div className="pj-skeleton" data-projects-loading aria-busy="true" aria-label="正在加载本地项目与 Git 工作树">
                    <div className="pj-skeleton-bar" />
                    <div className="pj-skeleton-grid">
                      <div className="pj-skeleton-block" />
                      <div className="pj-skeleton-block" />
                    </div>
                    <span className="text-caption text-muted-foreground">{"正在发现本地项目、文档、Git 提交图谱与并行工作树…"}</span>
                  </div>
                ) : !selectedProject ? (
                  <div className="flex flex-1 items-center justify-center p-6">
                    <EmptyState
                      message="还没有发现本地项目，点击「添加本地项目」选择本地代码仓库根目录。"
                      action={
                        <Button variant="primary" size="compact" leadingIcon={IconPlus} disabled={!bridge} onClick={() => void projectNavigation.addProject()}>
                          {"添加本地项目"}
                        </Button>
                      }
                    />
                  </div>
                ) : (
                  <>
                    {sel.tab === "overview" ? (
                      <OverviewTab
                        project={selectedProject}
                        overview={overview}
                        loading={overviewLoading}
                        error={overviewError}
                        onRefresh={() => void loadOverviewOnly(selectedProject.id)}
                        onOpenGit={() => openGitView("graph")}
                      />
                    ) : null}
                    {sel.tab === "git" ? (
                      <GitTab
                        project={selectedProject}
                        git={git}
                        loading={gitLoading}
                        error={gitError}
                        subView={gitSubView}
                        onSubViewChange={setGitSubView}
                        worktreeId={worktreeId}
                        onWorktreeChange={setWorktreeId}
                        branchFilter={branchFilter}
                        onBranchFilterChange={setBranchFilter}
                        query={gitQuery}
                        onQueryChange={setGitQuery}
                        focusCommitHash={sel.focusCommitHash}
                        onReloadGit={reloadSelectedGit}
                        onOpenFolder={wtId => void bridge?.openFolder(selectedProject.id, wtId)}
                      />
                    ) : null}
                  </>
                )}
              </div>
            }
          />
        </div>

        <Sheet
          open={createWtOpen}
          onOpenChange={setCreateWtOpen}
          title="新建并行 Git Worktree"
          description="为多个 Agent 分配相互独立的分支和工作目录，避免在同一目录互相覆盖文件。"
        >
          <Form onSubmit={() => void handleCreateWorktree()} aria-label="创建工作树">
            <TextField
              label="分支名称"
              value={newBranch}
              onChange={setNewBranch}
              placeholder="例如 codex/feature-git-ui"
              required
            />
            {localBranches.length ? (
              <Select
                aria-label="基准分支"
                value={newBaseBranch || git?.baseBranch || localBranches[0].shortName}
                onChange={setNewBaseBranch}
                options={localBranches.map(b => ({ value: b.shortName, label: "基于 " + b.shortName }))}
              />
            ) : null}
            <TextField
              label="目录后缀（可选）"
              value={newDirSuffix}
              onChange={setNewDirSuffix}
              placeholder="留空则按分支名生成相邻目录"
            />
            <div className="flex justify-end gap-2 pt-2">
              <Button variant="ghost" onClick={() => setCreateWtOpen(false)}>{"取消"}</Button>
              <Button variant="primary" type="submit" loading={creatingWt}>{"创建 Worktree"}</Button>
            </div>
          </Form>
        </Sheet>
      </div>
    </ReactActivity>
  );
}
