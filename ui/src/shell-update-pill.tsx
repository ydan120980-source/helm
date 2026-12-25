import { memo, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { IconArrowUp, IconExternalLink } from "@tabler/icons-react";
import { AccentProgressBar, AgentConcentricSpinner, Button } from "@ui/kit";
import { updateActions, useUpdate } from "@ui/data/update-host";
import { isComposing } from "@ui/kit/ime";
import { useKitMotion } from "@ui/kit/motion-mode";
import { reducedFade, sidebarPopover } from "@ui/design/motion";

const DISMISSED_KEY = "helm.update.dismissed.v1";

function readDismissed(): string {
  try {
    return localStorage.getItem(DISMISSED_KEY) ?? "";
  } catch {
    return "";
  }
}

function writeDismissed(token: string) {
  try {
    localStorage.setItem(DISMISSED_KEY, token);
  } catch {
    /* ignore storage failures */
  }
}

function summarizeNotes(raw?: string | null): string {
  if (!raw) return "";
  return raw
    .replace(/^#+\s*/gm, "")
    .replace(/\*\*(.*?)\*\*/g, "$1")
    .replace(/`([^`]+)`/g, "$1")
    .split(/\r?\n/)
    .map(line => line.trim())
    .filter(Boolean)
    .slice(0, 4)
    .join("\n");
}

/**
 * Restrained Codex/Claude-style titlebar update pill + anchored compact popover.
 * Never interrupts with a modal or full-width banner; respects per-version snooze.
 */
export const TitlebarUpdatePill = memo(function TitlebarUpdatePill({
  ready,
}: {
  ready: boolean;
}) {
  const { state, actionError } = useUpdate();
  const { full, fade } = useKitMotion();
  const [open, setOpen] = useState(false);
  const [dismissed, setDismissed] = useState<string>(() => readDismissed());
  const [coords, setCoords] = useState<{ top: number; right: number }>({ top: 52, right: 16 });
  const anchorRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const popoverRef = useRef<HTMLDivElement>(null);

  const version = state.latest?.version ?? "";
  const activeStatus =
    state.status === "downloaded" ||
    state.status === "downloading" ||
    state.status === "verifying" ||
    state.status === "available";
  const dismissToken = version ? `${state.status}:${version}` : "";
  const isDismissed =
    Boolean(dismissToken) &&
    state.status !== "downloading" &&
    state.status !== "verifying" &&
    dismissed === dismissToken;

  const visible = ready && activeStatus && !isDismissed;

  useEffect(() => {
    if (!visible && open) setOpen(false);
  }, [visible, open]);

  useLayoutEffect(() => {
    if (!open) return;
    const syncPos = () => {
      const rect = anchorRef.current?.getBoundingClientRect();
      if (!rect) return;
      setCoords({
        top: Math.round(rect.bottom + 8),
        right: Math.max(12, Math.round(window.innerWidth - rect.right)),
      });
    };
    syncPos();
    window.addEventListener("resize", syncPos);
    return () => window.removeEventListener("resize", syncPos);
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !anchorRef.current?.contains(target) &&
        !popoverRef.current?.contains(target)
      ) {
        setOpen(false);
      }
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !isComposing(event)) {
        event.preventDefault();
        event.stopPropagation();
        setOpen(false);
        requestAnimationFrame(() => {
          triggerRef.current?.focus({ preventScroll: true });
        });
      }
    };
    document.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  if (!visible) return null;

  const isDownloaded = state.status === "downloaded";
  const isDownloading = state.status === "downloading" || state.status === "verifying";
  const percent = Math.max(0, Math.min(100, Math.round(state.progress?.percent ?? 0)));
  const notesPreview = summarizeNotes(state.latest?.notes);

  const pillLabel = isDownloaded
    ? "重启更新"
    : state.status === "verifying"
      ? "校验更新…"
      : state.status === "downloading"
        ? `更新 ${percent}%`
        : version
          ? `新版本 ${version}`
          : "发现更新";

  const handleSnooze = () => {
    if (dismissToken) {
      writeDismissed(dismissToken);
      setDismissed(dismissToken);
    }
    setOpen(false);
  };

  const handlePrimary = () => {
    if (isDownloaded) {
      setOpen(false);
      void updateActions.install();
      return;
    }
    if (state.status === "available") {
      if (state.canInstall) {
        void updateActions.check();
      } else if (state.latest?.url) {
        updateActions.open(state.latest.url);
        setOpen(false);
      } else {
        setOpen(false);
        window.settingsUi?.openSection("about");
      }
    }
  };

  return (
    <div className="titlebar-update-wrap" ref={anchorRef} data-update-pill-wrap>
      <button
        ref={triggerRef}
        type="button"
        className="titlebar-update-pill"
        data-update-state={state.status}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-label={
          isDownloaded
            ? `Helm ${version} 已就绪，点击重启更新`
            : isDownloading
              ? `正在下载 Helm 更新 (${percent}%)`
              : `发现 Helm 新版本 ${version}`
        }
        onClick={() => setOpen(v => !v)}
      >
        {isDownloading ? (
          <AgentConcentricSpinner size={12} tone="accent" />
        ) : isDownloaded ? (
          <IconArrowUp size={12} stroke={2.1} aria-hidden="true" />
        ) : (
          <i className="titlebar-update-dot" aria-hidden="true" />
        )}
        <span className="tabular-nums">{pillLabel}</span>
      </button>

      {typeof document !== "undefined"
        ? createPortal(
            <div data-ui-portal="" className="contents">
              <AnimatePresence>
                {open ? (
                  <motion.div
                    ref={popoverRef}
                    role="dialog"
                    aria-label="应用更新"
                    className="titlebar-update-popover"
                    style={{ top: coords.top, right: coords.right }}
                    data-update-popover
                    initial={full ? { opacity: 0, y: -4, scale: 0.98 } : fade ? { opacity: 0 } : false}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={full ? { opacity: 0, y: -3, scale: 0.98, transition: sidebarPopover.exit } : fade ? { opacity: 0, transition: reducedFade } : undefined}
                    transition={full ? sidebarPopover : reducedFade}
                  >
                    <div className="flex items-start justify-between gap-2">
                      <div className="min-w-0">
                        <div className="text-caption font-semibold text-foreground">
                          {isDownloaded
                            ? "新版本已准备就绪"
                            : state.status === "verifying"
                              ? "正在校验安装包签名"
                              : state.status === "downloading"
                                ? "正在后台下载更新"
                                : "发现新版本"}
                        </div>
                        {version ? (
                          <div className="mt-0.5 font-mono text-micro text-muted-foreground tabular-nums">
                            {state.current ? `v${state.current} → v${version}` : `v${version}`}
                          </div>
                        ) : null}
                      </div>
                      {state.latest?.url ? (
                        <button
                          type="button"
                          className="titlebar-update-notes-link"
                          onClick={() => {
                            updateActions.open(state.latest!.url!);
                            setOpen(false);
                          }}
                        >
                          <span>{"发行说明"}</span>
                          <IconExternalLink size={11} aria-hidden="true" />
                        </button>
                      ) : null}
                    </div>

                    {isDownloading ? (
                      <div className="flex flex-col gap-1.5">
                        <AccentProgressBar percent={percent} />
                        <span className="text-micro text-muted-foreground tabular-nums">
                          {state.status === "verifying" ? "即将完成校验…" : `已下载 ${percent}%，下载完再由你决定是否重启`}
                        </span>
                      </div>
                    ) : notesPreview ? (
                      <p className="line-clamp-4 whitespace-pre-line text-micro leading-relaxed text-muted-foreground">
                        {notesPreview}
                      </p>
                    ) : (
                      <p className="text-micro text-muted-foreground">
                        {isDownloaded
                          ? "重启 Helm 即可完成安装，当前数据和工作区状态会自动保留。"
                          : "包含最新体验优化与问题修复，后台下载不打断当前操作。"}
                      </p>
                    )}

                    {actionError ? (
                      <p className="text-micro text-destructive" role="alert">
                        {actionError}
                      </p>
                    ) : null}

                    <div className="flex items-center justify-end gap-1.5 pt-0.5">
                      {isDownloading ? (
                        <Button
                          variant="ghost"
                          size="compact"
                          onClick={() => {
                            void updateActions.cancel();
                            setOpen(false);
                          }}
                        >
                          {"取消下载"}
                        </Button>
                      ) : (
                        <>
                          <Button variant="ghost" size="compact" onClick={handleSnooze}>
                            {"稍后"}
                          </Button>
                          <Button variant="primary" size="compact" onClick={handlePrimary}>
                            {isDownloaded
                              ? "重启并更新"
                              : state.canInstall
                                ? "立即下载"
                                : "前往下载"}
                          </Button>
                        </>
                      )}
                    </div>
                  </motion.div>
                ) : null}
              </AnimatePresence>
            </div>,
            document.body,
          )
        : null}
    </div>
  );
});
