import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { Button as FluidButton } from "@/components/ui/button";
import { Tabs, TabsList, TabItem } from "@/components/ui/tabs";
import { Switch as FluidSwitch } from "@/components/ui/switch";
import type { IconComponent } from "@/lib/icon-context";
import { cn } from "@/lib/utils";
import { isComposing } from "./ime";

export type ControlSize = "default" | "compact";

export interface ButtonProps {
  variant: "primary" | "secondary" | "tertiary" | "ghost";
  tone?: "danger";
  size?: ControlSize;
  trimLabel?: boolean;
  type?: "button" | "submit";
  leadingIcon?: IconComponent;
  trailingIcon?: IconComponent;
  loading?: boolean;
  disabled?: boolean;
  className?: string;
  onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void | Promise<any>;
  children: ReactNode;
  "aria-label"?: string;
  "aria-expanded"?: boolean;
  "aria-controls"?: string;
}

// Construct the native fluid element once so Radix can compose its own trigger
// attributes without widening the public kit Button API.
export function buttonElement({ variant, tone, size = "default", trimLabel, type = "button", leadingIcon, trailingIcon, loading, disabled, className, onClick, children, "aria-label": label, "aria-expanded": expanded, "aria-controls": controls }: ButtonProps) {
  return <FluidButton type={type} variant={variant} size={size}
    className={cn(tone === "danger" ? "text-destructive hover:text-destructive" : undefined, className)}
    leadingIcon={leadingIcon} trailingIcon={trailingIcon} loading={loading} disabled={disabled} trimLabel={trimLabel}
    aria-busy={loading || undefined} aria-label={label} aria-expanded={expanded} aria-controls={controls} onClick={onClick}>{children}</FluidButton>;
}

export function Button(props: ButtonProps) {
  const [asyncBusy, setAsyncBusy] = useState(false);
  const mounted = useRef(true);
  useEffect(() => () => { mounted.current = false; }, []);
  const loading = props.loading !== undefined ? props.loading : asyncBusy;
  const handleClick = props.onClick ? (event: React.MouseEvent<HTMLButtonElement>) => {
    if (props.disabled || loading) return;
    const result = props.onClick!(event);
    if (result && typeof (result as any).then === "function") {
      setAsyncBusy(true);
      (result as Promise<any>).finally(() => {
        if (mounted.current) setAsyncBusy(false);
      });
    }
  } : undefined;

  return buttonElement({
    ...props,
    loading,
    disabled: props.disabled || loading,
    onClick: handleClick,
  });
}

export interface IconButtonProps {
  icon: IconComponent;
  label: string;
  onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void | Promise<any>;
  size?: ControlSize;
  disabled?: boolean;
  loading?: boolean;
  className?: string;
  "aria-expanded"?: boolean;
  "aria-controls"?: string;
}

export function iconButtonElement({
  icon: Icon,
  label,
  onClick,
  size = "default",
  disabled,
  loading,
  className,
  "aria-expanded": ariaExpanded,
  "aria-controls": ariaControls,
}: IconButtonProps) {
  return <FluidButton type="button" variant="ghost" size={size === "compact" ? "icon-compact" : "icon"}
    aria-label={label} aria-expanded={ariaExpanded} aria-controls={ariaControls} onClick={onClick} disabled={disabled} loading={loading} aria-busy={loading || undefined} className={className}><Icon size={size === "compact" ? 14 : 16} /></FluidButton>;
}

export function IconButton(props: IconButtonProps) {
  const [asyncBusy, setAsyncBusy] = useState(false);
  const mounted = useRef(true);
  useEffect(() => () => { mounted.current = false; }, []);
  const loading = props.loading !== undefined ? props.loading : asyncBusy;
  const handleClick = props.onClick ? (event: React.MouseEvent<HTMLButtonElement>) => {
    if (props.disabled || loading) return;
    const result = props.onClick!(event);
    if (result && typeof (result as any).then === "function") {
      setAsyncBusy(true);
      (result as Promise<any>).finally(() => {
        if (mounted.current) setAsyncBusy(false);
      });
    }
  } : undefined;

  return iconButtonElement({
    ...props,
    loading,
    disabled: props.disabled || loading,
    onClick: handleClick,
  });
}

export function Segmented<T extends string>({ value, onChange, items, size = "default", fullWidth = false, "aria-label": label }: {
  value: T; onChange: (value: T) => void; items: { value: T; label: string; count?: string | number; countTone?: "danger" | "warn"; icon?: IconComponent; disabled?: boolean }[]; size?: ControlSize; fullWidth?: boolean; "aria-label": string;
}) {
  const list = useRef<HTMLDivElement>(null);
  const hasSelection = items.some(item => item.value === value && !item.disabled);
  useLayoutEffect(() => {
    if (!hasSelection) list.current?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.setAttribute("tabindex", "0");
  }, [hasSelection, items]);
  return <Tabs value={value} onValueChange={next => { const item = items.find(item => item.value === next); if (item && !item.disabled) onChange(item.value); }} size={size} className={fullWidth ? "w-full" : undefined}>
    <TabsList ref={list} aria-label={label} className={fullWidth ? "grid w-full auto-cols-fr grid-flow-col" : undefined} onKeyDown={event => {
      if (isComposing(event) || !["Home", "End"].includes(event.key)) return;
      const enabled = items.filter(item => !item.disabled), item = event.key === "Home" ? enabled[0] : enabled.at(-1);
      if (item) onChange(item.value);
    }}>{items.map(item => <TabItem key={item.value} value={item.value} label={item.label} count={item.count} countTone={item.countTone} icon={item.icon} disabled={item.disabled} data-count-tone={item.countTone} />)}</TabsList>
  </Tabs>;
}

// labelHidden: the label names the switch for assistive technology only (a list row already says what it switches).
export function Switch({ checked, onChange, label, disabled, labelHidden = false }: { checked: boolean; onChange: (checked: boolean) => void; label: string; disabled?: boolean; labelHidden?: boolean }) {
  return <FluidSwitch checked={checked} onToggle={() => onChange(!checked)} label={label} disabled={disabled} className={labelHidden ? "ff-switch-quiet" : undefined} />;
}
