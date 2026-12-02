'use strict';

const trayApi = window.__TAURI__;
const trayInvoke = (command, args) => trayApi.core.invoke(command, args);
Object.defineProperty(window, 'trayBridge', { value: Object.freeze({
  nativeResize: true,
  rows: () => trayInvoke('tray_rows'),
  snapshot: () => trayInvoke('tray_snapshot'),
  size: (height, width, animate) => trayInvoke('tray_size', {
    height,
    ...(width === undefined ? {} : { width }),
    ...(animate === undefined ? {} : { animate }),
  }),
  open: command => trayInvoke('tray_open', { command }),
  refresh: () => trayInvoke('tray_refresh'),
  setDockPins: pins => trayInvoke('tray_set_dock_pins', { pins }),
  setLightweight: enabled => trayInvoke('tray_set_lightweight', { enabled }),
  setPinned: pinned => trayInvoke('tray_set_pinned', { pinned }),
  setDrawer: open => trayInvoke('tray_set_drawer', { open }),
  saveWidgets: layout => trayInvoke('tray_widgets_save', { layout }),
  quit: () => trayInvoke('tray_quit'),
  dismiss: () => trayInvoke('tray_dismiss'),
  onUpdate(callback) {
    const subscribed = trayApi.event.listen('tray:update', () => callback());
    return () => { void subscribed.then(stop => stop(), () => {}); };
  },
}) });
window.addEventListener('keydown', event => {
  if (event.key === 'Escape') void trayInvoke('tray_dismiss');
});
