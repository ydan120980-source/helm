import { useEffect, useState } from "react";
import { IconCheck, IconClock, IconX } from "@tabler/icons-react";
import { AgentMark } from "./data-display";
import { Button } from "./controls";
import { InlineConfirmAction } from "./inline-confirm";

export interface DecisionRowOption {
  id: string;
  label: string;
  summary?: string | null;
  recommended?: boolean;
}

export interface DecisionRowProps {
  title: string;
  question?: string | null;
  context?: string | null;
  sourceAgent?: string;
  status: "pending_human" | "approved" | "deferred" | "rejected" | string;
  options: DecisionRowOption[];
  chosenOptionId?: string | null;
  userNote?: string | null;
  meta?: string;
  busy?: boolean;
  onRespond: (result: {
    status: "approved" | "deferred" | "rejected";
    chosenOptionId: string | null;
    userNote: string;
  }) => Promise<boolean | void> | boolean | void;
  onDelete?: () => Promise<void> | void;
}

const STATUS_TEXT: Record<string, string> = {
  pending_human: "待拍板",
  approved: "已同意",
  deferred: "已暂缓",
  rejected: "已驳回",
};

/**
 * Human-in-the-loop decision row. Lets the user pick an option, leave an optional
 * one-line note, and approve/defer/reject directly — persisted back for Agents via MCP.
 */
export function DecisionRow({
  title,
  question,
  context,
  sourceAgent,
  status,
  options,
  chosenOptionId,
  userNote,
  meta,
  busy = false,
  onRespond,
  onDelete,
}: DecisionRowProps) {
  const recommended = options.find(o => o.recommended)?.id ?? options[0]?.id ?? null;
  const [selectedId, setSelectedId] = useState<string | null>(chosenOptionId ?? recommended);
  const [note, setNote] = useState(userNote ?? "");
  const [editing, setEditing] = useState(status === "pending_human");

  useEffect(() => {
    setSelectedId(chosenOptionId ?? recommended);
  }, [chosenOptionId, recommended]);

  useEffect(() => {
    setNote(userNote ?? "");
  }, [userNote]);

  useEffect(() => {
    setEditing(status === "pending_human");
  }, [status]);

  const resolved = status !== "pending_human" && !editing;
  const chosenLabel = options.find(o => o.id === (chosenOptionId ?? selectedId))?.label;

  const submit = async (nextStatus: "approved" | "deferred" | "rejected") => {
    const ok = await onRespond({ status: nextStatus, chosenOptionId: selectedId, userNote: note });
    if (ok !== false) setEditing(false);
  };

  return (
    <div className="kit-decision-row" data-status={status} data-kit-decision-row>
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            {sourceAgent ? <AgentMark agent={sourceAgent} variant="icon" size={14} /> : null}
            <span className="text-caption font-semibold text-foreground">{title}</span>
            <span className="kit-status-tag" data-tone={status === "approved" ? "ok" : status === "pending_human" ? "warn" : "neutral"}>
              {STATUS_TEXT[status] ?? status}
            </span>
            {meta ? <span className="text-micro text-muted-foreground tabular-nums">{meta}</span> : null}
          </div>
          {question ? <p className="mt-1 text-caption text-foreground">{question}</p> : null}
          {context ? <p className="mt-0.5 text-micro text-muted-foreground">{context}</p> : null}
        </div>
        {resolved ? (
          <div className="flex shrink-0 items-center gap-1">
            <Button variant="ghost" size="compact" onClick={() => setEditing(true)}>
              {"修改"}
            </Button>
            {onDelete ? (
              <InlineConfirmAction label="移除" confirmLabel="确认移除" busy={busy} onConfirm={onDelete} />
            ) : null}
          </div>
        ) : null}
      </div>

      {resolved ? (
        <div className="mt-2 flex flex-wrap items-center gap-2 text-micro text-muted-foreground">
          {chosenLabel ? <span className="text-foreground">{`已选：${chosenLabel}`}</span> : null}
          {userNote ? <span>{`备注：${userNote}`}</span> : null}
        </div>
      ) : (
        <div className="mt-2.5 flex flex-col gap-2">
          {options.length > 0 ? (
            <div className="kit-decision-options" role="radiogroup" aria-label={title}>
              {options.map(opt => {
                const active = selectedId === opt.id;
                return (
                  <button
                    key={opt.id}
                    type="button"
                    role="radio"
                    aria-checked={active}
                    className="kit-decision-opt"
                    data-active={active ? "true" : undefined}
                    onClick={() => setSelectedId(opt.id)}
                  >
                    <span className="kit-decision-radio" data-active={active ? "true" : undefined} aria-hidden="true" />
                    <span className="min-w-0 flex-1 text-left">
                      <span className="flex flex-wrap items-center gap-1.5 text-caption font-medium text-foreground">
                        <span>{opt.label}</span>
                        {opt.recommended ? (
                          <span className="kit-status-tag" data-tone="ok">{"推荐"}</span>
                        ) : null}
                      </span>
                      {opt.summary ? (
                        <span className="mt-0.5 block text-micro text-muted-foreground">{opt.summary}</span>
                      ) : null}
                    </span>
                  </button>
                );
              })}
            </div>
          ) : null}

          <div className="flex flex-wrap items-center gap-2">
            <input
              type="text"
              className="kit-inline-input"
              value={note}
              onChange={e => setNote(e.target.value)}
              placeholder="附一句意见给 Agent（可选）"
              aria-label="决策备注"
            />
            <div className="flex shrink-0 items-center gap-1.5">
              <Button
                variant="primary"
                size="compact"
                leadingIcon={IconCheck}
                loading={busy}
                disabled={busy}
                onClick={() => void submit("approved")}
              >
                {"同意"}
              </Button>
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconClock}
                disabled={busy}
                onClick={() => void submit("deferred")}
              >
                {"暂缓"}
              </Button>
              <Button
                variant="ghost"
                size="compact"
                leadingIcon={IconX}
                disabled={busy}
                onClick={() => void submit("rejected")}
              >
                {"驳回"}
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
