import { type ReactNode, useEffect, useRef, useSyncExternalStore } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, animate, motion, useMotionValue, useReducedMotion, useTransform } from "motion/react";
import { portalRoot } from "@/lib/portal-root";
import { data, numberRoll, reducedFade, spring, staggerDelay } from "@ui/design/motion";
import { Value } from "./surfaces";
import type { UnknownLabel } from "./surfaces";
import { useKitMotion } from "./motion-mode";

function useMotionSetting() {
  return useKitMotion().mode;
}
const figureSize = { xl: "text-figure-xl", lg: "text-figure-lg", md: "text-figure-md", sm: "text-figure-sm",
  "cost-hero": "text-figure-cost-hero", inherit: "" };
interface FigureProps {
  text: string | null; unit?: string; size: keyof typeof figureSize; unknown?: UnknownLabel; animated?: boolean;
}
const digitStrip = "0\n1\n2\n3\n4\n5\n6\n7\n8\n9";
function RollingDigit({ character, index, initial, tier }: { character: string; index: number; initial: boolean; tier: typeof data.enter | typeof numberRoll }) {
  const target = Number(character) * 10;
  const tierRef = useRef(tier);
  tierRef.current = tier;
  const offset = useMotionValue(initial ? 0 : target);
  const y = useTransform(offset, value => `${-value}%`);
  useEffect(() => {
    const controls = animate(offset, target, { ...tierRef.current, delay: staggerDelay(index) });
    return () => {
      controls.stop();
      offset.jump(target);
    };
  }, [target, index, offset]);
  return <span className="odometer-digit relative inline-flex overflow-hidden leading-none" aria-hidden="true"><span className="invisible">{character}</span>
    <motion.span data-digit-strip className="absolute left-0 top-0 whitespace-pre leading-none" style={{ y }}>{digitStrip}</motion.span>
  </span>;
}
export function Figure({ text, unit, size, unknown = "未知", animated = true }: FigureProps) {
  const previous = useRef<string | null>(null), mode = useMotionSetting(), reduced = useReducedMotion();
  const initial = previous.current === null, inherit = size === "inherit";
  // Right-to-left keying keeps lower columns stationary when a figure gains or loses a digit,
  // and updating in place without remounting prevents flashing during background scans.
  const transition = initial ? data.enter : numberRoll;
  useEffect(() => { previous.current = text; }, [text]);
  const direct = !animated || mode !== "full" || reduced, fade = animated && (mode === "reduced" || mode === "full" && Boolean(reduced));
  let value: ReactNode;
  if (text === null) value = <Value value={null} unknown={unknown} />;
  else if (!direct) {
    const chars = [...text], totalDigits = chars.filter(character => /\d/.test(character)).length;
    let seenDigits = 0;
    value = <span className="inline-flex items-baseline leading-none" aria-label={text}>
      {chars.map((character, index) => {
        if (/\d/.test(character)) {
          const fromRight = totalDigits - 1 - seenDigits++;
          return <RollingDigit key={"d-" + fromRight} character={character} index={fromRight} initial={initial} tier={transition} />;
        }
        return <span key={"s-" + (chars.length - 1 - index)} aria-hidden="true">{character}</span>;
      })}
    </span>;
  } else if (fade && !initial) value = <motion.span key={text} initial={{ opacity: 0 }} animate={{ opacity: 1 }} transition={reducedFade}>{text}</motion.span>;
  else value = <span>{text}</span>;
  if (inherit && !unit) return <span className="inline-flex items-baseline tabular-nums">{value}</span>;
  return <span className={inherit ? "inline-flex items-baseline gap-2 tabular-nums" : "inline-flex items-baseline gap-2 text-foreground"}>
    <span className={inherit ? "tabular-nums" : figureSize[size] + " font-semibold tabular-nums"}>{value}</span>
    {unit ? <span className="text-caption text-muted-foreground">{unit}</span> : null}
  </span>;
}

/** A value that opens something: it reads exactly like the text around it (size, weight, colour, no padding), underlines on hover. */
export function ValueButton({ onClick, children, "aria-label": label }: { onClick: () => void; children: ReactNode; "aria-label"?: string }) {
  return <button type="button" aria-label={label} onClick={onClick} data-value-button
    className="inline-flex max-w-full min-w-0 cursor-pointer items-baseline gap-1 rounded-lg text-inherit underline-offset-4 outline-none hover:underline hover:bg-hover focus-visible:ring-1 focus-visible:ring-ring">
    {children}
  </button>;
}

const dots: Record<string, string> = {
  codex: "bg-agent-codex", claude: "bg-agent-claude", opencode: "bg-agent-opencode", workbuddy: "bg-agent-workbuddy", mimo: "bg-agent-mimo",
  gemini: "bg-agent-gemini", cursor: "bg-agent-cursor", zcode: "bg-agent-zcode", deepseek: "bg-agent-deepseek", antigravity: "bg-agent-antigravity",
  copilot: "bg-agent-copilot", cline: "bg-agent-cline", pi: "bg-agent-pi", "continue": "bg-agent-continue", kilo: "bg-agent-kilo", qwen: "bg-agent-qwen", kimi: "bg-agent-kimi", qoder: "bg-agent-qoder",
};
const marks = {
  12: "h-3 w-3 min-w-3 max-w-none",
  14: "h-3.5 w-3.5 min-w-3.5 max-w-none",
  16: "h-4 w-4 min-w-4 max-w-none",
  20: "h-5 w-5 min-w-5 max-w-none",
  24: "h-6 w-6 min-w-6 max-w-none",
};
type CatalogWindow = Window & {
  __HELM_ASSET_BASE__?: string;
  agentCatalog?: { agents: Record<string, { name: string; icon: string }>; markTone?: Record<string, string> };
};
export function AgentMark({ agent, variant, size = 20 }: { agent: string; variant: "icon" | "dot"; size?: 12 | 14 | 16 | 20 | 24 }) {
  const win = window as CatalogWindow;
  const catalog = win.agentCatalog;
  const meta = catalog?.agents[agent];
  const icon = meta?.icon ?? "ui/layout-grid";
  const base = win.__HELM_ASSET_BASE__ ?? "";
  return variant === "dot" ? <span className={"inline-flex shrink-0 rounded-full " + marks[size] + " " + (dots[agent] ?? "bg-muted")} role="img" aria-label={meta?.name ?? agent} />
    : <img width={size} height={size} className={marks[size] + " shrink-0" + (catalog?.markTone?.[agent] ?? "")} src={`${base}assets/${icon}.svg`} alt={meta?.name ?? agent} />;
}

type ToastMessage = { id: number; message: string; tone: "neutral" | "warn" } | null;
// How long one message stays, as the legacy toast (design/desktop-reference/preview.js toast()).
const TOAST_MS = 4500;
let currentToast: ToastMessage = null, sequence = 0, toastTimer: ReturnType<typeof setTimeout> | undefined;
const listeners = new Set<() => void>();
function publish(message: ToastMessage) {
  currentToast = message; clearTimeout(toastTimer);
  if (message) toastTimer = setTimeout(() => { if (currentToast?.id === message.id) publish(null); }, TOAST_MS);
  for (const listener of listeners) listener();
}
export const toast = {
  show(message: string, { tone = "neutral" }: { tone?: "neutral" | "warn" } = {}) {
    if (listeners.size === 0 && window.appShell?.toast) { window.appShell.toast(message); return; }
    publish({ id: ++sequence, message, tone });
  },
};
function subscribe(listener: () => void) { listeners.add(listener); return () => { listeners.delete(listener); if (listeners.size === 0) { currentToast = null; clearTimeout(toastTimer); } }; }
// Mounted with the gallery now and the app shell at M9. The newest announcement replaces the
// previous one; each leaves after TOAST_MS.
export function Toast() {
  const message = useSyncExternalStore(subscribe, () => currentToast), reduced = useReducedMotion(), mode = useMotionSetting();
  return createPortal(<div className="pointer-events-none fixed inset-x-0 bottom-6 z-50 flex justify-center" role="status" aria-live="polite">
    <AnimatePresence mode="wait">{message ? <motion.div key={message.id} className={"rounded-xl bg-surface-3 p-4 text-body " + (message.tone === "warn" ? "text-warn-text" : "text-foreground")}
      initial={{ opacity: 0, y: reduced || mode !== "full" ? 0 : 8 }} animate={{ opacity: 1, y: 0 }} exit={{ opacity: 0, transition: spring.moderate.exit }} transition={spring.moderate}>{message.message}</motion.div> : null}</AnimatePresence>
  </div>, portalRoot());
}

// The person's own avatar: a photo, or initials on one of three tones. Initials come from the
// page (profile-model.js); the kit does not derive them.
const avatarTones = {
  indigo: "from-avatar-indigo-from to-avatar-indigo-to text-avatar-indigo-text",
  teal: "from-avatar-teal-from to-avatar-teal-to text-avatar-teal-text",
  coral: "from-avatar-coral-from to-avatar-coral-to text-avatar-coral-text",
};
const avatarSizes = { 24: "h-6 w-6 text-micro", 40: "h-10 w-10 text-subtitle", 64: "h-16 w-16 text-title" };
export function Avatar({ initials, label, tone, photo, size }: { initials: string; label: string; tone: "indigo" | "teal" | "coral"; photo?: string | null; size: 24 | 40 | 64 }) {
  const box = "inline-flex shrink-0 items-center justify-center overflow-hidden rounded-full " + avatarSizes[size];
  return photo ? <img className={box + " object-cover"} src={photo} alt={label} />
    : <span className={box + " bg-linear-135 font-semibold " + avatarTones[tone]} role="img" aria-label={label}>{initials}</span>;
}

// Shares of one whole as adjacent segments (pricing coverage). Values are 0–1 fractions already
// computed by the existing modules; an unknown share is left out by the page and shown as Value.
const meterTones = { done: "bg-success", warn: "bg-warn", muted: "bg-muted-foreground" };
export function Meter({ segments, "aria-label": label }: { segments: { value: number; tone: "done" | "warn" | "muted"; label: string }[]; "aria-label": string }) {
  const mode = useMotionSetting(), reduced = useReducedMotion(), seen = useRef(false);
  const direct = mode !== "full" || reduced, transition = seen.current ? data.update : data.enter;
  useEffect(() => { seen.current = true; }, []);
  return <div className="flex h-1.5 w-full overflow-hidden rounded-full bg-surface-2" role="img" aria-label={label}>
    {segments.map(segment => {
      const width = Math.max(0, Math.min(1, segment.value)) * 100 + "%";
      return direct ? <span key={segment.label} className={"h-full " + meterTones[segment.tone]} data-meter-segment={segment.label} style={{ width }} />
        : <motion.span key={segment.label} className={"h-full " + meterTones[segment.tone]} data-meter-segment={segment.label} initial={{ width: 0 }} animate={{ width }} transition={transition} />;
    })}
  </div>;
}
