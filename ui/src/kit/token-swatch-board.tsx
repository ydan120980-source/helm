import type { CSSProperties } from "react";

export interface DesignTokenSwatch {
  name: string;
  value: string;
  previewKind?: "color" | "font" | "radius" | "motion" | "spacing" | "text" | string;
  note?: string | null;
}

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

function safeColorStyle(value: string): CSSProperties | undefined {
  const trimmed = value.trim();
  if (HEX_COLOR.test(trimmed)) {
    return { backgroundColor: trimmed };
  }
  return undefined;
}

/**
 * Displays agreed design tokens (colors, radii, typography, motion) cleanly
 * in a flat, frameless hairline grid.
 */
export function TokenSwatchBoard({
  tokens,
  rules,
}: {
  tokens: DesignTokenSwatch[];
  rules?: string[];
}) {
  return (
    <div className="flex flex-col gap-2.5" data-kit-token-board>
      {rules && rules.length > 0 ? (
        <ul className="kit-consensus-rules">
          {rules.map((rule, idx) => (
            <li key={idx} className="text-micro text-foreground">
              {rule}
            </li>
          ))}
        </ul>
      ) : null}

      {tokens.length > 0 ? (
        <div className="kit-token-grid">
          {tokens.map((token, idx) => {
            const swatch = token.previewKind === "color" ? safeColorStyle(token.value) : undefined;
            return (
              <div key={`${token.name}-${idx}`} className="kit-token-cell">
                <div className="flex items-center gap-2">
                  {swatch ? (
                    <span className="kit-token-swatch" style={swatch} aria-hidden="true" />
                  ) : null}
                  <span className="truncate text-micro font-medium text-foreground" title={token.name}>
                    {token.name}
                  </span>
                </div>
                <code
                  className="mt-0.5 block truncate font-mono text-micro text-muted-foreground tabular-nums"
                  title={token.value}
                >
                  {token.value}
                </code>
                {token.note ? (
                  <span className="mt-0.5 block truncate text-micro text-muted-foreground" title={token.note}>
                    {token.note}
                  </span>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}
    </div>
  );
}
