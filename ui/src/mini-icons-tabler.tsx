import type { ComponentType } from "react";
import { IconCheck, IconChevronDown, IconChevronRight, IconLoader2, IconX } from "@tabler/icons-react";
import type { IconComponent, IconName } from "@/lib/icon-types";

function tabler(Icon: ComponentType<{ size?: number; stroke?: number; className?: string }>): IconComponent {
  return function MiniTablerAdapter({ size, strokeWidth, className }) {
    return <Icon size={size} stroke={strokeWidth} className={className} />;
  };
}

// Slim icon map substituted for @/lib/icons-tabler strictly in ui/vite.mini.config.ts,
// keeping the mini-window bundle free of the 54+ main-app-only Tabler glyphs.
export const tablerIcons = {
  "chevron-right": tabler(IconChevronRight),
  "chevron-down": tabler(IconChevronDown),
  x: tabler(IconX),
  check: tabler(IconCheck),
  loader: tabler(IconLoader2),
} as Record<IconName, IconComponent>;
