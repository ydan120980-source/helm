import type { ReactNode } from "react";
import { MotionConfig, MotionGlobalConfig } from "motion/react";
import { ShapeProvider } from "@/lib/shape-context";
import { SizeProvider } from "@/lib/size-context";
import { IconProvider } from "@/lib/icon-context";
import { useMotionMode } from "./kit/motion-mode";
import { tablerIcons } from "./mini-icons-tabler";

export function MiniProviders({ children }: { children: ReactNode }) {
  const mode = useMotionMode();
  MotionGlobalConfig.skipAnimations = mode === "off";
  return (
    <MotionConfig reducedMotion={mode === "full" ? "never" : "always"}>
      <ShapeProvider defaultShape="rounded">
        <SizeProvider defaultSize="default">
          <IconProvider icons={tablerIcons}>{children}</IconProvider>
        </SizeProvider>
      </ShapeProvider>
    </MotionConfig>
  );
}
