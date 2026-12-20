import { useState, type ReactNode } from "react";
import { AgentMark, Figure, Reveal, StackBar, Value, ValueButton } from "@ui/kit";
import type { UsageCategories, UsageClient, UsageFact, UsageHost, UsagePrice } from "@ui/data/usage-host";
import { openAgentInCost, openModelInCost } from "../stats/sync";
import { SpeedCell } from "../perf-card";

/** Holds one chart's hovered key, so a hover re-renders that chart alone, not the page section around it. */
export function Hovered({ children }: { children: (active: string | null, setActive: (key: string | null) => void) => ReactNode }) {
  const [active, setActive] = useState<string | null>(null);
  return <>{children(active, setActive)}</>;
}

export function Price({ value, size, animated = true }: { value: UsagePrice; size?: "xl" | "md" | "sm"; animated?: boolean }) {
  return <span className="inline-flex" data-usage-price-lower={value.lowerValue ?? ""} data-usage-price-upper={value.upperValue ?? ""}>
    <Reveal
      aria-label={value.label}
      trigger={size ?
        <Figure text={value.lower} size={size} unknown="未定价" animated={animated} /> :
        <Value value={value.lower} unknown="未定价" />}
      content={
        <>
          <Value value={value.bounds} />
          <span>
            {"已计价占比 "}
            <Value value={value.coverage} />
          </span>
        </>
      }
    />
  </span>;
}

export function Facts({ items, onDay, inline = false }: {
  items: UsageFact[]; onDay?: (day: string) => void; inline?: boolean;
}) {
  return <div className={inline ? "flex flex-wrap items-baseline gap-x-4 gap-y-1.5 text-caption" : "flex flex-wrap items-start gap-x-8 gap-y-4"}>
    {items.map(item =>
      <div key={item.label} className={inline ? "flex items-baseline gap-1 whitespace-nowrap" : "flex min-w-0 flex-col gap-1"} title={item.title}>
        <span className="text-caption text-muted-foreground">{item.label}</span>
        <span className={inline ? "text-caption font-semibold text-foreground" : "font-semibold"}>
          {item.day && onDay ?
            <ValueButton onClick={() => onDay(item.day!)}>{item.value}</ValueButton> :
            <Value value={item.value} />}
        </span>
      </div>
    )}
  </div>;
}

/** Labelled values beside a chart; a value with an action (the old facts list's buttons) opens what it names. */
export function AsideFacts({ items, actions = {} }: { items: UsageFact[]; actions?: Record<string, (() => void) | undefined> }) {
  return <div className="flex min-w-0 flex-col" data-usage-aside-facts>
    {items.map(item =>
      <div key={item.label} className="flex min-h-9 items-center justify-between gap-3">
        <span className="text-caption text-muted-foreground">{item.label}</span>
        <span className="text-right text-body font-semibold">
          {actions[item.label] && item.value !== null ? <ValueButton onClick={actions[item.label]!}>{item.value}</ValueButton> : <Value value={item.value} />}
        </span>
      </div>
    )}
  </div>;
}

export function Categories({ value }: { value: UsageCategories }) {
  return <div className="flex min-w-0 flex-col gap-3" data-usage-categories>
    <StackBar segments={value.segments} height={6} unknown={value.unknown} aria-label="Token 分类构成" />
    <div className="flex flex-wrap gap-4">
      {value.tiles.map(tile =>
        <span key={tile.key} title={tile.title} className="flex items-baseline gap-2 text-caption"
          data-usage-category={tile.key} data-category-state={tile.state}>
          <span className="text-muted-foreground">{tile.label}</span>
          <Value value={tile.text} />
        </span>
      )}
    </div>
  </div>;
}

export function Clients({ items, host, today = false }: { items: UsageClient[]; host: UsageHost; today?: boolean }) {
  return (
    <div className="min-w-0" data-usage-clients>
      <div className="usage-clients-grid border-b border-border/40 pb-2 text-caption font-medium text-muted-foreground">
        <span className="whitespace-nowrap">模型</span>
        <span className="usage-clients-share whitespace-nowrap text-right">占比</span>
        <span className="whitespace-nowrap text-right">输出</span>
        <span className="whitespace-nowrap text-right">缓存命中</span>
        <span className="whitespace-nowrap text-right">生成速度</span>
        <span className="whitespace-nowrap text-right">首字 / 耗时</span>
        <span className="whitespace-nowrap text-right">Token</span>
        <span className="whitespace-nowrap text-right">估算</span>
      </div>
      <div className="flex flex-col">
        {items.map((client, clientIndex) => (
          <div
            key={client.id}
            className={clientIndex > 0 ? "pt-3" : "pt-1"}
          >
            <div className="usage-clients-grid usage-clients-row min-h-10 rounded-lg px-1 py-1.5" data-usage-client-row={client.id}>
              <span className="usage-clients-agent-span flex min-w-0 items-center gap-2" data-usage-client={client.id}>
                <AgentMark agent={client.id} variant="icon" size={20} />
                <span className="shrink-0 whitespace-nowrap text-body font-semibold text-foreground">{client.name}</span>
                <span className="flex min-w-0 items-baseline gap-1 truncate whitespace-nowrap text-caption text-muted-foreground">
                  {today && client.sessions !== null && client.sessions > 0 ? (
                    <span data-usage-session-agent={client.id}>
                      <ValueButton onClick={() => host.openSessions(client.id)}>
                        {client.sessions}
                        {" 个会话"}
                      </ValueButton>
                      {" · "}
                    </span>
                  ) : null}
                  <span data-usage-client-records>
                    {client.records}
                    {" 条记录"}
                  </span>
                </span>
              </span>
              <span className="flex justify-end whitespace-nowrap text-right text-caption font-semibold tabular-nums">
                <Value value={client.tokens} />
              </span>
              <span className="flex items-center justify-end gap-1 whitespace-nowrap text-caption font-semibold tabular-nums">
                <Price value={client.price} />
                <ValueButton
                  onClick={() => openAgentInCost(client.id)}
                  aria-label={"在费用页筛选 " + client.name}
                >
                  <span className="text-muted-foreground">{"›"}</span>
                </ValueButton>
              </span>
            </div>
            {client.models.map(model => {
              const perf = model.perf;
              const ttft = perf?.ttft ?? null;
              const dur = perf?.duration ?? null;
              return (
                <div
                  key={client.id + "/" + model.key}
                  className="usage-clients-grid usage-clients-row min-h-9 rounded-lg px-1 py-1"
                  data-usage-client-model={model.key}
                >
                  <span className="flex min-w-0 items-center pl-7 text-caption">
                    <span className="truncate text-foreground" title={model.name}>{model.name}</span>
                  </span>
                  <span className="usage-clients-share flex min-w-0 items-center justify-end gap-2">
                    <span className="w-10 shrink-0">
                      <StackBar
                        height={6}
                        unknown={model.fraction === null}
                        segments={
                          model.fraction === null
                            ? []
                            : [{ key: client.id + "/" + model.key, value: model.fraction, tone: "ink:2", label: model.name + " " + (model.share ?? "未知") }]
                        }
                        aria-label={model.name + " 占比"}
                      />
                    </span>
                    <span className="shrink-0 text-caption tabular-nums">
                      <Value value={model.share} />
                    </span>
                  </span>
                  <span className="flex justify-end whitespace-nowrap text-right text-caption tabular-nums">
                    <Value value={model.output} />
                  </span>
                  <span className="flex justify-end whitespace-nowrap text-right text-caption tabular-nums">
                    <Value value={model.hit} />
                  </span>
                  <span className="flex min-w-0 justify-end">
                    <SpeedCell perf={perf} />
                  </span>
                  <span className="flex flex-col items-end whitespace-nowrap text-right text-caption tabular-nums leading-tight" data-usage-model-latency>
                    {!ttft && !dur ? (
                      <span className="text-muted-foreground">{"—"}</span>
                    ) : (
                      <>
                        <span className="text-foreground">{ttft ? "首字 " + ttft : "—"}</span>
                        {dur ? <span className="text-micro text-muted-foreground">{"耗时 " + dur}</span> : null}
                      </>
                    )}
                  </span>
                  <span className="flex justify-end whitespace-nowrap text-right text-caption tabular-nums">
                    <Value value={model.tokens} />
                  </span>
                  <span className="flex items-center justify-end gap-1 whitespace-nowrap text-caption tabular-nums">
                    <Price value={model.price} />
                    <ValueButton
                      onClick={() => openModelInCost(model.key, client.id)}
                      aria-label={"在费用页查看 " + model.name + " 的详情"}
                    >
                      <span className="text-muted-foreground">{"›"}</span>
                    </ValueButton>
                  </span>
                </div>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}
