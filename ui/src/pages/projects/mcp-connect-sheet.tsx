import { useState } from "react";
import { IconCheck, IconCopy, IconPlugConnected, IconShieldLock } from "@tabler/icons-react";
import { AgentMark, Button, Disclosure, Sheet, Switch, toast } from "@ui/kit";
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
      title="连接本机 Agent"
      description="接通后，你的 AI 工具可以直接在 Helm 里运行检查、同步计划与待拍板决定，并在修改前自动备份原配置。"
    >
      <div className="flex flex-col gap-4" data-mcp-connect-sheet>
        <div className="flex items-center justify-between gap-2 pb-1">
          <div className="flex items-center gap-2">
            <IconPlugConnected size={15} className="pj-tone-ok" aria-hidden="true" />
            <span className="text-caption font-semibold text-foreground">
              {`已连接 ${connectedCount}/${agents.length} 个工具`}
            </span>
          </div>
          <span className="text-micro text-muted-foreground">{"随时可一键断开还原"}</span>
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
                          {"项目级保护护栏（自动拦截受保护文件改写，并在回合结束后同步进度）"}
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
          <span>{"修改用户级连接后，重新打开对应 AI 工具即可自动加载 Helm 全部检查与规范能力。"}</span>
          <Button
            variant="ghost"
            size="compact"
            onClick={() => toast.show("所有配置写入前已在 Helm 数据目录自动保留备份")}
          >
            {"安全可撤回"}
          </Button>
        </div>
        <Disclosure flush summary="手动配置命令与路径">
          <div className="flex flex-col gap-1.5 pt-2">
            <code className="block truncate rounded-lg bg-surface-1 px-2.5 py-1.5 font-mono text-micro text-muted-foreground" title={`${mcpBinary} --mcp-server`}>
              {`"${mcpBinary}" --mcp-server`}
            </code>
          </div>
        </Disclosure>
      </div>
    </Sheet>
  );
}
