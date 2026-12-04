import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./theme/mini-entry.css";
import { patchMiniWidgetModel } from "./data/mini-widget-defaults";
import { MiniProviders } from "./mini-providers";
import { MiniApp } from "./pages/mini";

type MiniHostWindow = Window & {
  __HELM_ASSET_BASE__?: string;
};
const hostWin = window as MiniHostWindow;
hostWin.__HELM_ASSET_BASE__ = "../";

// Isolate mini-window DIY widget storage synchronously before React mounts without
// pre-writing localStorage, so Rust-persisted miniWidgets can hydrate cleanly on fresh profiles.
patchMiniWidgetModel(window.widgetLayoutModel);

const params = new URLSearchParams(window.location.search);
if (params.get("theme") === "dark") {
  document.documentElement.classList.add("dark");
  document.body.classList.add("dark");
}
const motionParam = params.get("motion");
if (motionParam === "full" || motionParam === "reduced" || motionParam === "off") {
  document.body.dataset.motion = motionParam;
} else {
  const reduced = window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches;
  document.body.dataset.motion = reduced ? "reduced" : "full";
}

const rootEl = document.getElementById("mini-app");
if (rootEl) {
  rootEl.setAttribute("data-ui-root", "");
  createRoot(rootEl).render(
    <StrictMode>
      <MiniProviders>
        <MiniApp />
      </MiniProviders>
    </StrictMode>,
  );
}
