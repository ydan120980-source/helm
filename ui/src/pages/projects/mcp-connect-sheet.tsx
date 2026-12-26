import { useEffect, useMemo, useRef, useState } from "react";
import {
  IconCheck,
  IconChevronDown,
  IconCopy,
  IconFolderCog,
  IconPlugConnected,
  IconPlus,
  IconShieldLock,
  IconSparkles,
  IconTerminal2,
  IconTrash,
  IconX,
} from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  IconButton,
  Select,
  Sheet,
  Switch,
  TextField,
} from "@ui/kit";
import type {
  AgentMcpStatus,
  BuiltinSkillSummary,
  CliShimStatus,
  McpConfigFormat,
  SkillSyncTarget,
} from "@ui/data";
import { copyPlainText } from "./governance-panels";

const CUSTOM_FORMAT_OPTIONS: { value: McpConfigFormat; label: string }[] = [
  { value: "json_mcp_servers", label: "mcpServers（JSON）" },
  { value: "json_mcp_local", label: "mcp 数组（OpenCode）" },
  { value: "json_nested_mcp_servers", label: "mcp.servers（ZCode）" },
  { value: "toml_codex", label: "TOML（Codex）" },
  { value: "yaml_continue_dropin", label: "YAML 文件（Continue）" },
];

function compactConfigPath(raw?: string | null, scope?: string): string {
  if (!raw) return "";
  const norm = raw.replace(/\\/g, "/");
  const userHome = norm.match(/^[A-Za-z]:\/Users\/[^/]+(\/.*)$/);
  if (userHome) return `~${userHome[1]}`;
  const unixHome = norm.match(/^\/(?:Users|home)\/[^/]+(\/.*)$/);
  if (unixHome) return `~${unixHome[1]}`;
  if (scope === "project") {
    const parts = norm.split("/").filter(Boolean);
    if (parts.length >= 3) {
      return `…/${parts.slice(-2).join("/")}`;
    }
  }
  return norm;
}

function isRepairNeeded(item: AgentMcpStatus): boolean {
  return item.health === "shadow_config" || item.health === "stale_path";
}

function sortAgents(list: AgentMcpStatus[]): AgentMcpStatus[] {
  return [...list].sort((a, b) => {
    const score = (x: AgentMcpStatus) =>
      isRepairNeeded(x) ? 0 : x.mcpConnected ? 1 : x.customAgent ? 2 : x.installed ? 3 : 4;
    return score(a) - score(b);
  });
}

export function McpConnectSheet({
  open,
  onOpenChange,
  mcpBinary,
  agents,
  builtinSkills,
  skillTargets,
  cliShim,
  projectName,
  onToggleMcp,
  onToggleHooks,
  onPickConfig,
  onResetConfigOverride,
  onPickCustomFile,
  onUpsertCustomAgent,
  onRemoveCustomAgent,
  onSyncSkills,
  onInstallCliShim,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mcpBinary: string;
  agents: AgentMcpStatus[];
  builtinSkills?: BuiltinSkillSummary[];
  skillTargets?: SkillSyncTarget[];
  cliShim?: CliShimStatus | null;
  projectName?: string | null;
  onToggleMcp: (agent: string, connect: boolean) => Promise<void>;
  onToggleHooks: (agent: string, connect: boolean) => Promise<void>;
  onPickConfig?: (agent: string) => Promise<void>;
  onResetConfigOverride?: (agent: string) => Promise<void>;
  onPickCustomFile?: () => Promise<string | null>;
  onUpsertCustomAgent?: (
    label: string,
    configPath: string,
    format: McpConfigFormat,
  ) => Promise<boolean>;
  onRemoveCustomAgent?: (agent: string) => Promise<void>;
  onSyncSkills?: (targetId: string, forceOverwrite?: boolean) => Promise<void>;
  onInstallCliShim?: () => Promise<void>;
}) {
  const [busyKeys, setBusyKeys] = useState<Set<string>>(() => new Set());
  const [addingCustom, setAddingCustom] = useState(false);
  const [othersOpen, setOthersOpen] = useState(false);
  const [skillsOpen, setSkillsOpen] = useState(false);
  const [manualOpen, setManualOpen] = useState(false);
  const [customLabel, setCustomLabel] = useState("");
  const [customPath, setCustomPath] = useState("");
  const [customFormat, setCustomFormat] = useState<McpConfigFormat>("json_mcp_servers");
  const sheetRootRef = useRef<HTMLDivElement | null>(null);
  const customFormRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) {
      setAddingCustom(false);
      setCustomLabel("");
      setCustomPath("");
      setCustomFormat("json_mcp_servers");
    }
  }, [open]);

  useEffect(() => {
    if (!open || !addingCustom) return;
    const scrollTop = () => {
      const body = sheetRootRef.current?.closest<HTMLElement>("[data-sheet-body]");
      if (body) body.scrollTop = 0;
    };
    scrollTop();
    const raf = requestAnimationFrame(() => {
      scrollTop();
      const firstInput = customFormRef.current?.querySelector<HTMLInputElement>("input");
      firstInput?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(raf);
  }, [open, addingCustom]);

  const connectedCount = agents.filter(
    a => !(a.scope === "project" && !projectName) && a.mcpConnected && !isRepairNeeded(a),
  ).length;
  const repairCount = agents.filter(
    a => !(a.scope === "project" && !projectName) && isRepairNeeded(a),
  ).length;

  const { primaryAgents, otherAgents } = useMemo(() => {
    const primary: AgentMcpStatus[] = [];
    const others: AgentMcpStatus[] = [];
    for (const item of agents) {
      if (
        item.installed ||
        item.mcpConnected ||
        item.hookConnected ||
        isRepairNeeded(item) ||
        item.customAgent ||
        item.customPath
      ) {
        primary.push(item);
      } else {
        others.push(item);
      }
    }
    return {
      primaryAgents: sortAgents(primary),
      otherAgents: others,
    };
  }, [agents]);

  const runAction = async (key: string, fn: () => Promise<void>) => {
    setBusyKeys(prev => {
      const next = new Set(prev);
      next.add(key);
      return next;
    });
    try {
      await fn();
    } finally {
      setBusyKeys(prev => {
        const next = new Set(prev);
        next.delete(key);
        return next;
      });
    }
  };

  const handleSaveCustom = async () => {
    if (!onUpsertCustomAgent || !customLabel.trim() || !customPath.trim()) return;
    await runAction("custom:save", async () => {
      const ok = await onUpsertCustomAgent(
        customLabel.trim(),
        customPath.trim(),
        customFormat,
      );
      if (ok) {
        setCustomLabel("");
        setCustomPath("");
        setCustomFormat("json_mcp_servers");
        setAddingCustom(false);
      }
    });
  };

  const renderAgentRow = (item: AgentMcpStatus) => {
    const mcpBusy = busyKeys.has(`mcp:${item.agent}`);
    const hookBusy = busyKeys.has(`hook:${item.agent}`);
    const missingProjectScope = item.scope === "project" && !projectName;
    const needsRepair = !missingProjectScope && isRepairNeeded(item);
    // All runtime guard hooks are project-scoped (.claude/settings.local.json, .codex/hooks.json, etc.).
    const hookRequiresProject = !projectName;
    const showHookBar = !missingProjectScope && item.hookSupported && (item.mcpConnected || item.hookConnected);
    const pathDisplay = compactConfigPath(item.configPath, item.scope);

    return (
      <div key={item.agent} className="pj-gov-issue-row-wrap" data-mcp-agent-row={item.agent}>
        <div className="pj-mcp-row">
          <span className="mt-0.5 shrink-0">
            <AgentMark agent={item.agent} variant="icon" size={20} />
          </span>

          <div className="min-w-0 flex-1">
            <div className="flex min-w-0 items-center gap-1.5">
              <span className="truncate text-caption font-semibold text-foreground">
                {item.label}
              </span>
              <span className="pj-pill pj-pill-neutral shrink-0">
                {item.scope === "project" ? "项目级" : "用户级"}
              </span>
              {missingProjectScope ? (
                <span className="pj-pill pj-pill-warn shrink-0">{"需选项目"}</span>
              ) : needsRepair ? (
                <span className="pj-pill pj-pill-warn shrink-0">{"需修复"}</span>
              ) : item.mcpConnected ? (
                <span className="pj-pill pj-pill-ok shrink-0">
                  <IconCheck size={11} aria-hidden="true" />
                  <span>{"已接入"}</span>
                </span>
              ) : item.customAgent ? (
                <span className="pj-pill pj-pill-neutral shrink-0">{"自定义"}</span>
              ) : null}
            </div>

            <div className="mt-0.5 flex min-w-0 items-center gap-1.5">
              {missingProjectScope ? (
                <span className="truncate text-micro pj-tone-warn" data-mcp-project-scope-hint>
                  {"请先在顶栏选中具体项目后再开启项目级接入"}
                </span>
              ) : needsRepair && item.healthDetail ? (
                <span
                  className="truncate text-micro pj-tone-warn"
                  title={item.shadowConfigPath ?? item.configPath ?? undefined}
                >
                  {item.healthDetail}
                </span>
              ) : pathDisplay ? (
                <span
                  className="truncate font-mono text-micro text-muted-foreground"
                  title={item.configPath ?? undefined}
                >
                  {pathDisplay}
                </span>
              ) : item.note ? (
                <span className="truncate text-micro text-muted-foreground">{item.note}</span>
              ) : null}

              {!missingProjectScope && item.customPath && !item.customAgent && onResetConfigOverride ? (
                <button
                  type="button"
                  disabled={mcpBusy}
                  onClick={() =>
                    void runAction(`mcp:${item.agent}`, () => onResetConfigOverride(item.agent))
                  }
                  className="pj-mcp-reset-link"
                >
                  {"恢复自动"}
                </button>
              ) : null}
            </div>
          </div>

          <div className="flex shrink-0 items-center gap-1 pt-0.5">
            {needsRepair ? (
              <Button
                variant="secondary"
                size="compact"
                loading={mcpBusy}
                onClick={() => void runAction(`mcp:${item.agent}`, () => onToggleMcp(item.agent, true))}
              >
                {"修复"}
              </Button>
            ) : null}
            <span title="复制配置片段">
              <IconButton
                icon={IconCopy}
                size="compact"
                label={`复制 ${item.label} MCP 配置`}
                onClick={() =>
                  void copyPlainText(item.manualSnippet, `已复制 ${item.label} 配置片段`)
                }
              />
            </span>
            {onPickConfig && !item.customAgent ? (
              <span title={missingProjectScope ? "请先选择具体项目后再指定项目级配置" : "指定配置文件路径"}>
                <IconButton
                  icon={IconFolderCog}
                  size="compact"
                  label={`指定 ${item.label} 配置文件路径`}
                  disabled={missingProjectScope || mcpBusy}
                  onClick={() => void runAction(`mcp:${item.agent}`, () => onPickConfig(item.agent))}
                />
              </span>
            ) : null}
            {item.customAgent && onRemoveCustomAgent ? (
              <span title="移除自定义工具">
                <IconButton
                  icon={IconTrash}
                  size="compact"
                  label={`移除 ${item.label}`}
                  disabled={mcpBusy}
                  onClick={() =>
                    void runAction(`mcp:${item.agent}`, () => onRemoveCustomAgent(item.agent))
                  }
                />
              </span>
            ) : null}
            <Switch
              checked={!missingProjectScope && item.mcpConnected}
              disabled={missingProjectScope || !item.canAutoConnect || mcpBusy}
              label={`切换 ${item.label} 的 Helm MCP 接入`}
              labelHidden
              onChange={next =>
                void runAction(`mcp:${item.agent}`, () => onToggleMcp(item.agent, next))
              }
            />
          </div>
        </div>

        {showHookBar ? (
          <div
            className="pj-mcp-hook-bar"
            data-mcp-hook-row={item.agent}
          >
            <div className="flex min-w-0 flex-1 items-center gap-2">
              <IconShieldLock size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
              {hookRequiresProject ? (
                <span className="truncate text-micro text-muted-foreground" data-mcp-hook-scope-hint>
                  {"项目级越界护栏 · 请先在顶栏选中具体项目后开启"}
                </span>
              ) : (
                <span
                  className="truncate text-micro text-foreground"
                  title={item.hookConfigPath ?? undefined}
                >
                  {item.hookLabel ?? "写受保护文件前拦截，回合结束同步进度"}
                </span>
              )}
            </div>
            {!hookRequiresProject ? (
              <span className="shrink-0">
                <Switch
                  checked={item.hookConnected}
                  disabled={hookBusy}
                  label={`切换 ${item.label} 运行时护栏 Hook`}
                  labelHidden
                  onChange={next =>
                    void runAction(`hook:${item.agent}`, () => onToggleHooks(item.agent, next))
                  }
                />
              </span>
            ) : null}
          </div>
        ) : null}
      </div>
    );
  };

  const summaryBar = (
    <div
      className="flex items-center justify-between gap-2 border-b border-border/80 pb-2.5"
      data-mcp-sticky-bar
    >
      <div className="flex min-w-0 items-center gap-2">
        <IconPlugConnected size={15} className="pj-tone-ok shrink-0" aria-hidden="true" />
        <span className="shrink-0 text-caption font-semibold text-foreground tabular-nums">
          {`已连接 ${connectedCount} 个`}
        </span>
        {repairCount > 0 ? (
          <span className="pj-pill pj-pill-warn shrink-0 tabular-nums">
            {`${repairCount} 待修复`}
          </span>
        ) : null}
        {projectName ? (
          <span className="truncate text-micro text-muted-foreground">
            {`· 项目 ${projectName}`}
          </span>
        ) : null}
      </div>
      {onUpsertCustomAgent ? (
        <Button
          variant="ghost"
          size="compact"
          leadingIcon={addingCustom ? IconX : IconPlus}
          onClick={() => setAddingCustom(v => !v)}
        >
          {addingCustom ? "收起" : "自定义工具"}
        </Button>
      ) : null}
    </div>
  );

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      scrollable
      title="连接本机 Agent"
      description="自动定位生效配置文件，写入前自动备份原文件。"
      subHeader={summaryBar}
    >
      <div ref={sheetRootRef} className="flex flex-col gap-3 pt-1 pb-2" data-mcp-connect-sheet>

        {addingCustom && onUpsertCustomAgent ? (
          <div
            ref={customFormRef}
            className="flex flex-col gap-3 rounded-xl bg-surface-2 p-3 dark:bg-surface-5"
            data-mcp-custom-form
          >
            <div className="grid grid-cols-1 items-end gap-2.5 sm:grid-cols-2">
              <TextField
                label="工具名称"
                placeholder="例如 Windsurf / Trae / Zed"
                value={customLabel}
                onChange={setCustomLabel}
                maxLength={64}
                fullWidth
              />
              <div className="flex min-w-0 flex-col gap-1.5">
                <span className="pl-2.5 text-caption text-muted-foreground">{"配置格式"}</span>
                <Select
                  value={customFormat}
                  onChange={setCustomFormat}
                  options={CUSTOM_FORMAT_OPTIONS}
                  size="default"
                  aria-label="选择配置文件格式"
                />
              </div>
            </div>
            <div className="flex items-end gap-2">
              <div className="min-w-0 flex-1">
                <TextField
                  label="配置文件路径"
                  placeholder="绝对路径（.json / .jsonc / .toml / .yaml）"
                  value={customPath}
                  onChange={setCustomPath}
                  maxLength={512}
                  fullWidth
                />
              </div>
              {onPickCustomFile ? (
                <Button
                  variant="secondary"
                  size="default"
                  onClick={async () => {
                    const picked = await onPickCustomFile();
                    if (picked) setCustomPath(picked);
                  }}
                >
                  {"选择文件"}
                </Button>
              ) : null}
            </div>
            <div className="flex items-center justify-end gap-2">
              <Button variant="ghost" size="compact" onClick={() => setAddingCustom(false)}>
                {"取消"}
              </Button>
              <Button
                variant="primary"
                size="compact"
                loading={busyKeys.has("custom:save")}
                disabled={!customLabel.trim() || !customPath.trim()}
                onClick={() => void handleSaveCustom()}
              >
                {"添加到列表"}
              </Button>
            </div>
          </div>
        ) : null}

        <div className="flex flex-col" data-mcp-primary-list>
          {primaryAgents.map(renderAgentRow)}
        </div>

        {otherAgents.length > 0 ? (
          <div className="border-t border-border/40 pt-1">
            <button
              type="button"
              aria-expanded={othersOpen}
              onClick={() => setOthersOpen(v => !v)}
              className="pj-mcp-disclosure-btn"
            >
              <span className="tabular-nums">{`其他未检测到（${otherAgents.length}）`}</span>
              <IconChevronDown
                size={15}
                aria-hidden="true"
                className="pj-mcp-disclosure-chevron"
                data-open={othersOpen ? "true" : undefined}
              />
            </button>
            {othersOpen ? (
              <div className="flex flex-col pt-1" data-mcp-other-list>
                {otherAgents.map(renderAgentRow)}
              </div>
            ) : null}
          </div>
        ) : null}

        <p className="px-2 pt-0.5 text-micro text-muted-foreground">
          {"修改用户级配置后，重启对应工具即可生效。"}
        </p>

        {(skillTargets && skillTargets.length > 0) || cliShim ? (
          <div className="border-t border-border/40 pt-1" data-mcp-skills-section>
            <button
              type="button"
              aria-expanded={skillsOpen}
              onClick={() => setSkillsOpen(v => !v)}
              className="pj-mcp-disclosure-btn"
            >
              <span className="flex items-center gap-1.5">
                <IconSparkles size={14} className="text-muted-foreground" aria-hidden="true" />
                <span>{"官方技能包（helm-*）与命令行"}</span>
                {skillTargets &&
                skillTargets.some(t => t.detected && (t.missingCount > 0 || t.outdatedCount > 0)) ? (
                  <span className="pj-pill tabular-nums">{"可同步"}</span>
                ) : null}
              </span>
              <IconChevronDown
                size={15}
                aria-hidden="true"
                className="pj-mcp-disclosure-chevron"
                data-open={skillsOpen ? "true" : undefined}
              />
            </button>
            {skillsOpen ? (
              <div className="flex flex-col gap-3 px-2 pb-2 pt-2">
                {builtinSkills && builtinSkills.length > 0 ? (
                  <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                    {builtinSkills.map(sk => (
                      <div
                        key={sk.id}
                        className="flex flex-col gap-1 rounded-lg border border-border/50 bg-surface-2/60 px-3 py-2.5 dark:bg-surface-5/50"
                      >
                        <code className="whitespace-nowrap font-mono text-micro font-semibold text-foreground">
                          {sk.id}
                        </code>
                        <span className="text-micro font-medium text-foreground">
                          {sk.title}
                        </span>
                        <p className="text-micro leading-relaxed text-muted-foreground">
                          {sk.summary}
                        </p>
                      </div>
                    ))}
                  </div>
                ) : null}

                {skillTargets && skillTargets.length > 0 ? (
                  <div className="flex flex-col gap-1.5">
                    <p className="text-micro text-muted-foreground">
                      {"仅写入各工具的 helm-* 技能子目录，不触碰其他技能；检测到本地改动时默认跳过。"}
                    </p>
                    <div className="flex flex-col divide-y divide-border/40 rounded-xl border border-border/50">
                      {skillTargets
                        .filter(t => t.detected || t.syncedCount > 0 || t.modifiedCount > 0)
                        .map(target => {
                          const total = target.skills.length;
                          const syncing = busyKeys.has(`skill:${target.targetId}`);
                          const allSynced =
                            target.syncedCount === total && target.modifiedCount === 0;
                          return (
                            <div
                              key={target.targetId}
                              className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
                            >
                              <div className="min-w-0 flex-1">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className="text-caption font-medium text-foreground">
                                    {target.label}
                                  </span>
                                  <span className="pj-pill tabular-nums">
                                    {`${target.syncedCount}/${total} 已同步`}
                                  </span>
                                  {target.modifiedCount > 0 ? (
                                    <span className="pj-pill pj-pill-warn tabular-nums">
                                      {`${target.modifiedCount} 处本地修改`}
                                    </span>
                                  ) : null}
                                  {target.outdatedCount > 0 ? (
                                    <span className="pj-pill tabular-nums">
                                      {`${target.outdatedCount} 可更新`}
                                    </span>
                                  ) : null}
                                </div>
                                <div
                                  className="truncate font-mono text-micro text-muted-foreground"
                                  title={target.skillsDir}
                                >
                                  {compactConfigPath(target.skillsDir, "user")}
                                </div>
                              </div>
                              <div className="flex shrink-0 items-center gap-1.5">
                                {target.modifiedCount > 0 && onSyncSkills ? (
                                  <>
                                    <Button
                                      variant="secondary"
                                      size="compact"
                                      loading={syncing}
                                      onClick={() =>
                                        void runAction(`skill:${target.targetId}`, () =>
                                          onSyncSkills(target.targetId, false),
                                        )
                                      }
                                    >
                                      {"保留修改同步"}
                                    </Button>
                                    <Button
                                      variant="ghost"
                                      size="compact"
                                      loading={syncing}
                                      onClick={() =>
                                        void runAction(`skill:${target.targetId}`, () =>
                                          onSyncSkills(target.targetId, true),
                                        )
                                      }
                                    >
                                      {"备份后覆盖"}
                                    </Button>
                                  </>
                                ) : onSyncSkills ? (
                                  <Button
                                    variant={allSynced ? "ghost" : "secondary"}
                                    size="compact"
                                    disabled={allSynced}
                                    loading={syncing}
                                    onClick={() =>
                                      void runAction(`skill:${target.targetId}`, () =>
                                        onSyncSkills(target.targetId, false),
                                      )
                                    }
                                  >
                                    {allSynced ? "已最新" : "一键同步"}
                                  </Button>
                                ) : null}
                              </div>
                            </div>
                          );
                        })}
                    </div>
                  </div>
                ) : null}

                {cliShim ? (
                  <div className="flex flex-col gap-1.5 rounded-xl border border-border/50 bg-surface-2/60 p-2.5 dark:bg-surface-5/50">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex items-center gap-1.5 text-caption font-medium text-foreground">
                        <IconTerminal2 size={14} className="text-muted-foreground" aria-hidden="true" />
                        <span>{"本地命令行入口（helm.cmd）"}</span>
                        {cliShim.installed && cliShim.upToDate ? (
                          <span className="pj-pill pj-pill-ok">{"已安装"}</span>
                        ) : null}
                      </div>
                      <div className="flex items-center gap-1.5">
                        {onInstallCliShim ? (
                          <Button
                            variant={cliShim.installed && cliShim.upToDate ? "ghost" : "secondary"}
                            size="compact"
                            loading={busyKeys.has("cli:shim")}
                            onClick={() =>
                              void runAction("cli:shim", () => onInstallCliShim())
                            }
                          >
                            {cliShim.installed
                              ? cliShim.upToDate
                                ? "重新生成"
                                : "更新 helm.cmd"
                              : "生成 helm.cmd"}
                          </Button>
                        ) : null}
                        <span title="复制状态测试命令">
                          <IconButton
                            icon={IconCopy}
                            size="compact"
                            label="复制 Helm CLI 状态命令"
                            onClick={() =>
                              void copyPlainText(cliShim.directCommand, "已复制 Helm CLI 命令")
                            }
                          />
                        </span>
                      </div>
                    </div>
                    <p className="text-micro text-muted-foreground">
                      {`仅写入 ${compactConfigPath(cliShim.shimPath, "user")}（不修改系统环境变量 PATH），零桌面窗口冷启动。`}
                    </p>
                  </div>
                ) : null}
              </div>
            ) : null}
          </div>
        ) : null}

        <div className="border-t border-border/40 pt-1">
          <button
            type="button"
            aria-expanded={manualOpen}
            onClick={() => setManualOpen(v => !v)}
            className="pj-mcp-disclosure-btn"
          >
            <span>{"手动配置命令"}</span>
            <IconChevronDown
              size={15}
              aria-hidden="true"
              className="pj-mcp-disclosure-chevron"
              data-open={manualOpen ? "true" : undefined}
            />
          </button>
          {manualOpen ? (
            <div className="flex items-center gap-2 px-2 pb-1 pt-1.5">
              <code
                className="min-w-0 flex-1 truncate rounded-lg bg-surface-2 px-2.5 py-1.5 font-mono text-micro text-muted-foreground dark:bg-surface-5"
                title={`"${mcpBinary}" --mcp-server`}
              >
                {`"${mcpBinary}" --mcp-server`}
              </code>
              <span title="复制命令">
                <IconButton
                  icon={IconCopy}
                  size="compact"
                  label="复制手动配置命令"
                  onClick={() =>
                    void copyPlainText(`"${mcpBinary}" --mcp-server`, "已复制 MCP 启动命令")
                  }
                />
              </span>
            </div>
          ) : null}
        </div>
      </div>
    </Sheet>
  );
}
