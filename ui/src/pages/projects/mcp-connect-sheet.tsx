import { useState } from "react";
import { IconCheck, IconCopy, IconPlugConnected, IconShieldLock } from "@tabler/icons-react";
import { AgentMark, Button, Sheet, Switch, toast } from "@ui/kit";
import type { AgentMcpStatus } from "@ui/data";
import { copyPlainText } from "./governance-panels";

export function McpConnectSheet({
  open,
  onOpenChange,
  mcpBinary,
  agents,
  projectName,
  onToggleMcp,
  onToggleHooks,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mcpBinary: string;
  agents: AgentMcpStatus[];
  projectName?: string | null;
  onToggleMcp: (agent: string, connect: boolean) => Promise<void>;
  onToggleHooks: (agent: string, connect: boolean) => Promise<void>;
}) {
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const connectedCount = agents.filter(a => a.mcpConnected).length;

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="lg"
      scrollable
      title="Helm 原生 MCP 与运行时护栏连接"
      description="零外部依赖内置于 helm.exe，仅在外部 Agent 调用时按需无窗口启动；修改任何配置前自动备份，随时可一键撤回。"
    >
      <div className="flex flex-col gap-4" data-mcp-connect-sheet>
        <div className="pj-mesh-scope-box">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <IconPlugConnected size={15} className="pj-tone-ok" aria-hidden="true" />
              <span className="text-caption font-semibold text-foreground">
                {`原生 MCP 服务就绪 · 已接入 ${connectedCount}/${agents.length} 个客户端`}
              </span>
            </div>
            <span className="text-micro text-muted-foreground tabular-nums">
              {"12 工具 · 8 类资源 · 6 套剧本 Prompt"}
            </span>
          </div>
          <code className="mt-2 block truncate rounded-lg bg-surface-1 px-2.5 py-1.5 font-mono text-micro text-muted-foreground" title={`${mcpBinary} --mcp-server`}>
            {`"${mcpBinary}" --mcp-server`}
          </code>
        </div>

        <div className="flex flex-col">
          {agents.map(item => {
            const mcpBusy = busyKey === `mcp:${item.agent}`;
            const hookBusy = busyKey === `hook:${item.agent}`;
            return (
              <div key={item.agent} className="pj-gov-issue-row-wrap" data-mcp-agent-row={item.agent}>
                <div className="pj-gov-issue-row">
                  <AgentMark agent={item.agent} variant="icon" size={20} />
                  <div className="min-w-0 flex-1">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-caption font-semibold text-foreground">{item.label}</span>
                      <span className="pj-pill pj-pill-neutral">
                        {item.scope === "project"
                          ? projectName ? `项目级 · ${projectName}` : "项目级"
                          : "用户级"}
                      </span>
                      {item.installed ? (
                        <span className="text-micro pj-tone-ok">{"已检测到"}</span>
                      ) : (
                        <span className="text-micro text-muted-foreground">{"未检测安装"}</span>
                      )}
                      {item.mcpConnected ? (
                        <span className="pj-pill pj-pill-ok">
                          <IconCheck size={11} aria-hidden="true" />
                          <span>{"已接入"}</span>
                        </span>
                      ) : null}
                    </div>
                    <p className="mt-0.5 text-micro text-muted-foreground">{item.note}</p>
                    {item.configPath ? (
                      <code className="mt-0.5 block truncate font-mono text-micro text-muted-foreground" title={item.configPath}>
                        {item.configPath}
                      </code>
                    ) : null}
                  </div>
                  <div className="flex shrink-0 items-center gap-2">
                    <Button
                      variant="ghost"
                      size="compact"
                      leadingIcon={IconCopy}
                      onClick={() =>
                        void copyPlainText(
                          item.manualSnippet,
                          `已复制 ${item.label} MCP 配置片段`,
                        )
                      }
                    >
                      {"复制配置"}
                    </Button>
                    <Switch
                      checked={item.mcpConnected}
                      disabled={!item.canAutoConnect || mcpBusy}
                      label={`切换 ${item.label} 的 Helm MCP 接入`}
                      labelHidden
                      onChange={async next => {
                        setBusyKey(`mcp:${item.agent}`);
                        try {
                          await onToggleMcp(item.agent, next);
                        } finally {
                          setBusyKey(null);
                        }
                      }}
                    />
                  </div>
                </div>

                {item.hookSupported ? (
                  <div className="pj-gov-issue-sub">
                    <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-surface-1 px-3 py-2">
                      <div className="flex min-w-0 items-center gap-2">
                        <IconShieldLock size={14} className="shrink-0 text-muted-foreground" aria-hidden="true" />
                        <span className="text-micro text-foreground">
                          {"项目级实时护栏 Hook（PreToolUse 越界拦截 · Stop 结束自动同步看板）"}
                        </span>
                      </div>
                      <Switch
                        checked={item.hookConnected}
                        disabled={hookBusy}
                        label={`切换 ${item.label} 运行时护栏 Hook`}
                        labelHidden
                        onChange={async next => {
                          setBusyKey(`hook:${item.agent}`);
                          try {
                            await onToggleHooks(item.agent, next);
                          } finally {
                            setBusyKey(null);
                          }
                        }}
                      />
                    </div>
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>

        <div className="flex flex-wrap items-center justify-between gap-2 pt-1 text-micro text-muted-foreground">
          <span>{"更改用户级 MCP 配置后，重新打开对应 Agent 客户端即可自动加载 Helm 全部工具与剧本。"}</span>
          <Button
            variant="ghost"
            size="compact"
            onClick={() => toast.show("所有配置写入前已在 Helm 数据目录自动保留备份")}
          >
            {"安全可撤回"}
          </Button>
        </div>
      </div>
    </Sheet>
  );
}
