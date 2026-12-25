import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  IconAlertCircle,
  IconArrowRight,
  IconBrandGithub,
  IconCircleCheck,
  IconClock,
  IconExternalLink,
  IconGitBranch,
  IconGitCommit,
  IconGitFork,
  IconGitPullRequest,
  IconRefresh,
  IconTag,
} from "@tabler/icons-react";
import { Banner, Button, EmptyState, Form, Marquee, Markdown, SearchField, Segmented, Select, Sheet, SplitPane, Switch, TextArea, TextField, toast } from "@ui/kit";
import {
  getProjectBridge,
  projectErrorMessage,
  type GitState,
  type GithubProjectState,
  type PrCheckItem,
  type PrReviewThread,
  type ProjectCollaborationState,
  type ProjectEntry,
  type ProjectGovernanceState,
  type ProjectPrDetail,
} from "@ui/data";
import { githubActions, useGithub, type GithubRepoOverview } from "@ui/data/github-host";
import { GithubExploreTab } from "./github-explore";
import { GovernancePrEvidenceBanner } from "./governance-panels";
import {
  buildCiCheckFailureHandoff,
  buildGithubIssueHandoff,
  buildGithubPrHandoff,
  buildPrReviewThreadHandoff,
  type ProjectHandoffContext,
} from "./agent-handoff";
import { AgentHandoffButton } from "./agent-handoff-ui";
import type { TimelineSheetTarget } from "./timeline-sheet";
import { PageAgentSurface } from "./page-agent-surface";

type GithubSubTab = "prs" | "issues" | "commits" | "repos" | "explore";

const formatWhen = (value: string | null) => {
  if (!value) return "";
  const at = new Date(value);
  if (Number.isNaN(at.getTime())) return "";
  return (at.getMonth() + 1) + "/" + at.getDate() + " " + String(at.getHours()).padStart(2, "0") + ":" + String(at.getMinutes()).padStart(2, "0");
};

export function GithubTab({
  project,
  git,
  governance = null,
  collaboration = null,
  onOpenGovernance,
  onOpenTimeline,
  onFocusWorktree,
  onCollaborationSync,
  onJumpCommit,
  active = true,
}: {
  project: ProjectEntry | null;
  git: GitState | null;
  governance?: ProjectGovernanceState | null;
  collaboration?: ProjectCollaborationState | null;
  onOpenGovernance?: () => void;
  onOpenTimeline?: (target: TimelineSheetTarget) => void;
  onFocusWorktree?: (worktreeId: string) => void;
  onCollaborationSync?: () => void;
  onJumpCommit: (sha: string) => void;
  active?: boolean;
}) {
  const bridge = getProjectBridge();
  const { state: ghAccount } = useGithub();
  const ghConnected = ghAccount.connection.status === "connected";
  const repoCatalog = ghAccount.repoCatalog ?? [];
  const [state, setState] = useState<GithubProjectState | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const [subTab, setSubTab] = useState<GithubSubTab>(project ? "prs" : ghConnected ? "repos" : "explore");
  const [prState, setPrState] = useState<"all" | "open" | "closed">("all");
  const [issueState, setIssueState] = useState<"open" | "closed" | "all">("open");
  const [query, setQuery] = useState("");
  const [commitBranch, setCommitBranch] = useState<string>("default");

  const [selectedPrNum, setSelectedPrNum] = useState<number | null>(null);
  const [selectedIssueNum, setSelectedIssueNum] = useState<number | null>(null);
  const [selectedCommitSha, setSelectedCommitSha] = useState<string | null>(null);
  const [selectedRepoName, setSelectedRepoName] = useState<string | null>(null);
  const [repoOverview, setRepoOverview] = useState<GithubRepoOverview | null>(null);
  const [repoOverviewLoading, setRepoOverviewLoading] = useState(false);
  const [prDetailState, setPrDetailState] = useState<{ projectId: string; detail: ProjectPrDetail } | null>(null);
  const [prDetailLoading, setPrDetailLoading] = useState(false);
  const [showResolvedThreads, setShowResolvedThreads] = useState(false);
  const ghSeqRef = useRef(0);
  const prDetailSeqRef = useRef(0);
  const ghCacheRef = useRef(new Map<string, GithubProjectState>());
  const lastProjectIdRef = useRef<string | null>(project?.id ?? null);
  const projectIdRef = useRef<string | null>(project?.id ?? null);
  projectIdRef.current = project?.id ?? null;
  const onCollaborationSyncRef = useRef(onCollaborationSync);
  onCollaborationSyncRef.current = onCollaborationSync;
  const gitBaseBranchRef = useRef(git?.baseBranch ?? null);
  gitBaseBranchRef.current = git?.baseBranch ?? null;
  const prDetail = prDetailState && prDetailState.projectId === (project?.id ?? null) ? prDetailState.detail : null;

  const handoffCtx: ProjectHandoffContext | null = useMemo(
    () => (project ? { project, git, governance } : null),
    [project, git, governance],
  );

  const [prOpen, setPrOpen] = useState(false);
  const [prTitle, setPrTitle] = useState("");
  const [prBody, setPrBody] = useState("");
  const [prHead, setPrHead] = useState("");
  const [prBase, setPrBase] = useState("main");
  const [prDraft, setPrDraft] = useState(false);
  const [creatingPr, setCreatingPr] = useState(false);

  const projectId = project?.id ?? null;
  const cacheKey = projectId ? `${projectId}|${prState}|${issueState}|${commitBranch}` : null;

  const loadGithub = useCallback(async (force = false) => {
    const reqSeq = ++ghSeqRef.current;
    if (!bridge || !projectId) {
      setState(null);
      setLoading(false);
      return;
    }
    const cached = cacheKey ? ghCacheRef.current.get(cacheKey) ?? null : null;
    if (!cached || force) setLoading(true);
    setError("");
    try {
      const reply = await bridge.githubState(projectId, {
        prState,
        issueState,
        branch: commitBranch === "default" ? null : commitBranch,
        force,
      });
      if (ghSeqRef.current !== reqSeq || projectIdRef.current !== projectId) return;
      setLoading(false);
      if (!reply.ok) {
        setError(projectErrorMessage(reply.error));
        return;
      }
      if (cacheKey) ghCacheRef.current.set(cacheKey, reply.github);
      setState(reply.github);
      const defBase = reply.github.repoInfo?.defaultBranch ?? gitBaseBranchRef.current ?? "main";
      setPrBase(defBase);
      if (force) onCollaborationSyncRef.current?.();
    } catch {
      if (ghSeqRef.current === reqSeq && projectIdRef.current === projectId) {
        setLoading(false);
        setError(projectErrorMessage("PROJECT_GITHUB_UNAVAILABLE"));
      }
    }
  }, [bridge, projectId, cacheKey, prState, issueState, commitBranch]);

  useEffect(() => {
    if (!active) return;
    if (ghConnected && ghAccount.repoCatalog === null && !ghAccount.repositoriesLoading) {
      void githubActions.repositories();
    }
  }, [active, ghConnected, ghAccount.repoCatalog, ghAccount.repositoriesLoading]);

  useEffect(() => {
    const switchedProject = lastProjectIdRef.current !== projectId;
    lastProjectIdRef.current = projectId;
    if (switchedProject) {
      setPrDetailState(null);
      setQuery("");
      setSelectedPrNum(null);
      setSelectedIssueNum(null);
      setSelectedCommitSha(null);
    }
    const cached = cacheKey ? ghCacheRef.current.get(cacheKey) ?? null : null;
    if (cached) {
      setState(cached);
    } else if (switchedProject || !projectId) {
      setState(null);
    }
    setError("");
    if (!active) return;
    void loadGithub();
  }, [active, projectId, cacheKey, loadGithub]);

  useEffect(() => {
    if (!active) return;
    const onRefresh = () => { void loadGithub(true); };
    window.addEventListener("projects-github-refresh-request", onRefresh);
    return () => window.removeEventListener("projects-github-refresh-request", onRefresh);
  }, [active, loadGithub]);

  useEffect(() => {
    if (subTab === "explore") return;
    if (!projectId && subTab !== "repos") {
      setSubTab(ghConnected ? "repos" : "explore");
    } else if (state && !state.available && ghConnected && subTab !== "repos") {
      setSubTab("repos");
    }
  }, [projectId, state, ghConnected, subTab]);

  const localBranches = useMemo(
    () => (git?.branches ?? []).filter(b => !b.remote).map(b => b.shortName),
    [git],
  );

  useEffect(() => {
    if (!prHead && localBranches.length) {
      const defBase = state?.repoInfo?.defaultBranch ?? git?.baseBranch ?? "main";
      const activeBranch = git?.worktrees.find(w => w.id === git.activeWorktreeId)?.branch;
      const picked = activeBranch && activeBranch !== defBase
        ? activeBranch
        : localBranches.find(b => b !== defBase) ?? localBranches[0];
      if (picked) setPrHead(picked);
    }
  }, [localBranches, git, state?.repoInfo?.defaultBranch, prHead]);

  const openPrSheet = () => {
    const defBase = state?.repoInfo?.defaultBranch ?? git?.baseBranch ?? "main";
    setPrBase(defBase);
    if (!prTitle && prHead) {
      setPrTitle(prHead.replace(/[-_/]+/g, " "));
    }
    setPrOpen(true);
  };

  const handleCreatePr = async () => {
    if (!bridge || !projectId || !prTitle.trim() || !prHead.trim() || !prBase.trim()) return;
    setCreatingPr(true);
    const reply = await bridge.githubCreatePr(projectId, {
      title: prTitle.trim(),
      body: prBody,
      head: prHead.trim(),
      base: prBase.trim(),
      draft: prDraft,
    });
    setCreatingPr(false);
    if (!reply.ok) {
      toast.show(projectErrorMessage(reply.error), { tone: "warn" });
      return;
    }
    toast.show("PR 已创建：" + (reply.number ? `#${reply.number}` : reply.url));
    setPrOpen(false);
    setPrTitle("");
    setPrBody("");
    await loadGithub(true);
  };

  const qLower = query.trim().toLowerCase();
  const filteredPrs = useMemo(() => {
    const list = state?.pullRequests ?? [];
    if (!qLower) return list;
    return list.filter(pr =>
      pr.title.toLowerCase().includes(qLower) ||
      String(pr.number).includes(qLower) ||
      pr.headRef.toLowerCase().includes(qLower) ||
      pr.author.toLowerCase().includes(qLower),
    );
  }, [state?.pullRequests, qLower]);

  const filteredIssues = useMemo(() => {
    const list = state?.issues ?? [];
    if (!qLower) return list;
    return list.filter(issue =>
      issue.title.toLowerCase().includes(qLower) ||
      String(issue.number).includes(qLower) ||
      issue.labels.some(l => l.toLowerCase().includes(qLower)),
    );
  }, [state?.issues, qLower]);

  const filteredCommits = useMemo(() => {
    const list = state?.myCommits ?? [];
    if (!qLower) return list;
    return list.filter(c =>
      c.message.toLowerCase().includes(qLower) ||
      c.shortSha.toLowerCase().includes(qLower),
    );
  }, [state?.myCommits, qLower]);

  const filteredRepos = useMemo(() => {
    if (!qLower) return repoCatalog;
    return repoCatalog.filter(repo =>
      repo.fullName.toLowerCase().includes(qLower) ||
      (repo.description ?? "").toLowerCase().includes(qLower) ||
      (repo.defaultBranch ?? "").toLowerCase().includes(qLower),
    );
  }, [repoCatalog, qLower]);

  const activePr = useMemo(
    () => filteredPrs.find(p => p.number === selectedPrNum) ?? filteredPrs[0] ?? null,
    [filteredPrs, selectedPrNum],
  );
  const activeIssue = useMemo(
    () => filteredIssues.find(i => i.number === selectedIssueNum) ?? filteredIssues[0] ?? null,
    [filteredIssues, selectedIssueNum],
  );
  const activeCommit = useMemo(
    () => filteredCommits.find(c => c.sha === selectedCommitSha) ?? filteredCommits[0] ?? null,
    [filteredCommits, selectedCommitSha],
  );
  const activeRepo = useMemo(
    () => filteredRepos.find(r => r.fullName === selectedRepoName) ?? filteredRepos[0] ?? null,
    [filteredRepos, selectedRepoName],
  );

  const loadPrDetail = useCallback(async (prNumber: number, force = false) => {
    const reqSeq = ++prDetailSeqRef.current;
    if (!bridge?.prDetail || !projectId) {
      setPrDetailState(null);
      setPrDetailLoading(false);
      return;
    }
    setPrDetailLoading(true);
    try {
      const reply = await bridge.prDetail(projectId, prNumber, force);
      if (prDetailSeqRef.current !== reqSeq || projectIdRef.current !== projectId) return;
      setPrDetailLoading(false);
      if (reply.ok) {
        setPrDetailState({ projectId, detail: reply });
        if (force) onCollaborationSyncRef.current?.();
      }
    } catch {
      if (prDetailSeqRef.current === reqSeq && projectIdRef.current === projectId) {
        setPrDetailLoading(false);
      }
    }
  }, [bridge, projectId]);

  useEffect(() => {
    if (subTab !== "prs" || !activePr || !projectId) {
      prDetailSeqRef.current += 1;
      setPrDetailState(null);
      setPrDetailLoading(false);
      return;
    }
    setShowResolvedThreads(false);
    void loadPrDetail(activePr.number, false);
  }, [subTab, activePr?.number, projectId, loadPrDetail]);

  useEffect(() => {
    if (subTab !== "repos" || !ghConnected || !activeRepo) {
      setRepoOverview(null);
      return;
    }
    let cancelled = false;
    setRepoOverview(null);
    setRepoOverviewLoading(true);
    void githubActions.repoOverview(activeRepo.fullName).then(data => {
      if (cancelled) return;
      setRepoOverview(data);
      setRepoOverviewLoading(false);
    }).catch(() => {
      if (!cancelled) setRepoOverviewLoading(false);
    });
    return () => { cancelled = true; };
  }, [subTab, ghConnected, activeRepo?.fullName]);

  const openGithubConnect = () => {
    window.settingsUi?.openSection("account");
  };

  if (loading && !state && subTab !== "repos" && subTab !== "explore") {
    return (
      <div className="pj-pane-scroll p-4" data-project-github={project?.id ?? "account"}>
        <EmptyState message="正在加载 GitHub 仓库信息…" />
      </div>
    );
  }

  const showProjectGithub = Boolean(state?.available);
  const segmentItems: { value: GithubSubTab; label: string }[] = [
    ...(showProjectGithub ? [
      { value: "prs" as const, label: `Pull Requests (${state!.pullRequests.length})` },
      { value: "issues" as const, label: `Issues (${state!.issues.length})` },
      { value: "commits" as const, label: `我的 Commits (${state!.myCommits.length})` },
    ] : []),
    { value: "repos" as const, label: `已授权仓库${ghConnected ? ` (${repoCatalog.length})` : ""}` },
    { value: "explore" as const, label: "搜索项目" },
  ];

  return (
    <div className="pj-subpage" data-project-github={project?.id ?? "account"}>
      {subTab !== "explore" ? (
        <div className="pj-strip">
          <div className="flex min-w-0 flex-wrap items-center justify-between gap-3">
            <div className="flex min-w-0 flex-1 flex-wrap items-baseline gap-2.5">
              <h2 className="truncate text-subtitle font-semibold text-foreground">
                {subTab === "repos"
                  ? (ghConnected && ghAccount.connection.login ? `@${ghAccount.connection.login} 的 GitHub 仓库` : "GitHub 仓库与远程维护")
                  : (state?.repoInfo?.fullName ?? state?.remoteRepo ?? project?.remoteRepo ?? "GitHub 仓库")}
              </h2>
              <span className="flex min-w-0 flex-wrap items-center gap-1.5 text-caption text-muted-foreground">
                {subTab === "repos" ? (
                  ghConnected ? (
                    <>
                      <span>{repoCatalog.length + " 个已授权仓库"}</span>
                      {ghAccount.sync.enabled && ghAccount.sync.repository ? (
                        <>
                          <span aria-hidden="true">·</span>
                          <span className="text-micro text-foreground">{"同步至 " + ghAccount.sync.repository}</span>
                        </>
                      ) : null}
                    </>
                  ) : (
                    <span>{"尚未连接 GitHub 账号"}</span>
                  )
                ) : state?.repoInfo ? (
                  <>
                    <span>{state.repoInfo.isPrivate ? "私有" : "公开"}</span>
                    <span aria-hidden="true">·</span>
                    <span className="font-mono text-micro text-foreground">{state.repoInfo.defaultBranch}</span>
                    {state.login ? (
                      <>
                        <span aria-hidden="true">·</span>
                        <span>{"@" + state.login}</span>
                      </>
                    ) : null}
                    {state.repoInfo.stargazerCount > 0 ? (
                      <>
                        <span aria-hidden="true">·</span>
                        <span className="tabular-nums">{"★ " + state.repoInfo.stargazerCount}</span>
                      </>
                    ) : null}
                    {state.repoInfo.forkCount > 0 ? (
                      <>
                        <span aria-hidden="true">·</span>
                        <span className="tabular-nums">{"Fork " + state.repoInfo.forkCount}</span>
                      </>
                    ) : null}
                  </>
                ) : state?.login ? (
                  <span>{"@" + state.login}</span>
                ) : ghConnected && ghAccount.connection.login ? (
                  <span>{"@" + ghAccount.connection.login}</span>
                ) : (
                  <span>{"未连接 GitHub"}</span>
                )}
              </span>
            </div>
            <div className="flex shrink-0 items-center gap-1.5">
              {!ghConnected && !state?.available ? (
                <Button variant="secondary" size="compact" leadingIcon={IconBrandGithub} onClick={openGithubConnect}>
                  {"前往连接 GitHub"}
                </Button>
              ) : null}
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconRefresh}
                loading={subTab === "repos" ? ghAccount.repositoriesLoading : loading}
                onClick={() => {
                  if (subTab === "repos") {
                    if (ghConnected) void githubActions.repositories();
                  } else {
                    void loadGithub(true);
                  }
                }}
              >
                {subTab === "repos" ? "刷新列表" : "刷新仓库"}
              </Button>
              {subTab !== "repos" && state?.repoInfo?.url ? (
                <Button variant="secondary" size="compact" leadingIcon={IconExternalLink} onClick={() => void bridge?.openUrl(state.repoInfo!.url)}>
                  {"打开 GitHub"}
                </Button>
              ) : null}
              {subTab !== "repos" && state?.available ? (
                <Button variant="secondary" size="compact" leadingIcon={IconGitPullRequest} onClick={openPrSheet}>
                  {"发起 PR"}
                </Button>
              ) : null}
            </div>
          </div>
          {subTab !== "repos" && state?.repoInfo?.description ? (
            <Marquee text={state.repoInfo.description} className="text-caption text-muted-foreground" />
          ) : null}
        </div>
      ) : null}

      <div className="pj-subbar" data-project-github-nav>
        <Segmented
          size="compact"
          value={subTab}
          onChange={setSubTab}
          aria-label="GitHub 功能视图"
          items={segmentItems}
        />
        {subTab !== "explore" && (showProjectGithub || subTab === "repos") ? (
          <div className="flex min-w-0 items-center gap-2">
            {subTab === "prs" ? (
              <Select
                size="compact"
                aria-label="PR 状态"
                value={prState}
                onChange={val => setPrState(val as "all" | "open" | "closed")}
                options={[
                  { value: "all", label: "全部 PR" },
                  { value: "open", label: "Open PR" },
                  { value: "closed", label: "Closed / Merged" },
                ]}
              />
            ) : null}
            {subTab === "issues" ? (
              <Select
                size="compact"
                aria-label="Issue 状态"
                value={issueState}
                onChange={val => setIssueState(val as "open" | "closed" | "all")}
                options={[
                  { value: "open", label: "Open Issues" },
                  { value: "closed", label: "Closed Issues" },
                  { value: "all", label: "全部 Issues" },
                ]}
              />
            ) : null}
            {subTab === "commits" && localBranches.length ? (
              <Select
                size="compact"
                aria-label="Commit 分支"
                value={commitBranch}
                onChange={setCommitBranch}
                options={[
                  { value: "default", label: "默认分支" },
                  ...localBranches.slice(0, 20).map(b => ({ value: b, label: b })),
                ]}
              />
            ) : null}
            <div className="w-48 min-w-0">
              <SearchField
                value={query}
                onChange={setQuery}
                placeholder={subTab === "repos" ? "筛选仓库名或简介…" : "过滤标题 / 编号…"}
                variant="filled"
                aria-label="搜索 GitHub 条目"
              />
            </div>
            {subTab === "prs" && project && activePr && onOpenTimeline ? (
              <button
                type="button"
                className="pj-inline-link pj-inline-link-muted"
                data-github-open-timeline
                onClick={() =>
                  onOpenTimeline({
                    projectId: project.id,
                    projectName: project.name,
                    title: `#${activePr.number} ${activePr.title}`,
                    worktreeId: prDetail?.matchedWorktreeId ?? null,
                    branch: activePr.headRef,
                    prNumber: activePr.number,
                    prUrl: activePr.url,
                    primaryAgent: prDetail?.prCost?.primaryAgent ?? collaboration?.prCosts?.[String(activePr.number)]?.primaryAgent ?? null,
                  })
                }
              >
                <span>{"动态与费用"}</span>
                <IconArrowRight size={12} aria-hidden="true" />
              </button>
            ) : null}
          </div>
        ) : null}
      </div>

      {subTab !== "explore" && error ? (
        <div className="px-3 pt-2">
          <Banner tone="error">{error}</Banner>
        </div>
      ) : null}

      {subTab === "explore" ? (
        <div className="pj-subpage-body">
          <GithubExploreTab />
        </div>
      ) : subTab !== "repos" && state && !state.available ? (
        <div className="pj-pane-scroll p-4">
          <Banner
            tone="warn"
            title="当前项目的 GitHub 远端暂不可用"
            action={
              <div className="flex items-center gap-2">
                {ghConnected ? (
                  <Button variant="secondary" size="compact" onClick={() => setSubTab("repos")}>
                    {"查看已授权仓库"}
                  </Button>
                ) : (
                  <Button variant="primary" size="compact" onClick={openGithubConnect}>
                    {"前往连接 GitHub"}
                  </Button>
                )}
              </div>
            }
          >
            {state.error || "请先确认已连接 GitHub 账号或本机 gh CLI，且当前目录已配置 GitHub origin 远端。"}
          </Banner>
        </div>
      ) : (showProjectGithub || subTab === "repos") ? (
        <>

          {subTab === "repos" && !ghConnected ? (
            <div className="flex flex-1 items-center justify-center p-6">
              <EmptyState
                message="尚未连接 GitHub 账号。连接后可在此直接查看所有已授权仓库的分支、最近提交、Issue 与 Release 状态。"
                action={
                  <Button variant="primary" size="compact" leadingIcon={IconBrandGithub} onClick={openGithubConnect}>
                    {"前往连接 GitHub ›"}
                  </Button>
                }
              />
            </div>
          ) : (
          <div className="pj-subpage-body">
            <SplitPane
              direction="horizontal"
              initialSize={0.42}
              minFirst={260}
              minSecond={300}
              storageKey="qd.projects.gh.v1"
              ariaLabel="调整 GitHub 列表与详情宽度"
              first={
                <div className="pj-pane">
                  <div className="pj-pane-scroll p-2">
                    {subTab === "repos" ? (
                      filteredRepos.length ? (
                        <div className="flex flex-col gap-1" role="listbox" aria-label="已授权 GitHub 仓库列表">
                          {filteredRepos.map(repo => {
                            const selected = activeRepo?.fullName === repo.fullName;
                            return (
                              <button
                                key={repo.fullName}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                data-selected={selected ? "true" : undefined}
                                className="pj-gh-row"
                                onClick={() => setSelectedRepoName(repo.fullName)}
                              >
                                <div className="flex min-w-0 items-center gap-1.5">
                                  <span className={"pj-pill shrink-0 " + (repo.private ? "pj-pill-neutral" : "pj-pill-ok")}>
                                    {repo.private ? "私有" : "公开"}
                                  </span>
                                  <Marquee text={repo.fullName} className="min-w-0 flex-1 text-caption font-medium text-foreground" />
                                </div>
                                {repo.description ? (
                                  <span className="truncate text-micro text-muted-foreground">{repo.description}</span>
                                ) : null}
                                <div className="flex min-w-0 items-center justify-between gap-2 text-micro text-muted-foreground">
                                  <span className="truncate font-mono">
                                    {(repo.defaultBranch ?? "main") + (repo.canPush ? " · 可写" : " · 只读")}
                                  </span>
                                  {repo.pushedAt ? <span className="shrink-0 tabular-nums">{"更新 " + formatWhen(repo.pushedAt)}</span> : null}
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      ) : (
                        <EmptyState message={ghAccount.repositoriesLoading ? "正在读取已授权仓库…" : "没有匹配的 GitHub 仓库。"} />
                      )
                    ) : null}
                    {subTab === "prs" ? (
                      filteredPrs.length ? (
                        <div className="flex flex-col gap-1" role="listbox" aria-label="Pull Requests 列表">
                          {filteredPrs.map(pr => {
                            const selected = activePr?.number === pr.number;
                            const prCost = collaboration?.prCosts?.[String(pr.number)] ?? null;
                            const failedCi = pr.ciFailedCount ?? 0;
                            const pendingCi = pr.ciPendingCount ?? 0;
                            const unresolvedReviews = pr.unresolvedThreadCount ?? 0;
                            const statusToneClass = failedCi > 0 || pr.mergeable === "CONFLICTING" || unresolvedReviews > 0
                              ? "pj-st-err"
                              : pendingCi > 0
                                ? "pj-st-warn"
                                : pr.reviewDecision === "APPROVED" || pr.state === "MERGED"
                                  ? "pj-st-ok"
                                  : "";
                            const statusParts: string[] = [];
                            if (failedCi > 0) statusParts.push(`CI ${failedCi} 失败`);
                            else if (pendingCi > 0) statusParts.push(`CI ${pendingCi} 运行中`);
                            if (unresolvedReviews > 0) statusParts.push(`${unresolvedReviews} 条待回复`);
                            if (!statusParts.length) {
                              if (pr.state === "MERGED") statusParts.push("已合并");
                              else if (pr.reviewDecision === "APPROVED") statusParts.push("已批准 · 可合并");
                              else if (pr.checksSummary) statusParts.push(pr.checksSummary);
                            }

                            return (
                              <button
                                key={pr.number}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                data-selected={selected ? "true" : undefined}
                                className="pj-gh-row"
                                onClick={() => setSelectedPrNum(pr.number)}
                              >
                                <div className="flex min-w-0 items-center gap-1.5">
                                  <span className="shrink-0 text-micro text-muted-foreground tabular-nums">{"#" + pr.number}</span>
                                  <Marquee text={pr.title} className="min-w-0 flex-1 text-caption font-medium text-foreground" />
                                </div>
                                <div className="flex min-w-0 items-center justify-between gap-2 text-micro text-muted-foreground">
                                  <span className="flex min-w-0 flex-1 items-center gap-1.5 overflow-hidden">
                                    {statusParts.length ? (
                                      <span className={"shrink-0 " + statusToneClass}>{statusParts.join(" · ")}</span>
                                    ) : null}
                                    {pr.headRef ? (
                                      <span className="min-w-0 truncate font-mono text-muted-foreground" title={pr.headRef}>
                                        {pr.headRef}
                                      </span>
                                    ) : null}
                                  </span>
                                  <span className="shrink-0 tabular-nums">
                                    {prCost && prCost.estimatedCostUsd > 0
                                      ? `$${prCost.estimatedCostUsd.toFixed(2)}`
                                      : `+${pr.additions} −${pr.deletions}`}
                                  </span>
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      ) : (
                        <EmptyState message="当前筛选条件下没有 Pull Requests。" />
                      )
                    ) : null}

                    {subTab === "issues" ? (
                      filteredIssues.length ? (
                        <div className="flex flex-col gap-1" role="listbox" aria-label="Issues 列表">
                          {filteredIssues.map(issue => {
                            const selected = activeIssue?.number === issue.number;
                            return (
                              <button
                                key={issue.number}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                data-selected={selected ? "true" : undefined}
                                className="pj-gh-row"
                                onClick={() => setSelectedIssueNum(issue.number)}
                              >
                                <div className="flex min-w-0 items-center gap-1.5">
                                  <span className={"pj-pill shrink-0 " + (issue.state === "OPEN" ? "pj-pill-ok" : "pj-pill-neutral")}>
                                    {issue.state}
                                  </span>
                                  <span className="shrink-0 text-micro text-muted-foreground tabular-nums">{"#" + issue.number}</span>
                                  <Marquee text={issue.title} className="min-w-0 flex-1 text-caption font-medium text-foreground" />
                                </div>
                                <div className="flex min-w-0 items-center justify-between gap-2 text-micro text-muted-foreground">
                                  <span className="flex min-w-0 flex-1 items-center gap-1 overflow-hidden">
                                    <span className="truncate">{"@" + (issue.author || "unknown")}</span>
                                    {issue.labels.slice(0, 2).map(lbl => (
                                      <span key={lbl} className="pj-pill pj-pill-tag">{lbl}</span>
                                    ))}
                                  </span>
                                  <span className="shrink-0 tabular-nums">{issue.commentsCount + " 评论"}</span>
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      ) : (
                        <EmptyState message="当前筛选条件下没有 Issues。" />
                      )
                    ) : null}

                    {subTab === "commits" ? (
                      filteredCommits.length ? (
                        <div className="flex flex-col gap-1" role="listbox" aria-label="我的 Commits 列表">
                          {filteredCommits.map(commit => {
                            const selected = activeCommit?.sha === commit.sha;
                            return (
                              <button
                                key={commit.sha}
                                type="button"
                                role="option"
                                aria-selected={selected}
                                data-selected={selected ? "true" : undefined}
                                className="pj-gh-row"
                                onClick={() => setSelectedCommitSha(commit.sha)}
                              >
                                <div className="flex min-w-0 items-center gap-1.5">
                                  <code className="shrink-0 font-mono text-micro text-accent-text">{commit.shortSha}</code>
                                  <Marquee text={commit.message} className="min-w-0 flex-1 text-caption font-medium text-foreground" />
                                </div>
                                <div className="flex min-w-0 items-center justify-between gap-2 text-micro text-muted-foreground">
                                  <span className="truncate">{commit.login ? "@" + commit.login : commit.author}</span>
                                  <span className="shrink-0 tabular-nums">{commit.date.slice(0, 16).replace("T", " ")}</span>
                                </div>
                              </button>
                            );
                          })}
                        </div>
                      ) : (
                        <EmptyState message="未查询到当前登录账号在所选分支上的远端提交记录。" />
                      )
                    ) : null}
                  </div>
                </div>
              }
              second={
                <div className="pj-pane">
                  <div className="pj-pane-scroll p-4">
                    {subTab === "prs" ? (
                      activePr ? (() => {
                        const detailMatches = prDetail?.pr.number === activePr.number ? prDetail : null;
                        const checks: PrCheckItem[] = detailMatches?.checks ?? activePr.checks ?? [];
                        const threads: PrReviewThread[] = detailMatches?.reviewThreads ?? activePr.reviewThreads ?? [];
                        const failedChecks = checks.filter(c =>
                          ["FAILURE", "ERROR", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"].includes((c.conclusion ?? "").toUpperCase()),
                        );
                        const pendingChecks = checks.filter(c =>
                          ["QUEUED", "IN_PROGRESS", "PENDING", "WAITING"].includes((c.status ?? "").toUpperCase()),
                        );
                        const unresolvedThreads = threads.filter(t => !t.isResolved && !t.isOutdated);
                        const visibleThreads = showResolvedThreads ? threads : unresolvedThreads;
                        const prCost = detailMatches?.prCost ?? collaboration?.prCosts?.[String(activePr.number)] ?? null;
                        const matchedWtId = detailMatches?.matchedWorktreeId
                          ?? git?.worktrees.find(w => w.branch === activePr.headRef)?.id
                          ?? null;
                        const localGov = detailMatches?.governanceLatest
                          ?? (governance?.branch === activePr.headRef ? governance.latestRun ?? null : null);
                        const hasPrBlockers = failedChecks.length > 0 || unresolvedThreads.length > 0;

                        return (
                          <div className="flex flex-col gap-3.5" data-pr-detail={activePr.number}>
                            <div className="flex min-w-0 flex-col gap-2.5 rounded-2xl bg-surface-1 p-4">
                              <div className="flex min-w-0 flex-col gap-2">
                                <div className="flex min-w-0 items-center gap-2">
                                  <span className={
                                    activePr.state === "MERGED"
                                      ? "pj-pill pj-pill-worktree shrink-0"
                                      : activePr.state === "OPEN"
                                        ? "pj-pill pj-pill-ok shrink-0"
                                        : "pj-pill pj-pill-neutral shrink-0"
                                  }>
                                    {activePr.isDraft ? "Draft" : activePr.state}
                                  </span>
                                  <span className="shrink-0 text-caption text-muted-foreground tabular-nums">{"#" + activePr.number}</span>
                                  <h3 className="min-w-0 flex-1 truncate text-subtitle font-semibold text-foreground" title={activePr.title}>
                                    {activePr.title}
                                  </h3>
                                </div>

                                <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1 text-micro text-muted-foreground">
                                  <code
                                    className="inline-flex min-w-0 max-w-full items-center rounded-lg bg-card px-2 py-0.5 font-mono text-micro text-foreground"
                                    title={activePr.headRef + " → " + activePr.baseRef}
                                  >
                                    <span className="truncate">{activePr.headRef + " → " + activePr.baseRef}</span>
                                  </code>
                                  <span className="shrink-0 tabular-nums">{"+" + activePr.additions + " −" + activePr.deletions}</span>
                                  <span className="shrink-0">{"@" + (activePr.author || "unknown")}</span>
                                  <span className="shrink-0 tabular-nums">{"更新于 " + activePr.updatedAt.slice(0, 16).replace("T", " ")}</span>
                                  {matchedWtId && onFocusWorktree ? (
                                    <button
                                      type="button"
                                      className="pj-inline-link"
                                      onClick={() => onFocusWorktree(matchedWtId)}
                                    >
                                      <IconGitFork size={12} aria-hidden="true" />
                                      <span>{"定位本地工作树"}</span>
                                    </button>
                                  ) : null}
                                </div>

                                <div className="flex flex-wrap items-center gap-1.5 pt-0.5">
                                  {handoffCtx ? (
                                    <AgentHandoffButton
                                      variant="secondary"
                                      label={hasPrBlockers ? "复制 PR 问题单" : "交接 PR 核查"}
                                      copiedLabel="已复制"
                                      withPreview
                                      previewIconOnly
                                      handoffTag={`gh-pr-${activePr.number}`}
                                      getPack={() =>
                                        failedChecks.length > 0
                                          ? buildCiCheckFailureHandoff(handoffCtx, activePr, failedChecks, state?.remoteRepo)
                                          : unresolvedThreads.length > 0
                                            ? buildPrReviewThreadHandoff(handoffCtx, activePr, unresolvedThreads, state?.remoteRepo)
                                            : buildGithubPrHandoff(handoffCtx, activePr, state?.remoteRepo)
                                      }
                                    />
                                  ) : null}
                                  <Button
                                    variant="secondary"
                                    size="compact"
                                    leadingIcon={IconRefresh}
                                    loading={prDetailLoading}
                                    onClick={() => void loadPrDetail(activePr.number, true)}
                                  >
                                    {"刷新检查"}
                                  </Button>
                                  <Button variant="ghost" size="compact" leadingIcon={IconExternalLink} onClick={() => void bridge?.openUrl(activePr.url)}>
                                    {"GitHub"}
                                  </Button>
                                </div>
                              </div>

                              {/* 4-metric Merge Readiness Strip */}
                              <div className="pj-pr-readiness" data-pr-readiness>
                                <div>
                                  <div className="pj-pr-rd-k">{"本地代码检查"}</div>
                                  <div className={"pj-pr-rd-v " + (localGov?.overallStatus === "pass" ? "pj-st-ok" : localGov?.overallStatus === "fail" || localGov?.overallStatus === "blocked" ? "pj-st-err" : "")}>
                                    {localGov
                                      ? `${localGov.verdictLabel} (${localGov.coverage.passed}/${localGov.coverage.applicable})`
                                      : "未记录"}
                                  </div>
                                </div>
                                <div>
                                  <div className="pj-pr-rd-k">{"远端 CI 检查"}</div>
                                  <div className={"pj-pr-rd-v " + (failedChecks.length > 0 ? "pj-st-err" : pendingChecks.length > 0 ? "pj-st-warn" : checks.length > 0 ? "pj-st-ok" : "")}>
                                    {checks.length === 0
                                      ? (activePr.checksSummary || "暂无检查")
                                      : failedChecks.length > 0
                                        ? `${failedChecks.length} 失败 / ${checks.length}`
                                        : pendingChecks.length > 0
                                          ? `${pendingChecks.length} 运行中`
                                          : `${checks.length} 项全通过`}
                                  </div>
                                </div>
                                <div>
                                  <div className="pj-pr-rd-k">{"待解决审查"}</div>
                                  <div className={"pj-pr-rd-v " + (unresolvedThreads.length > 0 ? "pj-st-err" : threads.length > 0 ? "pj-st-ok" : "")}>
                                    {unresolvedThreads.length > 0
                                      ? `${unresolvedThreads.length} 条待回复`
                                      : threads.length > 0
                                        ? "全部已解决"
                                        : activePr.reviewDecision === "APPROVED"
                                          ? "已批准"
                                          : "暂无意见"}
                                  </div>
                                </div>
                                <div>
                                  <div className="pj-pr-rd-k">{"估算费用"}</div>
                                  <div className="pj-pr-rd-v">
                                    {prCost && prCost.estimatedCostUsd > 0
                                      ? `$${prCost.estimatedCostUsd.toFixed(2)}`
                                      : "暂无"}
                                  </div>
                                </div>
                              </div>
                            </div>

                            {/* Individual CI Checks */}
                            {checks.length > 0 ? (
                              <section className="flex flex-col gap-2" data-pr-ci-checks>
                                <div className="flex items-center justify-between gap-2">
                                  <span className="text-caption font-semibold text-foreground">
                                    {`CI 检查明细 (${checks.length})`}
                                  </span>
                                  {handoffCtx && failedChecks.length > 0 ? (
                                    <AgentHandoffButton
                                      variant="ghost"
                                      label={`复制失败检查 (${failedChecks.length})`}
                                      copiedLabel="已复制"
                                      handoffTag={`pr-ci-all-${activePr.number}`}
                                      getPack={() => buildCiCheckFailureHandoff(handoffCtx, activePr, failedChecks, state?.remoteRepo)}
                                    />
                                  ) : null}
                                </div>
                                <div className="pj-pr-check-list">
                                  {checks.map(ck => {
                                    const isFail = ["FAILURE", "ERROR", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"].includes((ck.conclusion ?? "").toUpperCase());
                                    const isPending = ["QUEUED", "IN_PROGRESS", "PENDING", "WAITING"].includes((ck.status ?? "").toUpperCase());
                                    return (
                                      <div key={`${ck.name}:${ck.headSha ?? ""}`} className="pj-pr-check-row" data-pr-check-item={ck.name}>
                                        <div className="flex min-w-0 flex-1 items-center gap-2.5">
                                          {isFail ? (
                                            <IconAlertCircle size={15} className="shrink-0 pj-st-err" aria-hidden="true" />
                                          ) : isPending ? (
                                            <IconClock size={15} className="shrink-0 pj-st-warn" aria-hidden="true" />
                                          ) : (
                                            <IconCircleCheck size={15} className="shrink-0 pj-st-ok" aria-hidden="true" />
                                          )}
                                          <div className="min-w-0 flex-1">
                                            <div className="truncate font-medium text-foreground">{ck.name}</div>
                                            {ck.summary ? (
                                              <div className="truncate text-micro text-muted-foreground" title={ck.summary}>
                                                {ck.summary}
                                              </div>
                                            ) : null}
                                          </div>
                                        </div>
                                        <div className="flex shrink-0 items-center gap-2">
                                          {isFail && handoffCtx ? (
                                            <AgentHandoffButton
                                              variant="secondary"
                                              label="交给 Agent"
                                              copiedLabel="已复制"
                                              handoffTag={`pr-ci-${activePr.number}-${ck.name}`}
                                              getPack={() => buildCiCheckFailureHandoff(handoffCtx, activePr, [ck], state?.remoteRepo)}
                                            />
                                          ) : (
                                            <span className="text-micro text-muted-foreground">
                                              {isPending ? "运行中" : ck.conclusion === "SKIPPED" ? "已跳过" : "通过"}
                                            </span>
                                          )}
                                          {ck.detailsUrl ? (
                                            <button
                                              type="button"
                                              className="pj-inline-link pj-inline-link-muted"
                                              aria-label={`打开 ${ck.name} 日志`}
                                              onClick={() => void bridge?.openUrl(ck.detailsUrl)}
                                            >
                                              <IconExternalLink size={13} aria-hidden="true" />
                                            </button>
                                          ) : null}
                                        </div>
                                      </div>
                                    );
                                  })}
                                </div>
                              </section>
                            ) : null}

                            {/* Unresolved PR Review Threads */}
                            {threads.length > 0 ? (
                              <section className="flex flex-col gap-2" data-pr-review-threads>
                                <div className="flex flex-wrap items-center justify-between gap-2">
                                  <span className="text-caption font-semibold text-foreground">
                                    {`审查意见 (${unresolvedThreads.length} 待处理 / 共 ${threads.length})`}
                                  </span>
                                  <div className="flex items-center gap-2">
                                    {threads.length > unresolvedThreads.length ? (
                                      <button
                                        type="button"
                                        className="pj-inline-link pj-inline-link-muted"
                                        onClick={() => setShowResolvedThreads(v => !v)}
                                      >
                                        {showResolvedThreads ? "仅看待处理" : "显示已解决"}
                                      </button>
                                    ) : null}
                                    {handoffCtx && unresolvedThreads.length > 0 ? (
                                      <AgentHandoffButton
                                        variant="secondary"
                                        label={`批量交接 (${unresolvedThreads.length})`}
                                        copiedLabel="已复制"
                                        withPreview
                                        previewIconOnly
                                        handoffTag={`pr-threads-all-${activePr.number}`}
                                        getPack={() => buildPrReviewThreadHandoff(handoffCtx, activePr, unresolvedThreads, state?.remoteRepo)}
                                      />
                                    ) : null}
                                  </div>
                                </div>
                                {visibleThreads.length ? (
                                  <div className="pj-pr-review-list">
                                    {visibleThreads.map(th => (
                                      <div key={th.threadId} className="pj-pr-review-card" data-pr-review-thread={th.threadId}>
                                        <div className="flex flex-wrap items-center justify-between gap-2 text-micro text-muted-foreground">
                                          <span className="flex min-w-0 items-center gap-2">
                                            <code className="truncate font-mono font-medium text-foreground">
                                              {th.path ? `${th.path}${th.line ? `:${th.line}` : ""}` : "PR 整体评论"}
                                            </code>
                                            <span>{"@" + (th.author || "reviewer")}</span>
                                            {th.isResolved ? <span className="pj-pill pj-pill-ok">{"已解决"}</span> : null}
                                          </span>
                                          {handoffCtx && !th.isResolved ? (
                                            <AgentHandoffButton
                                              variant="ghost"
                                              label="交给 Agent 处理此意见"
                                              copiedLabel="已复制"
                                              handoffTag={`pr-thread-${th.threadId}`}
                                              getPack={() => buildPrReviewThreadHandoff(handoffCtx, activePr, [th], state?.remoteRepo)}
                                            />
                                          ) : null}
                                        </div>
                                        <p className="text-caption text-foreground leading-relaxed whitespace-pre-wrap">
                                          {th.body || "(无正文)"}
                                        </p>
                                      </div>
                                    ))}
                                  </div>
                                ) : (
                                  <EmptyState message="所有审查意见均已解决。" />
                                )}
                              </section>
                            ) : null}

                            {activePr.body ? (
                              <Markdown text={activePr.body} onLink={url => void bridge?.openUrl(url)} />
                            ) : checks.length === 0 && threads.length === 0 ? (
                              <EmptyState message="此 Pull Request 没有附加描述。" />
                            ) : null}
                          </div>
                        );
                      })() : (
                        <EmptyState message="从左侧选择一个 Pull Request 查看详情。" />
                      )
                    ) : null}

                    {subTab === "issues" ? (
                      activeIssue ? (
                        <div className="flex flex-col gap-3">
                          <div className="flex min-w-0 flex-col gap-2.5 rounded-xl bg-surface-1 p-3.5">
                            <div className="flex min-w-0 flex-wrap items-center justify-between gap-2">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className={"pj-pill " + (activeIssue.state === "OPEN" ? "pj-pill-ok" : "pj-pill-neutral")}>
                                  {activeIssue.state}
                                </span>
                                <span className="text-caption text-muted-foreground tabular-nums">{"#" + activeIssue.number}</span>
                                {activeIssue.labels.map(lbl => (
                                  <span key={lbl} className="pj-pill pj-pill-tag">{lbl}</span>
                                ))}
                              </div>
                              <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                                {handoffCtx ? (
                                  <AgentHandoffButton
                                    variant="secondary"
                                    label="交接 Issue"
                                    copiedLabel="已复制"
                                    withPreview
                                    previewIconOnly
                                    handoffTag={`gh-issue-${activeIssue.number}`}
                                    getPack={() => buildGithubIssueHandoff(handoffCtx, activeIssue, state?.remoteRepo)}
                                  />
                                ) : null}
                                <Button variant="secondary" size="compact" leadingIcon={IconExternalLink} onClick={() => void bridge?.openUrl(activeIssue.url)}>
                                  {"在 GitHub 打开"}
                                </Button>
                              </div>
                            </div>
                            <h3 className="text-subtitle font-semibold text-foreground">{activeIssue.title}</h3>
                            <span className="text-micro text-muted-foreground">
                              {"创建者 @" + (activeIssue.author || "unknown") + " · " + activeIssue.commentsCount + " 评论 · 更新于 " + activeIssue.updatedAt.slice(0, 16).replace("T", " ")}
                            </span>
                          </div>
                          {activeIssue.body ? (
                            <Markdown text={activeIssue.body} onLink={url => void bridge?.openUrl(url)} />
                          ) : (
                            <EmptyState message="此 Issue 没有附加描述。" />
                          )}
                        </div>
                      ) : (
                        <EmptyState message="从左侧选择一个 Issue 查看详情。" />
                      )
                    ) : null}

                    {subTab === "commits" ? (
                      activeCommit ? (
                        <div className="flex flex-col gap-3">
                          <div className="flex min-w-0 items-start justify-between gap-3 rounded-xl bg-surface-1 p-3">
                            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                              <div className="flex flex-wrap items-center gap-2">
                                <code className="pj-pill pj-pill-head font-mono">{activeCommit.shortSha}</code>
                                <span className="font-mono text-micro text-muted-foreground">{activeCommit.sha.slice(0, 16)}</span>
                              </div>
                              <h3 className="text-subtitle font-semibold text-foreground">{activeCommit.message}</h3>
                              <span className="text-micro text-muted-foreground">
                                {(activeCommit.login ? "@" + activeCommit.login : activeCommit.author) + " · " + activeCommit.date.slice(0, 16).replace("T", " ")}
                              </span>
                            </div>
                            <div className="flex shrink-0 items-center gap-1.5">
                              <Button variant="primary" size="compact" leadingIcon={IconGitBranch} onClick={() => onJumpCommit(activeCommit.sha)}>
                                {"在提交树定位"}
                              </Button>
                              <Button variant="secondary" size="compact" leadingIcon={IconExternalLink} onClick={() => void bridge?.openUrl(activeCommit.url)}>
                                {"GitHub"}
                              </Button>
                            </div>
                          </div>
                          <EmptyState message="点击「在提交树定位」可直接在本地 Git 提交图谱中选中该提交并查看完整代码 Diff。" />
                        </div>
                      ) : (
                        <EmptyState message="从左侧选择一条提交记录查看详情。" />
                      )
                    ) : null}
                    {subTab === "repos" ? (
                      activeRepo ? (
                        <div className="flex flex-col gap-3">
                          <div className="flex min-w-0 items-start justify-between gap-3 rounded-xl bg-surface-1 p-3">
                            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
                              <div className="flex flex-wrap items-center gap-1.5">
                                <span className={"pj-pill " + (activeRepo.private ? "pj-pill-neutral" : "pj-pill-ok")}>
                                  {activeRepo.private ? "私有" : "公开"}
                                </span>
                                {activeRepo.defaultBranch ? (
                                  <span className="pj-pill pj-pill-branch">{activeRepo.defaultBranch}</span>
                                ) : null}
                                <span className="pj-pill pj-pill-neutral">{activeRepo.canPush ? "可写" : "只读"}</span>
                              </div>
                              <h3 className="text-subtitle font-semibold text-foreground">{activeRepo.fullName}</h3>
                              {activeRepo.description ? (
                                <p className="text-caption text-muted-foreground">{activeRepo.description}</p>
                              ) : null}
                              <span className="text-micro text-muted-foreground tabular-nums">
                                {activeRepo.pushedAt ? "最近推送 " + formatWhen(activeRepo.pushedAt) : "尚无推送记录"}
                              </span>
                            </div>
                            {activeRepo.htmlUrl ? (
                              <Button variant="secondary" size="compact" leadingIcon={IconExternalLink} onClick={() => void githubActions.open(activeRepo.htmlUrl!)}>
                                {"在 GitHub 打开"}
                              </Button>
                            ) : null}
                          </div>
                          {repoOverviewLoading ? (
                            <EmptyState message="正在读取仓库详情…" />
                          ) : repoOverview ? (
                            <>
                              <div className="grid grid-cols-3 gap-2">
                                <div className="rounded-xl bg-surface-1 px-3 py-2">
                                  <div className="text-micro text-muted-foreground">{"分支"}</div>
                                  <div className="text-body font-semibold text-foreground tabular-nums">{repoOverview.branches.length}</div>
                                </div>
                                <div className="rounded-xl bg-surface-1 px-3 py-2">
                                  <div className="text-micro text-muted-foreground">{"未关闭 Issue"}</div>
                                  <div className="text-body font-semibold text-foreground tabular-nums">{repoOverview.openIssuesCount}</div>
                                </div>
                                <div className="rounded-xl bg-surface-1 px-3 py-2">
                                  <div className="text-micro text-muted-foreground">{"Release"}</div>
                                  <div className="text-body font-semibold text-foreground tabular-nums">{repoOverview.releases.length}</div>
                                </div>
                              </div>
                              {repoOverview.branches.length ? (
                                <div className="flex flex-col gap-1.5">
                                  <div className="flex items-center gap-1.5 text-caption font-semibold text-foreground">
                                    <IconGitBranch size={14} className="text-muted-foreground" aria-hidden="true" />
                                    <span>{"远程分支"}</span>
                                  </div>
                                  <div className="flex flex-wrap gap-1.5">
                                    {repoOverview.branches.slice(0, 16).map(branch => (
                                      <span key={branch} className={"pj-pill " + (branch === repoOverview.defaultBranch ? "pj-pill-head" : "pj-pill-branch")}>
                                        {branch}
                                      </span>
                                    ))}
                                  </div>
                                </div>
                              ) : null}
                              {repoOverview.commits.length ? (
                                <div className="flex flex-col gap-1.5">
                                  <div className="flex items-center gap-1.5 text-caption font-semibold text-foreground">
                                    <IconGitCommit size={14} className="text-muted-foreground" aria-hidden="true" />
                                    <span>{"最近提交"}</span>
                                  </div>
                                  <div className="flex flex-col gap-1">
                                    {repoOverview.commits.slice(0, 8).map(commit => (
                                      <div key={commit.sha} className="flex items-baseline justify-between gap-2 rounded-lg bg-surface-1 px-2.5 py-1.5 text-caption">
                                        <span className="min-w-0 truncate text-foreground">
                                          <code className="mr-2 font-mono text-micro text-muted-foreground">{commit.sha}</code>
                                          {commit.message}
                                        </span>
                                        <span className="shrink-0 text-micro text-muted-foreground tabular-nums">{formatWhen(commit.date)}</span>
                                      </div>
                                    ))}
                                  </div>
                                </div>
                              ) : null}
                              {repoOverview.releases.length ? (
                                <div className="flex flex-col gap-1.5">
                                  <div className="flex items-center gap-1.5 text-caption font-semibold text-foreground">
                                    <IconTag size={14} className="text-muted-foreground" aria-hidden="true" />
                                    <span>{"最近发布"}</span>
                                  </div>
                                  <div className="flex flex-col gap-1">
                                    {repoOverview.releases.slice(0, 5).map(rel => (
                                      <div key={rel.tag} className="flex items-baseline justify-between gap-2 rounded-lg bg-surface-1 px-2.5 py-1.5 text-caption">
                                        <span className="flex items-center gap-1.5 text-foreground">
                                          <span className="font-mono font-medium">{rel.tag}</span>
                                          {rel.prerelease ? <span className="pj-pill pj-pill-neutral">{"预览版"}</span> : null}
                                          {rel.draft ? <span className="pj-pill pj-pill-warn">{"草稿"}</span> : null}
                                        </span>
                                        <span className="shrink-0 text-micro text-muted-foreground tabular-nums">{formatWhen(rel.publishedAt)}</span>
                                      </div>
                                    ))}
                                  </div>
                                </div>
                              ) : null}
                            </>
                          ) : (
                            <EmptyState message="未能读取该仓库详情，请稍后重试。" />
                          )}
                        </div>
                      ) : (
                        <EmptyState message="从左侧选择一个已授权仓库查看远程分支、提交与发布状态。" />
                      )
                    ) : null}
                  </div>
                </div>
              }
            />
          </div>
          )}
        </>
      ) : null}

      <Sheet
        open={prOpen}
        onOpenChange={setPrOpen}
        title="创建 GitHub Pull Request"
        description="基于当前仓库已推送分支直接发起 PR，不会自动修改或推送本地提交。"
        size="lg"
      >
        <Form onSubmit={() => void handleCreatePr()} aria-label="创建 Pull Request">
          <GovernancePrEvidenceBanner
            state={governance}
            headBranch={prHead || localBranches[0] || null}
            onOpenGovernance={
              onOpenGovernance
                ? () => {
                    setPrOpen(false);
                    onOpenGovernance();
                  }
                : undefined
            }
            onInsertSummary={md => {
              setPrBody(prev => (prev.trim() ? `${prev.trim()}\n\n${md}` : md));
              toast.show("已将本地代码检查摘要附入 PR 说明");
            }}
          />
          <div className="grid gap-3 sm:grid-cols-2">
            {localBranches.length ? (
              <Select
                aria-label="源分支"
                value={prHead || localBranches[0]}
                onChange={setPrHead}
                options={localBranches.map(b => ({ value: b, label: "源分支：" + b }))}
              />
            ) : (
              <TextField label="源分支" value={prHead} onChange={setPrHead} required />
            )}
            <Select
              aria-label="目标分支"
              value={prBase}
              onChange={setPrBase}
              options={[...new Set([state?.repoInfo?.defaultBranch || "main", ...localBranches])].map(b => ({
                value: b,
                label: "目标分支：" + b,
              }))}
            />
          </div>
          <TextField label="PR 标题" value={prTitle} onChange={setPrTitle} placeholder="输入 Pull Request 标题" required />
          <TextArea label="PR 说明 (Markdown)" value={prBody} onChange={setPrBody} rows={6} placeholder="描述本次修改、测试验证与注意事项…" />
          <Switch label="作为 Draft PR 创建" checked={prDraft} onChange={setPrDraft} />
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" onClick={() => setPrOpen(false)}>{"取消"}</Button>
            <Button variant="primary" type="submit" loading={creatingPr}>{"提交 Pull Request"}</Button>
          </div>
        </Form>
      </Sheet>
      <PageAgentSurface page="projects.github" projectId={project?.id ?? null} className="pj-page-surface-dock mx-3 mb-3 rounded-xl border border-border/50 bg-card px-4 py-3" />
    </div>
  );
}
