import type { ReactNode } from "react";

export interface HairlineSectionProps {
  title: string;
  count?: number | string;
  meta?: ReactNode;
  action?: ReactNode;
  children: ReactNode;
  className?: string;
}

/** Frameless native section separated only by quiet typography and hairline rules. */
export function HairlineSection({
  title,
  count,
  meta,
  action,
  children,
  className = "",
}: HairlineSectionProps) {
  return (
    <section className={"kit-hl-section " + className} data-kit-hairline-section>
      <div className="kit-hl-section-head">
        <div className="flex min-w-0 flex-wrap items-center gap-2">
          <h3 className="text-caption font-semibold text-foreground">{title}</h3>
          {count !== undefined && count !== "" ? (
            <span className="text-micro text-muted-foreground tabular-nums">{count}</span>
          ) : null}
          {meta ? <span className="text-micro text-muted-foreground">{meta}</span> : null}
        </div>
        {action ? <div className="flex shrink-0 items-center gap-1.5">{action}</div> : null}
      </div>
      <div className="kit-hl-list">{children}</div>
    </section>
  );
}

export interface HairlineRowProps {
  leading?: ReactNode;
  title: ReactNode;
  subtitle?: ReactNode;
  meta?: ReactNode;
  trailing?: ReactNode;
  tone?: "neutral" | "ok" | "warn" | "error" | "accent";
  muted?: boolean;
  onClick?: () => void;
  children?: ReactNode;
  className?: string;
}

/** Native transparent row with a subtle hairline divider and zero card-in-card chrome. */
export function HairlineRow({
  leading,
  title,
  subtitle,
  meta,
  trailing,
  tone = "neutral",
  muted = false,
  onClick,
  children,
  className = "",
}: HairlineRowProps) {
  return (
    <div
      className={"kit-hl-row " + className}
      data-tone={tone}
      data-muted={muted ? "true" : undefined}
      data-kit-hairline-row
    >
      <div className="kit-hl-row-main">
        {leading ? <span className="kit-hl-leading">{leading}</span> : null}
        <div className="min-w-0 flex-1">
          {onClick ? (
            <button
              type="button"
              className="kit-hl-title-btn"
              onClick={onClick}
            >
              <span className="text-caption font-medium text-foreground">{title}</span>
            </button>
          ) : (
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-caption font-medium text-foreground">{title}</span>
            </div>
          )}
          {subtitle ? (
            <p className="mt-0.5 text-micro text-muted-foreground">{subtitle}</p>
          ) : null}
          {meta ? (
            <div className="mt-1 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-micro text-muted-foreground tabular-nums">
              {meta}
            </div>
          ) : null}
        </div>
        {trailing ? <div className="kit-hl-trailing">{trailing}</div> : null}
      </div>
      {children ? <div className="kit-hl-row-extra">{children}</div> : null}
    </div>
  );
}
