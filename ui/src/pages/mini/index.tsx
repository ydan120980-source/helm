import { useEffect, useState } from "react";
import {
  IconExternalLink,
  IconLayoutSidebar,
  IconPin,
  IconPinnedFilled,
  IconPower,
  IconRefresh,
} from "@tabler/icons-react";
import {
  Button,
  IconButton,
  MiniDrawerPanel,
  MiniFrame,
  MiniPanel,
  MiniTabPanel,
  Segmented,
  Switch,
} from "@ui/kit";
import { miniStore, useMiniStore } from "@ui/data/mini-host";
import { QuotaTab } from "./quota-tab";
import { StatsTab } from "./stats-tab";
import { WidgetsDrawer } from "./widgets-drawer";

type MiniTab = "quota" | "stats";

const CATEGORY_COMMAND: Record<string, string> = {
  quota: "show-quota",
  cost: "show-cost",
  usage: "show-usage",
  sessions: "show-sessions",
  agents: "show-connect",
};

export function MiniApp() {
  const { snapshot, refreshing, measure, store } = useMiniStore();
  const [tab, setTab] = useState<MiniTab>("quota");

  useEffect(() => {
    void miniStore.init();
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) {
        void miniStore.dismiss();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  const drawerOpen = Boolean(snapshot?.drawerOpen);
  const nativeResize = store.isNativeResize();
  const [drawerMounted, setDrawerMounted] = useState(drawerOpen);
  if (drawerOpen && !drawerMounted) {
    setDrawerMounted(true);
  }
  const hostExpanded = nativeResize ? drawerOpen : drawerOpen || drawerMounted;
  const pinned = Boolean(snapshot?.pinned);
  const lightweightMode = snapshot?.lightweightMode ?? true;
  const memoryText =
    snapshot?.memoryMb != null
      ? (snapshot.mainOpen ? "主窗口运行中 · 约 " : "主窗口已释放 · 约 ") + snapshot.memoryMb.toFixed(1) + " MB"
      : snapshot?.mainOpen
        ? "主窗口运行中"
        : "主窗口已释放 · 极致轻量";

  return (
    <MiniFrame
      drawerOpen={drawerOpen}
      hostExpanded={hostExpanded}
      nativeResize={nativeResize}
      onMeasure={({ width, height, widthChanged }) => {
        const motionOff = document.body.dataset.motion === "off";
        void store.reportSize(width, height, nativeResize && widthChanged && !motionOff);
      }}
    >
      <header className="mini-header">
        <div className="mini-brand">
          <IconButton
            icon={IconLayoutSidebar}
            size="compact"
            label={drawerOpen ? "收起小组件空间" : "展开小组件空间"}
            aria-expanded={drawerOpen}
            className={drawerOpen ? "mini-tool-active" : undefined}
            onClick={() => store.toggleDrawer()}
          />
          <span className="mini-wordmark">Helm</span>
        </div>

        <div className="mini-header-actions">
          <IconButton
            icon={IconRefresh}
            size="compact"
            label="刷新额度与用量"
            loading={refreshing}
            onClick={() => store.refresh()}
          />
          <IconButton
            icon={pinned ? IconPinnedFilled : IconPin}
            size="compact"
            label={pinned ? "取消固定小窗" : "固定在右下角"}
            className={pinned ? "mini-tool-active" : undefined}
            onClick={() => store.togglePinned()}
          />
          <IconButton
            icon={IconExternalLink}
            size="compact"
            label="打开 Helm 主窗口"
            onClick={() => store.openMain(tab === "stats" ? "show-usage" : "show-quota")}
          />
        </div>
      </header>

      <div className="mini-body">
        <MiniDrawerPanel
          open={drawerOpen}
          nativeResize={nativeResize}
          onExitComplete={() => setDrawerMounted(false)}
        >
          <WidgetsDrawer
            onOpenPage={category => {
              void store.openMain(CATEGORY_COMMAND[category] ?? "show-overview");
            }}
          />
        </MiniDrawerPanel>

        <div className="mini-right-col">
          <div className="mini-seg-full mini-seg-primary" data-mini-primary-tabs="">
            <Segmented
              size="compact"
              value={tab}
              onChange={setTab}
              aria-label="小窗视图"
              items={[
                { value: "quota", label: "额度" },
                { value: "stats", label: "统计" },
              ]}
            />
          </div>

          <MiniPanel className="mini-panel-main mini-scroll" data-mini-panel="main">
            <MiniTabPanel tabKey={tab}>
              {tab === "quota" ? (
                <QuotaTab
                  rows={snapshot?.rows ?? []}
                  measure={measure}
                  dockPins={snapshot?.dockPins ?? []}
                  onMeasureChange={next => store.setMeasure(next)}
                  onToggleDockPin={key => {
                    void store.toggleDockPin(key);
                  }}
                  onOpenQuota={() => {
                    void store.openMain("show-quota");
                  }}
                  onOpenConnect={() => {
                    void store.openMain("show-connect");
                  }}
                />
              ) : (
                <StatsTab usage={snapshot?.usage ?? null} />
              )}
            </MiniTabPanel>
          </MiniPanel>
        </div>
      </div>

      <footer className="mini-footer">
        <div className="mini-footer-lite">
          <Switch
            checked={lightweightMode}
            onChange={checked => {
              void store.setLightweight(checked);
            }}
            label="极致轻量模式"
          />
          <span className="mini-footer-ram" data-mini-ram="">
            {memoryText}
          </span>
        </div>
        <div className="mini-footer-actions">
          <Button
            variant="ghost"
            size="compact"
            className="mini-footer-btn"
            leadingIcon={IconExternalLink}
            onClick={() => store.openMain(tab === "stats" ? "show-usage" : "show-quota")}
          >
            打开主窗口
          </Button>
          <Button
            variant="ghost"
            size="compact"
            className="mini-footer-btn mini-footer-quit"
            leadingIcon={IconPower}
            onClick={() => store.quit()}
          >
            退出
          </Button>
        </div>
      </footer>
    </MiniFrame>
  );
}
