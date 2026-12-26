import { IconCheck, IconCircleDot, IconX } from "@tabler/icons-react";
import type { SurfaceAction, SurfaceBlock } from "@ui/data";
import { Button } from "./controls";
import { Markdown } from "./markdown";
import { TokenSwatchBoard } from "./token-swatch-board";

export interface DeclarativeSurfaceHandlers {
  onOpenFile?: (relPath: string, line?: number | null) => void;
  onAction?: (action: SurfaceAction) => void;
}

/**
 * Renders safe, declarative Agent-authored UI blocks using Helm's native Kit primitives.
 * Every block inherits Helm's native typography, spacing, and active StyleProfile.
 */
export function DeclarativeSurfaceRenderer({
  blocks,
  onOpenFile,
  onAction,
}: {
  blocks: SurfaceBlock[];
} & DeclarativeSurfaceHandlers) {
  if (!blocks.length) return null;

  return (
    <div className="kit-surface-blocks" data-kit-surface-blocks>
      {blocks.map((block, index) => {
        switch (block.type) {
          case "metrics":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <div className="kit-sb-metrics">
                  {block.items.slice(0, 8).map((m, i) => (
                    <div key={i} className="kit-sb-metric">
                      <span className="flex items-center gap-1.5 text-micro text-muted-foreground">
                        {m.tone && m.tone !== "neutral" ? (
                          <span className="kit-sb-dot" data-tone={m.tone} aria-hidden="true" />
                        ) : null}
                        <span className="truncate">{m.label}</span>
                      </span>
                      <div className="mt-0.5 flex items-baseline gap-1.5">
                        <span className="text-subtitle font-semibold text-foreground tabular-nums">
                          {m.value}
                        </span>
                        {m.delta ? (
                          <span className="text-micro text-muted-foreground tabular-nums">{m.delta}</span>
                        ) : null}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            );

          case "kv":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <dl className="kit-sb-kv">
                  {block.rows.map((row, i) => (
                    <div key={i} className="kit-sb-kv-row">
                      <dt className="text-micro text-muted-foreground">{row.key}</dt>
                      <dd className="min-w-0 text-micro text-foreground">
                        {row.file && onOpenFile ? (
                          <button
                            type="button"
                            className="kit-file-link font-mono"
                            onClick={() => onOpenFile(row.file!, row.line)}
                          >
                            {row.value}
                          </button>
                        ) : (
                          <span className={row.mono ? "font-mono" : undefined}>{row.value}</span>
                        )}
                      </dd>
                    </div>
                  ))}
                </dl>
              </div>
            );

          case "list":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <div className="kit-sb-list">
                  {block.items.map((item, i) => (
                    <div key={i} className="kit-sb-list-row">
                      <div className="min-w-0 flex-1">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="text-caption font-medium text-foreground">{item.title}</span>
                          {item.badge ? (
                            <span className="kit-status-tag" data-tone={item.tone ?? "neutral"}>
                              {item.badge}
                            </span>
                          ) : null}
                          {item.meta ? (
                            <span className="text-micro text-muted-foreground tabular-nums">{item.meta}</span>
                          ) : null}
                        </div>
                        {item.subtitle ? (
                          <p className="mt-0.5 text-micro text-muted-foreground">{item.subtitle}</p>
                        ) : null}
                      </div>
                      {item.file && onOpenFile ? (
                        <button
                          type="button"
                          className="kit-file-link shrink-0 font-mono text-micro"
                          onClick={() => onOpenFile(item.file!, item.line)}
                        >
                          {item.line ? `${item.file}:${item.line}` : item.file}
                        </button>
                      ) : null}
                    </div>
                  ))}
                </div>
              </div>
            );

          case "steps":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <ol className="kit-sb-steps">
                  {block.steps.map((s, i) => (
                    <li key={i} className="kit-sb-step" data-status={s.status}>
                      <span className="kit-sb-step-icon" data-status={s.status} aria-hidden="true">
                        {s.status === "done" ? (
                          <IconCheck size={11} />
                        ) : s.status === "fail" ? (
                          <IconX size={11} />
                        ) : (
                          <IconCircleDot size={11} />
                        )}
                      </span>
                      <span className="min-w-0 flex-1">
                        <span className="text-caption text-foreground">{s.label}</span>
                        {s.detail ? (
                          <span className="ml-2 text-micro text-muted-foreground">{s.detail}</span>
                        ) : null}
                      </span>
                    </li>
                  ))}
                </ol>
              </div>
            );

          case "swatches":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <TokenSwatchBoard tokens={block.tokens} />
              </div>
            );

          case "comparison":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <div className="kit-sb-compare">
                  <div className="kit-sb-compare-head">
                    <span className="text-micro text-muted-foreground">{"维度"}</span>
                    <span className="text-micro text-muted-foreground">{block.leftLabel}</span>
                    <span className="text-micro text-muted-foreground">{block.rightLabel}</span>
                  </div>
                  {block.rows.map((r, i) => (
                    <div key={i} className="kit-sb-compare-row">
                      <span className="text-micro font-medium text-foreground">{r.label}</span>
                      <span className="text-micro text-muted-foreground">{r.left}</span>
                      <span className="text-micro text-foreground">{r.right}</span>
                    </div>
                  ))}
                </div>
              </div>
            );

          case "markdown":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <div className="kit-sb-md">
                  <Markdown text={block.content} />
                </div>
              </div>
            );

          case "progress_list":
            return (
              <div key={index} className="kit-sb-group">
                {block.title ? (
                  <span className="text-micro font-medium text-muted-foreground">{block.title}</span>
                ) : null}
                <div className="kit-sb-progress-list">
                  {block.items.map((item, i) => {
                    const pct = Number.isFinite(item.percent)
                      ? Math.max(0, Math.min(100, item.percent))
                      : 0;
                    return (
                      <div key={i} className="kit-sb-progress-row">
                        <div className="flex items-baseline justify-between gap-2">
                          <span className="truncate text-caption font-medium text-foreground">
                            {item.label}
                          </span>
                          <span className="shrink-0 text-micro text-muted-foreground tabular-nums">
                            {item.valueLabel ?? `${Math.round(pct)}%`}
                          </span>
                        </div>
                        <div className="kit-sb-progress-track" aria-hidden="true">
                          <div
                            className="kit-sb-progress-fill"
                            data-tone={item.tone ?? "neutral"}
                            style={{ transform: `scaleX(${pct / 100})` }}
                          />
                        </div>
                        {item.detail ? (
                          <span className="text-micro text-muted-foreground">{item.detail}</span>
                        ) : null}
                      </div>
                    );
                  })}
                </div>
              </div>
            );

          case "callout":
            return (
              <div key={index} className="kit-sb-callout" data-tone={block.tone ?? "neutral"}>
                {block.title ? (
                  <div className="text-caption font-medium text-foreground">{block.title}</div>
                ) : null}
                <p className="text-micro leading-relaxed text-muted-foreground">{block.body}</p>
              </div>
            );

          case "actions":
            return (
              <div key={index} className="flex flex-wrap items-center gap-1.5 pt-1">
                {block.items.map((act, i) => (
                  <Button
                    key={i}
                    variant={
                      act.variant === "primary"
                        ? "primary"
                        : act.variant === "secondary"
                          ? "secondary"
                          : "ghost"
                    }
                    size="compact"
                    onClick={() => onAction?.(act)}
                  >
                    {act.label}
                  </Button>
                ))}
              </div>
            );

          default:
            return null;
        }
      })}
    </div>
  );
}
