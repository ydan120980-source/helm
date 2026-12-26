import { useSyncExternalStore } from "react";
import type {
  AgentMcpStatus,
  CliShimStatus,
  ContextHealthSummary,
  CustomViewSpec,
  HandoffBundle,
  HandoffSections,
  LessonCategory,
  LessonEntry,
  LessonScope,
  McpConfigFormat,
  McpDirective,
  MeshSnapshot,
  PlaybookEntry,
  ResolvedCustomView,
  ReviewProfile,
  ReviewSession,
  ScorecardEvaluation,
  ScorecardInput,
  SessionBloatReport,
  SkillSyncReport,
  SkillSyncTarget,
  StyleConfigState,
  StyleProfile,
  SurfacePageId,
  WorkspaceItem,
  WorkspaceItemKind,
  WorkspaceItemStatus,
} from "./mesh-host";
import type {
  CheckRunResult,
  EvidenceLedgerEntry,
  FileApproval,
  FileRevertResult,
  GateTier,
  GovernanceBudgetPolicy,
  GovernanceTraceFilesReply,
  HookSyncResult,
  InitReviewResult,
  ProjectGovernanceState,
  ProtectedPathsPolicy,
  TaskContract,
  TaskContractInput,
  ViolationReason,
} from "./governance-host";

export type ProjectTab = "overview" | "git" | "governance" | "storage" | "github" | "sessions";

export interface ProjectEntry {
  id: string;
  name: string;
  root: string;
  commonDir: string | null;
  source: "manual" | "session" | "both";
  isGit: boolean;
  branch: string | null;
  worktreeCount: number;
  dirtyCount: number;
  conflictCount: number;
  ahead: number;
  behind: number;
  remoteRepo: string | null;
  worktreePaths: string[];
  aliasPaths?: string[];
  latestSessionAt: string | null;
}

export type ProjectListReply =
  | { ok: true; projects: ProjectEntry[] }
  | { ok: false; error: string };

export interface ProjectStackItem {
  name: string;
  category: "language" | "framework" | "ui" | "build" | "test" | "runtime";
  version?: string | null;
  source: string;
}

export interface ProjectDirNode {
  name: string;
  path: string;
  kind: "dir" | "file";
  fileCount?: number;
  children?: ProjectDirNode[];
}

export interface ProjectDocEntry {
  path: string;
  name: string;
  category: "readme" | "plan" | "guide" | "changelog" | "doc";
  sizeBytes: number;
  mtimeMs: number;
}

export interface ProjectTestSuite {
  runner: string;
  command: string;
  scriptName: string;
  testFilesCount: number;
  detectedResults: { path: string; name: string; mtimeMs: number }[];
}

export interface ProjectOverview {
  projectId: string;
  name: string;
  root: string;
  description: string | null;
  stack: ProjectStackItem[];
  languages: { name: string; files: number; share: number }[];
  tree: ProjectDirNode[];
  docs: ProjectDocEntry[];
  plans: ProjectDocEntry[];
  tests: ProjectTestSuite[];
  totalFiles: number;
  scannedAt: string;
}

export interface ProjectDocContent {
  path: string;
  name: string;
  content: string;
  truncated: boolean;
  sizeBytes: number;
}

export interface ProjectImageData {
  path: string;
  mime: string;
  dataUrl: string;
  sizeBytes: number;
}

export interface OpenWithApp {
  id: string;
  label: string;
  category: "ide" | "editor" | "tool" | "system";
  supportsFile: boolean;
  supportsDir: boolean;
  supportsLine: boolean;
}

export interface GitWorktreeInfo {
  id: string;
  path: string;
  name: string;
  branch: string | null;
  head: string;
  detached: boolean;
  isMain: boolean;
  locked: boolean;
  prunable: boolean;
  dirtyFiles: string[];
  stagedCount: number;
  unstagedCount: number;
  untrackedCount: number;
  unmergedFiles: string[];
  ahead: number;
  behind: number;
  baseChangedFiles: string[];
}

export interface GitWorktreeConflict {
  kind: "unmerged" | "dirty-overlap" | "branch-overlap" | "detached" | "diverged";
  severity: "error" | "warning";
  summary: string;
  files: string[];
  worktreeIds: string[];
  branches: string[];
}

export interface GitBranchInfo {
  name: string;
  shortName: string;
  remote: boolean;
  current: boolean;
  head: string;
  upstream: string | null;
  ahead: number;
  behind: number;
  worktreeId: string | null;
  lastCommitAt: string | null;
}

export interface GitTagInfo {
  name: string;
  head: string;
  date: string | null;
}

export interface GitStashInfo {
  ref: string;
  message: string;
  branch: string | null;
  date: string | null;
}

export interface GitCommitRefBadge {
  kind: "head" | "branch" | "remote" | "tag" | "worktree";
  label: string;
}

export interface GitCommitEdge {
  from: number;
  to: number;
  color: number;
  kind: "straight" | "merge" | "branch";
}

export interface GitCommitNode {
  hash: string;
  shortHash: string;
  parents: string[];
  author: string;
  email: string;
  date: string;
  subject: string;
  refs: GitCommitRefBadge[];
  lane: number;
  lanesBefore: number;
  lanesAfter: number;
  edges: GitCommitEdge[];
  color: number;
}

export interface GitWorkingFile {
  path: string;
  status: "add" | "edit" | "delete" | "rename" | "unmerged" | "untracked";
  staged: boolean;
  unstaged: boolean;
  added: number;
  removed: number;
}

export interface GitState {
  isGit: boolean;
  projectId: string;
  activeWorktreeId: string | null;
  baseBranch: string | null;
  remoteUrl: string | null;
  remoteRepo: string | null;
  worktrees: GitWorktreeInfo[];
  conflicts: GitWorktreeConflict[];
  branches: GitBranchInfo[];
  tags: GitTagInfo[];
  stashes: GitStashInfo[];
  commits: GitCommitNode[];
  changes: GitWorkingFile[];
  fetchedAt: string;
}

export interface GitCommitDetail {
  hash: string;
  shortHash: string;
  parents: string[];
  author: string;
  date: string;
  subject: string;
  body: string;
  refs: string[];
  files: { path: string; status: "add" | "edit" | "delete" | "rename"; added: number; removed: number }[];
  diff: string;
  truncated: boolean;
}

export interface GitFileDiff {
  path: string;
  diff: string;
  truncated: boolean;
}

export interface GithubCommitItem {
  sha: string;
  shortSha: string;
  message: string;
  author: string;
  login: string | null;
  date: string;
  url: string;
}

export interface PrCheckItem {
  repoFullName: string;
  prNumber: number;
  name: string;
  headSha: string;
  status: string;
  conclusion: string;
  detailsUrl: string;
  summary: string;
  startedAt: string;
  completedAt: string;
}

export interface PrReviewThread {
  repoFullName: string;
  prNumber: number;
  threadId: string;
  path: string;
  line: number | null;
  author: string;
  body: string;
  isResolved: boolean;
  isOutdated: boolean;
  url: string;
  createdAt: string;
  updatedAt: string;
}

export interface GithubPrItem {
  number: number;
  title: string;
  state: "OPEN" | "CLOSED" | "MERGED";
  isDraft: boolean;
  author: string;
  headRef: string;
  baseRef: string;
  headSha?: string;
  createdAt: string;
  updatedAt: string;
  syncedAt?: string;
  url: string;
  additions: number;
  deletions: number;
  reviewDecision: string | null;
  mergeable?: string;
  mergeStateStatus?: string;
  checksSummary: string | null;
  ciFailedCount?: number;
  ciPendingCount?: number;
  ciPassedCount?: number;
  unresolvedThreadCount?: number;
  checks?: PrCheckItem[];
  reviewThreads?: PrReviewThread[];
  body: string;
}

export interface GithubIssueItem {
  number: number;
  title: string;
  state: "OPEN" | "CLOSED";
  author: string;
  labels: string[];
  commentsCount: number;
  createdAt: string;
  updatedAt: string;
  url: string;
  body: string;
}

export interface GithubRepoInfo {
  fullName: string;
  description: string | null;
  isPrivate: boolean;
  defaultBranch: string;
  url: string;
  stargazerCount: number;
  forkCount: number;
  openIssueCount: number;
  pushedAt: string | null;
}

export interface GithubSyncMeta {
  fromCache: boolean;
  notModified304: boolean;
  stale: boolean;
  lastSyncAt: string | null;
  syncError: string | null;
}

export interface GithubProjectState {
  available: boolean;
  authSource: "gh-cli" | "github-app" | "none";
  login: string | null;
  remoteRepo: string | null;
  repoInfo: GithubRepoInfo | null;
  myCommits: GithubCommitItem[];
  pullRequests: GithubPrItem[];
  issues: GithubIssueItem[];
  syncMeta?: GithubSyncMeta;
  error: string | null;
  fetchedAt: string;
}

export type WorktreePrimaryStatus =
  | "working"
  | "needs_you"
  | "in_review"
  | "ready"
  | "merged_cleanup"
  | "idle";

export type BoardLaneKey = "working" | "needs_you" | "in_review" | "ready" | "idle";

export interface DerivedWorktreeSeat {
  projectId: string;
  projectName: string;
  worktreeId: string;
  worktreeName: string;
  worktreePath: string;
  branch: string | null;
  isMain: boolean;
  status: WorktreePrimaryStatus;
  boardLane: BoardLaneKey;
  statusLabel: string;
  statusDetail: string;
  targetTab: ProjectTab;
  taskTitle: string | null;
  allowedPaths: string[];
  primaryAgent: string | null;
  activeAgents: string[];
  prNumber: number | null;
  prState: string | null;
  prUrl: string | null;
  ciFailedCount: number;
  ciPendingCount: number;
  ciPassedCount: number;
  unresolvedReviewCount: number;
  conflictCount: number;
  scopeOverlapCount: number;
  dirtyCount: number;
  ahead: number;
  behind: number;
  governanceStatus: string | null;
  governanceTripped: boolean;
  cleanupReady: boolean;
  totalTokens: number;
  estimatedCostUsd: number;
  updatedAt: string;
}

export interface WorktreeContractSummary {
  worktreeId: string;
  worktreeName?: string | null;
  branch?: string | null;
  contract: TaskContract;
}

export interface ScopeOverlapWarning {
  worktreeIds: string[];
  branches: string[];
  taskTitles: string[];
  overlappingPatterns: string[];
  summary: string;
}

export interface CommitAttributionItem {
  projectId: string;
  sha: string;
  branch: string;
  worktreeId: string;
  sessionKey: string;
  agent: string;
  model: string;
  tokens: number;
  costUsd: number;
  confidence: "exact" | "window" | "unattributed";
  computedAt: string;
}

export interface WorktreeCostSummary {
  worktreeId: string;
  branch: string;
  commitCount: number;
  attributedCommitCount: number;
  totalTokens: number;
  estimatedCostUsd: number;
  primaryAgent: string | null;
  activeAgents: string[];
}

export interface PrCostSummary {
  prNumber: number;
  headRef: string;
  commitCount: number;
  attributedCommitCount: number;
  totalTokens: number;
  estimatedCostUsd: number;
  primaryAgent: string | null;
}

export interface WorkspaceEventItem {
  seq: number;
  projectId: string;
  worktreeId: string;
  branch: string;
  prNumber: number | null;
  kind: string;
  severity: "neutral" | "warn" | "error" | "good";
  actor: string;
  title: string;
  detail: string;
  refSha: string;
  tokens: number;
  costUsd: number;
  dedupeKey: string;
  createdAt: string;
}

export interface GovernanceRunSummary {
  runId: string;
  projectId: string;
  worktreeId: string;
  branch: string;
  headSha: string;
  tier: string;
  overallStatus: string;
  passedCount: number;
  failedCount: number;
  missingCount: number;
  durationMs: number;
  summaryJson: string;
  finishedAt: string;
}

export interface ProjectCollaborationState {
  ok: true;
  projectId: string;
  revision: number;
  seats: DerivedWorktreeSeat[];
  contracts: WorktreeContractSummary[];
  scopeOverlaps: ScopeOverlapWarning[];
  commitAttributions: CommitAttributionItem[];
  worktreeCosts: Record<string, WorktreeCostSummary>;
  prCosts: Record<string, PrCostSummary>;
  governanceHistory: GovernanceRunSummary[];
  fetchedAt: string;
}

export interface ProjectPrDetail {
  ok: true;
  pr: GithubPrItem;
  checks: PrCheckItem[];
  reviewThreads: PrReviewThread[];
  prCost: PrCostSummary;
  matchedWorktreeId: string | null;
  governanceLatest: EvidenceLedgerEntry | null;
  fromCache: boolean;
  syncError: string | null;
  syncedAt: string;
}

export interface ProjectTimelineState {
  ok: true;
  projectId: string;
  events: WorkspaceEventItem[];
  commits: CommitAttributionItem[];
  summary: {
    totalTokens: number;
    estimatedCostUsd: number;
    commitCount: number;
    attributedCount: number;
    primaryAgent: string | null;
    eventCount: number;
  };
  revision: number;
}

export interface ActionBoardSnapshot {
  ok: true;
  scopeProjectId: string | null;
  lanes: {
    working: DerivedWorktreeSeat[];
    needsYou: DerivedWorktreeSeat[];
    inReview: DerivedWorktreeSeat[];
    ready: DerivedWorktreeSeat[];
  };
  idleSeats?: DerivedWorktreeSeat[];
  counts: {
    working: number;
    needsYou: number;
    inReview: number;
    ready: number;
    idle?: number;
    total: number;
  };
  projects: { id: string; name: string; seatCount: number }[];
  revision: number;
  fetchedAt: string;
}

export interface GovernanceProgressEvent {
  projectId: string;
  worktreeId: string;
  tier: GateTier;
  phase: "prepare" | "check_start" | "check_done" | "finalize" | "done" | string;
  checkId?: string | null;
  checkName?: string | null;
  status?: "pass" | "cached" | "fail" | "blocked" | "missing" | "skipped" | "timeout" | "error" | string | null;
  completed: number;
  total: number;
  durationMs?: number | null;
  summary?: string | null;
}

export interface GovernanceDoneEvent {
  projectId: string;
  worktreeId: string;
  tier: GateTier;
}

export type ArtifactCategory = "build" | "deps" | "output" | "cache";

export interface ArtifactEntry {
  id: string;
  projectId: string;
  worktreeId: string;
  relPath: string;
  fullPath: string;
  name: string;
  category: ArtifactCategory;
  ecosystem: string;
  sizeBytes: number;
  fileCount: number;
  lastModifiedMs: number;
  idleDays: number;
  inUse: boolean;
  inUseReason: string | null;
  truncated: boolean;
  origin?: "builtin" | "custom_rule" | "agent_finding" | string;
  sourceAgent?: string | null;
  reason?: string | null;
  findingId?: string | null;
}

export interface StorageWorktreeGroup {
  projectId: string;
  projectName: string;
  worktreeId: string;
  worktreeName: string;
  worktreePath: string;
  branch: string | null;
  isMain: boolean;
  totalBytes: number;
  reclaimableBytes: number;
  artifacts: ArtifactEntry[];
}

export type SharedCacheStatus = "active" | "installed" | "not_found";

export interface SharedCacheInfo {
  id: string;
  label: string;
  kind: "package" | "compiler" | string;
  status: SharedCacheStatus;
  path: string | null;
  sizeBytes: number | null;
  truncated: boolean;
  hint: string;
}

export interface StorageScanResult {
  scope: "project" | "all";
  scannedProjects: number;
  scannedWorktrees: number;
  totalBytes: number;
  reclaimableBytes: number;
  staleBuildBytes: number;
  inUseBytes: number;
  groups: StorageWorktreeGroup[];
  sharedCaches: SharedCacheInfo[];
  truncated: boolean;
  scannedAt: string;
}

export interface CleanArtifactItemRequest {
  projectId: string;
  worktreeId: string;
  relPath: string;
}

export type CleanItemStatus =
  | "deleted"
  | "skipped_in_use"
  | "skipped_missing"
  | "skipped_unsafe"
  | "failed";

export interface CleanArtifactItemResult {
  projectId: string;
  worktreeId: string;
  relPath: string;
  status: CleanItemStatus;
  freedBytes: number;
  message: string | null;
}

export interface StorageCleanResult {
  deletedCount: number;
  skippedCount: number;
  failedCount: number;
  freedBytes: number;
  items: CleanArtifactItemResult[];
}

export interface ProjectBridge {
  list(): Promise<ProjectListReply>;
  add(): Promise<{ ok: true; canceled?: boolean; projectId?: string; projects: ProjectEntry[] } | { ok: false; error: string }>;
  cloneGithub?(repository: string): Promise<{ ok: true; canceled?: boolean; projectId?: string; localPath?: string; alreadyExisted?: boolean; projects: ProjectEntry[] } | { ok: false; error: string }>;
  remove(projectId: string): Promise<ProjectListReply>;
  overview(projectId: string, options?: { force?: boolean }): Promise<{ ok: true; overview: ProjectOverview } | { ok: false; error: string }>;
  readDoc(projectId: string, relPath: string): Promise<{ ok: true; doc: ProjectDocContent } | { ok: false; error: string }>;
  readFile?(projectId: string, relPath: string, worktreeId?: string | null): Promise<{ ok: true; file: ProjectDocContent } | { ok: false; error: string }>;
  readImage?(projectId: string, docRelPath: string | null, imgSrc: string, worktreeId?: string | null): Promise<{ ok: true; image: ProjectImageData } | { ok: false; error: string }>;
  openWithApps?(): Promise<{ ok: boolean; apps: OpenWithApp[] }>;
  openWith?(projectId: string, appId: string, options?: { relPath?: string | null; worktreeId?: string | null; line?: number | null }): Promise<{ ok: boolean; error?: string }>;
  gitState(projectId: string, options?: { worktreeId?: string | null; branch?: string | null; query?: string | null; limit?: number; force?: boolean }): Promise<{ ok: true; git: GitState } | { ok: false; error: string }>;
  gitCommit(projectId: string, hash: string, worktreeId?: string | null): Promise<{ ok: true; detail: GitCommitDetail } | { ok: false; error: string }>;
  gitDiff(projectId: string, filePath: string, options?: { worktreeId?: string | null; staged?: boolean; commit?: string | null }): Promise<{ ok: true; diff: GitFileDiff } | { ok: false; error: string }>;
  gitFetch(projectId: string): Promise<{ ok: true; message: string } | { ok: false; error: string }>;
  worktreeCreate(projectId: string, request: { branch: string; baseBranch?: string | null; dirName?: string | null }): Promise<{ ok: true; worktreePath: string } | { ok: false; error: string }>;
  worktreeCreateWithTask?(projectId: string, request: { branch: string; baseBranch?: string | null; dirName?: string | null }, contract?: TaskContractInput | null): Promise<{ ok: true; worktreeId: string; worktreePath: string; branch: string; contract: TaskContract | null; scopeOverlaps: ScopeOverlapWarning[] } | { ok: false; error: string }>;
  worktreeRemove(projectId: string, worktreeId: string, force?: boolean): Promise<{ ok: true } | { ok: false; error: string }>;
  githubState(projectId: string, options?: { branch?: string | null; prState?: "open" | "closed" | "all"; issueState?: "open" | "closed" | "all"; force?: boolean }): Promise<{ ok: true; github: GithubProjectState } | { ok: false; error: string }>;
  prDetail?(projectId: string, prNumber: number, force?: boolean): Promise<ProjectPrDetail | { ok: false; error: string }>;
  collaborationState?(projectId: string): Promise<ProjectCollaborationState | { ok: false; error: string }>;
  timeline?(projectId: string, options?: { worktreeId?: string | null; branch?: string | null; prNumber?: number | null }): Promise<ProjectTimelineState | { ok: false; error: string }>;
  boardSnapshot?(scopeProjectId?: string | null): Promise<ActionBoardSnapshot | { ok: false; error: string }>;
  githubCreatePr(projectId: string, request: { title: string; body: string; head: string; base: string; draft?: boolean }): Promise<{ ok: true; url: string; number: number | null } | { ok: false; error: string }>;
  storageInspect?(options?: { projectId?: string | null; scope?: "project" | "all" }): Promise<{ ok: true; storage: StorageScanResult } | { ok: false; error: string }>;
  storageClean?(items: CleanArtifactItemRequest[]): Promise<{ ok: true; result: StorageCleanResult } | { ok: false; error: string }>;
  storageFindingResolve?(projectId: string, findingId: string, resolved: boolean): Promise<{ ok: true; finding: unknown } | { ok: false; error: string }>;
  storageRuleDelete?(projectId: string, ruleId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  governanceState?(projectId: string, worktreeId?: string | null): Promise<{ ok: true; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceRun?(projectId: string, options?: { worktreeId?: string | null; tier?: GateTier }): Promise<{ ok: true; run: EvidenceLedgerEntry; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceCancel?(projectId: string, worktreeId?: string | null): Promise<{ ok: true; canceled: boolean } | { ok: false; error: string }>;
  onGovernanceProgress?(callback: (event: GovernanceProgressEvent) => void): () => void;
  onGovernanceDone?(callback: (event: GovernanceDoneEvent) => void): () => void;
  governanceSaveContract?(projectId: string, input: TaskContractInput, worktreeId?: string | null): Promise<{ ok: true; contract: TaskContract; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceClearContract?(projectId: string, worktreeId?: string | null): Promise<{ ok: true; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceSavePolicy?(projectId: string, policy: ProtectedPathsPolicy, worktreeId?: string | null): Promise<{ ok: true; policy: ProtectedPathsPolicy; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceSetTrust?(projectId: string, trusted: boolean, worktreeId?: string | null): Promise<{ ok: true; trusted: boolean; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceInitReview?(projectId: string, options?: { worktreeId?: string | null; overwrite?: boolean }): Promise<{ ok: true; result: InitReviewResult; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceSyncHooks?(projectId: string, options?: { worktreeId?: string | null; overwrite?: boolean; runInstall?: boolean }): Promise<{ ok: true; result: HookSyncResult; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceSaveBudget?(projectId: string, budget: GovernanceBudgetPolicy, worktreeId?: string | null): Promise<{ ok: true; budget: GovernanceBudgetPolicy; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceApproveViolation?(projectId: string, path: string, reason: ViolationReason, options?: { worktreeId?: string | null; note?: string | null }): Promise<{ ok: true; approval: FileApproval; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceRevokeApproval?(projectId: string, approvalId: string, worktreeId?: string | null): Promise<{ ok: true; removed: boolean; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceRevertFile?(projectId: string, path: string, worktreeId?: string | null): Promise<{ ok: true; result: FileRevertResult; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceResetBreaker?(projectId: string, worktreeId?: string | null): Promise<{ ok: true; budget: GovernanceBudgetPolicy; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceRunCheck?(projectId: string, checkId: string, worktreeId?: string | null): Promise<{ ok: true; run: EvidenceLedgerEntry; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceSetToolIgnored?(projectId: string, toolId: string, ignored: boolean, worktreeId?: string | null): Promise<{ ok: true; ignoredTools: string[]; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceCustomRuleTrust?(projectId: string, ruleId: string, trusted: boolean, options?: { enabled?: boolean; worktreeId?: string | null }): Promise<{ ok: true; rule: import("./governance-host").CustomCheckRule; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceCustomRuleDelete?(projectId: string, ruleId: string, worktreeId?: string | null): Promise<{ ok: true; removed: boolean; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceAgentReportResolve?(projectId: string, reportId: string, resolved: boolean, worktreeId?: string | null): Promise<{ ok: true; report: import("./governance-host").AgentCheckReport | null; state: ProjectGovernanceState } | { ok: false; error: string }>;
  governanceTraceFiles?(projectId: string, paths: string[], worktreeId?: string | null): Promise<GovernanceTraceFilesReply | { ok: false; error: string }>;
  meshSnapshot?(projectId?: string | null, focusProjectId?: string | null): Promise<MeshSnapshot | { ok: false; error: string }>;
  meshConnectMcp?(agent: string, connect: boolean, projectId?: string | null): Promise<{ ok: true; configPath: string; agents: AgentMcpStatus[] } | { ok: false; error: string }>;
  meshConnectHooks?(agent: string, projectId: string, connect: boolean): Promise<{ ok: true; connected: boolean; agents: AgentMcpStatus[] } | { ok: false; error: string }>;
  meshPickMcpConfig?(agent: string, projectId?: string | null): Promise<{ ok: true; configPath: string; agents: AgentMcpStatus[] } | { ok: false; error?: string; canceled?: boolean }>;
  meshResetMcpConfigOverride?(agent: string, projectId?: string | null): Promise<{ ok: true; agents: AgentMcpStatus[] } | { ok: false; error: string }>;
  meshPickCustomAgentFile?(): Promise<{ ok: true; path: string } | { ok: false; error?: string; canceled?: boolean }>;
  meshUpsertCustomAgent?(label: string, configPath: string, format: McpConfigFormat, projectId?: string | null): Promise<{ ok: true; agents: AgentMcpStatus[] } | { ok: false; error: string }>;
  meshRemoveCustomAgent?(agent: string, projectId?: string | null): Promise<{ ok: true; agents: AgentMcpStatus[] } | { ok: false; error: string }>;
  meshOpenReview?(projectId: string, options?: { worktreeId?: string | null; profile?: ReviewProfile; playbookId?: string | null; title?: string | null; goal?: string | null; sessionId?: string | null }): Promise<{ ok: true; session: ReviewSession; directive: McpDirective } | { ok: false; error: string }>;
  meshCancelReview?(projectId: string, sessionId: string, reason?: string | null): Promise<{ ok: true; session: ReviewSession } | { ok: false; error: string }>;
  meshDeleteReview?(projectId: string, sessionId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshCleanupDirective?(projectId: string): Promise<{ ok: true; directive: McpDirective } | { ok: false; error: string }>;
  meshCleanOrphanCargo?(): Promise<{ ok: true; deleted: number; freedBytes: number } | { ok: false; error: string }>;
  meshImportPlaybook?(): Promise<{ ok: true; playbook: PlaybookEntry; playbooks: PlaybookEntry[] } | { ok: false; error?: string; canceled?: boolean }>;
  meshOpenPlaybooksDir?(): Promise<{ ok: true; path: string } | { ok: false; error: string }>;
  meshScorecardEvaluate?(input: ScorecardInput): Promise<{ ok: true; evaluation: ScorecardEvaluation } | { ok: false; error: string }>;
  meshLaunchAgentTerminal?(projectId: string, agent: string, options?: { worktreeId?: string | null; resumeSessionId?: string | null }): Promise<{ ok: true; message: string } | { ok: false; error: string }>;
  meshRevision?(): Promise<{ ok: true; revision: string } | { ok: false; error: string }>;
  meshWorkspaceList?(options?: { projectId?: string | null; targetPage?: SurfacePageId | null; kind?: WorkspaceItemKind | null; includeClosed?: boolean }): Promise<{ ok: true; items: WorkspaceItem[] } | { ok: false; error: string }>;
  meshWorkspaceUpsert?(projectId: string, payload: Partial<WorkspaceItem> & { title: string; kind: WorkspaceItemKind }): Promise<{ ok: true; item: WorkspaceItem } | { ok: false; error: string }>;
  meshWorkspaceRespond?(projectId: string, itemId: string, options: { action: "decision" | "toggle_step" | "status"; status?: WorkspaceItemStatus | null; chosenOptionId?: string | null; userNote?: string | null; stepId?: string | null; done?: boolean | null }): Promise<{ ok: true; item: WorkspaceItem } | { ok: false; error: string }>;
  meshWorkspaceDelete?(projectId: string, itemId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshStyleGet?(): Promise<{ ok: true; styleConfig: StyleConfigState } | { ok: false; error: string }>;
  meshStyleSet?(profile: StyleProfile, projectId?: string | null): Promise<{ ok: true; styleConfig: StyleConfigState } | { ok: false; error: string }>;
  meshStyleReset?(projectId?: string | null): Promise<{ ok: true; styleConfig: StyleConfigState } | { ok: false; error: string }>;
  meshStyleApplyProposal?(proposalId: string, apply: boolean, projectId?: string | null): Promise<{ ok: true; styleConfig: StyleConfigState } | { ok: false; error: string }>;
  meshSyncSkills?(targetId: string, options?: { projectId?: string | null; forceOverwrite?: boolean }): Promise<{ ok: true; report: SkillSyncReport; skillTargets: SkillSyncTarget[] } | { ok: false; error: string }>;
  meshInstallCliShim?(): Promise<{ ok: true; cliShim: CliShimStatus } | { ok: false; error: string }>;
  meshViewResolve?(viewId: string, projectId?: string | null): Promise<{ ok: true; resolved: ResolvedCustomView } | { ok: false; error: string }>;
  meshViewConfirm?(viewId: string, pin?: boolean | null): Promise<{ ok: true; view: CustomViewSpec } | { ok: false; error: string }>;
  meshViewPin?(viewId: string, pinned: boolean): Promise<{ ok: true; view: CustomViewSpec } | { ok: false; error: string }>;
  meshViewDelete?(viewId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshViewImportTemplate?(projectId: string, templateId: string): Promise<{ ok: true; resolved: ResolvedCustomView } | { ok: false; error: string }>;
  meshContextHealth?(options?: { projectId?: string | null; agent?: string | null; hours?: number }): Promise<{ ok: true; summary: ContextHealthSummary } | { ok: false; error: string }>;
  meshSessionBloat?(sessionKey: string): Promise<{ ok: true; report: SessionBloatReport } | { ok: false; error: string }>;
  meshHandoffBuild?(projectId: string, options?: { worktreeId?: string | null; sessionKey?: string | null; targetAgent?: string | null; sections?: HandoffSections | null; writeFile?: boolean; markdownOverride?: string | null }): Promise<{ ok: true; bundle: HandoffBundle } | { ok: false; error: string }>;
  meshLessonAdd?(input: { projectId?: string | null; scope?: LessonScope; category: LessonCategory; triggerPaths?: string[]; symptom: string; rule: string; sourceAgent?: string | null; sourceSession?: string | null }): Promise<{ ok: true; lesson: LessonEntry } | { ok: false; error: string }>;
  meshLessonDelete?(lessonId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshVisualGateGet?(projectId: string, options?: { worktreeId?: string | null; scan?: boolean }): Promise<{ ok: true; policy: import("./mesh-host").VisualGatePolicy; rules: import("./mesh-host").VisualRedlineRuleMeta[]; scan?: CheckRunResult | null } | { ok: false; error: string }>;
  meshVisualGateSet?(projectId: string, patch: { mode?: import("./mesh-host").VisualGateMode; stopHookEnabled?: boolean; autoRecordLesson?: boolean; disabledRules?: string[]; ignorePaths?: string[] }): Promise<{ ok: true; policy: import("./mesh-host").VisualGatePolicy } | { ok: false; error: string }>;
  meshCompareList?(projectId?: string | null): Promise<{ ok: true; sessions: import("./mesh-host").CompareSessionSpec[] } | { ok: false; error: string }>;
  meshCompareUpsert?(input: { id?: string | null; projectId: string; title?: string | null; beforeLabel?: string | null; afterLabel?: string | null; beforeUrl?: string | null; afterUrl?: string | null; viewportPreset?: import("./mesh-host").CompareViewportPreset; layoutMode?: import("./mesh-host").CompareLayoutMode; playbackRate?: number; syncScroll?: boolean; syncClick?: boolean }): Promise<{ ok: true; session: import("./mesh-host").CompareSessionSpec } | { ok: false; error: string }>;
  meshCompareDelete?(sessionId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshCompareBridgePrepare?(beforeUrl?: string | null, afterUrl?: string | null): Promise<{ ok: true; bridge: import("./mesh-host").PreparedCompareBridge } | { ok: false; error: string }>;
  meshVisualAnnotate?(input: { projectId: string; worktreeId?: string | null; sessionId?: string | null; side?: string | null; title?: string | null; note: string; expected?: string | null; category?: string | null; selector?: string | null; componentStack?: string[]; viewport?: string | null; beforeAfterRef?: string | null; animationTimestampMs?: number | null; playbackRate?: number | null; computedSummary?: string | null; recordLesson?: boolean; lessonRule?: string | null }): Promise<{ ok: true; result: import("./mesh-host").VisualAnnotationResult } | { ok: false; error: string }>;
  meshFindingPromoteLesson?(projectId: string, itemId: string, options?: { category?: LessonCategory; rule?: string | null }): Promise<{ ok: true; finding: import("./mesh-host").WorkspaceItem; lesson: LessonEntry } | { ok: false; error: string }>;
  meshPerfList?(projectId?: string | null): Promise<{ ok: true; runs: import("./mesh-host").PerfAutopsyRun[]; evidenceCards: import("./mesh-host").PerfEvidenceCard[] } | { ok: false; error: string }>;
  meshPerfRecord?(input: import("./mesh-host").RecordPerfAutopsyInput): Promise<{ ok: true; run: import("./mesh-host").PerfAutopsyRun; evidenceCards: import("./mesh-host").PerfEvidenceCard[] } | { ok: false; error: string }>;
  meshPerfProbeHttp?(input: { projectId: string; url: string; runs?: number | null; phase?: import("./mesh-host").PerfPhase | null; groupKey?: string | null; title?: string | null }): Promise<{ ok: true; run: import("./mesh-host").PerfAutopsyRun; evidenceCards: import("./mesh-host").PerfEvidenceCard[] } | { ok: false; error: string }>;
  meshPerfDelete?(runId: string): Promise<{ ok: true; removed: boolean } | { ok: false; error: string }>;
  meshPerfDispatchFinding?(projectId: string, groupKey: string, options?: { recordLesson?: boolean }): Promise<{ ok: true; result: import("./mesh-host").PerfDispatchResult } | { ok: false; error: string }>;
  meshSignalsList?(options?: { projectId?: string | null; includeResolved?: boolean }): Promise<{ ok: true; revision: number; unreadCount: number; signals: unknown[] } | { ok: false; error: string }>;
  meshSignalsAck?(signalId: string, options?: { acked?: boolean; resolved?: boolean }): Promise<{ ok: true; signal: unknown } | { ok: false; error: string }>;
  meshReportUiFault?(input: { dedupeKey: string; title: string; summary: string; severity?: "p0" | "p1" | "p2" }): Promise<{ ok: true; revision: number } | { ok: false; error: string }>;
  openFolder(projectId: string, worktreeId?: string | null): Promise<{ ok: boolean }>;
  openUrl(url: string): Promise<{ ok: boolean }>;
}

declare global {
  interface Window {
    projectBridge?: ProjectBridge;
    __helmPendingOpenBoard?: boolean;
  }
}

export const PROJECT_ERRORS: Record<string, string> = {
  PROJECT_BRIDGE_UNAVAILABLE: "当前环境暂不支持桌面项目功能（请通过桌面端运行）。",
  PROJECT_NOT_FOUND: "未找到所选项目或目录已移除。",
  PROJECT_PATH_REJECTED: "所选路径不在允许的项目范围内。",
  PROJECT_DOC_UNAVAILABLE: "无法读取该文档或超出文本大小限制。",
  PROJECT_NOT_GIT: "当前项目目录尚未初始化 Git 仓库。",
  PROJECT_GIT_FAILED: "Git 命令执行失败，请检查仓库状态后重试。",
  PROJECT_BRANCH_INVALID: "分支名称不符合 Git 命名规则。",
  PROJECT_WORKTREE_MAIN: "主工作树不可直接移除。",
  PROJECT_GITHUB_UNAVAILABLE: "未能读取 GitHub 仓库信息，请检查 gh 登录状态或网络连接。",
  PROJECT_PR_INVALID: "请填写有效的 PR 标题和分支信息。",
  PROJECT_CLONE_TARGET_EXISTS: "目标文件夹下已存在同名非空目录，请换一个父目录。",
  PROJECT_STORAGE_UNAVAILABLE: "当前环境暂不支持构建产物空间扫描（请通过桌面端运行）。",
  PROJECT_STORAGE_EMPTY: "请先选择至少一个可清理的构建产物目录。",
  PROJECT_STORAGE_TOO_MANY_ITEMS: "单次最多清理 200 个目录，请分批选择后再清理。",
};

export function projectErrorMessage(code: string | null | undefined, fallback = "操作没有完成，请重试。"): string {
  if (!code) return fallback;
  return PROJECT_ERRORS[code] ?? (code.startsWith("PROJECT_") ? fallback : code);
}

export function normalizePathKey(value: string | null | undefined): string {
  if (!value) return "";
  return value.replaceAll("\\", "/").replace(/\/+$/, "").toLowerCase();
}

export function matchProjectForCwd(projects: ProjectEntry[], cwd: string | null | undefined): ProjectEntry | null {
  const key = normalizePathKey(cwd);
  if (!key) return null;
  for (const project of projects) {
    if (normalizePathKey(project.root) === key) return project;
    if (project.worktreePaths.some(p => normalizePathKey(p) === key)) return project;
    if (project.aliasPaths?.some(p => normalizePathKey(p) === key)) return project;
  }
  for (const project of projects) {
    const rootKey = normalizePathKey(project.root);
    if (rootKey && key.startsWith(rootKey + "/")) return project;
    if (project.worktreePaths.some(p => {
      const wp = normalizePathKey(p);
      return Boolean(wp) && key.startsWith(wp + "/");
    })) return project;
    if (project.aliasPaths?.some(p => {
      const ap = normalizePathKey(p);
      return Boolean(ap) && key.startsWith(ap + "/");
    })) return project;
  }
  return null;
}

export interface ProjectSelectionState {
  projects: ProjectEntry[];
  loading: boolean;
  error: string;
  selectedId: string | null;
  tab: ProjectTab;
  focusCwd: string | null;
  focusName: string | null;
  focusWorktreeId: string | null;
  focusCommitHash: string | null;
  seq: number;
  activeGit: GitState | null;
}

let selectionState: ProjectSelectionState = {
  projects: [],
  loading: false,
  error: "",
  selectedId: null,
  tab: "overview",
  focusCwd: null,
  focusName: null,
  focusWorktreeId: null,
  focusCommitHash: null,
  seq: 0,
  activeGit: null,
};

const listeners = new Set<() => void>();
const notify = () => { for (const listener of listeners) listener(); };
let inFlightListPromise: Promise<ProjectListReply> | null = null;
let lastListLoadedAt = 0;

let demoProjectBridgeProvider: (() => ProjectBridge | null) | null = null;
export function registerDemoProjectBridge(provider: () => ProjectBridge | null) {
  demoProjectBridgeProvider = provider;
}

export function getProjectBridge(): ProjectBridge | null {
  return typeof window !== "undefined" ? (window.projectBridge ?? demoProjectBridgeProvider?.() ?? null) : null;
}

export const projectNavigation = {
  setTab(tab: ProjectTab) {
    if (selectionState.tab === tab) return;
    selectionState = { ...selectionState, tab };
    notify();
  },
  selectProject(projectId: string | null) {
    if (selectionState.selectedId === projectId) return;
    selectionState = { ...selectionState, selectedId: projectId, activeGit: null };
    notify();
  },
  focusProject(target: { projectId?: string | null; cwd?: string | null; name?: string | null; tab?: ProjectTab; worktreeId?: string | null; commitHash?: string | null }) {
    const matched = target.projectId
      ? selectionState.projects.find(p => p.id === target.projectId) ?? null
      : matchProjectForCwd(selectionState.projects, target.cwd)
        ?? (target.name ? selectionState.projects.find(p => p.name.toLowerCase() === target.name!.toLowerCase()) ?? null : null);
    selectionState = {
      ...selectionState,
      selectedId: matched?.id ?? target.projectId ?? selectionState.selectedId,
      tab: target.tab ?? selectionState.tab,
      focusCwd: target.cwd ?? null,
      focusName: target.name ?? null,
      focusWorktreeId: target.worktreeId ?? null,
      focusCommitHash: target.commitHash ?? null,
      seq: selectionState.seq + 1,
    };
    notify();
  },
  setActiveGit(git: GitState | null) {
    let projects = selectionState.projects;
    if (git && git.isGit && git.projectId) {
      const idx = projects.findIndex(p => p.id === git.projectId);
      if (idx >= 0) {
        const prev = projects[idx];
        const activeWt = git.worktrees.find(w => w.id === git.activeWorktreeId) ?? git.worktrees[0] ?? null;
        const dirtyCount = git.worktrees.reduce((sum, w) => sum + w.dirtyFiles.length, 0);
        const nextEntry: ProjectEntry = {
          ...prev,
          isGit: true,
          branch: activeWt?.branch ?? prev.branch,
          worktreeCount: git.worktrees.length,
          dirtyCount,
          conflictCount: git.conflicts.length,
          ahead: activeWt?.ahead ?? 0,
          behind: activeWt?.behind ?? 0,
          remoteRepo: git.remoteRepo ?? prev.remoteRepo,
        };
        const changed =
          prev.isGit !== nextEntry.isGit ||
          prev.branch !== nextEntry.branch ||
          prev.worktreeCount !== nextEntry.worktreeCount ||
          prev.dirtyCount !== nextEntry.dirtyCount ||
          prev.conflictCount !== nextEntry.conflictCount ||
          prev.ahead !== nextEntry.ahead ||
          prev.behind !== nextEntry.behind ||
          prev.remoteRepo !== nextEntry.remoteRepo;
        if (changed) {
          projects = projects.slice();
          projects[idx] = nextEntry;
        }
      }
    }
    if (selectionState.activeGit === git && projects === selectionState.projects) return;
    selectionState = { ...selectionState, activeGit: git, projects };
    notify();
  },
  ensureList(maxAgeMs = 25_000): Promise<ProjectListReply> {
    if (
      !selectionState.focusCwd &&
      !selectionState.focusName &&
      lastListLoadedAt > 0 &&
      Date.now() - lastListLoadedAt < maxAgeMs
    ) {
      return Promise.resolve({ ok: true, projects: selectionState.projects });
    }
    return projectNavigation.refreshList();
  },
  async refreshList(): Promise<ProjectListReply> {
    const bridge = getProjectBridge();
    if (!bridge) {
      selectionState = { ...selectionState, loading: false, error: PROJECT_ERRORS.PROJECT_BRIDGE_UNAVAILABLE };
      notify();
      return { ok: false, error: "PROJECT_BRIDGE_UNAVAILABLE" };
    }
    if (inFlightListPromise) return inFlightListPromise;
    const silent = lastListLoadedAt > 0 || selectionState.projects.length > 0;
    if (!silent) {
      selectionState = { ...selectionState, loading: true, error: "" };
      notify();
    }
    inFlightListPromise = (async (): Promise<ProjectListReply> => {
      try {
        const reply = await bridge.list();
        if (!reply.ok) {
          selectionState = { ...selectionState, loading: false, error: projectErrorMessage(reply.error) };
          notify();
          return reply;
        }
        lastListLoadedAt = Date.now();
        const list = reply.projects;
        const byCwd = selectionState.focusCwd ? matchProjectForCwd(list, selectionState.focusCwd) : null;
        const byName = !byCwd && selectionState.focusName
          ? list.find(p => p.name.toLowerCase() === selectionState.focusName!.toLowerCase()) ?? null
          : null;
        const keepExisting = selectionState.selectedId && list.some(p => p.id === selectionState.selectedId)
          ? selectionState.selectedId
          : null;
        const nextSelected = byCwd?.id ?? byName?.id ?? keepExisting ?? list[0]?.id ?? null;
        selectionState = {
          ...selectionState,
          projects: list,
          loading: false,
          error: "",
          selectedId: nextSelected,
          focusCwd: null,
          focusName: null,
        };
        notify();
        return reply;
      } catch (err) {
        const code = err instanceof Error && err.message ? err.message : "PROJECT_BRIDGE_UNAVAILABLE";
        selectionState = { ...selectionState, loading: false, error: projectErrorMessage(code) };
        notify();
        return { ok: false, error: code };
      } finally {
        inFlightListPromise = null;
      }
    })();
    return inFlightListPromise;
  },
  async addProject(): Promise<boolean> {
    const bridge = getProjectBridge();
    if (!bridge) return false;
    const reply = await bridge.add();
    if (!reply.ok) {
      selectionState = { ...selectionState, error: projectErrorMessage(reply.error) };
      notify();
      return false;
    }
    if (reply.canceled) return false;
    lastListLoadedAt = Date.now();
    selectionState = {
      ...selectionState,
      projects: reply.projects,
      selectedId: reply.projectId ?? selectionState.selectedId ?? reply.projects[0]?.id ?? null,
      error: "",
    };
    notify();
    return true;
  },
  async cloneGithubProject(repository: string): Promise<{ ok: true; canceled?: boolean; projectId?: string; localPath?: string; alreadyExisted?: boolean } | { ok: false; error: string }> {
    const bridge = getProjectBridge();
    if (!bridge?.cloneGithub) return { ok: false, error: PROJECT_ERRORS.PROJECT_BRIDGE_UNAVAILABLE };
    const reply = await bridge.cloneGithub(repository);
    if (!reply.ok) {
      return { ok: false, error: projectErrorMessage(reply.error) };
    }
    if (reply.canceled) return { ok: true, canceled: true };
    lastListLoadedAt = Date.now();
    selectionState = {
      ...selectionState,
      projects: reply.projects,
      selectedId: reply.projectId ?? selectionState.selectedId ?? reply.projects[0]?.id ?? null,
      tab: "overview",
      error: "",
    };
    notify();
    return {
      ok: true,
      projectId: reply.projectId,
      localPath: reply.localPath,
      alreadyExisted: reply.alreadyExisted,
    };
  },
  async removeProject(projectId: string): Promise<boolean> {
    const bridge = getProjectBridge();
    if (!bridge) return false;
    const reply = await bridge.remove(projectId);
    if (!reply.ok) {
      selectionState = { ...selectionState, error: projectErrorMessage(reply.error) };
      notify();
      return false;
    }
    const nextSelected = selectionState.selectedId === projectId
      ? (reply.projects[0]?.id ?? null)
      : selectionState.selectedId;
    lastListLoadedAt = Date.now();
    selectionState = {
      ...selectionState,
      projects: reply.projects,
      selectedId: nextSelected,
      activeGit: selectionState.selectedId === projectId ? null : selectionState.activeGit,
      error: "",
    };
    notify();
    return true;
  },
};

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useProjectSelection(): ProjectSelectionState {
  return useSyncExternalStore(subscribe, () => selectionState);
}

export function useProjectSelector<T>(selector: (state: ProjectSelectionState) => T): T {
  return useSyncExternalStore(subscribe, () => selector(selectionState));
}

/** Match sessions whose cwd sits inside (or equals) the given worktree path, newest first. */
export function matchWorktreeSessions<T extends { cwd: string | null; end?: string }>(
  wtPath: string,
  sessions: readonly T[],
): T[] {
  const key = normalizePathKey(wtPath);
  if (!key) return [];
  const matched = sessions.filter(s => {
    const sk = normalizePathKey(s.cwd);
    return Boolean(sk) && (sk === key || sk.startsWith(key + "/"));
  });
  return matched.sort((a, b) => {
    const be = b.end ?? "";
    const ae = a.end ?? "";
    return be > ae ? 1 : be < ae ? -1 : 0;
  });
}
