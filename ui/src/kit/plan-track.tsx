import { IconCheck } from "@tabler/icons-react";
import { AgentMark } from "./data-display";

export interface PlanTrackStep {
  id: string;
  title: string;
  done: boolean;
  note?: string | null;
  ownerAgent?: string | null;
}

export function PlanTrack({
  goal,
  steps,
  onToggleStep,
}: {
  goal?: string | null;
  steps: PlanTrackStep[];
  onToggleStep?: (stepId: string, nextDone: boolean) => void;
}) {
  const doneCount = steps.filter(s => s.done).length;
  return (
    <div className="kit-plan-track" data-kit-plan-track>
      {goal ? <p className="text-micro text-muted-foreground">{goal}</p> : null}
      {steps.length > 0 ? (
        <div className="mt-2 flex flex-col gap-1">
          {steps.map(step => (
            <button
              key={step.id}
              type="button"
              role="checkbox"
              aria-checked={step.done}
              className="kit-check-row"
              data-done={step.done ? "true" : undefined}
              disabled={!onToggleStep}
              onClick={() => onToggleStep?.(step.id, !step.done)}
            >
              <span className="kit-check-box" data-done={step.done ? "true" : undefined} aria-hidden="true">
                {step.done ? <IconCheck size={11} /> : null}
              </span>
              <span className="min-w-0 flex-1 text-left">
                <span className="kit-check-label text-caption text-foreground">{step.title}</span>
                {step.note ? (
                  <span className="mt-0.5 block text-micro text-muted-foreground">{step.note}</span>
                ) : null}
              </span>
              {step.ownerAgent ? <AgentMark agent={step.ownerAgent} variant="icon" size={14} /> : null}
            </button>
          ))}
          <span className="mt-1 text-micro text-muted-foreground tabular-nums">
            {`已完成 ${doneCount} / ${steps.length}`}
          </span>
        </div>
      ) : null}
    </div>
  );
}

export interface TodoChecklistEntry {
  id: string;
  text: string;
  done: boolean;
}

export function TodoChecklist({
  items,
  blockedBy,
  handoffNote,
  onToggleItem,
}: {
  items: TodoChecklistEntry[];
  blockedBy?: string | null;
  handoffNote?: string | null;
  onToggleItem?: (id: string, nextDone: boolean) => void;
}) {
  return (
    <div className="kit-todo-list" data-kit-todo-list>
      {blockedBy ? (
        <p className="mb-1.5 text-micro kit-tone-warn">{`阻塞原因：${blockedBy}`}</p>
      ) : null}
      {items.length > 0 ? (
        <div className="flex flex-col gap-1">
          {items.map(item => (
            <button
              key={item.id}
              type="button"
              role="checkbox"
              aria-checked={item.done}
              className="kit-check-row"
              data-done={item.done ? "true" : undefined}
              disabled={!onToggleItem}
              onClick={() => onToggleItem?.(item.id, !item.done)}
            >
              <span className="kit-check-box" data-done={item.done ? "true" : undefined} aria-hidden="true">
                {item.done ? <IconCheck size={11} /> : null}
              </span>
              <span className="kit-check-label min-w-0 flex-1 text-left text-caption text-foreground">
                {item.text}
              </span>
            </button>
          ))}
        </div>
      ) : null}
      {handoffNote ? (
        <p className="mt-1.5 text-micro text-muted-foreground">{handoffNote}</p>
      ) : null}
    </div>
  );
}
