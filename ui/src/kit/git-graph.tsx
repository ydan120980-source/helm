import { memo, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { GitCommitNode } from "@ui/data/project-host";
import { AgentMark } from "./agent-mark";
import { Marquee } from "./marquee";
import { EmptyState } from "./surfaces";

const ROW_H = 30;
const LANE_W = 12;
const PAD_X = 8;
const GRAPH_VIRT_THRESHOLD = 80;
const GRAPH_OVERSCAN = 18;
const GRAPH_BUCKET_ROWS = 6;

const laneX = (lane: number) => PAD_X + lane * LANE_W;
const laneClass = (color: number) => "pj-lane-" + (((color % 8) + 8) % 8);

const REF_CLASS: Record<string, string> = {
  head: "pj-pill pj-pill-head",
  branch: "pj-pill pj-pill-branch",
  remote: "pj-pill pj-pill-remote",
  tag: "pj-pill pj-pill-tag",
  worktree: "pj-pill pj-pill-worktree",
};

function shortDate(iso: string): string {
  if (!iso) return "";
  const ms = Date.parse(iso);
  if (Number.isNaN(ms)) return iso.slice(0, 10);
  const d = new Date(ms);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mi = String(d.getMinutes()).padStart(2, "0");
  return `${mm}/${dd} ${hh}:${mi}`;
}

export interface GitCommitAttributionHint {
  agent: string;
  costUsd: number;
  confidence: string;
}

export const GitGraph = memo(function GitGraph({
  commits,
  selectedHash,
  onSelect,
  attributions,
}: {
  commits: GitCommitNode[];
  selectedHash: string | null;
  onSelect: (hash: string) => void;
  attributions?: ReadonlyMap<string, GitCommitAttributionHint>;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  const rafRef = useRef<number | null>(null);
  const [scrollWindow, setScrollWindow] = useState({ bucket: 0, viewport: 600 });

  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);

  const prepared = useMemo(() => {
    let maxLanes = 1;
    const rows = commits.map((commit, index) => {
      maxLanes = Math.max(maxLanes, commit.lanesBefore, commit.lanesAfter, commit.lane + 1);
      const prev = index > 0 ? commits[index - 1] : null;
      const incoming = prev
        ? Array.from(new Map(prev.edges.map(e => [`${e.to}:${e.color}`, e])).values())
        : [];
      return {
        commit,
        incoming,
        cx: laneX(commit.lane),
        isMerge: commit.parents.length > 1,
        visibleRefs: commit.refs.slice(0, 2),
        hiddenRefCount: Math.max(0, commit.refs.length - 2),
        dateText: shortDate(commit.date),
      };
    });
    const graphWidth = Math.max(28, PAD_X * 2 + Math.max(0, maxLanes - 1) * LANE_W);
    return { rows, graphWidth };
  }, [commits]);

  const commitsKey = `${commits.length}:${commits[0]?.hash ?? ""}:${commits.at(-1)?.hash ?? ""}`;
  useEffect(() => {
    setScrollWindow(prev => (prev.bucket === 0 ? prev : { ...prev, bucket: 0 }));
    if (listRef.current) listRef.current.scrollTop = 0;
  }, [commitsKey]);

  const virtualized = prepared.rows.length > GRAPH_VIRT_THRESHOLD;
  const { startIdx, endIdx, topPad, bottomPad } = useMemo(() => {
    if (!virtualized) return { startIdx: 0, endIdx: prepared.rows.length, topPad: 0, bottomPad: 0 };
    const topRow = scrollWindow.bucket * GRAPH_BUCKET_ROWS;
    const visible = Math.ceil(scrollWindow.viewport / ROW_H);
    const end = Math.min(prepared.rows.length, topRow + visible + GRAPH_OVERSCAN);
    const start = Math.min(end, Math.max(0, topRow - GRAPH_OVERSCAN));
    return {
      startIdx: start,
      endIdx: end,
      topPad: start * ROW_H,
      bottomPad: (prepared.rows.length - end) * ROW_H,
    };
  }, [virtualized, prepared.rows.length, scrollWindow]);

  const onScroll = () => {
    if (!virtualized || rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const el = listRef.current;
      if (!el) return;
      const bucket = Math.floor(el.scrollTop / (ROW_H * GRAPH_BUCKET_ROWS));
      const viewport = Math.max(240, el.clientHeight || 600);
      setScrollWindow(prev => (prev.bucket === bucket && Math.abs(prev.viewport - viewport) < 40 ? prev : { bucket, viewport }));
    });
  };

  if (!commits.length) {
    return <EmptyState message="当前条件没有可显示的提交记录。" />;
  }

  const { graphWidth } = prepared;
  const listStyle = { "--pj-graph-col": `${graphWidth}px` } as CSSProperties;

  return (
    <div ref={listRef} className="pj-graph-list" style={listStyle} role="listbox" aria-label="Git 提交树" onScroll={onScroll}>
      <div className="pj-graph-header">
        <span>图谱</span>
        <span>提交说明</span>
        <span>SHA</span>
        <span className="pj-graph-col-extra">作者</span>
        <span className="pj-graph-col-extra text-right">时间</span>
      </div>
      {topPad > 0 ? <div aria-hidden="true" style={{ height: topPad, flexShrink: 0 }} /> : null}
      {prepared.rows.slice(startIdx, endIdx).map(({ commit, incoming, cx, isMerge, visibleRefs, hiddenRefCount, dateText }) => {
        const selected = commit.hash === selectedHash;
        const attr = attributions?.get(commit.hash);
        const hasAttrCost = Boolean(attr && attr.confidence !== "unattributed" && (attr.costUsd > 0 || attr.agent));

        return (
          <button
            key={commit.hash}
            type="button"
            role="option"
            aria-selected={selected}
            data-selected={selected || undefined}
            data-commit-row={commit.hash}
            onClick={() => onSelect(commit.hash)}
            className="pj-graph-row"
          >
            <span className="pj-graph-lane-cell" data-graph-cell="lanes">
              <svg
                width={graphWidth}
                height={ROW_H}
                viewBox={`0 0 ${graphWidth} ${ROW_H}`}
                aria-hidden="true"
                className="block shrink-0 overflow-visible"
              >
                {incoming.map((edge, idx) => {
                  const x = laneX(edge.to);
                  return (
                    <line
                      key={"in-" + idx}
                      x1={x}
                      y1={0}
                      x2={x}
                      y2={15}
                      strokeWidth={2}
                      className={laneClass(edge.color)}
                    />
                  );
                })}
                {commit.edges.map((edge, idx) => {
                  const x1 = laneX(edge.from);
                  const x2 = laneX(edge.to);
                  const d = edge.from === edge.to
                    ? `M ${x1} 15 L ${x1} ${ROW_H}`
                    : `M ${x1} 15 C ${x1} 23, ${x2} 22, ${x2} ${ROW_H}`;
                  return (
                    <path
                      key={"out-" + idx}
                      d={d}
                      fill="none"
                      strokeWidth={2}
                      className={laneClass(edge.color)}
                    />
                  );
                })}
                <circle
                  cx={cx}
                  cy={15}
                  r={isMerge ? 4.5 : 3.5}
                  className={laneClass(commit.color)}
                />
                {isMerge ? (
                  <circle cx={cx} cy={15} r={1.8} className="fill-card" />
                ) : null}
              </svg>
            </span>

            <span className="pj-graph-desc-cell" data-graph-cell="subject">
              <Marquee text={commit.subject || "(无提交说明)"} className="min-w-0 flex-1 text-caption text-foreground" />
              {hasAttrCost && attr ? (
                <span
                  className="inline-flex shrink-0 items-center gap-1 rounded-full bg-surface-2 px-1.5 py-0.5 font-mono text-micro text-muted-foreground tabular-nums"
                  title={attr.agent ? `${attr.agent} · $${attr.costUsd.toFixed(2)}` : `$${attr.costUsd.toFixed(2)}`}
                >
                  {attr.agent ? <AgentMark agent={attr.agent} variant="icon" size={12} /> : null}
                  {attr.costUsd > 0 ? <span>{`$${attr.costUsd.toFixed(2)}`}</span> : null}
                </span>
              ) : null}
              {visibleRefs.length ? (
                <span className="pj-graph-refs" data-graph-cell="refs">
                  {visibleRefs.map((refItem, idx) => (
                    <span
                      key={idx}
                      className={REF_CLASS[refItem.kind] ?? "pj-pill pj-pill-neutral"}
                      title={refItem.label}
                    >
                      <Marquee text={refItem.label} />
                    </span>
                  ))}
                  {hiddenRefCount > 0 ? (
                    <span
                      className="pj-pill pj-pill-neutral"
                      title={commit.refs.slice(2).map(r => r.label).join(", ")}
                    >
                      {"+" + hiddenRefCount}
                    </span>
                  ) : null}
                </span>
              ) : null}
            </span>

            <span className="truncate font-mono text-micro text-muted-foreground tabular-nums" data-graph-cell="sha">
              {commit.shortHash}
            </span>
            <span className="pj-graph-col-extra truncate text-micro text-muted-foreground" data-graph-cell="author" title={commit.author}>
              {commit.author}
            </span>
            <span className="pj-graph-col-extra truncate text-right text-micro text-muted-foreground tabular-nums" data-graph-cell="date">
              {dateText}
            </span>
          </button>
        );
      })}
      {bottomPad > 0 ? <div aria-hidden="true" style={{ height: bottomPad, flexShrink: 0 }} /> : null}
    </div>
  );
});
