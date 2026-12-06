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

// Synchronize Helm's in-app motion preference (shared localStorage on tauri.localhost)
// with fallback to OS prefers-reduced-motion, honoring explicit ?motion= test overrides.
const MOTION_KEY = "agentusage.motion.v1";
const motionParam = params.get("motion");
const reducedMedia = window.matchMedia?.("(prefers-reduced-motion: reduce)");

function applyMiniMotion() {
  if (motionParam === "full" || motionParam === "reduced" || motionParam === "off") {
    document.body.dataset.motion = motionParam;
    return;
  }
  let pref: string | null = null;
  try {
    pref = localStorage.getItem(MOTION_KEY);
  } catch {
    pref = null;
  }
  if (pref === "off" || pref === "reduced") {
    document.body.dataset.motion = pref;
  } else {
    document.body.dataset.motion = reducedMedia?.matches ? "reduced" : "full";
  }
}

applyMiniMotion();
window.addEventListener("storage", event => {
  if (event.key === MOTION_KEY || event.key === null) applyMiniMotion();
});
window.addEventListener("focus", applyMiniMotion);
reducedMedia?.addEventListener?.("change", applyMiniMotion);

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
