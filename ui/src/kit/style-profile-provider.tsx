import { useEffect, type CSSProperties, type ReactNode } from "react";
import type { StyleProfile } from "@ui/data";

const HEX_COLOR = /^#[0-9a-fA-F]{6}$/;

export function styleProfileAttrs(profile?: StyleProfile | null) {
  const custom = Boolean(profile && profile.mode === "custom");
  const customHex = custom && profile?.accent && HEX_COLOR.test(profile.accent) ? profile.accent : null;
  return {
    mode: custom ? "custom" : "native",
    accent: custom ? (customHex ? "hex" : profile?.accent ?? "native") : "native",
    density: custom ? profile?.density ?? "comfortable" : "comfortable",
    radius: custom ? profile?.radius ?? "native" : "native",
    surface: custom ? profile?.surfaceStyle ?? "native" : "native",
    blockStyle: custom ? profile?.customBlockStyle ?? "native_hairline" : "native_hairline",
    customHex,
  };
}

/**
 * Applies a validated token-level StyleProfile to `document.documentElement` so
 * global styling flows consistently across all pages AND Radix portals (`[data-ui-portal]`).
 */
export function applyGlobalStyleProfile(profile?: StyleProfile | null) {
  if (typeof document === "undefined") return;
  const el = document.documentElement;
  const attrs = styleProfileAttrs(profile);
  el.classList.add("kit-style-scope");
  el.setAttribute("data-helm-style-mode", attrs.mode);
  el.setAttribute("data-helm-accent", attrs.accent);
  el.setAttribute("data-helm-density", attrs.density);
  el.setAttribute("data-helm-radius", attrs.radius);
  el.setAttribute("data-helm-surface", attrs.surface);
  el.setAttribute("data-helm-block-style", attrs.blockStyle);
  if (attrs.customHex) {
    el.style.setProperty("--helm-custom-accent", attrs.customHex);
  } else {
    el.style.removeProperty("--helm-custom-accent");
  }
}

/**
 * Applies either Helm's untouched native visual language (`mode: "native"`)
 * or a validated token-level StyleProfile override scoped to its subtree
 * (and optionally mirrors the effective profile to document portals while active).
 */
export function StyleProfileProvider({
  profile,
  globalProfile,
  className = "",
  children,
}: {
  profile?: StyleProfile | null;
  globalProfile?: StyleProfile | null;
  className?: string;
  children: ReactNode;
}) {
  const attrs = styleProfileAttrs(profile);
  const style: CSSProperties | undefined = attrs.customHex
    ? ({ "--helm-custom-accent": attrs.customHex } as CSSProperties)
    : undefined;

  useEffect(() => {
    if (globalProfile !== undefined) {
      applyGlobalStyleProfile(globalProfile);
    }
  }, [globalProfile]);

  return (
    <div
      className={"kit-style-scope " + className}
      data-helm-style-mode={attrs.mode}
      data-helm-accent={attrs.accent}
      data-helm-density={attrs.density}
      data-helm-radius={attrs.radius}
      data-helm-surface={attrs.surface}
      data-helm-block-style={attrs.blockStyle}
      style={style}
    >
      {children}
    </div>
  );
}
