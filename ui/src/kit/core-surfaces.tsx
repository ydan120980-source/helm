import { useId, useState, type ReactNode } from "react";
import { Accordion, AccordionItem, AccordionTrigger, AccordionContent } from "@/components/ui/accordion";

export function Disclosure({ open, defaultOpen = false, onOpenChange, summary, actions, flush = false, highlight = "item", children }: {
  open?: boolean; defaultOpen?: boolean; onOpenChange?: (open: boolean) => void; summary: ReactNode; actions?: ReactNode; /** Lined up with the rest of its card. */ flush?: boolean; highlight?: "trigger" | "item"; children: ReactNode;
}) {
  const [localOpen, setLocalOpen] = useState(defaultOpen), id = useId();
  const expanded = open ?? localOpen;
  // fluid sizes an accordion to w-72; a disclosure spans its container.
  return <Accordion className={"w-full" + (flush ? " ff-disclosure-flush" : "")} type="single" collapsible value={expanded ? id : ""} onValueChange={(value: string) => { const next = value === id; setLocalOpen(next); onOpenChange?.(next); }}>
    <AccordionItem value={id} highlight={highlight}>{actions ? <div className="flex items-center gap-3"><div className="min-w-0 flex-1"><AccordionTrigger>{summary}</AccordionTrigger></div><div className="flex shrink-0 items-center gap-2">{actions}</div></div> : <AccordionTrigger>{summary}</AccordionTrigger>}<AccordionContent>{children}</AccordionContent></AccordionItem>
  </Accordion>;
}

export function EmptyState({ message, action }: { message: string; action?: ReactNode }) {
  return <div className="flex items-center gap-3 text-body text-muted-foreground"><p>{message}</p>{action}</div>;
}
