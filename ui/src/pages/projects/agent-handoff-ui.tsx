import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { IconCheck, IconCopy, IconEye, IconRobot } from "@tabler/icons-react";
import { Button, CheckMark, IconButton, Segmented, Sheet, toast } from "@ui/kit";
import {
  resolveHandoffView,
  type AgentHandoffPack,
  type HandoffRenderOptions,
  type PromptDetailLevel,
} from "./agent-handoff";

const COPY_DEBOUNCE_MS = 350;

async function copyHandoffText(text: string): Promise<boolean> {
  if (!text) return false;
  try {
    if (window.usageBridge?.copyText) {
      await window.usageBridge.copyText(text);
      return true;
    }
    if (navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
      return true;
    }
    return false;
  } catch {
    return false;
  }
}

export async function copyAgentHandoffPack(
  pack: AgentHandoffPack,
  opts?: Partial<HandoffRenderOptions>,
): Promise<boolean> {
  const detail = opts?.detail ?? pack.defaultOptions?.detail ?? "compact";
  const view = resolveHandoffView(pack, { ...opts, detail });
  const ok = await copyHandoffText(view.text);
  if (ok) {
    toast.show(`已复制「${pack.title}」（${detail === "full" ? "完整版" : "精简版"}）`);
  } else {
    toast.show("复制失败，请检查系统剪贴板权限", { tone: "warn" });
  }
  return ok;
}

type ModalState = {
  pack: AgentHandoffPack | null;
  seq: number;
};

let modalState: ModalState = { pack: null, seq: 0 };
const modalListeners = new Set<() => void>();
function emitModal() {
  for (const fn of modalListeners) fn();
}

export function openAgentHandoff(pack: AgentHandoffPack) {
  toast.dismiss();
  modalState = { pack, seq: modalState.seq + 1 };
  emitModal();
}

export function closeAgentHandoff() {
  if (!modalState.pack) return;
  modalState = { ...modalState, pack: null };
  emitModal();
}

function subscribeModal(listener: () => void) {
  modalListeners.add(listener);
  return () => {
    modalListeners.delete(listener);
  };
}

function formatTextMetrics(text: string): string {
  const lines = text ? text.split("\n").length : 0;
  const chars = text.length;
  const charLabel = chars >= 1000 ? `${(chars / 1000).toFixed(1)}K 字` : `${chars} 字`;
  return `${lines} 行 · ${charLabel}`;
}

/** Shared single preview Sheet mounted at ProjectsPage level — pure clipboard & compact/full switcher. */
export function AgentHandoffSheet() {
  const snap = useSyncExternalStore(subscribeModal, () => modalState, () => modalState);
  const pack = snap.pack;

  const [detail, setDetail] = useState<PromptDetailLevel>("compact");
  const [includeMissingTools, setIncludeMissingTools] = useState(true);
  const [includeBoundaries, setIncludeBoundaries] = useState(true);
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const timerRef = useRef<number | null>(null);
  const lastCopyAtRef = useRef(0);

  useEffect(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    if (!pack) {
      setCopied(false);
      return;
    }
    setDetail(pack.defaultOptions?.detail ?? "compact");
    setIncludeMissingTools(pack.defaultOptions?.includeMissingTools ?? true);
    setIncludeBoundaries(pack.defaultOptions?.includeBoundaries ?? true);
    setCopied(false);
  }, [snap.seq, pack]);

  useEffect(() => () => {
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
  }, []);

  const currentView = useMemo(() => {
    if (!pack) return { text: "", redacted: false, truncationNote: undefined };
    return resolveHandoffView(pack, { detail, includeMissingTools, includeBoundaries });
  }, [pack, detail, includeMissingTools, includeBoundaries]);

  const renderedText = currentView.text;

  const handleCopy = async () => {
    if (!pack || !renderedText || busy) return;
    const now = Date.now();
    if (now - lastCopyAtRef.current < COPY_DEBOUNCE_MS) return;
    lastCopyAtRef.current = now;
    setBusy(true);
    try {
      const ok = await copyHandoffText(renderedText);
      if (ok) {
        setCopied(true);
        toast.show(`已复制「${pack.title}」（${detail === "full" ? "完整版" : "精简版"}）`);
        if (timerRef.current !== null) window.clearTimeout(timerRef.current);
        timerRef.current = window.setTimeout(() => {
          timerRef.current = null;
          setCopied(false);
        }, 1600);
      } else {
        toast.show("复制失败，请检查系统剪贴板权限", { tone: "warn" });
      }
    } finally {
      setBusy(false);
    }
  };

  const hasToggles = Boolean(pack?.supportsMissingToolsToggle || pack?.supportsBoundariesToggle);

  return (
    <Sheet
      open={Boolean(pack)}
      onOpenChange={open => {
        if (!open) closeAgentHandoff();
      }}
      size="lg"
      scrollable
      title={pack?.title ?? "Agent 交接单"}
      description={pack ? `${pack.subtitle}${pack.summaryLine ? ` · ${pack.summaryLine}` : ""}` : undefined}
      footer={
        <div className="flex w-full flex-wrap items-center justify-end gap-2">
          <Button variant="ghost" size="compact" onClick={closeAgentHandoff}>
            {"关闭"}
          </Button>
          <Button
            variant="primary"
            size="compact"
            leadingIcon={copied ? IconCheck : IconCopy}
            loading={busy}
            disabled={!renderedText}
            onClick={() => void handleCopy()}
          >
            {copied ? "已复制交接单" : `复制${detail === "full" ? "完整版" : "精简版"}`}
          </Button>
        </div>
      }
    >
      {pack ? (
        <div className="flex flex-col gap-3" data-agent-handoff-sheet={pack.kind}>
          <div className="pj-handoff-toolbar">
            <div data-agent-handoff-detail={detail}>
              <Segmented
                size="compact"
                value={detail}
                onChange={v => {
                  setCopied(false);
                  setDetail(v as PromptDetailLevel);
                }}
                aria-label="切换交接单详略版本"
                items={[
                  { value: "compact", label: "精简版（推荐）" },
                  { value: "full", label: "完整版" },
                ]}
              />
            </div>
            <span className="text-micro text-muted-foreground tabular-nums">
              {formatTextMetrics(renderedText)}
            </span>
          </div>

          {hasToggles ? (
            <div className="pj-handoff-options">
              {pack.supportsMissingToolsToggle ? (
                <label className="pj-handoff-option">
                  <CheckMark
                    checked={includeMissingTools}
                    onChange={next => {
                      setCopied(false);
                      setIncludeMissingTools(next);
                    }}
                    label="附带缺失工具缺口"
                  />
                  <span className="text-micro text-foreground">{"附带缺失工具缺口"}</span>
                </label>
              ) : null}
              {pack.supportsBoundariesToggle ? (
                <label className="pj-handoff-option">
                  <CheckMark
                    checked={includeBoundaries}
                    onChange={next => {
                      setCopied(false);
                      setIncludeBoundaries(next);
                    }}
                    label="附带受保护路径与任务边界"
                  />
                  <span className="text-micro text-foreground">{"附带受保护路径与任务边界"}</span>
                </label>
              ) : null}
            </div>
          ) : null}

          <div className="pj-handoff-note">
            <span>{"推荐在「Agent 协同看板」通过原生 MCP 与外部 Agent 双向协同；纯文本复制适合尚未接入 MCP 的场景。"}</span>
            <Button
              variant="ghost"
              size="compact"
              onClick={() => {
                closeAgentHandoff();
                window.__helmPendingOpenBoard = true;
                window.dispatchEvent(new Event("projects-open-board"));
              }}
            >
              {"去协同看板"}
            </Button>
          </div>

          {currentView.redacted || currentView.truncationNote ? (
            <div className="pj-handoff-note">
              {currentView.redacted ? <span>{"敏感密钥已自动隐藏。"}</span> : null}
              {currentView.truncationNote ? <span>{currentView.truncationNote}</span> : null}
            </div>
          ) : null}

          <pre tabIndex={0} className="pj-handoff-preview" aria-label={`${pack.title} 文本预览`}>
            {renderedText}
          </pre>
        </div>
      ) : null}
    </Sheet>
  );
}

/** Lazy one-click Copy + optional Preview companion trigger (zero external launch). */
export function AgentHandoffButton({
  getPack,
  label = "复制给 Agent",
  copiedLabel = "已复制",
  previewLabel = "预览",
  variant = "secondary",
  withPreview = false,
  previewIconOnly = false,
  disabled = false,
  handoffTag,
}: {
  getPack: () => AgentHandoffPack;
  label?: string;
  copiedLabel?: string;
  previewLabel?: string;
  variant?: "primary" | "secondary" | "ghost";
  withPreview?: boolean;
  previewIconOnly?: boolean;
  disabled?: boolean;
  handoffTag?: string;
}) {
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const timerRef = useRef<number | null>(null);
  const lastCopyAtRef = useRef(0);

  useEffect(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setCopied(false);
  }, [handoffTag]);

  useEffect(() => () => {
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
  }, []);

  const handleCopy = async () => {
    if (disabled || busy) return;
    const now = Date.now();
    if (now - lastCopyAtRef.current < COPY_DEBOUNCE_MS) return;
    lastCopyAtRef.current = now;
    setBusy(true);
    try {
      const pack = getPack();
      const ok = await copyAgentHandoffPack(pack);
      if (ok) {
        setCopied(true);
        if (timerRef.current !== null) window.clearTimeout(timerRef.current);
        timerRef.current = window.setTimeout(() => {
          timerRef.current = null;
          setCopied(false);
        }, 1600);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <span className="inline-flex shrink-0 items-center gap-1" data-agent-handoff-action={handoffTag}>
      <Button
        variant={variant}
        size="compact"
        leadingIcon={copied ? IconCheck : IconRobot}
        loading={busy}
        disabled={disabled}
        onClick={() => void handleCopy()}
      >
        {copied ? copiedLabel : label}
      </Button>
      {withPreview ? (
        previewIconOnly ? (
          <IconButton
            icon={IconEye}
            size="compact"
            label={`预览${label}`}
            disabled={disabled}
            onClick={() => openAgentHandoff(getPack())}
          />
        ) : (
          <Button
            variant="secondary"
            size="compact"
            leadingIcon={IconEye}
            disabled={disabled}
            onClick={() => openAgentHandoff(getPack())}
          >
            {previewLabel}
          </Button>
        )
      ) : null}
    </span>
  );
}

/** Dense-row icon trigger: click directly copies compact factual brief (or opens preview when mode="preview"). */
export function AgentHandoffIconButton({
  getPack,
  label,
  mode = "copy",
  disabled = false,
  handoffTag,
}: {
  getPack: () => AgentHandoffPack;
  label: string;
  mode?: "copy" | "preview";
  disabled?: boolean;
  handoffTag?: string;
}) {
  const [copied, setCopied] = useState(false);
  const [busy, setBusy] = useState(false);
  const timerRef = useRef<number | null>(null);
  const lastCopyAtRef = useRef(0);

  useEffect(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setCopied(false);
  }, [handoffTag]);

  useEffect(() => () => {
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
  }, []);

  const handleClick = async () => {
    if (disabled || busy) return;
    if (mode === "preview") {
      openAgentHandoff(getPack());
      return;
    }
    const now = Date.now();
    if (now - lastCopyAtRef.current < COPY_DEBOUNCE_MS) return;
    lastCopyAtRef.current = now;
    setBusy(true);
    try {
      const ok = await copyAgentHandoffPack(getPack());
      if (ok) {
        setCopied(true);
        if (timerRef.current !== null) window.clearTimeout(timerRef.current);
        timerRef.current = window.setTimeout(() => {
          timerRef.current = null;
          setCopied(false);
        }, 1500);
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <span className="inline-flex shrink-0" data-agent-handoff-icon={handoffTag}>
      <IconButton
        icon={copied ? IconCheck : IconRobot}
        size="compact"
        label={label}
        loading={busy}
        disabled={disabled}
        onClick={() => void handleClick()}
      />
    </span>
  );
}
