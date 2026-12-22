import { useSyncExternalStore } from "react";

// GitHub identity and sync (docs/m2/GITHUB-AND-UPDATE-20261104.md). The window holds no token: it sees the service's
// state and asks it to act. Without the bridge (the browser preview) everything reads as not configured.
// Application updates are a separate host: they need no GitHub account (./update-host).
export interface GithubRepoSummary {
  fullName: string;
  private: boolean;
  defaultBranch: string | null;
  description: string | null;
  htmlUrl: string | null;
  pushedAt: string | null;
  openIssuesCount: number;
  canPush: boolean;
  ownerMatches: boolean;
}
export interface GithubRepoOverview {
  fullName: string;
  private: boolean;
  defaultBranch: string | null;
  description: string | null;
  htmlUrl: string | null;
  pushedAt: string | null;
  openIssuesCount: number;
  stargazersCount: number;
  canPush: boolean;
  branches: string[];
  commits: { sha: string; message: string; date: string | null; author: string | null }[];
  releases: { tag: string; name: string | null; prerelease: boolean; draft: boolean; publishedAt: string | null }[];
}
export interface GithubState {
  schemaVersion: "GithubStateV1"; configured: boolean;
  deviceFlowConfigured?: boolean;
  ghCliAvailable?: boolean;
  tokenCreateUrl?: string | null;
  connection: {
    status: "none" | "pending" | "connected" | "expired";
    login: string | null; name: string | null; avatar: string | null;
    bio?: string | null; htmlUrl?: string | null; authMode?: string | null;
    connectedAt: string | null;
    device: { userCode: string; verificationUri: string; expiresAt: string } | null;
    error: string | null;
  };
  sync: { enabled: boolean; repository: string | null; status: "idle" | "syncing" | "ok" | "error"; stage?: "auth" | "aggregate" | "push" | "done" | null; lastSuccess: string | null; days: number | null; error: string | null; device: string | null };
  repositories: string[] | null;
  repositoriesError?: string | null;
  repoCatalog?: GithubRepoSummary[] | null;
  repositoriesLoading: boolean;
  installUrl: string | null;
}
export interface GithubSearchRepoItem {
  fullName: string;
  description: string | null;
  htmlUrl: string;
  defaultBranch: string | null;
  language: string | null;
  stargazersCount: number;
  forksCount: number;
  openIssuesCount: number;
  topics: string[];
  license: string | null;
  private: boolean;
  pushedAt: string | null;
  ownerLogin: string | null;
}
export interface GithubSearchReposResult {
  totalCount: number;
  items: GithubSearchRepoItem[];
}
export interface GithubRemoteTreeNode {
  name: string;
  path: string;
  kind: "dir" | "file";
  fileCount?: number;
  children?: GithubRemoteTreeNode[];
}
export interface GithubRemoteRepoInspect {
  fullName: string;
  description: string | null;
  homepage: string | null;
  htmlUrl: string;
  defaultBranch: string;
  private: boolean;
  archived: boolean;
  stargazersCount: number;
  watchersCount?: number;
  forksCount: number;
  openIssuesCount: number;
  license: string | null;
  topics: string[];
  pushedAt: string | null;
  createdAt: string | null;
  languages: { name: string; bytes: number; share: number }[];
  stackHints: string[];
  releases?: {
    tagName: string;
    name: string | null;
    publishedAt: string | null;
    htmlUrl: string;
    prerelease: boolean;
  }[];
  contributors?: {
    login: string;
    avatarUrl: string | null;
    contributions: number;
    htmlUrl: string;
  }[];
  tree: GithubRemoteTreeNode[];
  totalTreeEntries: number;
  truncatedTree: boolean;
  readme: string | null;
}
export interface GithubRemoteFile {
  path: string;
  content: string;
  truncated: boolean;
}
type Reply = { ok: true; state: GithubState } | { ok: false; error: string };
type OverviewReply = { ok: true; overview: GithubRepoOverview } | { ok: false; error: string };
type SearchReposReply = { ok: true; result: GithubSearchReposResult } | { ok: false; error: string };
type InspectRemoteReply = { ok: true; repo: GithubRemoteRepoInspect } | { ok: false; error: string };
type RemoteFileReply = { ok: true; file: GithubRemoteFile } | { ok: false; error: string };
export interface GithubBridge {
  get(): Promise<Reply>; connect(): Promise<Reply>; cancel(): Promise<Reply>; disconnect(): Promise<Reply>; repositories(): Promise<Reply>;
  connectToken?(token: string): Promise<Reply>;
  connectGh?(): Promise<Reply>;
  createRepo?(name: string): Promise<Reply>;
  repoOverview?(repository: string): Promise<OverviewReply>;
  searchRepos?(query: string, sort?: string | null, page?: number): Promise<SearchReposReply>;
  inspectRemoteRepo?(repository: string): Promise<InspectRemoteReply>;
  remoteFile?(repository: string, path: string): Promise<RemoteFileReply>;
  setSync(request: { enabled: boolean; repository: string | null }): Promise<Reply>; syncNow(): Promise<Reply>;
  copyCode(): Promise<boolean>; open(url: string): Promise<boolean>; onUpdate(callback: () => void): () => void;
}
declare global { interface Window { githubBridge?: GithubBridge } }

export const GITHUB_MESSAGES: Record<string, string> = {
  GITHUB_NOT_CONFIGURED: "当前预览版暂不支持连接 GitHub。",
  GITHUB_OFFLINE: "连不上 GitHub，请检查网络或系统代理后重试。",
  GITHUB_RATE_LIMITED: "GitHub 暂时限制了请求，请稍后再试。",
  GITHUB_AUTH_REQUIRED: "登录状态或 Token 已失效，请重新连接。",
  GITHUB_FORBIDDEN: "没有这个仓库的写入权限，请确认已授予仓库权限。",
  GITHUB_REQUEST_FAILED: "GitHub 请求没有完成，请重试。",
  GITHUB_DENIED: "你在 GitHub 上取消了授权。",
  GITHUB_CODE_EXPIRED: "验证码已过期，请重新连接。",
  GITHUB_SECURE_STORAGE_REQUIRED: "系统加密存储不可用，无法安全保存登录信息，已取消连接。",
  GITHUB_REPOSITORY_INVALID: "请输入有效的仓库名，或选择一个有写入权限的私有仓库。",
  GITHUB_NOT_CONNECTED: "请先连接 GitHub。",
  GITHUB_BUSY: "上一步还在进行，请稍等。",
  GITHUB_SYNC_CONFLICT: "同步发生冲突，请重试；若反复出现，请检查仓库中的同名文件。",
  GITHUB_GH_NOT_INSTALLED: "未检测到 GitHub CLI (gh)，可改用 Token 连接。",
  GITHUB_GH_NOT_LOGGED_IN: "本机 gh CLI 尚未登录，请先登录或改用 Token 连接。",
};
export const githubMessage = (code: string | null) => code ? GITHUB_MESSAGES[code] ?? GITHUB_MESSAGES.GITHUB_REQUEST_FAILED : "";

const OFFLINE: GithubState = {
  schemaVersion: "GithubStateV1", configured: false, deviceFlowConfigured: false, ghCliAvailable: false, tokenCreateUrl: null,
  connection: { status: "none", login: null, name: null, avatar: null, bio: null, htmlUrl: null, authMode: null, connectedAt: null, device: null, error: null },
  sync: { enabled: false, repository: null, status: "idle", stage: null, lastSuccess: null, days: null, error: null, device: null },
  repositories: null,
  repositoriesError: null,
  repoCatalog: null,
  repositoriesLoading: false,
  installUrl: null,
};
let state = OFFLINE, actionError = "", loaded = false;
const listeners = new Set<() => void>();
const publish = () => { for (const listener of listeners) listener(); };
async function apply(reply: Promise<Reply> | undefined) {
  if (!reply) return null;
  let result: GithubState | null = null;
  try { const value = await reply; if (value.ok) { state = value.state; result = value.state; actionError = ""; } else actionError = githubMessage(value.error); }
  catch { actionError = githubMessage("GITHUB_REQUEST_FAILED"); }
  publish();
  return result;
}
const load = () => apply(window.githubBridge?.get());
function subscribe(listener: () => void) {
  listeners.add(listener);
  if (!loaded) { loaded = true; void load(); window.githubBridge?.onUpdate(() => { void load(); }); }
  return () => { listeners.delete(listener); };
}
let version = 0, cached = { state, actionError };
const read = () => { if (cached.state !== state || cached.actionError !== actionError) { cached = { state, actionError }; version++; } return cached; };

export const githubActions = {
  connect: () => apply(window.githubBridge?.connect()),
  connectToken: (token: string) => apply(window.githubBridge?.connectToken?.(token)),
  connectGh: () => apply(window.githubBridge?.connectGh?.()),
  createRepo: (name: string) => apply(window.githubBridge?.createRepo?.(name)),
  repoOverview: async (repository: string): Promise<GithubRepoOverview | null> => {
    try {
      const reply = await window.githubBridge?.repoOverview?.(repository);
      if (reply?.ok) return reply.overview;
      actionError = githubMessage(reply?.error ?? "GITHUB_REQUEST_FAILED");
      publish();
      return null;
    } catch {
      actionError = githubMessage("GITHUB_REQUEST_FAILED");
      publish();
      return null;
    }
  },
  searchRepos: async (query: string, sort?: string | null, page?: number): Promise<SearchReposReply> => {
    try {
      const reply = await window.githubBridge?.searchRepos?.(query, sort ?? null, page ?? 1);
      return reply ?? { ok: false, error: "GITHUB_NOT_CONFIGURED" };
    } catch {
      return { ok: false, error: "GITHUB_REQUEST_FAILED" };
    }
  },
  inspectRemoteRepo: async (repository: string): Promise<InspectRemoteReply> => {
    try {
      const reply = await window.githubBridge?.inspectRemoteRepo?.(repository);
      return reply ?? { ok: false, error: "GITHUB_NOT_CONFIGURED" };
    } catch {
      return { ok: false, error: "GITHUB_REQUEST_FAILED" };
    }
  },
  remoteFile: async (repository: string, path: string): Promise<RemoteFileReply> => {
    try {
      const reply = await window.githubBridge?.remoteFile?.(repository, path);
      return reply ?? { ok: false, error: "GITHUB_NOT_CONFIGURED" };
    } catch {
      return { ok: false, error: "GITHUB_REQUEST_FAILED" };
    }
  },
  cancel: () => apply(window.githubBridge?.cancel()),
  disconnect: () => apply(window.githubBridge?.disconnect()),
  repositories: () => apply(window.githubBridge?.repositories()),
  setSync: (request: { enabled: boolean; repository: string | null }) => apply(window.githubBridge?.setSync(request)),
  syncNow: () => apply(window.githubBridge?.syncNow()),
  copyCode: async () => { try { return await window.githubBridge?.copyCode() ?? false; } catch { return false; } },
  open: async (url: string) => { try { return await window.githubBridge?.open(url) ?? false; } catch { return false; } },
};
export function useGithub() { return useSyncExternalStore(subscribe, read); }
