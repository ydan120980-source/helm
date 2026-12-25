import type { CSSProperties, ReactNode } from "react";
import type { StyleProfile } from "@ui/data";

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

/**
 * Applies either Helm's untouched native visual language (`mode: "native"`)
 * or a validated token-level StyleProfile override scoped to its subtree.
 */
export function StyleProfileProvider({
  profile,
  className = "",
  children,
}: {
  profile?: StyleProfile | null;
  className?: string;
  children: ReactNode;
}) {
  const custom = Boolean(profile && profile.mode === "custom");
  const customHex = custom && profile?.accent && HEX_COLOR.test(profile.accent) ? profile.accent : null;
  const style: CSSProperties | undefined = customHex
    ? ({ "--helm-custom-accent": customHex } as CSSProperties)
    : undefined;

  return (
    <div
      className={"kit-style-scope " + className}
      data-helm-style-mode={custom ? "custom" : "native"}
      data-helm-accent={custom ? (customHex ? "hex" : profile?.accent ?? "native") : "native"}
      data-helm-density={custom ? profile?.density ?? "comfortable" : "comfortable"}
      data-helm-radius={custom ? profile?.radius ?? "native" : "native"}
      data-helm-surface={custom ? profile?.surfaceStyle ?? "native" : "native"}
      data-helm-block-style={custom ? profile?.customBlockStyle ?? "native_hairline" : "native_hairline"}
      style={style}
    >
      {children}
    </div>
  );
}
