import { useMemo, useRef, useSyncExternalStore } from "react";
import { Button } from "@ui/kit";
import { useViewActive } from "@ui/data";
import { useQuotaHost, type QuotaAccount, type QuotaCapability, type QuotaGrid, type QuotaHost } from "@ui/data/quota-host";
import { getAgeTick, subscribeAgeTick } from "@ui/data/widget-data";

const noopSubscribe = () => () => {};

/** The quota host and its grid, re-derived on every change and every half minute while visible. */
export function useQuotaGrid(): { host: QuotaHost; grid: QuotaGrid; active: boolean } {
  const active = useViewActive("quota");
  const host = useQuotaHost(active);
  const frozenTick = useRef(0);
  const tick = useSyncExternalStore(
    active ? subscribeAgeTick : noopSubscribe,
    () => {
      if (active) { const next = getAgeTick(); frozenTick.current = next; return next; }
      return frozenTick.current;
    },
  );
  const version = host.gridVersion();
  // version and tick are the change signals: the host publishes a new version on every change.
  const grid = useMemo(() => host.model.gridView(), [host, version, tick]);
  return { host, grid, active };
}

/** One explicit read of a connection: Codex through its own CLI, the others through their adapter. */
export function refreshQuota(host: QuotaHost, account: QuotaAccount) {
  if (account.agent === "codex") host.refresh(account.id);
  else void host.providerAction("refresh", account.id);
}

/** The page island owns the sheets; the summary island and other pages reach them through quotaUi. */
export const quotaUi = {
  connect: (agent: string, id?: string) => window.quotaUi?.connect(agent, id),
  details: (agent: string, account?: string) => window.quotaUi?.openDetails(agent, account),
  locate: (kind: "attention" | "old") => window.quotaUi?.locate(kind),
};

/** The one repair a connection that needs attention offers (model.fixView). */
export function QuotaFix({ host, account, capability, size = "compact" }: { host: QuotaHost; account: QuotaAccount; capability: QuotaCapability | undefined; size?: "default" | "compact" }) {
  const view = host.model.fixView(account, capability);
  const run = () => {
    if (view.action === "details") quotaUi.details(account.agent, account.id);
    else if (view.action === "credential") quotaUi.connect(account.agent, account.id);
    else if (view.action === "refresh") refreshQuota(host, account);
    else void host.providerAction(view.action, account.id);
  };
  return <span data-provider-action={view.action}>
    <Button variant="secondary" size={size} disabled={view.action === "refresh" ? account.refresh.disabled : account.busy} onClick={run}>{view.label}</Button>
  </span>;
}

/** The name a card or connection shows: the person's own name for it, else the service's. */
export function nameOf(host: QuotaHost, key: string, fallback: string) {
  return host.model.displayName(key, fallback);
}
