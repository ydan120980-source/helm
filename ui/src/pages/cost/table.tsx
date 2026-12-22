import { useState } from "react";
import { IconChevronRight } from "@tabler/icons-react";
import { AgentMark, Button, Card, IconButton, EmptyState, LineChart, SearchField, Segmented, StackBar, TipCard, Value } from "@ui/kit";
import type { CostHost, CostRow, CostSnapshot } from "@ui/data/cost-host";
import { SpeedCell } from "../perf-card";
import { CostAmount } from "./amount";

export function RowSpark({ row }: { row: CostRow }) {
  const [active, setActive] = useState<number | null>(null);
  if (!row.points.length) return null;
  return <LineChart
    variant="spark"
    size="row"
    x={row.points.map(point => ({ key: point.key, label: point.label }))}
    series={[{ key: "tokens", label: "Token", tone: "cost:line", style: "area", values: row.points.map(point => point.value) }]}
    active={active}
    onActiveChange={setActive}
    tooltip={index => {
      const point = row.points[index];
      return point ? <TipCard title={point.key} rows={[{ key: "tokens", label: "Token", tone: "cost:line",
        value: <Value value={point.value === null ? null : point.readout.slice(point.key.length + 3)} unknown="未报告" /> }]} /> : null;
    }}
    aria-label={row.name + " 的每日 Token"} />;
}

export function CostTableView({ host, snapshot }: { host: CostHost; snapshot: CostSnapshot }) {
  const { state, view } = snapshot;
  const open = (row: CostRow) => row.other ? host.set({ all: true }) : host.set({ open: state.open === row.key ? null : row.key });
  const sort = (value: "tokens" | "cost", label: string) => {
    const active = state.sort === value;
    return (
      <Button
        variant="ghost"
        size="compact"
        aria-pressed={active}
        className={active ? "text-foreground font-semibold" : "text-muted-foreground"}
        onClick={() => host.set({ sort: value })}
      >
        {label}{active ? " ↓" : ""}
      </Button>
    );
  };

  // Fixed-area responsive grid defined in theme CSS (zero horizontal scrolling).
  const gridCols = "cost-detail-grid";

  return <section data-cost-table-section>
    <Card title="费用明细" meta={<Segmented
      value={state.by}
      onChange={host.group}
      size="compact"
      aria-label="按什么分组"
      items={[{ value: "model", label: "模型 " + view.counts.model }, { value: "agent", label: "Agent " + view.counts.agent }]} />}>
      <div className="flex min-w-0 flex-col gap-3 overflow-x-hidden" data-cost-table data-compare={Boolean(view.span.compare)}>
        {view.search ? <SearchField
          value={state.query}
          onChange={query => host.set({ query })}
          placeholder={state.by === "agent" ? "筛选 Agent" : "筛选模型或 Agent"}
          aria-label="筛选列表" /> : null}
        {view.table.length ? <div className="flex min-w-0 flex-col divide-y divide-border/35" role="table" aria-label="费用明细列表">
          <div className={gridCols + " pb-2 text-caption font-medium text-muted-foreground"} role="row">
            <span role="columnheader" className="min-w-0 truncate">{state.by === "agent" ? "Agent · 模型数" : "模型 · 使用方"}</span>
            <span role="columnheader" className="flex justify-end">{sort("tokens", "Token")}</span>
            <span role="columnheader" className="flex justify-end">{sort("cost", "估算")}</span>
            <span role="columnheader" className="text-right">{"生成速度"}</span>
            <span role="columnheader" className="text-left">{"构成"}</span>
            <span role="columnheader" className="hidden text-left lg:block">{"走势"}</span>
            <span role="columnheader" aria-hidden="true" />
          </div>
          {view.table.map(row => {
            const expanded = state.open === row.key;
            return <div
              key={row.key}
              role="row"
              data-row-key={row.key}
              data-expanded={expanded || undefined}
              className={gridCols + " cost-detail-row cursor-pointer rounded-xl px-1.5 py-2.5 " + (expanded ? "bg-selected/50" : "")}
              onClick={event => { if (!(event.target as HTMLElement).closest("button, a, input, select, textarea")) open(row); }}
            >
              <div className="flex min-w-0 items-center gap-2.5" title={row.title}>
                <span className="inline-flex size-5 shrink-0 items-center justify-center" data-cost-row-mark={row.agent ?? undefined}>
                  {row.agent ? <AgentMark agent={row.agent} variant="icon" size={20} /> : null}
                </span>
                <span className="flex min-w-0 flex-1 flex-col">
                  <span data-cost-row-name className="truncate text-body font-medium text-foreground">{row.name}</span>
                  <small className="truncate text-micro text-muted-foreground">{row.sub}</small>
                </span>
              </div>
              <div className="flex min-w-0 flex-col items-end text-right tabular-nums leading-tight">
                <span className="text-body text-foreground">{row.tokens}</span>
                <small className="text-micro text-muted-foreground">
                  {row.share}
                  {view.span.compare && row.change ? " · " + row.change : ""}
                </small>
              </div>
              <div className="flex min-w-0 flex-col items-end text-right tabular-nums leading-tight">
                <span
                  className={"flex max-w-full truncate whitespace-nowrap " + (row.unknown ? "text-muted-foreground" : "font-semibold text-foreground")}
                  data-cost-row-amount
                  data-value={row.unknown ? "unknown" : undefined}
                >
                  <CostAmount text={row.amount} />
                </span>
                <small className="max-w-full truncate text-micro text-muted-foreground">
                  {row.rate ? row.rate + "/M" : ""}
                  {row.rate && row.note ? " · " : ""}
                  {row.note || (!row.rate ? "—" : "")}
                </small>
              </div>
              <div className="flex min-w-0 justify-end">
                <SpeedCell perf={row.perf} align="right" />
              </div>
              <div className="min-w-0">
                <StackBar
                  height={6}
                  segments={row.mix}
                  unknown={row.unknown}
                  tooltip={key => <TipCard title="费用构成 · 已计价部分" rows={row.mix.map(part => {
                    const split = part.label.indexOf(" ");
                    return { key: part.key, label: part.label.slice(0, split), value: part.label.slice(split + 1), tone: part.tone, hatched: part.pattern === "hatched", pointed: key === part.key };
                  })} />}
                  aria-label={row.name + " 的费用构成"}
                />
              </div>
              <div className="hidden min-w-0 overflow-hidden lg:flex lg:justify-end" data-cost-row-spark>
                <RowSpark row={row} />
              </div>
              <div className="flex justify-end">
                <IconButton
                  icon={IconChevronRight}
                  size="compact"
                  onClick={() => open(row)}
                  label={row.other ? "展开全部，" + row.name : row.name + " 的费用详情"}
                />
              </div>
            </div>;
          })}
        </div> : <EmptyState message={state.query ? "没有匹配“" + state.query + "”的" + (state.by === "agent" ? " Agent。" : "模型。") :
          view.rows.length ? "当前范围没有可显示的用量。" : "当前范围暂无用量。"} />}
        {state.all && !state.query && view.canFold ?
          <Button variant="ghost" size="compact" onClick={() => host.set({ all: false })}>{"收起，只看前 6 个"}</Button> : null}
      </div>
    </Card>
  </section>;
}
