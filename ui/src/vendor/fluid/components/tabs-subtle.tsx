"use client";

import {
  useRef,
  useState,
  useCallback,
  useEffect,
  createContext,
  useContext,
  forwardRef,
  type ReactNode,
  type HTMLAttributes,
} from "react";
import * as TabsPrimitive from "@radix-ui/react-tabs";
import { motion, AnimatePresence, MotionConfigContext, useReducedMotion } from "motion/react";
import type { IconComponent } from "@/lib/icon-context";
import { cn } from "@/lib/utils";
import { spring } from "@/lib/springs";
import { fontWeights } from "@/lib/font-weight";
import { useShape } from "@/lib/shape-context";
import { SizeProvider, useSize, type SizeVariant } from "@/lib/size-context";
import { useFluidHover } from "@/hooks/use-fluid-hover";

interface TabsSubtleContextValue {
  registerTab: (index: number, element: HTMLElement | null) => void;
  hoveredIndex: number | null;
  selectedIndex: number;
  idPrefix: string | undefined;
  activeLabel: boolean;
}

const TabsSubtleContext = createContext<TabsSubtleContextValue | null>(null);

function useTabsSubtle() {
  const ctx = useContext(TabsSubtleContext);
  if (!ctx) throw new Error("useTabsSubtle must be used within a TabsSubtle");
  return ctx;
}

interface TabsSubtleProps extends Omit<HTMLAttributes<HTMLDivElement>, "onSelect"> {
  children: ReactNode;
  selectedIndex: number;
  onSelect: (index: number) => void;
  idPrefix?: string;
  /** When true, only the selected tab shows its text label. Requires icons on tabs. */
  activeLabel?: boolean;
  /** Pins the tabs to one step of the size ladder (default 36px, compact
   *  28px — see /docs/sizes). Omitted, they follow the surrounding
   *  SizeProvider. */
  size?: SizeVariant;
}

const TabsSubtle = forwardRef<HTMLDivElement, TabsSubtleProps>(
  ({ children, selectedIndex, onSelect, idPrefix, activeLabel = false, size, className, ...props }, ref) => {
    const containerRef = useRef<HTMLDivElement>(null);
    // Whether the pointer is over the list: a ref for blur, which reads it at
    // the moment it runs, and the same flag as state for the render, which
    // picks the hover pill's exit from it. Both flip in the same handlers.
    const isMouseInside = useRef(false);
    const [mouseInside, setMouseInside] = useState(false);
    const shape = useShape();

    const {
      activeIndex: hoveredIndex,
      setActiveIndex: setHoveredIndex,
      itemRects: tabRects,
      handlers,
      registerItem: registerTab,
    } = useFluidHover(containerRef, { axis: "x" });
    // The hover hook observes each registered button and the container already.
    // A new React children array does not imply a geometry change; measuring
    // synchronously here duplicated that pass and forced navigation layout.

    // Wrap handlers to track isMouseInside
    const handleMouseMove = useCallback(
      (e: React.MouseEvent) => {
        isMouseInside.current = true;
        setMouseInside(true);
        handlers.onMouseMove(e);
      },
      [handlers]
    );

    const handleMouseLeave = useCallback(() => {
      isMouseInside.current = false;
      setMouseInside(false);
      handlers.onMouseLeave();
    }, [handlers]);

    const [focusedIndex, setFocusedIndex] = useState<number | null>(null);
    const osReduced = useReducedMotion();
    const motionConfig = useContext(MotionConfigContext);
    const reduced = Boolean(osReduced) || motionConfig.reducedMotion === "always";

    const selectedRect = tabRects[selectedIndex];
    const hoverRect =
      hoveredIndex !== null ? tabRects[hoveredIndex] : null;
    const focusRect = focusedIndex !== null ? tabRects[focusedIndex] : null;
    const isHoveringSelected = hoveredIndex === selectedIndex;
    const isHovering = hoveredIndex !== null && !isHoveringSelected;

    const root = (
      <TabsSubtleContext.Provider
        value={{ registerTab, hoveredIndex, selectedIndex, idPrefix, activeLabel }}
      >
        {/* Root is merged into List via `asChild` so a single <div> is
            emitted. Radix owns
            role="tablist", roving tabindex, and Arrow/Home/End keyboard
            navigation. Radix tab values are strings, so the numeric
            selectedIndex is mapped through String()/Number().
            `activationMode="manual"` keeps manual activation: arrows move
            focus, Enter/Space selects. */}
        <TabsPrimitive.Root
          asChild
          value={String(selectedIndex)}
          onValueChange={(value) => onSelect(Number(value))}
          activationMode="manual"
        >
          <TabsPrimitive.List
            ref={(node: HTMLDivElement | null) => {
              containerRef.current = node;
              if (typeof ref === "function") ref(node);
              else if (ref) (ref as React.MutableRefObject<HTMLDivElement | null>).current = node;
            }}
            onMouseMove={handleMouseMove}
            onMouseLeave={handleMouseLeave}
            onFocus={(e: React.FocusEvent<HTMLDivElement>) => {
              const indexAttr = (e.target as HTMLElement)
                .closest("[data-fluid-hover-index]")
                ?.getAttribute("data-fluid-hover-index");
              if (indexAttr != null) {
                const idx = Number(indexAttr);
                setHoveredIndex(idx);
                setFocusedIndex(
                  (e.target as HTMLElement).matches(":focus-visible") ? idx : null
                );
              }
            }}
            onBlur={(e: React.FocusEvent<HTMLDivElement>) => {
              if (containerRef.current?.contains(e.relatedTarget as Node)) return;
              setFocusedIndex(null);
              if (isMouseInside.current) return;
              setHoveredIndex(null);
            }}
            className={cn(
              // -mx-1 px-1 / -my-1 py-1 give the 2px-outset focus ring room
              // to draw without being clipped by overflow-x-auto. The
              // max-width allows for the negative margins: fit-content
              // parents size against the margin box (8px narrower than the
              // border box), so a plain max-w-full would clamp the list 8px
              // too small and clip the first/last tab's ring.
              "relative flex items-center select-none overflow-x-auto max-w-[calc(100%_+_8px)] scrollbar-hide -mx-1 px-1 -my-1 py-1 [contain:layout_style]",
              className
            )}
            {...props}
          >
            {/* Selected pill */}
            {selectedRect && (
              <motion.div
                className={cn("absolute left-0 top-0 bg-active pointer-events-none", shape.bg)}
                initial={false}
                animate={{
                  x: selectedRect.left,
                  y: selectedRect.top,
                  width: selectedRect.width,
                  height: selectedRect.height,
                  opacity: isHovering ? 0.8 : 1,
                }}
                transition={
                  reduced
                    ? { duration: 0, opacity: { duration: 0.08 } }
                    : {
                        ...spring.moderate,
                        opacity: { duration: 0.08 },
                      }
                }
              />
            )}

            {/* Hover pill */}
            <AnimatePresence>
              {hoverRect && !isHoveringSelected && selectedRect && (
                <motion.div
                  className={cn("absolute left-0 top-0 bg-active pointer-events-none", shape.bg)}
                  initial={
                    reduced
                      ? {
                          x: hoverRect.left,
                          y: hoverRect.top,
                          width: hoverRect.width,
                          height: hoverRect.height,
                          opacity: 0,
                        }
                      : {
                          x: selectedRect.left,
                          y: selectedRect.top,
                          width: selectedRect.width,
                          height: selectedRect.height,
                          opacity: 0,
                        }
                  }
                  animate={{
                    x: hoverRect.left,
                    y: hoverRect.top,
                    width: hoverRect.width,
                    height: hoverRect.height,
                    opacity: 0.4,
                  }}
                  exit={
                    !reduced && !mouseInside && selectedRect
                      ? {
                          x: selectedRect.left,
                          y: selectedRect.top,
                          width: selectedRect.width,
                          height: selectedRect.height,
                          opacity: 0,
                          transition: { ...spring.moderate, opacity: { duration: 0.06 } },
                        }
                      : { opacity: 0, transition: spring.fast.exit }
                  }
                  transition={
                    reduced
                      ? { duration: 0, opacity: { duration: 0.08 } }
                      : {
                          ...spring.fast,
                          opacity: { duration: 0.08 },
                        }
                  }
                />
              )}
            </AnimatePresence>

            {/* Focus ring */}
            <AnimatePresence>
              {focusRect && (
                <motion.div
                  className={cn("absolute left-0 top-0 pointer-events-none z-20 border border-[color:var(--focus-ring,#6B97FF)]", shape.focusRing)}
                  initial={false}
                  animate={{
                    x: focusRect.left - 2,
                    y: focusRect.top - 2,
                    width: focusRect.width + 4,
                    height: focusRect.height + 4,
                  }}
                  exit={{ opacity: 0, transition: spring.fast.exit }}
                  transition={
                    reduced
                      ? { duration: 0, opacity: { duration: 0.08 } }
                      : {
                          ...spring.fast,
                          opacity: { duration: 0.08 },
                        }
                  }
                />
              )}
            </AnimatePresence>

            {children}
          </TabsPrimitive.List>
        </TabsPrimitive.Root>
      </TabsSubtleContext.Provider>
    );

    // A size prop pins every tab to one ladder step.
    return size ? <SizeProvider size={size}>{root}</SizeProvider> : root;
  }
);

TabsSubtle.displayName = "TabsSubtle";

interface TabsSubtleItemProps extends HTMLAttributes<HTMLButtonElement> {
  icon?: IconComponent;
  label: string;
  index: number;
}

const TabsSubtleItem = forwardRef<HTMLButtonElement, TabsSubtleItemProps>(
  ({ icon: Icon, label, index, className, ...props }, ref) => {
    const internalRef = useRef<HTMLButtonElement | null>(null);
    const { registerTab, hoveredIndex, selectedIndex, idPrefix, activeLabel } = useTabsSubtle();
    // The collapsing label animates to a MEASURED layout width, not "auto":
    // framer resolves an "auto" target from the element's *visual*
    // (transformed) size, so under a scaled ancestor (e.g. /demo's card) the
    // spring overshoots to scale-x the real width and snaps when "auto"
    // lands. offsetWidth and ResizeObserver are transform-immune — same
    // setup as the accordions' height animation.
    const [labelWidth, setLabelWidth] = useState<number | null>(null);
    const labelRoRef = useRef<ResizeObserver | null>(null);
    const measureLabel = useCallback((el: HTMLSpanElement | null) => {
      labelRoRef.current?.disconnect();
      labelRoRef.current = null;
      // Only collapsing icon labels use this width. Ordinary tabs already have
      // their natural text width and must not force a layout to measure a copy.
      if (!el || !activeLabel) return;
      let frame = 0;
      const update = () => {
        if (frame) return;
        frame = requestAnimationFrame(() => {
          frame = 0;
          setLabelWidth(el.offsetWidth);
        });
      };
      setLabelWidth(el.offsetWidth);
      labelRoRef.current = new ResizeObserver(update);
      labelRoRef.current.observe(el);
    }, [activeLabel]);
    const shape = useShape();
    const sizeClasses = useSize();

    useEffect(() => {
      registerTab(index, internalRef.current);
      return () => registerTab(index, null);
    }, [index, registerTab]);

    const isSelected = selectedIndex === index;
    const isActive = hoveredIndex === index || isSelected;
    const collapseLabel = activeLabel && !!Icon;
    const showLabel = !collapseLabel || isSelected;

    const labelContent = (
      // Both stacked spans carry the text-box trim so the invisible bold
      // sizer and the visible label keep identical boxes.
      <span
        ref={measureLabel}
        className={cn("inline-grid whitespace-nowrap", sizeClasses.text)}
      >
        <span
          className="col-start-1 row-start-1 invisible"
          style={{ fontVariationSettings: fontWeights.semibold }}
          aria-hidden="true"
        >
          {label}
        </span>
        <span
          className={cn(
            "col-start-1 row-start-1 transition-[color,font-variation-settings] duration-80",
            isActive ? "text-foreground" : "text-muted-foreground"
          )}
          style={{
            fontVariationSettings: isSelected
              ? fontWeights.semibold
              : fontWeights.normal,
          }}
        >
          {label}
        </span>
      </span>
    );

    return (
      // Radix Trigger renders a native <button type="button"> and wires
      // role="tab", aria-selected, roving tabindex, and activation for us.
      // id/aria-controls are only overridden when an idPrefix is supplied so
      // externally rendered TabsSubtlePanel elements stay linked.
      <TabsPrimitive.Trigger
        ref={(node: HTMLButtonElement | null) => {
          internalRef.current = node;
          if (typeof ref === "function") ref(node);
          else if (ref) (ref as React.MutableRefObject<HTMLButtonElement | null>).current = node;
        }}
        value={String(index)}
        data-fluid-hover-index={index}
        id={idPrefix ? `${idPrefix}-tab-${index}` : undefined}
        aria-controls={idPrefix ? `${idPrefix}-panel-${index}` : undefined}
        aria-label={collapseLabel && !showLabel ? label : undefined}
        className={cn(
          // Fixed heights (was py-2 around a 19.5px line box ≈ 35.5px) so the
          // text-box trim on the label doesn't shrink the tab. Standalone
          // pills sit directly on the ladder's control height.
          "relative z-10 flex items-center cursor-pointer bg-transparent border-none outline-none",
          sizeClasses.control,
          sizeClasses.px,
          !collapseLabel && sizeClasses.gap,
          shape.bg,
          className
        )}
        {...props}
      >
        {Icon && (
          <Icon
            size={sizeClasses.icon}
            strokeWidth={isActive ? 2 : 1.5}
            className={cn(
              "shrink-0 transition-[color,stroke-width] duration-80",
              isActive ? "text-foreground" : "text-muted-foreground"
            )}
          />
        )}
        {collapseLabel ? (
          <AnimatePresence initial={false}>
            {showLabel && (
              <motion.span
                key="label"
                className="overflow-hidden"
                // Until the measurement lands, let CSS resolve the width
                // instead of handing framer "auto": framer resolves an "auto"
                // target from the element's *visual* size, so under a scaled
                // ancestor (the /demo card, ~1.76x) it writes back a layout
                // width that much too wide, then springs back down when the
                // measured value arrives — the selected tab visibly pulses on
                // arrival. Plain CSS auto is the true layout width, and the
                // measured number that follows matches it exactly.
                style={labelWidth == null ? { width: "auto" } : undefined}
                initial={{ width: 0, opacity: 0, marginLeft: 0 }}
                animate={{
                  ...(labelWidth != null ? { width: labelWidth } : null),
                  opacity: 1,
                  // 8px matches the ladder's icon-to-label gap (gap-2); the
                  // compact 6px is its own value, 2px wider than gap-1.
                  marginLeft: sizeClasses.variant === "compact" ? 6 : 8,
                }}
                exit={{ width: 0, opacity: 0, marginLeft: 0 }}
                transition={{
                  ...spring.fast,
                  opacity: { duration: 0.06 },
                }}
              >
                {labelContent}
              </motion.span>
            )}
          </AnimatePresence>
        ) : (
          labelContent
        )}
      </TabsPrimitive.Trigger>
    );
  }
);

TabsSubtleItem.displayName = "TabsSubtleItem";

interface TabsSubtlePanelProps extends HTMLAttributes<HTMLDivElement> {
  index: number;
  selectedIndex: number;
  idPrefix: string;
  children: ReactNode;
}

// Rendered outside <TabsSubtle> at every call site, so it cannot use Radix's
// Tabs.Content (which requires the Tabs.Root context). It stays a plain
// tabpanel linked to its tab through the shared idPrefix.
const TabsSubtlePanel = forwardRef<HTMLDivElement, TabsSubtlePanelProps>(
  ({ index, selectedIndex, idPrefix, children, className, ...props }, ref) => {
    const isSelected = selectedIndex === index;

    return (
      <div
        ref={ref}
        id={`${idPrefix}-panel-${index}`}
        role="tabpanel"
        aria-labelledby={`${idPrefix}-tab-${index}`}
        hidden={!isSelected}
        tabIndex={-1}
        className={cn("outline-none", className)}
        {...props}
      >
        {isSelected && children}
      </div>
    );
  }
);

TabsSubtlePanel.displayName = "TabsSubtlePanel";

export { TabsSubtle, TabsSubtleItem, TabsSubtlePanel };
export default TabsSubtle;
