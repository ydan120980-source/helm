import { useEffect, useState } from "react";
import { Button } from "./controls";

export interface InlineConfirmActionProps {
  label: string;
  confirmLabel?: string;
  cancelLabel?: string;
  busy?: boolean;
  variant?: "ghost" | "secondary";
  onConfirm: () => Promise<void> | void;
}

/**
 * Quiet two-tap inline confirmation for destructive or cancellation actions
 * without breaking reading flow with an extra modal dialog.
 */
export function InlineConfirmAction({
  label,
  confirmLabel = "确认",
  cancelLabel = "返回",
  busy = false,
  variant = "ghost",
  onConfirm,
}: InlineConfirmActionProps) {
  const [armed, setArmed] = useState(false);

  useEffect(() => {
    if (!armed) return;
    const timer = setTimeout(() => setArmed(false), 4000);
    return () => clearTimeout(timer);
  }, [armed]);

  if (!armed) {
    return (
      <Button
        variant={variant}
        size="compact"
        loading={busy}
        onClick={() => setArmed(true)}
      >
        {label}
      </Button>
    );
  }

  return (
    <span className="inline-flex items-center gap-1" data-kit-inline-confirm="armed">
      <Button
        variant="primary"
        size="compact"
        loading={busy}
        onClick={() => {
          setArmed(false);
          void onConfirm();
        }}
      >
        {confirmLabel}
      </Button>
      <Button
        variant="ghost"
        size="compact"
        disabled={busy}
        onClick={() => setArmed(false)}
      >
        {cancelLabel}
      </Button>
    </span>
  );
}
