import { memo, useEffect, useMemo, useRef, useState } from "react";
import { Highlight } from "./markdown";

const DIFF_VIRT_THRESHOLD = 250;
const DIFF_ROW_H = 19;
const DIFF_OVERSCAN = 36;
const DIFF_BUCKET_ROWS = 10;

// A change as lines: "*** path" before each file, "@@" for a place in it, then lines added, removed and kept.
// The tints say which side of the change a line is on, not whether it is good.
export const DiffBlock = memo(function DiffBlock({ text, resetKey, query = "", current, fill = false, embedded = false }: { text: string; resetKey?: string; query?: string; current?: boolean; fill?: boolean; embedded?: boolean }) {
  const lines = useMemo(() => text.split("\n"), [text]);
  const scrollerRef = useRef<HTMLDivElement>(null);
  const rafRef = useRef<number | null>(null);
  const [scrollWindow, setScrollWindow] = useState({ bucket: 0, viewport: 640 });
  const virtualized = !query && lines.length > DIFF_VIRT_THRESHOLD;

  const effectiveReset = resetKey !== undefined ? resetKey : text.slice(0, 64);
  useEffect(() => {
    setScrollWindow(prev => (prev.bucket === 0 ? prev : { ...prev, bucket: 0 }));
    if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
  }, [effectiveReset]);
  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);

  const { start, end, topPad, bottomPad } = useMemo(() => {
    if (!virtualized) return { start: 0, end: lines.length, topPad: 0, bottomPad: 0 };
    const topRow = scrollWindow.bucket * DIFF_BUCKET_ROWS;
    const visible = Math.ceil(scrollWindow.viewport / DIFF_ROW_H);
    const s = Math.max(0, topRow - DIFF_OVERSCAN);
    const e = Math.min(lines.length, topRow + visible + DIFF_OVERSCAN);
    return { start: s, end: e, topPad: s * DIFF_ROW_H, bottomPad: (lines.length - e) * DIFF_ROW_H };
  }, [virtualized, lines.length, scrollWindow]);

  const onScroll = () => {
    if (!virtualized || rafRef.current !== null) return;
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      const el = scrollerRef.current;
      if (!el) return;
      const bucket = Math.floor(el.scrollTop / (DIFF_ROW_H * DIFF_BUCKET_ROWS));
      const viewport = Math.max(320, el.clientHeight || 640);
      setScrollWindow(prev => (prev.bucket === bucket && Math.abs(prev.viewport - viewport) < 40 ? prev : { bucket, viewport }));
    });
  };

  const rootClass = fill
    ? "min-h-0 flex-1 overflow-auto bg-card py-2 font-mono text-caption text-foreground"
    : embedded
      ? "overflow-auto bg-card py-2 font-mono text-caption text-foreground"
      : "max-h-96 overflow-auto rounded-xl bg-surface-2 py-2 font-mono text-caption text-foreground";
  return <div ref={scrollerRef} className={rootClass} data-diff onScroll={onScroll}>
    <div className="inline-block min-w-full">
      {topPad > 0 ? <div aria-hidden="true" style={{ height: topPad }} /> : null}
      {lines.slice(start, end).map((line, relIdx) => {
        const index = start + relIdx;
        if (line.startsWith("*** ")) return <div key={index} className="truncate px-4 pb-1 pt-2 font-sans font-medium text-muted-foreground" data-diff-file title={line.slice(4)}>{line.slice(4)}</div>;
        const isMeta = line.startsWith("diff --git ") || line.startsWith("index ") || line.startsWith("--- ") || line.startsWith("+++ ") || line.startsWith("@@");
        const mark = isMeta ? "" : line[0];
        const kind = isMeta ? "text-muted-foreground" : mark === "+" ? "ff-diff-add" : mark === "-" ? "ff-diff-del" : "";
        return <div key={index} className={"whitespace-pre px-4 " + kind} data-diff-line={mark === "+" ? "add" : mark === "-" ? "del" : undefined}><Highlight text={line.length ? line : " "} query={query} current={current} /></div>;
      })}
      {bottomPad > 0 ? <div aria-hidden="true" style={{ height: bottomPad }} /> : null}
    </div>
  </div>;
});
