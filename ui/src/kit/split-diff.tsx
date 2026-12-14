import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { IconArrowDown, IconArrowUp } from "@tabler/icons-react";
import { IconButton, Segmented } from "./controls";
import { DiffBlock } from "./diff-block";
import { FileMark } from "./side-list";
import { EmptyState } from "./surfaces";

export type DiffViewMode = "unified" | "split";

interface WordSegment {
  text: string;
  changed: boolean;
}

interface SplitLine {
  kind: "hunk" | "pair" | "file";
  hunkIndex?: number;
  header?: string;
  oldNum: string;
  oldText: string;
  oldKind: "" | "del" | "hunk";
  oldSegments?: WordSegment[] | null;
  newNum: string;
  newText: string;
  newKind: "" | "add" | "hunk";
  newSegments?: WordSegment[] | null;
}

function unquoteGitPath(raw: string): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith("\"") && trimmed.endsWith("\"") && trimmed.length >= 2) {
    return trimmed.slice(1, -1).replace(/\\"/g, "\"").replace(/\\\\/g, "\\");
  }
  return trimmed;
}

function normalizeGitHeaderPath(rawPath: string): string {
  const clean = unquoteGitPath(rawPath).replaceAll("\\", "/");
  if (clean.startsWith("a/") || clean.startsWith("b/")) return clean.slice(2);
  return clean;
}

/**
 * Splits a multi-file `git diff` / `git show` unified patch into per-file sections
 * keyed by normalized relative path (`src/app.ts`, etc.).
 */
export function splitDiffByFile(rawDiff: string): Map<string, string> {
  const map = new Map<string, string>();
  if (!rawDiff || !rawDiff.trim()) return map;
  const lines = rawDiff.replace(/\r\n?/g, "\n").split("\n");
  let currentPaths: string[] = [];
  let buffer: string[] = [];

  const flush = () => {
    if (!buffer.length || !currentPaths.length) {
      buffer = [];
      return;
    }
    const text = buffer.join("\n");
    for (const p of currentPaths) {
      if (p && !map.has(p)) map.set(p, text);
    }
    buffer = [];
  };

  for (const line of lines) {
    if (line.startsWith("diff --git ")) {
      flush();
      const rest = line.slice("diff --git ".length);
      const match = /^("[^"]+"|\S+)\s+("[^"]+"|\S+)$/.exec(rest.trim());
      if (match) {
        const oldP = normalizeGitHeaderPath(match[1]);
        const newP = normalizeGitHeaderPath(match[2]);
        currentPaths = newP === oldP ? [newP] : [newP, oldP];
      } else {
        currentPaths = [];
      }
      buffer = [line];
      continue;
    }
    if (line.startsWith("*** ") && buffer.length === 0) {
      currentPaths = [normalizeGitHeaderPath(line.slice(4))];
      buffer = [line];
      continue;
    }
    if (line.startsWith("rename to ") && buffer.length > 0) {
      const target = normalizeGitHeaderPath(line.slice("rename to ".length));
      if (target && !currentPaths.includes(target)) currentPaths.unshift(target);
    }
    if (currentPaths.length || buffer.length) {
      buffer.push(line);
    }
  }
  flush();
  return map;
}

function tokenizeLine(line: string): string[] {
  return line.match(/[A-Za-z0-9_]+|\s+|[^\sA-Za-z0-9_]+/g) ?? [];
}

function computeWordDiff(oldText: string, newText: string): {
  oldSegments: WordSegment[];
  newSegments: WordSegment[];
} | null {
  if (oldText === newText) return null;
  if (!oldText || !newText || oldText.length > 500 || newText.length > 500) return null;
  const a = tokenizeLine(oldText);
  const b = tokenizeLine(newText);
  const n = a.length;
  const m = b.length;
  if (!n || !m || n > 110 || m > 110) return null;

  const dp = new Uint16Array((n + 1) * (m + 1));
  const cols = m + 1;
  for (let i = n - 1; i >= 0; i--) {
    for (let j = m - 1; j >= 0; j--) {
      if (a[i] === b[j]) {
        dp[i * cols + j] = dp[(i + 1) * cols + (j + 1)] + 1;
      } else {
        const down = dp[(i + 1) * cols + j];
        const right = dp[i * cols + (j + 1)];
        dp[i * cols + j] = down >= right ? down : right;
      }
    }
  }

  const oldSegs: WordSegment[] = [];
  const newSegs: WordSegment[] = [];
  const pushSeg = (target: WordSegment[], text: string, changed: boolean) => {
    const prev = target[target.length - 1];
    if (prev && prev.changed === changed) prev.text += text;
    else target.push({ text, changed });
  };

  let i = 0;
  let j = 0;
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      pushSeg(oldSegs, a[i], false);
      pushSeg(newSegs, b[j], false);
      i++;
      j++;
    } else if (dp[(i + 1) * cols + j] >= dp[i * cols + (j + 1)]) {
      pushSeg(oldSegs, a[i], true);
      i++;
    } else {
      pushSeg(newSegs, b[j], true);
      j++;
    }
  }
  while (i < n) pushSeg(oldSegs, a[i++], true);
  while (j < m) pushSeg(newSegs, b[j++], true);

  return { oldSegments: oldSegs, newSegments: newSegs };
}

const SPLIT_VIRT_THRESHOLD = 160;
const SPLIT_ROW_H = 20;
const SPLIT_OVERSCAN = 32;
const SPLIT_BUCKET_ROWS = 8;

const wordDiffCache = new WeakMap<SplitLine, { oldSegments: WordSegment[]; newSegments: WordSegment[] } | null>();

function getRowWordDiff(row: SplitLine): { oldSegments: WordSegment[]; newSegments: WordSegment[] } | null {
  if (row.kind !== "pair" || row.oldKind !== "del" || row.newKind !== "add") return null;
  if (wordDiffCache.has(row)) return wordDiffCache.get(row) ?? null;
  const computed = computeWordDiff(row.oldText, row.newText);
  wordDiffCache.set(row, computed);
  return computed;
}

function parseSplitDiff(text: string, omitFileHeader = false): {
  rows: SplitLine[];
  hunkCount: number;
  hunkRowIndices: number[];
  pureSide: "add" | "del" | null;
  capped: boolean;
} {
  const rows: SplitLine[] = [];
  const hunkRowIndices: number[] = [];
  const normalized = text.replace(/\r\n?/g, "\n");
  const raw = normalized.endsWith("\n") ? normalized.slice(0, -1).split("\n") : normalized.split("\n");
  let oldLine = 1;
  let newLine = 1;
  let inHunk = false;
  let hunkCount = 0;
  let hasOldContent = false;
  let hasNewContent = false;
  let hasContext = false;
  const dels: { num: number; text: string }[] = [];
  const adds: { num: number; text: string }[] = [];

  const flushPairs = () => {
    const count = Math.max(dels.length, adds.length);
    for (let i = 0; i < count; i++) {
      const d = dels[i];
      const a = adds[i];
      if (d) hasOldContent = true;
      if (a) hasNewContent = true;
      rows.push({
        kind: "pair",
        oldNum: d ? String(d.num) : "",
        oldText: d ? d.text : "",
        oldKind: d ? "del" : "",
        newNum: a ? String(a.num) : "",
        newText: a ? a.text : "",
        newKind: a ? "add" : "",
      });
    }
    dels.length = 0;
    adds.length = 0;
  };

  for (const line of raw) {
    if (
      line.startsWith("diff --git ") ||
      line.startsWith("index ") ||
      line.startsWith("new file ") ||
      line.startsWith("deleted file ") ||
      line.startsWith("similarity index ") ||
      line.startsWith("rename from ") ||
      line.startsWith("rename to ") ||
      line.startsWith("--- ") ||
      line.startsWith("+++ ") ||
      line.startsWith("*** ")
    ) {
      flushPairs();
      if (!omitFileHeader && (line.startsWith("diff --git ") || line.startsWith("*** "))) {
        const label = line.startsWith("diff --git ")
          ? normalizeGitHeaderPath(line.slice("diff --git ".length).split(/\s+/).pop() ?? line)
          : line.slice(4);
        rows.push({
          kind: "file",
          header: label,
          oldNum: "", oldText: "", oldKind: "hunk",
          newNum: "", newText: "", newKind: "hunk",
        });
      }
      continue;
    }
    const hunk = /^@@\s+-(\d+)(?:,\d+)?\s+\+(\d+)(?:,\d+)?\s+@@(.*)$/.exec(line);
    if (hunk) {
      flushPairs();
      oldLine = Math.max(1, Number(hunk[1]));
      newLine = Math.max(1, Number(hunk[2]));
      inHunk = true;
      hunkRowIndices.push(rows.length);
      rows.push({
        kind: "hunk",
        hunkIndex: hunkCount++,
        header: line,
        oldNum: "", oldText: "", oldKind: "hunk",
        newNum: "", newText: "", newKind: "hunk",
      });
      continue;
    }
    if (line.startsWith("-")) {
      inHunk = true;
      dels.push({ num: oldLine++, text: line.slice(1) });
    } else if (line.startsWith("+")) {
      inHunk = true;
      adds.push({ num: newLine++, text: line.slice(1) });
    } else if (line.startsWith("\\")) {
      continue;
    } else {
      flushPairs();
      const body = line.startsWith(" ") ? line.slice(1) : line;
      if (inHunk) {
        hasContext = true;
        rows.push({
          kind: "pair",
          oldNum: String(oldLine++),
          oldText: body,
          oldKind: "",
          newNum: String(newLine++),
          newText: body,
          newKind: "",
        });
      }
    }
  }
  flushPairs();
  const pureSide = !hasContext && hasNewContent && !hasOldContent
    ? "add"
    : !hasContext && hasOldContent && !hasNewContent
      ? "del"
      : null;
  const maxRows = 4000;
  const capped = rows.length > maxRows;
  const finalRows = capped ? rows.slice(0, maxRows) : rows;
  const finalHunkRowIndices = capped ? hunkRowIndices.filter(idx => idx < maxRows) : hunkRowIndices;
  return {
    rows: finalRows,
    hunkCount: finalHunkRowIndices.length,
    hunkRowIndices: finalHunkRowIndices,
    pureSide,
    capped,
  };
}

function estimateSplitRowHeight(row: SplitLine, charsPerLine: number): number {
  if (row.kind !== "pair") return 28;
  const maxLen = Math.max(row.oldText.length, row.newText.length);
  const wrappedLines = Math.max(1, Math.ceil(maxLen / charsPerLine));
  return wrappedLines * 20 + 6;
}

function lowerBoundOffset(offsets: Float64Array, targetY: number): number {
  let lo = 0;
  let hi = offsets.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (offsets[mid + 1] <= targetY) lo = mid + 1;
    else hi = mid;
  }
  return lo;
}

function renderSegments(text: string, segments: WordSegment[] | null | undefined, markClass: string) {
  if (!segments) return text || " ";
  return segments.map((seg, idx) =>
    seg.changed ? <mark key={idx} className={markClass}>{seg.text}</mark> : <span key={idx}>{seg.text}</span>,
  );
}

export function firstDiffLine(diffText: string): number | null {
  if (!diffText) return null;
  const m = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,\d+)? @@/m.exec(diffText);
  if (!m) return null;
  const n = Number(m[1]);
  return Number.isSafeInteger(n) && n > 0 ? n : null;
}

export const SplitDiff = memo(function SplitDiff({
  text,
  title,
  filePath,
  added,
  removed,
  truncated = false,
  defaultMode = "split",
  query,
  current,
  embedded = false,
  actions,
}: {
  text: string;
  title?: string;
  filePath?: string | null;
  added?: number;
  removed?: number;
  truncated?: boolean;
  defaultMode?: DiffViewMode;
  query?: string;
  current?: boolean;
  embedded?: boolean;
  actions?: ReactNode;
}) {
  const [mode, setMode] = useState<DiffViewMode>(query ? "unified" : defaultMode);
  const [activeHunk, setActiveHunk] = useState(0);
  const [scrollWindow, setScrollWindow] = useState({ scrollTop: 0, viewport: 720, width: 960 });
  const scrollerRef = useRef<HTMLDivElement>(null);
  const scrollRafRef = useRef<number | null>(null);

  useEffect(() => {
    if (query) setMode("unified");
  }, [query]);

  useEffect(() => () => {
    if (scrollRafRef.current !== null) cancelAnimationFrame(scrollRafRef.current);
  }, []);

  const slicedText = useMemo(() => {
    if (!text) return "";
    if (!filePath) return text;
    const perFile = splitDiffByFile(text);
    if (!perFile.size) return text;
    const key = filePath.replaceAll("\\", "/");
    return perFile.get(key) ?? text;
  }, [text, filePath]);

  const { rows: splitRows, hunkCount, hunkRowIndices, pureSide, capped } = useMemo(
    () => (mode === "split" && slicedText
      ? parseSplitDiff(slicedText, Boolean(filePath))
      : { rows: [], hunkCount: 0, hunkRowIndices: [], pureSide: null, capped: false }),
    [mode, slicedText, filePath],
  );

  const virtualized = splitRows.length > SPLIT_VIRT_THRESHOLD;
  const rowOffsets = useMemo(() => {
    if (!virtualized) return null;
    // Estimate monospace chars per half-pane column (split pane = ~44% of container width minus gutters).
    const colWidth = Math.max(220, (scrollWindow.width - 120) / (pureSide ? 1 : 2));
    const charsPerLine = Math.max(28, Math.floor(colWidth / 7.4));
    const offsets = new Float64Array(splitRows.length + 1);
    let y = 0;
    for (let i = 0; i < splitRows.length; i++) {
      offsets[i] = y;
      y += estimateSplitRowHeight(splitRows[i], charsPerLine);
    }
    offsets[splitRows.length] = y;
    return offsets;
  }, [virtualized, splitRows, pureSide, scrollWindow.width]);

  const { startIdx, endIdx, topPad, bottomPad } = useMemo(() => {
    if (!virtualized || !rowOffsets) return { startIdx: 0, endIdx: splitRows.length, topPad: 0, bottomPad: 0 };
    const topIdx = lowerBoundOffset(rowOffsets, scrollWindow.scrollTop);
    const botIdx = lowerBoundOffset(rowOffsets, scrollWindow.scrollTop + scrollWindow.viewport);
    const end = Math.min(splitRows.length, botIdx + SPLIT_OVERSCAN + 1);
    const start = Math.min(end, Math.max(0, topIdx - SPLIT_OVERSCAN));
    const totalH = rowOffsets[splitRows.length];
    return {
      startIdx: start,
      endIdx: end,
      topPad: rowOffsets[start],
      bottomPad: Math.max(0, totalH - rowOffsets[end]),
    };
  }, [virtualized, splitRows.length, rowOffsets, scrollWindow.scrollTop, scrollWindow.viewport]);

  const handleSplitScroll = () => {
    if (!virtualized || scrollRafRef.current !== null) return;
    scrollRafRef.current = requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const el = scrollerRef.current;
      if (!el) return;
      const quantTop = Math.floor(el.scrollTop / 120) * 120;
      const viewport = Math.max(320, el.clientHeight || 720);
      const width = Math.max(480, Math.round((el.clientWidth || 960) / 80) * 80);
      setScrollWindow(prev => (
        prev.scrollTop === quantTop && Math.abs(prev.viewport - viewport) < 40 && prev.width === width
          ? prev
          : { scrollTop: quantTop, viewport, width }
      ));
    });
  };

  useEffect(() => {
    setActiveHunk(0);
    setScrollWindow(prev => (prev.scrollTop === 0 ? prev : { ...prev, scrollTop: 0 }));
    if (scrollerRef.current) scrollerRef.current.scrollTop = 0;
  }, [slicedText, mode]);

  const jumpHunk = (delta: number) => {
    if (!hunkCount || !scrollerRef.current) return;
    const next = (activeHunk + delta + hunkCount) % hunkCount;
    setActiveHunk(next);
    const rowIdx = hunkRowIndices[next];
    if (virtualized && rowOffsets && rowIdx !== undefined) {
      scrollerRef.current.scrollTo({ top: Math.max(0, rowOffsets[rowIdx] - 12), behavior: "smooth" });
      return;
    }
    const target = scrollerRef.current.querySelector<HTMLElement>(`[data-hunk-idx="${next}"]`);
    target?.scrollIntoView({ block: "start", behavior: "smooth" });
  };

  if (!text.trim()) {
    return <EmptyState message="当前文件或提交暂无文本差异可展示。" />;
  }

  const displayTitle = filePath || title || "变更差异";

  return (
    <div className={"pj-diff-root" + (embedded ? " pj-diff-embedded" : "")} data-split-diff>
      <div className="pj-diff-toolbar">
        <div className="pj-diff-toolbar-left">
          {filePath ? <FileMark path={filePath} size={14} /> : null}
          <span className="pj-diff-title font-mono text-caption font-medium text-foreground" title={displayTitle}>
            {displayTitle}
          </span>
          {mode === "split" && pureSide ? (
            <span className="pj-pill pj-diff-pure-pill shrink-0">
              {pureSide === "add" ? "新增文件 · 全宽" : "已删除文件 · 全宽"}
            </span>
          ) : null}
          {(added || removed) ? (
            <span className="pj-diff-stats font-mono text-micro tabular-nums">
              {added ? <span className="ff-count-add">{"+" + added}</span> : null}
              {removed ? <span className="ff-count-del">{"−" + removed}</span> : null}
            </span>
          ) : null}
          {truncated ? (
            <span className="pj-diff-trunc-note shrink-0 text-micro text-muted-foreground">{"· 截断 256KB"}</span>
          ) : null}
        </div>
        <div className="pj-diff-toolbar-right">
          {mode === "split" && hunkCount > 0 ? (
            <span className="pj-diff-hunk-nav text-micro text-muted-foreground tabular-nums">
              <IconButton icon={IconArrowUp} label="上一个差异块" size="compact" onClick={() => jumpHunk(-1)} />
              <span className="px-0.5">{`${activeHunk + 1}/${hunkCount}`}</span>
              <IconButton icon={IconArrowDown} label="下一个差异块" size="compact" onClick={() => jumpHunk(1)} />
            </span>
          ) : null}
          <Segmented
            size="compact"
            value={mode}
            onChange={setMode}
            aria-label="差异对比视图"
            items={[
              { value: "split", label: "并排" },
              { value: "unified", label: "行内" },
            ]}
          />
          {actions}
        </div>
      </div>

      {mode === "unified" ? (
        <div ref={scrollerRef} className="pj-diff-scroll">
          <DiffBlock text={slicedText} query={query} current={current} fill={!embedded} embedded={embedded} />
        </div>
      ) : splitRows.length === 0 ? (
        <div className="pj-split-diff flex items-center justify-center p-6">
          <EmptyState message="此文件暂无文本行差异（可能为二进制文件、权限变更或空白差异）。" />
        </div>
      ) : pureSide ? (
        <div ref={scrollerRef} className="pj-split-diff" onScroll={handleSplitScroll}>
          <table className="pj-split-table" data-pure-side={pureSide}>
            <colgroup>
              <col className="pj-col-num" />
              <col className="pj-col-code-full" />
            </colgroup>
            <tbody>
              {topPad > 0 ? <tr aria-hidden="true"><td colSpan={2} style={{ height: topPad, padding: 0, border: 0 }} /></tr> : null}
              {splitRows.slice(startIdx, endIdx).map((row, relIdx) => {
                const idx = startIdx + relIdx;
                return row.kind === "file" || row.kind === "hunk" ? (
                  <tr
                    key={idx}
                    data-hunk-idx={row.kind === "hunk" ? row.hunkIndex : undefined}
                    className={"pj-split-row " + (row.kind === "file" ? "pj-split-file" : "pj-split-hunk")}
                  >
                    <td colSpan={2} className="font-medium">{row.header}</td>
                  </tr>
                ) : (
                  <tr key={idx} className="pj-split-row">
                    <td className={"pj-split-num " + (pureSide === "add" ? "pj-split-add" : "pj-split-del")}>{pureSide === "add" ? row.newNum : row.oldNum}</td>
                    <td className={"pj-split-code " + (pureSide === "add" ? "pj-split-add" : "pj-split-del")}>
                      {pureSide === "add" ? (row.newText || " ") : (row.oldText || " ")}
                    </td>
                  </tr>
                );
              })}
              {bottomPad > 0 ? <tr aria-hidden="true"><td colSpan={2} style={{ height: bottomPad, padding: 0, border: 0 }} /></tr> : null}
              {capped ? (
                <tr className="pj-split-row pj-split-hunk">
                  <td colSpan={2} className="text-micro">{"… 已展示前 4,000 行差异；完整内容可切换 Unified 或在编辑器中查看。"}</td>
                </tr>
              ) : null}
            </tbody>
          </table>
        </div>
      ) : (
        <div ref={scrollerRef} className="pj-split-diff" onScroll={handleSplitScroll}>
          <table className="pj-split-table">
            <colgroup>
              <col className="pj-col-num" />
              <col className="pj-col-code" />
              <col className="pj-col-num" />
              <col className="pj-col-code" />
            </colgroup>
            <tbody>
              {topPad > 0 ? <tr aria-hidden="true"><td colSpan={4} style={{ height: topPad, padding: 0, border: 0 }} /></tr> : null}
              {splitRows.slice(startIdx, endIdx).map((row, relIdx) => {
                const idx = startIdx + relIdx;
                if (row.kind === "file" || row.kind === "hunk") {
                  return (
                    <tr
                      key={idx}
                      data-hunk-idx={row.kind === "hunk" ? row.hunkIndex : undefined}
                      className={"pj-split-row " + (row.kind === "file" ? "pj-split-file" : "pj-split-hunk")}
                    >
                      <td colSpan={4} className="font-medium">{row.header}</td>
                    </tr>
                  );
                }
                const word = getRowWordDiff(row);
                return (
                  <tr key={idx} className="pj-split-row">
                    <td className={"pj-split-num " + (row.oldKind === "del" ? "pj-split-del" : !row.oldNum && !row.oldKind ? "pj-split-empty" : "")}>{row.oldNum}</td>
                    <td className={"pj-split-code " + (row.oldKind === "del" ? "pj-split-del" : !row.oldNum && !row.oldKind ? "pj-split-empty" : "")}>
                      {renderSegments(row.oldText, word?.oldSegments, "pj-word-del")}
                    </td>
                    <td className={"pj-split-num pj-split-divider " + (row.newKind === "add" ? "pj-split-add" : !row.newNum && !row.newKind ? "pj-split-empty" : "")}>{row.newNum}</td>
                    <td className={"pj-split-code " + (row.newKind === "add" ? "pj-split-add" : !row.newNum && !row.newKind ? "pj-split-empty" : "")}>
                      {renderSegments(row.newText, word?.newSegments, "pj-word-add")}
                    </td>
                  </tr>
                );
              })}
              {bottomPad > 0 ? <tr aria-hidden="true"><td colSpan={4} style={{ height: bottomPad, padding: 0, border: 0 }} /></tr> : null}
              {capped ? (
                <tr className="pj-split-row pj-split-hunk">
                  <td colSpan={4} className="text-micro">{"… 已展示前 4,000 行差异；完整内容可切换 Unified 或在编辑器中查看。"}</td>
                </tr>
              ) : null}
            </tbody>
          </table>
        </div>
      )}
    </div>
  );
});
