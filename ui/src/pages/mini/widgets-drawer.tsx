import { useState } from "react";
import { IconAdjustmentsHorizontal, IconPalette, IconPlus, IconX } from "@tabler/icons-react";
import {
  Button,
  MiniPanel,
  Segmented,
  Sortable,
  WidgetAddSlot,
  WidgetGrip,
  WidgetPlace,
  WidgetTool,
  WidgetTools,
} from "@ui/kit";
import {
  changeWidgets,
  useWidgetState,
  widgetModel,
  type WidgetBackground,
  type WidgetConfig,
  type WidgetSize,
  type WidgetType,
} from "@ui/data/widgets";
import { WIDGETS } from "@ui/pages/widgets/registry";

const SIZE_LABELS: Record<WidgetSize, string> = { s: "小", m: "中", l: "大" };
const SURFACE_CYCLE: WidgetBackground[] = ["plain", "soft", "tint", "inv"];
const SURFACE_LABEL: Record<WidgetBackground, string> = { plain: "默认", soft: "浅灰", tint: "着色", inv: "反色" };

function RenderWidget({ config }: { config: WidgetConfig }) {
  const Component = WIDGETS[config.type];
  return <Component config={config} />;
}

export function WidgetsDrawer({
  onOpenPage,
}: {
  onOpenPage: (category: string) => void;
}) {
  const state = useWidgetState();
  const model = widgetModel();
  const layout = model.activeLayout(state);
  const [editing, setEditing] = useState(false);
  const [picking, setPicking] = useState(false);
  const [category, setCategory] = useState<string>("all");
  const [scrolled, setScrolled] = useState(false);

  const types = (Object.keys(model.TYPES) as WidgetType[]).filter(
    type => category === "all" || model.TYPES[type].category === category,
  );
  const full = layout.widgets.length >= 8;

  const cycleSurface = (config: WidgetConfig) => {
    const idx = SURFACE_CYCLE.indexOf(config.background);
    const next = SURFACE_CYCLE[(idx + 1) % SURFACE_CYCLE.length];
    changeWidgets((m, s) => m.update(s, config.key, { background: next }));
  };

  const renderSlot = (config: WidgetConfig, index: number) => (
    <div
      className="flex min-w-0 flex-col gap-1"
      data-mini-widget-slot={config.key}
      data-mini-editing={editing ? "true" : undefined}
    >
      {editing ? (
        <WidgetTools index={index}>
          <WidgetGrip />
          {model.SIZES.map(size => (
            <WidgetTool
              key={size}
              label={"尺寸" + SIZE_LABELS[size]}
              pressed={config.size === size}
              onClick={() => changeWidgets((m, s) => m.update(s, config.key, { size }))}
            >
              {size.toUpperCase()}
            </WidgetTool>
          ))}
          <span className="flex-1" />
          <WidgetTool
            label={"切换表面：" + SURFACE_LABEL[config.background]}
            onClick={() => cycleSurface(config)}
          >
            <IconPalette size={12} aria-hidden="true" />
          </WidgetTool>
          <WidgetTool
            label={"移除" + model.TYPES[config.type].name}
            onClick={() => changeWidgets((m, s) => m.remove(s, config.key))}
          >
            <IconX size={12} aria-hidden="true" />
          </WidgetTool>
        </WidgetTools>
      ) : null}
      <WidgetPlace
        value={{
          order: index,
          onOpen: editing ? undefined : () => onOpenPage(model.TYPES[config.type].category),
        }}
      >
        <RenderWidget config={config} />
      </WidgetPlace>
    </div>
  );

  return (
    <MiniPanel className="mini-drawer-panel" data-mini-panel="widgets">
      <div className="mini-drawer-head" data-mini-drawer-head="" data-scrolled={scrolled ? "true" : undefined}>
        <span className="mini-panel-meta">
          {editing ? (
            <>
              <b className="font-semibold text-foreground">编辑小组件</b> · 拖拽排序
            </>
          ) : (
            <>
              <b className="font-semibold text-foreground">{layout.name}</b> · {layout.widgets.length} 个小组件
            </>
          )}
        </span>
        <Button
          variant={editing ? "primary" : "ghost"}
          size="compact"
          className={editing ? "mini-edit-done" : "mini-edit-trigger"}
          leadingIcon={editing ? undefined : IconAdjustmentsHorizontal}
          onClick={() => {
            const next = !editing;
            setEditing(next);
            if (!next) setPicking(false);
          }}
        >
          {editing ? "完成" : "编辑"}
        </Button>
      </div>

      <div
        className="mini-drawer-scroll mini-scroll"
        data-mini-widget-board=""
        onScroll={event => {
          const next = event.currentTarget.scrollTop > 1;
          if (next !== scrolled) setScrolled(next);
        }}
      >
        <Sortable
          eager={!editing}
          immediate={editing}
          focusable={editing}
          aria-label="小窗小组件排序"
          onReorder={keys => changeWidgets((m, s) => m.reorder(s, keys))}
          items={layout.widgets.map((config, index) => ({
            key: config.key,
            label: model.TYPES[config.type].name,
            node: renderSlot(config, index),
          }))}
        />

        {editing || !layout.widgets.length ? (
          picking ? (
            <div className="mini-widget-picker" data-mini-widget-picker="">
              <div className="flex items-center justify-between gap-2">
                <span className="mini-group-title">添加小组件</span>
                <Button variant="ghost" size="compact" onClick={() => setPicking(false)}>
                  收起
                </Button>
              </div>
              <Segmented
                size="compact"
                value={category}
                onChange={setCategory}
                aria-label="小组件分类"
                items={[
                  { value: "all", label: "全部" },
                  { value: "quota", label: "额度" },
                  { value: "cost", label: "费用" },
                  { value: "usage", label: "用量" },
                  { value: "sessions", label: "会话" },
                  { value: "agents", label: "Agent" },
                ]}
              />
              <div className="flex flex-col">
                {types.map(type => {
                  const count = layout.widgets.filter(item => item.type === type).length;
                  return (
                    <div key={type} className="mini-picker-row" data-mini-picker-type={type}>
                      <span className="truncate text-caption text-foreground">{model.TYPES[type].name}</span>
                      <Button
                        variant={count ? "secondary" : "primary"}
                        size="compact"
                        leadingIcon={IconPlus}
                        disabled={full}
                        onClick={() => changeWidgets((m, s) => m.add(s, type))}
                      >
                        {count ? "再加" : "添加"}
                      </Button>
                    </div>
                  );
                })}
              </div>
            </div>
          ) : (
            <WidgetAddSlot onClick={() => setPicking(true)}>
              <span className="flex flex-col items-center gap-0.5 py-0.5 text-center">
                <span className="inline-flex items-center gap-1.5 text-caption font-semibold text-foreground">
                  <IconPlus size={14} aria-hidden="true" />
                  添加小组件
                </span>
                <span className="text-micro text-muted-foreground">复用主屏全部 14 款小组件 · 独立保存布局</span>
              </span>
            </WidgetAddSlot>
          )
        ) : null}
      </div>
    </MiniPanel>
  );
}
