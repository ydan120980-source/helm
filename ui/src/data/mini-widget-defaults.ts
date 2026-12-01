import type { WidgetConfig, WidgetLayoutModel, WidgetSize, WidgetState, WidgetType } from "./widgets";

export const MINI_WIDGET_KEY = "agentusage.mini-widgets.v1";

const MINI_DEFAULT_SPECS: readonly [WidgetType, WidgetSize, string | null][] = [
  ["cost.month", "m", null],
  ["usage.week", "m", "cost"],
  ["quota.status", "s", null],
];

export function miniDefaultWidgets(model?: Pick<WidgetLayoutModel, "TYPES">): WidgetState {
  const widgets: WidgetConfig[] = MINI_DEFAULT_SPECS.map(([type, size, period], index) => ({
    key: "mw" + (index + 1),
    type,
    size,
    color: "agent",
    background: "plain",
    agent: "all",
    period: period ?? model?.TYPES?.[type]?.periods?.[0] ?? null,
    readout: false,
  }));
  return {
    active: "mini",
    layouts: [{ id: "mini", name: "日常盯盘", widgets }],
  };
}

/** Isolates widgetLayoutModel onto the mini-window key without pre-writing localStorage. */
export function patchMiniWidgetModel(model: WidgetLayoutModel | undefined): void {
  if (!model || model.KEY === MINI_WIDGET_KEY) return;
  const origParse = model.parse.bind(model);
  Object.defineProperty(model, "KEY", { value: MINI_WIDGET_KEY, configurable: true });
  Object.defineProperty(model, "defaults", {
    value: () => miniDefaultWidgets(model),
    configurable: true,
  });
  Object.defineProperty(model, "parse", {
    value: (raw: string | null) => {
      if (!raw) return miniDefaultWidgets(model);
      const parsed = origParse(raw);
      return parsed && Array.isArray(parsed.layouts) && parsed.layouts.length
        ? parsed
        : miniDefaultWidgets(model);
    },
    configurable: true,
  });
}
