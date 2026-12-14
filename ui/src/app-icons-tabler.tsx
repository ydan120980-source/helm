import type { ComponentType } from "react";
import {
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconInfoCircle,
  IconLoader2,
  IconSearch,
  IconSelector,
  IconX,
} from "@tabler/icons-react";
import type { IconComponent, IconName } from "@/lib/icon-types";

function tabler(Icon: ComponentType<{ size?: number; stroke?: number; className?: string }>): IconComponent {
  return function AppTablerAdapter({ size, strokeWidth, className }) {
    return <Icon size={size} stroke={strokeWidth} className={className} />;
  };
}

// Slim icon map covering only the slots actually queried via useIcons() in vendored fluid primitives,
// eliminating ~52 unused Tabler SVG components from the main entry bundle.
export const tablerIcons = {
  "chevron-right": tabler(IconChevronRight),
  "chevron-down": tabler(IconChevronDown),
  "chevrons-up-down": tabler(IconSelector),
  x: tabler(IconX),
  check: tabler(IconCheck),
  loader: tabler(IconLoader2),
  search: tabler(IconSearch),
  info: tabler(IconInfoCircle),
} as Record<IconName, IconComponent>;
