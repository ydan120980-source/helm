import { useEffect, useRef, useState } from "react";
import {
  IconExternalLink,
  IconPin,
  IconPinnedFilled,
  IconPower,
  IconRefresh,
} from "@tabler/icons-react";
import { Button, IconButton, Segmented, Switch } from "@ui/kit/core-controls";
import { MiniFrame, MiniPanel, MiniTabPanel } from "@ui/kit/mini-shell";
import { miniStore, useMiniStore } from "@ui/data/mini-host";
import { QuotaTab } from "./quota-tab";
import { StatsTab } from "./stats-tab";

type MiniTab = "quota" | "stats";

export function MiniApp() {
  const { snapshot, refreshing, measure, store } = useMiniStore();
  const [tab, setTab] = useState<MiniTab>("quota");

  const pinned = Boolean(snapshot?.pinned);
  const pinnedRef = useRef(pinned);
  pinnedRef.current = pinned;

  useEffect(() => {
    void miniStore.init();
    const mountedAt = Date.now();
    let blurTimer: ReturnType<typeof setTimeout> | null = null;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.isComposing) {
        void miniStore.dismiss();
      }
    };
    const onBlur = () => {
      if (pinnedRef.current || Date.now() - mountedAt < 300) return;
      if (blurTimer) clearTimeout(blurTimer);
      blurTimer = setTimeout(() => {
        if (!pinnedRef.current && !document.hasFocus()) {
          void miniStore.dismiss();
        }
      }, 120);
    };
    const onFocus = () => {
      if (blurTimer) {
        clearTimeout(blurTimer);
        blurTimer = null;
      }
    };
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    return () => {
      if (blurTimer) clearTimeout(blurTimer);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
    };
  }, []);
  const lightweightMode = snapshot?.lightweightMode ?? true;
  const memoryText =
    snapshot?.memoryMb != null
      ? (snapshot.mainOpen ? "主窗口运行中 · 约 " : "主窗口已释放 · 约 ") + snapshot.memoryMb.toFixed(1) + " MB"
      : snapshot?.mainOpen
        ? "主窗口运行中"
        : "主窗口已释放 · 极致轻量";

  return (
    <MiniFrame>
      <header className="mini-header">
        <div className="mini-brand">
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
            label={pinned ? "取消固定（点击外部自动收起）" : "固定在顶层"}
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
