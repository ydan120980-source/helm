import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Avatar, Badge, Button, Card, CopyButton, Disclosure, Select, SettingRow, Switch, TaskStageCard, TextField, type TaskStageItem } from "@ui/kit";
import { projectNavigation, useViewActive } from "@ui/data";
import { isInteractiveDemoMode } from "@ui/data/demo-mode";
import { githubActions, githubMessage, useGithub } from "@ui/data/github-host";
import { Block, Section } from "./search";

const when = (value: string | null) => {
  if (!value) return "";
  const at = new Date(value);
  if (Number.isNaN(at.getTime())) return "";
  return (at.getMonth() + 1) + "/" + at.getDate() + " " + String(at.getHours()).padStart(2, "0") + ":" + String(at.getMinutes()).padStart(2, "0");
};
const authLabel = (mode: string | null | undefined) => mode === "gh" ? "GitHub CLI" : mode === "pat" ? "Access Token" : mode === "device" ? "网页授权" : "GitHub";

/** The person's GitHub: who is connected, private sync, and repository inspection for remote maintenance. */
export function AccountSection({ active }: { active: boolean }) {
  const { state, actionError } = useGithub();
  const { connection, sync, repositories, repoCatalog, repositoriesLoading, configured, deviceFlowConfigured, ghCliAvailable, tokenCreateUrl } = state;
  const visible = useViewActive("settings") && active;
  const [tokenInput, setTokenInput] = useState("");
  const [connecting, setConnecting] = useState(false);
  const [newRepoName, setNewRepoName] = useState("helm-usage-sync");
  const [creatingRepo, setCreatingRepo] = useState(false);
  const [showCreateRepo, setShowCreateRepo] = useState(false);
  const [demoSyncStep, setDemoSyncStep] = useState(-1);
  const demoSyncTimer = useRef<ReturnType<typeof setInterval> | null>(null);
  const checking = useRef(false);
  const connected = connection.status === "connected", repository = sync.repository;
  const syncing = sync.status === "syncing";
  const demoSyncAvailable = !configured && isInteractiveDemoMode();

  useEffect(() => () => { if (demoSyncTimer.current) clearInterval(demoSyncTimer.current); }, []);
  const stopDemoSync = () => {
    if (demoSyncTimer.current) { clearInterval(demoSyncTimer.current); demoSyncTimer.current = null; }
    setDemoSyncStep(-1);
  };
  const startDemoSync = () => {
    if (demoSyncTimer.current) clearInterval(demoSyncTimer.current);
    setDemoSyncStep(0);
    let step = 0;
    demoSyncTimer.current = setInterval(() => {
      step += 1;
      if (step >= 4) {
        if (demoSyncTimer.current) { clearInterval(demoSyncTimer.current); demoSyncTimer.current = null; }
        setDemoSyncStep(4);
      } else {
        setDemoSyncStep(step);
      }
    }, 850);
  };

  const syncStages: TaskStageItem[] = useMemo(() => {
    const aggDone = demoSyncStep >= 0
      ? "已聚合最近 42 天各 Agent 与模型汇总"
      : sync.days !== null
        ? `已聚合最近 ${sync.days} 天各 Agent 与模型汇总`
        : "已聚合本地各 Agent 与模型按日汇总";
    const specs = [
      { id: "agg", label: "汇总每日用量", run: "正在合并本地按日 Token 与费用记录", pending: "按天汇总各 Agent 与模型用量", done: aggDone, dur: "0.8s" },
      { id: "mask", label: "白名单脱敏校验", run: "正在按白名单过滤本机路径与全部密钥", pending: "按白名单剥离本机路径、正文与凭证", done: "100% 脱敏 · 已剥离路径、正文与密钥", dur: "0.9s" },
      { id: "push", label: "写入私有仓库", run: "正在推送结构化每日汇总至私有仓库", pending: "将脱敏每日汇总推送至目标私有仓库", done: `已推送结构化快照至 ${repository ?? "helm-usage-sync"}`, dur: "0.9s" },
      { id: "check", label: "校验远端一致", run: "正在回读远端提交摘要并核对一致性", pending: "回读远端提交摘要确认写入一致", done: "远端提交哈希一致 · 备份已是最新", dur: "0.8s" },
    ];
    if (demoSyncStep >= 0) {
      return specs.map((spec, idx) => ({
        id: spec.id,
        label: spec.label,
        detail: idx < demoSyncStep ? spec.done : idx === demoSyncStep ? spec.run : spec.pending,
        duration: idx < demoSyncStep ? spec.dur : undefined,
        status: idx < demoSyncStep ? "done" : idx === demoSyncStep ? "active" : "pending",
      }));
    }
    const failed = Boolean(sync.error);
    const done = sync.status === "ok" || Boolean(sync.lastSuccess);
    const activeIdx = syncing
      ? sync.stage === "done"
        ? 3
        : sync.stage === "push"
          ? 2
          : sync.stage === "aggregate"
            ? 1
            : 0
      : -1;
    const failIdx = !failed
      ? -1
      : sync.error === "GITHUB_AUTH_REQUIRED" || sync.error === "GITHUB_NOT_CONNECTED"
        ? 0
        : 2;
    return specs.map((spec, idx) => ({
      id: spec.id,
      label: spec.label,
      detail: syncing
        ? idx < activeIdx
          ? spec.done
          : idx === activeIdx
            ? spec.run
            : "等待执行"
        : failed && idx === failIdx
          ? githubMessage(sync.error!)
          : failed && idx < failIdx
            ? spec.done
            : done && !failed
              ? spec.done
              : "仅同步按日汇总",
      status: syncing
        ? idx < activeIdx
          ? "done"
          : idx === activeIdx
            ? "active"
            : "pending"
        : failed
          ? idx < failIdx
            ? "done"
            : idx === failIdx
              ? "fail"
              : "pending"
          : done
            ? "done"
            : "pending",
    }));
  }, [demoSyncStep, sync.days, sync.error, sync.status, sync.stage, sync.lastSuccess, syncing, repository]);

  const demoSyncRunning = demoSyncStep >= 0 && demoSyncStep < 4;
  const demoSyncDone = demoSyncStep === 4;
  const syncPhase: "idle" | "running" | "done" | "fail" =
    syncing || demoSyncRunning
      ? "running"
      : sync.error
        ? "fail"
        : demoSyncDone || sync.status === "ok" || Boolean(sync.lastSuccess)
          ? "done"
          : "idle";
  const syncStageHint = sync.stage === "push" ? "正在写入私有仓库…" : sync.stage === "aggregate" ? "正在按白名单汇总每日用量…" : sync.stage === "done" ? "正在校验远端提交…" : "正在同步…";
  const syncSubtitle = demoSyncRunning
    ? `演示同步中 · 第 ${demoSyncStep + 1} / 4 步`
    : demoSyncDone
      ? "示例汇总已同步 · 42 天数据 · 耗时 3.4s"
      : sync.error
        ? githubMessage(sync.error)
        : syncing
          ? syncStageHint
          : sync.lastSuccess
            ? "最近同步 " + when(sync.lastSuccess) + (sync.days !== null ? " · " + sync.days + " 天的数据" : "")
            : "点击后同步每日用量汇总。";

  useEffect(() => {
    if (visible && connected) void githubActions.repositories();
  }, [visible, connected, connection.login, connection.connectedAt]);
  useEffect(() => {
    if (!connected) {
      setShowCreateRepo(false);
    }
  }, [connected, connection.login]);

  const connectGh = useCallback(async () => {
    if (checking.current) return;
    checking.current = true;
    setConnecting(true);
    try { await githubActions.connectGh(); }
    finally { checking.current = false; setConnecting(false); }
  }, []);

  const connectToken = useCallback(async () => {
    const clean = tokenInput.trim();
    if (!clean || checking.current) return;
    checking.current = true;
    setConnecting(true);
    try {
      const next = await githubActions.connectToken(clean);
      if (next?.connection.status === "connected") setTokenInput("");
    } finally { checking.current = false; setConnecting(false); }
  }, [tokenInput]);

  const createSyncRepo = useCallback(async () => {
    const clean = newRepoName.trim();
    if (!clean || creatingRepo) return;
    setCreatingRepo(true);
    try {
      const next = await githubActions.createRepo(clean);
      if (next?.sync.repository) setShowCreateRepo(false);
    } finally { setCreatingRepo(false); }
  }, [newRepoName, creatingRepo]);

  const busy = syncing || repositoriesLoading || connecting || creatingRepo;
  const options = (repositories ?? []).map(value => ({ value, label: value }));
  const selected = options.some(option => option.value === repository);
  const repositoryHint = !connected ? "连接后选择" : repositoriesLoading ? "正在读取仓库…" : repositories === null ? "仓库列表暂不可用" : options.length ? "选择私有仓库" : "没有可用的私有仓库";
  const shown = connection.name || connection.login || "";

  return <Section name="account" title="账号与同步">
    <Block keywords="GitHub 登录 绑定 账号 连接 断开 Token gh CLI">
      <Card title="GitHub 账号">
        <div data-github-connection={connection.status} data-configured={configured || undefined} className="flex flex-col gap-3">
          {connection.status === "none" ? <>
            <SettingRow
              title="连接你的 GitHub 账号"
              description={connection.error ? githubMessage(connection.error) : "连接后可同步每日用量汇总，并在项目页查看已授权仓库。"}
              control={<div className="flex flex-wrap items-center gap-2">
                {ghCliAvailable ? <Button variant="primary" size="compact" loading={connecting} disabled={!configured || busy} onClick={() => { void connectGh(); }}>从 gh CLI 一键导入</Button> : null}
                {deviceFlowConfigured ? <Button variant="secondary" size="compact" disabled={!configured || busy} onClick={() => { void githubActions.connect(); }}>网页授权登录</Button> : null}
              </div>}
            />
            <div className="flex flex-col gap-2 rounded-xl bg-hover p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-caption font-medium text-foreground">使用 Personal Access Token 连接</span>
                <div className="flex items-center gap-2">
                  {!ghCliAvailable ? <Button variant="ghost" size="compact" disabled={!configured || busy} onClick={() => { void connectGh(); }}>尝试从 gh CLI 读取</Button> : null}
                  {tokenCreateUrl ? <Button variant="ghost" size="compact" onClick={() => { void githubActions.open(tokenCreateUrl); }}>生成 Token ›</Button> : null}
                </div>
              </div>
              <div className="flex flex-wrap items-end gap-2">
                <div className="min-w-0 flex-1">
                  <TextField
                    fullWidth
                    type="password"
                    label="GitHub Personal Access Token"
                    value={tokenInput}
                    onChange={setTokenInput}
                    onCommit={() => { void connectToken(); }}
                    placeholder="粘贴 ghp_... 或 github_pat_..."
                    autoComplete="off"
                    spellCheck={false}
                    disabled={!configured || busy}
                  />
                </div>
                <Button variant={ghCliAvailable ? "secondary" : "primary"} size="compact" loading={connecting} disabled={!configured || busy || tokenInput.trim().length < 8} onClick={() => { void connectToken(); }}>连接</Button>
              </div>
              <span className="text-micro text-muted-foreground">{"需勾选 repo 与 read:user 权限，Token 仅加密保存在本机。"}</span>
            </div>
          </> : null}

          {connection.status === "pending" && connection.device ? <div className="flex flex-col gap-3 py-2">
            <p className="text-body text-foreground">在 GitHub 页面输入这个代码</p>
            <div className="flex flex-wrap items-center gap-3">
              <code className="rounded-xl bg-muted px-4 py-2 font-mono text-title font-semibold tracking-widest text-foreground" data-github-code>{connection.device.userCode}</code>
              <CopyButton label="复制代码" onCopy={githubActions.copyCode} />
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button variant="primary" size="compact" onClick={() => githubActions.open(connection.device!.verificationUri)}>打开 GitHub</Button>
              <Button variant="ghost" size="compact" onClick={() => { void githubActions.cancel(); }}>取消</Button>
              <span className="text-caption text-muted-foreground">{"正在等待授权 · " + when(connection.device.expiresAt) + " 前有效"}</span>
            </div>
          </div> : null}

          {connected || connection.status === "expired" ? <SettingRow
            title={<span className="flex items-center gap-3">
              <Avatar initials={shown.slice(0, 1).toUpperCase() || "G"} label={shown} tone="indigo" size={40} photo={connection.avatar} />
              <span className="flex min-w-0 flex-col">
                <span className="flex items-center gap-2">
                  <span className="truncate text-body font-semibold text-foreground">{shown}</span>
                  <Badge tone="neutral">{authLabel(connection.authMode)}</Badge>
                </span>
                <span className="truncate text-caption text-muted-foreground">
                  {connection.login ? "@" + connection.login : ""}
                  {connection.connectedAt ? " · 连接于 " + when(connection.connectedAt) : ""}
                </span>
              </span>
            </span>}
            description={connection.status === "expired" ? githubMessage("GITHUB_AUTH_REQUIRED") : connection.bio ?? undefined}
            control={<span className="flex flex-wrap items-center gap-2">
              <Button variant="ghost" size="compact" onClick={() => window.settingsUi?.openProfile()}>自定义资料</Button>
              {connection.status === "expired" && ghCliAvailable ? <Button variant="primary" size="compact" onClick={() => { void connectGh(); }}>重新导入</Button> : null}
              <Button variant="secondary" size="compact" disabled={busy} onClick={() => { void githubActions.disconnect(); }}>断开</Button>
            </span>} /> : null}
        </div>
        {actionError ? <p role="alert" className="text-caption text-warn-text">{actionError}</p> : null}
      </Card>
    </Block>

    <Block keywords="同步 数据 仓库 私有 备份 新建">
      <Card title="私有仓库同步">
        <div data-github-sync={sync.status}>
          <SettingRow title="同步到我的私有仓库" control={<Switch labelHidden label="同步到我的私有仓库" checked={sync.enabled} disabled={!connected || busy || (!selected && !sync.enabled)} onChange={enabled => { void githubActions.setSync({ enabled, repository }); }} />} />
          <SettingRow title="同步仓库"
            description={state.repositoriesError ? githubMessage(state.repositoriesError) : connected && repositories !== null && !selected && repository ? "上次选择的仓库已不可用，请重新选择。" : connected && repositories?.length === 0 ? "没有检测到你名下的私有仓库，可直接点击右侧新建一个。" : undefined}
            control={<div className="flex flex-wrap items-center gap-2">
              <div className="w-60"><Select value={selected ? repository! : "none"} disabled={!connected || busy || !options.length} onChange={value => {
                if (value === "none") return;
                void githubActions.setSync({ enabled: true, repository: value });
              }} aria-label="同步到哪个私有仓库" options={[{ value: "none", label: repositoryHint }, ...options]} /></div>
              {connected ? <Button variant="secondary" size="compact" loading={repositoriesLoading} disabled={busy} onClick={() => { void githubActions.repositories(); }}>刷新</Button> : null}
              {connected ? <Button variant="ghost" size="compact" disabled={busy} onClick={() => setShowCreateRepo(v => !v)}>{showCreateRepo ? "收起" : "新建私有仓库"}</Button> : null}
            </div>} />
          {connected && showCreateRepo ? <div className="my-2 flex flex-wrap items-end gap-2 rounded-xl bg-hover p-3">
            <div className="min-w-0 flex-1">
              <TextField
                fullWidth
                label={`新建私有仓库（${connection.login}/）`}
                value={newRepoName}
                onChange={setNewRepoName}
                onCommit={() => { void createSyncRepo(); }}
                placeholder="helm-usage-sync"
                maxLength={100}
              />
            </div>
            <Button variant="primary" size="compact" loading={creatingRepo} disabled={busy || !newRepoName.trim()} onClick={() => { void createSyncRepo(); }}>创建并启用同步</Button>
          </div> : null}
          <div className="my-2">
            <TaskStageCard
              data-task-stage="github-sync"
              surface="inset"
              layout="sync"
              title="立即同步"
              badge={repository ?? undefined}
              subtitle={syncSubtitle}
              phase={syncPhase}
              stages={syncStages}
              priority={
                syncPhase === "running"
                  ? { label: "同步中", tone: "high" }
                  : syncPhase === "fail"
                    ? { label: "需处理", tone: "urgent" }
                    : syncPhase === "done"
                      ? { label: "已同步", tone: "ok" }
                      : { label: "待同步", tone: "normal" }
              }
              action={<div className="flex flex-wrap items-center gap-2">
                {demoSyncRunning ? (
                  <Button variant="secondary" size="compact" onClick={stopDemoSync}>取消</Button>
                ) : <>
                  <Button variant="secondary" size="compact" loading={syncing} disabled={!sync.enabled || !connected || !selected || busy} onClick={() => { void githubActions.syncNow(); }}>立即同步</Button>
                  {demoSyncAvailable ? (
                    <Button variant="ghost" size="compact" onClick={startDemoSync}>
                      {demoSyncDone ? "重播同步流程" : "体验同步流程"}
                    </Button>
                  ) : null}
                </>}
              </div>}
            />
          </div>
        </div>
        <Disclosure flush summary="会同步什么">
          <div className="flex flex-col gap-1 text-caption text-muted-foreground" data-github-sync-scope>
            <p>会同步：每天各 Agent、各模型的 Token 和估算费用汇总。</p>
            <p>不会同步：对话内容、本机路径、会话 ID、项目名或任何 API 密钥。</p>
            <p>只在你主动触发同步时写入目标私有仓库。</p>
          </div>
        </Disclosure>
      </Card>
    </Block>

    {connected ? <Block keywords="仓库 远程 维护 分支 提交 Release 项目">
      <Card title="远程仓库维护">
        <SettingRow
          title="在项目页维护已授权仓库"
          description={repoCatalog ? `已授权 ${repoCatalog.length} 个仓库，可在项目页集中查看分支、提交、Issue 与 Release 状态。` : "可在项目页集中查看已授权仓库的分支、提交、Issue 与 Release 状态。"}
          control={
            <Button
              variant="secondary"
              size="compact"
              onClick={() => {
                projectNavigation.setTab("github");
                window.appShell?.navigate("projects");
              }}
            >
              {"前往项目页 ›"}
            </Button>
          }
        />
      </Card>
    </Block> : null}
  </Section>;
}
