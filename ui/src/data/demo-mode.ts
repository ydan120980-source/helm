/** Zero-dependency interactive demo detector shared across data bridges and UI pages. */
export function isInteractiveDemoMode(): boolean {
  if (typeof window === "undefined") return false;
  const w = window as unknown as {
    usageBridge?: unknown;
    projectBridge?: unknown;
    quotaBridge?: unknown;
    usageTransport?: unknown;
    __TAURI__?: unknown;
    previewUsage?: { schemaVersion?: string };
  };
  if (w.usageBridge || w.projectBridge || w.quotaBridge || w.usageTransport || w.__TAURI__) return false;
  return (
    new URLSearchParams(window.location.search).has("demo") ||
    w.previewUsage?.schemaVersion !== "LocalUsagePreviewV1"
  );
}
