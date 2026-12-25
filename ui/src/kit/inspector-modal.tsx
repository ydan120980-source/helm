import type { ReactNode } from "react";
import { Sheet } from "./surfaces";

export interface InspectorNavItem {
  id: string;
  label: string;
  meta?: string;
  badge?: string;
}

export interface InspectorModalProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  title: string;
  description?: string;
  toolbar?: ReactNode;
  navLabel?: string;
  navItems?: InspectorNavItem[];
  activeNavId?: string | null;
  onSelectNav?: (id: string) => void;
  navFooter?: ReactNode;
  children: ReactNode;
  footer?: ReactNode;
}

/**
 * Wide two-pane reading & inspection dialog (960px × 84dvh bounded).
 * Keeps navigation slim on the left and gives documentation/markdown/specs
 * a full-height unobstructed reading pane on the right.
 */
export function InspectorModal({
  open,
  onOpenChange,
  title,
  description,
  toolbar,
  navLabel = "目录",
  navItems,
  activeNavId,
  onSelectNav,
  navFooter,
  children,
  footer,
}: InspectorModalProps) {
  const hasSidebar = Boolean(navItems && navItems.length > 0 && onSelectNav);

  return (
    <Sheet
      open={open}
      onOpenChange={onOpenChange}
      size="reader"
      autoHeight={!hasSidebar}
      scrollable={false}
      title={title}
      description={description}
      footer={footer}
    >
      <div className="kit-inspector-shell" data-kit-inspector>
        {toolbar ? <div className="kit-inspector-toolbar">{toolbar}</div> : null}
        <div className="kit-inspector-body" data-split={hasSidebar ? "true" : undefined}>
          {hasSidebar && navItems && onSelectNav ? (
            <aside className="kit-inspector-nav" aria-label={navLabel}>
              <div className="kit-inspector-nav-list">
                {navItems.map(item => {
                  const active = item.id === activeNavId;
                  return (
                    <button
                      key={item.id}
                      type="button"
                      className="kit-inspector-nav-item"
                      data-active={active ? "true" : undefined}
                      aria-current={active ? "true" : undefined}
                      onClick={() => onSelectNav(item.id)}
                    >
                      <span className="kit-inspector-nav-title">{item.label}</span>
                      {item.meta || item.badge ? (
                        <span className="kit-inspector-nav-meta">
                          {item.badge ? <span>{item.badge}</span> : null}
                          {item.meta ? <span className="truncate">{item.meta}</span> : null}
                        </span>
                      ) : null}
                    </button>
                  );
                })}
              </div>
              {navFooter ? <div className="kit-inspector-nav-foot">{navFooter}</div> : null}
            </aside>
          ) : null}
          <div className="kit-inspector-pane">{children}</div>
        </div>
      </div>
    </Sheet>
  );
}
