import { useCallback, useEffect, useRef, useState } from "react";
import type * as T from "./types";
import type { ShellBridge } from "./shell-host";
import type { ProjectBridge } from "./project-host";

// usage-data.js replaces only get/refresh with decoded snapshot methods. This
// interface describes that renderer bridge, never the packed preload transport.
export interface UsageBridge {
  connections(): Promise<T.Connections>;
  connectionsV2(): Promise<T.ConnectionsV2>;
  configState(): Promise<T.ConfigReply<T.ConfigState>>;
  configChoose(agent: T.ConfigAgent, scope: T.ConfigScope): Promise<T.ConfigReply<{ state: T.ConfigState; canceled?: true }>>;
  configCheck(agent: T.ConfigAgent, scope: T.ConfigScope): Promise<T.ConfigReply<{ state: T.ConfigState }>>;
  configForget(agent: T.ConfigAgent, scope: T.ConfigScope): Promise<T.ConfigReply<{ state: T.ConfigState }>>;
  configCancel(): Promise<T.ConfigReply<{ state: T.ConfigState }>>;
  configManage(action: "list" | "release" | "preview" | "apply" | "undo" | "import", agent: T.ConfigAgent, scope: T.ConfigScope, kind: T.ConfigKind, request?: T.JsonObject): Promise<T.ConfigReply<T.ConfigActionResult>>;
  agentSetup(agent: string): Promise<T.SetupReply>;
  agentSetupAction(request: { agent: string; actionId: string; revision: number }): Promise<T.SetupReply>;
  installers(): Promise<T.InstallReply>;
  installerAction(request: { action: "check" | "install" | "cancel" | "official" | "dismiss-installer" | "copy-launch" | "check-all" | "upgrade-all"; agent: string; revision: number }): Promise<T.InstallReply>;
  onInstallUpdate: T.Subscribe;
  pricing(): Promise<T.Pricing>;
  pricingCoverage(): Promise<T.PriceCoverage | null>;
  savePrice(entry: T.PriceEntry): Promise<T.Pricing>;
  resetPrice(entry: T.PriceKey): Promise<T.Pricing>;
  syncPrices(): Promise<T.PriceSync>;
  autoPrices(enabled: boolean): Promise<T.PriceSync>;
  saveBilling(value: T.Billing): Promise<T.Pricing>;
  previewCodex(): Promise<T.MaintenancePreview | null>;
  applyCodex(id: string): Promise<T.MaintenanceApply>;
  get(revision?: number | null): Promise<T.UsageState>;
  refresh(): Promise<T.UsageState>;
  performanceState(): Promise<{ workerStarts: number; requests: number; completed: number; failed: number; maxInFlight: number; packedSnapshotBytes: number; inFlight: number; workerPresent: boolean }>;
  statisticsDiagnostics(): Promise<{ requests: Awaited<ReturnType<UsageBridge["performanceState"]>>; lifecycle: { workerFailures: number; timeouts: number; rejected: number }; owner: T.JsonObject | null }>;
  setEnabled(value: boolean): Promise<T.UsageState>;
  setRefreshInterval(value: number): Promise<T.UsageState>;
  setSubscription(agent: string, fee: number | null): Promise<T.UsageState>;
  chooseSource(agent: string): Promise<T.SourceChooseResult>;
  customDraft(id?: string): Promise<T.CustomDraft>;
  customChoose(token: string): Promise<{ canceled: true } | { selected: true; count: number; locations: string[] }>;
  customSample(token: string): Promise<{ fields: { path: string; type: string; example: string }[]; rows: number; bytes: number }>;
  customPreview(token: string, config: T.CustomDefinition): Promise<T.CustomPreview>;
  customApply(id: string): Promise<T.CustomSaved>;
  customChange(id: string, action: "enable" | "remove" | "rollback", value?: boolean): Promise<T.CustomSaved>;
  customImport(): Promise<{ canceled: true } | T.CustomDraft>;
  customExport(id: string): Promise<T.SavedFile>;
  sources(): Promise<T.SourceDiscovery>;
  changeSource(name: "all" | "enable" | "reset" | "remove" | "include", agent: string | null, value?: string | boolean): Promise<T.SourceChangeResult>;
  exportStatistics(snapshot: T.UsageSnapshot): Promise<T.SavedFile>;
  exportCost(request: { by: "model" | "agent"; from?: string | null; to?: string | null; [key: string]: unknown }): Promise<T.SavedFile>;
  probePrice(entry: T.PriceEntry): Promise<T.PriceProbe>;
  agents(action: string, ...args: unknown[]): Promise<any>;
  revealSourcePath(path: string): Promise<{ shown: boolean }>;
  dataInfo?(): Promise<{ version: string; path: string; bytes: number }>;
  openData(): Promise<void>;
  agentUse(request: { offset: number }): Promise<{ rows: T.AgentUseRow[]; searched: number; total: number; next: number | null }>;
  tryPrice(request: { key: string; targets: string[] }): Promise<T.PriceTry>;
  pricePlan(request: { auto?: boolean; fallback?: string | null; partial?: boolean }): Promise<T.PricePlan>;
  sessions(selection?: { range?: "today" | "7" | "30" | "all"; recent?: boolean }): Promise<T.SessionList>;
  sessionSummary(selection: T.SessionSelection): Promise<T.SessionSummary>;
  sessionLabels(): Promise<T.SessionLabels>;
  transcript(key: string, proof?: unknown): Promise<T.Transcript>;
  searchTranscripts(request: { query: string; range: string; agent: string; offset: number }): Promise<T.TranscriptSearch>;
  transcriptPart(key: string, request: T.TranscriptPartRequest): Promise<T.TranscriptPart>;
  transcriptFind(key: string, request: { stamp: string; query: string }): Promise<T.TranscriptFind>;
  transcriptStamp(key: string): Promise<{ stamp: string }>;
  transcriptCopy(key: string, request: { stamp: string; from: number; to: number }): Promise<{ copied: true }>;
  transcriptExport(key: string, request: { stamp: string; from: number; to: number; name: string }): Promise<T.SavedFile>;
  openLink(url: string): Promise<{ opened: true }>;
  setSessionLabel(key: string, patch: { alias?: string | null; pinned?: boolean; group?: string | null }): Promise<T.SessionLabels>;
  transcriptFacts(key: string): Promise<T.TranscriptFacts>;
  transcriptFileHistory(request: { key: string; path: string; offset: number }): Promise<{ schemaVersion: "TranscriptFileHistoryV1"; results: { key: string; exact: boolean; path: string; added: number; removed: number; calls: number }[]; searched: number; total: number; next: number | null }>;
  attention(): Promise<T.Attention>;
  copyResume(key: string): Promise<{ copied: true }>;
  copyText(text: string): Promise<{ copied: true }>;
  openFolder(key: string): Promise<{ opened: true; path: string }>;
  openWith?(key: string, appId: string, options?: { filePath?: string | null; line?: number | null }): Promise<{ ok: boolean }>;
  workbench(selection?: T.WorkbenchSelection): Promise<T.Workbench>;
  requestLogs?(query?: T.RequestLogQuery): Promise<T.RequestLogsPage>;
  saveWorkbench(value: T.WorkbenchSave): Promise<T.Workbench>;
  reprice(): Promise<{ recalculated: true; records: number; sequence: number; priceBasis: T.PriceBasis }>;
  exportProjects(selection?: T.WorkbenchSelection): Promise<T.SavedFile>;
  onUpdate: T.Subscribe;
  onCollectionState?: (callback: (state: { collecting: boolean; checkedAt?: string | null; error?: string | null; diagnostic?: unknown; collectionSeq?: number }) => void) => T.Unsubscribe;
}
export interface QuotaBridge {
  providerExperimental(value: boolean): Promise<T.QuotaReply<T.ProviderState>>;
  providers(): Promise<T.QuotaReply<T.ProviderState>>;
  providerConnect(request: T.ProviderConnect): Promise<T.QuotaReply<T.ProviderState>>;
  providerAction(request: T.ProviderAction): Promise<T.QuotaReply<T.ProviderState>>;
  providerGuide(adapter: string): Promise<T.QuotaReply<T.ProviderState>>;
  providerPassiveGuide(id: string): Promise<T.QuotaReply<T.ProviderState>>;
  providerWebsiteLogin(request: T.ProviderConnect): Promise<T.QuotaReply<T.ProviderState>>;
  providerClientLogin(request: T.ProviderConnect): Promise<T.QuotaReply<T.ProviderState>>;
  providerWebsiteCancel(): Promise<T.QuotaReply<T.ProviderState>>;
  onProviderUpdate: T.Subscribe;
  discoverAntigravity(): Promise<{ ok: true; discovery: T.RuntimeDiscovery } | { ok: false; errorCode: string; discovery: null }>;
  antigravitySetup(): Promise<T.SetupReply>;
  antigravitySetupAction(request: { actionId: string; revision: number }): Promise<T.SetupReply>;
  getV2(): Promise<T.QuotaReply<T.QuotaStateV2, null>>;
  get(): Promise<T.QuotaReply<T.QuotaState>>;
  login(alias: string): Promise<T.QuotaReply<T.QuotaState>>;
  cancel(): Promise<T.QuotaReply<T.QuotaState>>;
  refresh(id: string): Promise<T.QuotaReply<T.QuotaState>>;
  refreshAll(): Promise<T.QuotaReply<T.QuotaState>>;
  setAutoRefresh(value: "off" | "1min"): Promise<T.QuotaReply<T.QuotaState>>;
  remove(id: string): Promise<T.QuotaReply<T.QuotaState>>;
  chooseExecutable(): Promise<T.QuotaReply<T.QuotaState>>;
  onUpdate: T.Subscribe;
}
export interface WindowBridge {
  menu(name: "app" | "statistics" | "appearance" | "about"): Promise<true>;
  theme(value: "light" | "dark"): Promise<true>;
  state(): Promise<T.WindowState>;
  toggleMini?(): Promise<{ open: boolean }>;
  onCommand(callback: (command: string) => void): T.Unsubscribe;
  onState(callback: (state: T.WindowState) => void): T.Unsubscribe;
}
interface TauriApi {
  core: { invoke<Result>(command: string, args?: Record<string, unknown>): Promise<Result> };
  event: { listen<Result>(event: string, callback: (event: { payload: Result }) => void): Promise<T.Unsubscribe> };
}
declare global {
  interface Window {
    usageBridge?: UsageBridge;
    quotaBridge?: QuotaBridge;
    windowBridge?: WindowBridge;
    __TAURI__?: TauriApi;
  }
}

function installTauriReader(api: TauriApi) {
  if (typeof document !== "undefined") {
    document.documentElement?.classList?.add("tauri-reader");
  }
  const pendingListeners = new Map<string, Set<{ overlap: boolean }>>();
  const activeListeners = new Map<string, number>();
  const readBeforeSubscribe = new Set<string>();
  const READ_EVENT_MAP: Record<string, string[]> = {
    usage_get: ["usage:update", "usage:collectionState"],
    usage_refresh: ["usage:update", "usage:collectionState"],
    usage_connections: ["usage:update"],
    usage_connections_v2: ["usage:update"],
    usage_installers: ["usage:installUpdate"],
    quota_get: ["quota:update"],
    quota_providers: ["quota:providerUpdate"],
    github_get: ["github:update"],
    update_get: ["update:state"],
    desktop_state: ["window:state"],
  };
  const markRead = (command: string) => {
    const events = READ_EVENT_MAP[command];
    if (!events) return;
    for (const event of events) {
      const pending = pendingListeners.get(event);
      if (pending && pending.size > 0) {
        for (const entry of pending) entry.overlap = true;
      } else if ((activeListeners.get(event) ?? 0) === 0) {
        readBeforeSubscribe.add(event);
      }
    }
  };
  const invoke = <Result,>(command: string, args?: Record<string, unknown>) => {
    markRead(command);
    return api.core.invoke<Result>(command, args).catch((error: unknown) => {
      throw error instanceof Error ? error : Error(String(error));
    });
  };
  const listen = <Result,>(event: string, callback: (payload: Result) => void, ready?: () => void, catchUp?: () => void): T.Unsubscribe => {
    let stopped = false;
    let unlistenFn: T.Unsubscribe | null = null;
    let retryTimer: ReturnType<typeof setTimeout> | null = null;
    const entry = { overlap: readBeforeSubscribe.delete(event) };
    let set = pendingListeners.get(event);
    if (!set) {
      set = new Set();
      pendingListeners.set(event, set);
    }
    set.add(entry);
    const clearPending = () => {
      const current = pendingListeners.get(event);
      if (current) {
        current.delete(entry);
        if (current.size === 0) pendingListeners.delete(event);
      }
    };
    const register = (attempt: number) => {
      api.event.listen<Result>(event, ({ payload }) => { if (!stopped) callback(payload); }).then(
        unlisten => {
          clearPending();
          if (stopped) {
            unlisten();
            return;
          }
          unlistenFn = unlisten;
          activeListeners.set(event, (activeListeners.get(event) ?? 0) + 1);
          ready?.();
          if (entry.overlap) catchUp?.();
        },
        () => {
          if (stopped) {
            clearPending();
            return;
          }
          if (attempt < 2) {
            const delay = attempt === 0 ? 50 : 150;
            retryTimer = setTimeout(() => {
              retryTimer = null;
              if (!stopped) register(attempt + 1);
            }, delay);
          } else {
            clearPending();
          }
        },
      );
    };
    register(0);
    return () => {
      if (stopped) return;
      stopped = true;
      clearPending();
      if (retryTimer !== null) {
        clearTimeout(retryTimer);
        retryTimer = null;
      }
      if (unlistenFn) {
        const current = activeListeners.get(event) ?? 0;
        if (current <= 1) activeListeners.delete(event);
        else activeListeners.set(event, current - 1);
        const fn = unlistenFn;
        unlistenFn = null;
        fn();
      }
    };
  };
  // usage-data.js consumes this transport after the classic bundle loads.
  const transport = {
    get: (revision?: number | null) => invoke<T.UsageState>("usage_get", { revision: revision ?? null }),
    refresh: (revision?: number | null) => invoke<T.UsageState>("usage_refresh", { revision: revision ?? null }),
    performanceState: () => invoke<Awaited<ReturnType<UsageBridge["performanceState"]>>>("usage_performance_state"),
    statisticsDiagnostics: () => invoke<Awaited<ReturnType<UsageBridge["statisticsDiagnostics"]>>>("usage_statistics_diagnostics"),
    setRefreshInterval: (value: number) => invoke<T.UsageState>("usage_set_refresh_interval", { value }),
    sessions: (selection?: Parameters<UsageBridge["sessions"]>[0]) =>
      invoke<ArrayBuffer | ArrayBufferView | T.SessionList>("usage_sessions", { selection }).then(value => {
        if (value instanceof ArrayBuffer) {
          return { schemaVersion: "SessionListBytesV1", sessionBytes: value } as unknown as T.SessionList;
        }
        if (ArrayBuffer.isView(value)) {
          const slice = value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength);
          return { schemaVersion: "SessionListBytesV1", sessionBytes: slice } as unknown as T.SessionList;
        }
        return value;
      }),
    sessionSummary: (selection: T.SessionSelection) => invoke<T.SessionSummary>("usage_session_summary", { selection }),
    dataInfo: () => invoke<{ version: string; path: string; bytes: number }>("usage_data_info"),
    openData: () => invoke<void>("usage_open_data"),
    sources: () => invoke<T.SourceDiscovery>("usage_sources"),
    configState: () => invoke<Awaited<ReturnType<UsageBridge["configState"]>>>("usage_config_state"),
    configChoose: (agent: T.ConfigAgent, scope: T.ConfigScope) =>
      invoke<Awaited<ReturnType<UsageBridge["configChoose"]>>>("usage_config_choose", { agent, scope }),
    configCheck: (agent: T.ConfigAgent, scope: T.ConfigScope) =>
      invoke<Awaited<ReturnType<UsageBridge["configCheck"]>>>("usage_config_check", { agent, scope }),
    configForget: (agent: T.ConfigAgent, scope: T.ConfigScope) =>
      invoke<Awaited<ReturnType<UsageBridge["configForget"]>>>("usage_config_forget", { agent, scope }),
    configCancel: () => invoke<Awaited<ReturnType<UsageBridge["configCancel"]>>>("usage_config_cancel"),
    configManage: (...[action, agent, scope, kind, request]: Parameters<UsageBridge["configManage"]>) =>
      invoke<Awaited<ReturnType<UsageBridge["configManage"]>>>("usage_config_manage", { action, agent, scope, kind, request }),
    customDraft: (id?: string) => invoke<T.CustomDraft>("usage_custom_draft", { id }),
    customChoose: (token: string) => invoke<Awaited<ReturnType<UsageBridge["customChoose"]>>>("usage_custom_choose", { token }),
    customSample: (token: string) => invoke<Awaited<ReturnType<UsageBridge["customSample"]>>>("usage_custom_sample", { token }),
    customPreview: (token: string, config: T.CustomDefinition) => invoke<T.CustomPreview>("usage_custom_preview", { token, config }),
    customApply: (id: string) => invoke<T.CustomSaved>("usage_custom_apply", { id }),
    customChange: (id: string, action: Parameters<UsageBridge["customChange"]>[1], value?: boolean) =>
      invoke<T.CustomSaved>("usage_custom_change", { id, action, value }),
    customImport: () => invoke<Awaited<ReturnType<UsageBridge["customImport"]>>>("usage_custom_import"),
    customExport: (id: string) => invoke<T.SavedFile>("usage_custom_export", { id }),
    connections: () => invoke<T.Connections>("usage_connections"),
    connectionsV2: () => invoke<T.ConnectionsV2>("usage_connections_v2"),
    setEnabled: (value: boolean) => invoke<T.UsageState>("usage_set_enabled", { value }),
    setSubscription: (agent: string, fee: number | null) => invoke<T.UsageState>("usage_subscription", { agent, fee }),
    chooseSource: (agent: string) => invoke<T.SourceChooseResult>("usage_choose_source", { agent }),
    changeSource: (name: string, agent: string | null, value?: string | boolean) =>
      invoke<T.SourceChangeResult>("usage_change_source", { name, agent, value }),
    revealSourcePath: (file: string) => invoke<{ shown: boolean }>("usage_reveal_source", { file }),
    pricing: () => invoke<T.Pricing>("usage_pricing"),
    pricingCoverage: () => invoke<T.PriceCoverage | null>("usage_pricing", { view: "coverage" }),
    savePrice: (entry: T.PriceEntry) => invoke<T.Pricing>("usage_price_save", { entry }),
    resetPrice: (entry: T.PriceKey) => invoke<T.Pricing>("usage_price_reset", { entry }),
    saveBilling: (value: T.Billing) => invoke<T.Pricing>("usage_billing_save", { value }),
    previewCodex: () => invoke<T.MaintenancePreview | null>("usage_codex_preview"),
    applyCodex: (id: string) => invoke<T.MaintenanceApply>("usage_codex_apply", { id }),
    syncPrices: () => invoke<T.PriceSync>("usage_price_sync"),
    autoPrices: (enabled: boolean) => invoke<T.PriceSync>("usage_price_auto", { enabled }),
    probePrice: (entry: T.PriceEntry) => invoke<T.PriceProbe>("usage_price_probe", { entry }),
    tryPrice: (request: Parameters<UsageBridge["tryPrice"]>[0]) => invoke<T.PriceTry>("usage_price_try", { request }),
    pricePlan: (request: Parameters<UsageBridge["pricePlan"]>[0]) => invoke<T.PricePlan>("usage_price_plan", { request }),
    reprice: () => invoke<Awaited<ReturnType<UsageBridge["reprice"]>>>("usage_reprice"),
    saveWorkbench: (value: T.WorkbenchSave) => invoke<T.Workbench>("usage_workbench_save", { value }),
    workbench: (selection?: T.WorkbenchSelection) => invoke<T.Workbench>("usage_workbench", { selection }),
    attention: () => invoke<T.Attention>("usage_attention"),
    requestLogs: (query?: T.RequestLogQuery) => invoke<T.RequestLogsPage>("usage_request_logs", { query: query ?? {} }),
    sessionLabels: () => invoke<T.SessionLabels>("usage_session_labels"),
    // Agent admin actions dispatched to the built-in Rust inventory/config host.
    agents: (action: string, ...args: unknown[]) => invoke("usage_agents", { action, args }),
    agentSetup: (agent: string) => invoke<T.SetupReply>("usage_agent_setup", { agent }),
    agentSetupAction: (request: Parameters<UsageBridge["agentSetupAction"]>[0]) => invoke<T.SetupReply>("usage_agent_setup_action", { request }),
    agentUse: (request: Parameters<UsageBridge["agentUse"]>[0]) => invoke<Awaited<ReturnType<UsageBridge["agentUse"]>>>("usage_agent_use", { request }),
    installers: () => invoke<T.InstallReply>("usage_installers"),
    installerAction: (request: Parameters<UsageBridge["installerAction"]>[0]) => invoke<T.InstallReply>("usage_installer_action", { request }),
    onInstallUpdate: (callback: () => void) => listen("usage:installUpdate", callback, undefined, callback),
    setSessionLabel: (key: string, patch: Parameters<UsageBridge["setSessionLabel"]>[1]) =>
      invoke<T.SessionLabels>("usage_session_label", { key, patch }),
    transcript: (key: string, proof?: unknown) => invoke<T.Transcript>("usage_transcript", { key, proof }),
    transcriptPart: (key: string, request: T.TranscriptPartRequest) =>
      invoke<T.TranscriptPart>("usage_transcript_part", { key, request }),
    transcriptFind: (key: string, request: Parameters<UsageBridge["transcriptFind"]>[1]) =>
      invoke<T.TranscriptFind>("usage_transcript_find", { key, request }),
    transcriptStamp: (key: string) => invoke<{ stamp: string }>("usage_transcript_stamp", { key }),
    transcriptFacts: (key: string) => invoke<T.TranscriptFacts>("usage_transcript_facts", { key }),
    searchTranscripts: (request: Parameters<UsageBridge["searchTranscripts"]>[0]) =>
      invoke<T.TranscriptSearch>("usage_search_transcripts", { request }),
    transcriptFileHistory: (request: Parameters<UsageBridge["transcriptFileHistory"]>[0]) =>
      invoke<Awaited<ReturnType<UsageBridge["transcriptFileHistory"]>>>("usage_transcript_file_history", { request }),
    onUpdate: (callback: () => void) => listen("usage:update", callback, undefined, callback),
    onCollectionState: (callback: (state: { collecting: boolean; checkedAt?: string | null; error?: string | null; diagnostic?: unknown; collectionSeq?: number }) => void) =>
      listen("usage:collectionState", callback, undefined, () => {
        void invoke<T.UsageState & { collectionSeq?: number }>("usage_get", { sinceRevision: null }).then(state => {
          if (state && typeof state === "object") {
            callback({
              collecting: Boolean(state.collecting),
              checkedAt: state.checkedAt ?? null,
              error: state.error ?? null,
              diagnostic: state.diagnostic ?? null,
              collectionSeq: state.collectionSeq,
            });
          }
        }).catch(() => {});
      }),
    exportStatistics: (payload: T.UsageSnapshot) => invoke<T.SavedFile>("usage_export_statistics", { payload }),
    exportCost: (request: Parameters<UsageBridge["exportCost"]>[0]) => invoke<T.SavedFile>("usage_export_cost", { request }),
    exportProjects: (selection?: T.WorkbenchSelection) => invoke<T.SavedFile>("usage_export_projects", { selection }),
    transcriptCopy: (key: string, request: Parameters<UsageBridge["transcriptCopy"]>[1]) =>
      invoke<{ copied: true }>("usage_transcript_copy", { key, request }),
    transcriptExport: (key: string, request: Parameters<UsageBridge["transcriptExport"]>[1]) =>
      invoke<T.SavedFile>("usage_transcript_export", { key, request }),
    copyText: (text: string) => invoke<{ copied: true }>("usage_copy_text", { text }),
    copyResume: (key: string) => invoke<{ copied: true }>("usage_copy_resume", { key }),
    openLink: (url: string) => invoke<{ opened: true }>("usage_open_link", { url }),
    openFolder: (key: string) => invoke<{ opened: true; path: string }>("usage_open_folder", { key }),
    openWith: (key: string, appId: string, options?: { filePath?: string | null; line?: number | null }) =>
      invoke<{ ok: boolean }>("usage_open_with", {
        key,
        appId,
        filePath: options?.filePath ?? null,
        line: options?.line ?? null,
      }),
  };
  Object.defineProperty(window, "usageTransport", { enumerable: true, value: Object.freeze(transport) });
  Object.defineProperty(window, "previewUsage", { enumerable: true, value: Object.freeze({
    schemaVersion: "LocalUsagePreviewV1", sequence: 0,
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone,
    daily: [], hourly: [], sources: [], loading: true,
  }) });
  const windowBridge: WindowBridge = {
    menu: name => invoke<true>("desktop_menu", { name }).catch((error: unknown) => {
      window.appShell?.toast("无法打开窗口菜单，请重试。");
      throw error;
    }),
    theme: (value: "light" | "dark") => invoke<true>("desktop_theme", { value }),
    state: () => invoke<T.WindowState>("desktop_state"),
    toggleMini: () => invoke<{ open: boolean }>("desktop_toggle_mini"),
    onCommand: callback => {
      let live = true;
      const consume = () => { void invoke<string | null>("desktop_take_open_command").then(command => {
        if (live && command) callback(command);
      }, () => {}); };
      const native = listen("window:command", callback);
      const pending = listen("window:openCommandPending", consume, consume);
      return () => { live = false; native(); pending(); };
    },
    onState: callback => {
      let live = true;
      const stop = listen("window:state", callback, undefined, () => {
        void invoke<T.WindowState>("desktop_state").then(state => { if (live) callback(state); }, () => {});
      });
      return () => { live = false; stop(); };
    },
  };
  Object.defineProperty(window, "windowBridge", { enumerable: true, value: Object.freeze(windowBridge) });
  const providers = () => invoke<T.QuotaReply<T.ProviderState>>("quota_providers");
  const quotaState = () => invoke<T.QuotaReply<T.QuotaState>>("quota_get", { versionTwo: false });
  const quotaBridge: QuotaBridge = {
    providers,
    providerExperimental: enabled => invoke("quota_provider_experimental", { enabled }),
    providerConnect: request => invoke("quota_provider_connect", { request }),
    providerAction: request => invoke("quota_provider_action", { request }),
    providerGuide: adapter => invoke("quota_provider_guide", { adapter }),
    providerPassiveGuide: id => invoke("quota_provider_passive_guide", { id }),
    providerWebsiteLogin: request => invoke("quota_provider_website_login", { request }),
    providerClientLogin: request => invoke("quota_provider_client_login", { request }),
    providerWebsiteCancel: () => invoke("quota_provider_website_cancel"),
    onProviderUpdate: callback => listen("quota:providerUpdate", callback, undefined, callback),
    discoverAntigravity: () => invoke("quota_discover_antigravity"),
    antigravitySetup: () => invoke("quota_antigravity_setup"),
    antigravitySetupAction: request => invoke("quota_antigravity_setup_action", { request }),
    getV2: () => invoke("quota_get", { versionTwo: true }),
    get: quotaState,
    login: alias => invoke("quota_login", { alias }),
    cancel: () => invoke("quota_cancel"),
    refresh: id => invoke("quota_refresh", { id }),
    refreshAll: () => invoke("quota_refresh_all"),
    setAutoRefresh: value => invoke("quota_set_auto_refresh", { value }),
    remove: id => invoke("quota_remove", { id }),
    chooseExecutable: () => invoke("quota_choose_executable"),
    onUpdate: callback => listen("quota:update", callback, undefined, callback),
  };
  Object.defineProperty(window, "quotaBridge", { enumerable: true, value: Object.freeze(quotaBridge) });
  const shellBridge: ShellBridge = {
    get: () => invoke("shell_get"),
    set: patch => invoke("shell_set", { patch }),
    readHistory: id => invoke("shell_read_history", { id }),
  };
  Object.defineProperty(window, "shellBridge", { enumerable: true, value: Object.freeze(shellBridge) });
  const githubBridge: NonNullable<Window["githubBridge"]> = {
    get: () => invoke("github_get"),
    connect: () => invoke("github_connect"),
    connectToken: token => invoke("github_connect_token", { token }),
    connectGh: () => invoke("github_connect_gh"),
    createRepo: name => invoke("github_create_repo", { name }),
    repoOverview: repository => invoke("github_repo_overview", { repository }),
    searchRepos: (query, sort, page) => invoke("github_search_repos", { query, sort: sort ?? null, page: page ?? 1 }),
    inspectRemoteRepo: repository => invoke("github_inspect_remote_repo", { repository }),
    remoteFile: (repository, path) => invoke("github_remote_file", { repository, path }),
    cancel: () => invoke("github_cancel"),
    disconnect: () => invoke("github_disconnect"),
    repositories: () => invoke("github_repositories"),
    setSync: request => invoke("github_set_sync", { request }),
    syncNow: () => invoke("github_sync_now"),
    copyCode: () => invoke("github_copy_code"),
    open: url => invoke("github_open", { url }),
    onUpdate: callback => listen("github:update", callback, undefined, callback),
  };
  Object.defineProperty(window, "githubBridge", { enumerable: true, value: Object.freeze(githubBridge) });
  const updateBridge: NonNullable<Window["updateBridge"]> = {
    get: () => invoke("update_get"),
    check: () => invoke("update_check"),
    cancel: () => invoke("update_cancel"),
    install: () => invoke("update_install"),
    open: url => invoke("update_open", { url }),
    onUpdate: callback => listen("update:state", callback, undefined, callback),
  };
  Object.defineProperty(window, "updateBridge", { enumerable: true, value: Object.freeze(updateBridge) });
  const projectBridge: ProjectBridge = {
    list: () => invoke("project_list"),
    add: () => invoke("project_add"),
    cloneGithub: repository => invoke("project_clone_github", { repository }),
    remove: projectId => invoke("project_remove", { projectId }),
    overview: (projectId, options) => invoke("project_overview", { projectId, force: options?.force ?? false }),
    readDoc: (projectId, relPath) => invoke("project_read_doc", { projectId, relPath }),
    readFile: (projectId, relPath, worktreeId) => invoke("project_read_file", { projectId, relPath, worktreeId: worktreeId ?? null }),
    readImage: (projectId, docRelPath, imgSrc, worktreeId) => invoke("project_read_image", { projectId, docRelPath, imgSrc, worktreeId: worktreeId ?? null }),
    openWithApps: () => invoke("project_open_with_apps"),
    openWith: (projectId, appId, options) => invoke("project_open_with", {
      projectId,
      appId,
      relPath: options?.relPath ?? null,
      worktreeId: options?.worktreeId ?? null,
      line: options?.line ?? null,
    }),
    gitState: (projectId, options) => {
      const { force, ...rest } = options ?? {};
      return invoke("project_git_state", { projectId, options: options ? rest : null, force: force ?? false });
    },
    gitCommit: (projectId, hash, worktreeId) => invoke("project_git_commit", { projectId, hash, worktreeId: worktreeId ?? null }),
    gitDiff: (projectId, filePath, options) => invoke("project_git_diff", { projectId, filePath, options: options ?? null }),
    gitFetch: projectId => invoke("project_git_fetch", { projectId }),
    worktreeCreate: (projectId, request) => invoke("project_worktree_create", { projectId, request }),
    worktreeCreateWithTask: (projectId, request, contract) => invoke("project_worktree_create_with_task", {
      projectId,
      request,
      contract: contract ?? null,
    }),
    worktreeRemove: (projectId, worktreeId, force) => invoke("project_worktree_remove", { projectId, worktreeId, force: force ?? false }),
    githubState: (projectId, options) => invoke("project_github_state", { projectId, options: options ?? null }),
    prDetail: (projectId, prNumber, force) => invoke("project_pr_detail", {
      projectId,
      prNumber,
      force: force ?? false,
    }),
    collaborationState: projectId => invoke("project_collaboration_state", { projectId }),
    timeline: (projectId, options) => invoke("project_timeline", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      branch: options?.branch ?? null,
      prNumber: options?.prNumber ?? null,
    }),
    boardSnapshot: scopeProjectId => invoke("project_board_snapshot", {
      scopeProjectId: scopeProjectId ?? null,
    }),
    githubCreatePr: (projectId, request) => invoke("project_github_create_pr", { projectId, request }),
    storageInspect: options => invoke("project_storage_inspect", {
      projectId: options?.projectId ?? null,
      scope: options?.scope ?? "project",
    }),
    storageClean: items => invoke("project_storage_clean", { items }),
    storageFindingResolve: (projectId, findingId, resolved) => invoke("project_storage_finding_resolve", {
      projectId,
      findingId,
      resolved,
    }),
    storageRuleDelete: (projectId, ruleId) => invoke("project_storage_rule_delete", {
      projectId,
      ruleId,
    }),
    governanceState: (projectId, worktreeId) => invoke("governance_state", {
      projectId,
      worktreeId: worktreeId ?? null,
    }),
    governanceRun: (projectId, options) => invoke("governance_run", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      tier: options?.tier ?? "quick",
    }),
    governanceCancel: (projectId, worktreeId) => invoke("governance_cancel", {
      projectId,
      worktreeId: worktreeId ?? null,
    }),
    onGovernanceProgress: callback => listen("governance:progress", callback),
    onGovernanceDone: callback => listen("governance:done", callback),
    governanceSaveContract: (projectId, input, worktreeId) => invoke("governance_save_contract", {
      projectId,
      worktreeId: worktreeId ?? null,
      input,
    }),
    governanceClearContract: (projectId, worktreeId) => invoke("governance_clear_contract", {
      projectId,
      worktreeId: worktreeId ?? null,
    }),
    governanceSavePolicy: (projectId, policy, worktreeId) => invoke("governance_save_policy", {
      projectId,
      worktreeId: worktreeId ?? null,
      policy,
    }),
    governanceSetTrust: (projectId, trusted, worktreeId) => invoke("governance_set_trust", {
      projectId,
      worktreeId: worktreeId ?? null,
      trusted,
    }),
    governanceInitReview: (projectId, options) => invoke("governance_init_review", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      overwrite: options?.overwrite ?? false,
    }),
    governanceSyncHooks: (projectId, options) => invoke("governance_sync_hooks", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      overwrite: options?.overwrite ?? false,
      runInstall: options?.runInstall ?? true,
    }),
    governanceSaveBudget: (projectId, budget, worktreeId) => invoke("governance_save_budget", {
      projectId,
      worktreeId: worktreeId ?? null,
      budget,
    }),
    governanceApproveViolation: (projectId, path, reason, options) => invoke("governance_approve_violation", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      path,
      reason,
      note: options?.note ?? null,
    }),
    governanceRevokeApproval: (projectId, approvalId, worktreeId) => invoke("governance_revoke_approval", {
      projectId,
      worktreeId: worktreeId ?? null,
      approvalId,
    }),
    governanceRevertFile: (projectId, path, worktreeId) => invoke("governance_revert_file", {
      projectId,
      worktreeId: worktreeId ?? null,
      path,
    }),
    governanceResetBreaker: (projectId, worktreeId) => invoke("governance_reset_breaker", {
      projectId,
      worktreeId: worktreeId ?? null,
    }),
    governanceRunCheck: (projectId, checkId, worktreeId) => invoke("governance_run_check", {
      projectId,
      worktreeId: worktreeId ?? null,
      checkId,
    }),
    governanceSetToolIgnored: (projectId, toolId, ignored, worktreeId) => invoke("governance_set_tool_ignored", {
      projectId,
      worktreeId: worktreeId ?? null,
      toolId,
      ignored,
    }),
    governanceCustomRuleTrust: (projectId, ruleId, trusted, options) => invoke("governance_custom_rule_trust", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      ruleId,
      trusted,
      enabled: options?.enabled ?? null,
    }),
    governanceCustomRuleDelete: (projectId, ruleId, worktreeId) => invoke("governance_custom_rule_delete", {
      projectId,
      worktreeId: worktreeId ?? null,
      ruleId,
    }),
    governanceAgentReportResolve: (projectId, reportId, resolved, worktreeId) => invoke("governance_agent_report_resolve", {
      projectId,
      worktreeId: worktreeId ?? null,
      reportId,
      resolved,
    }),
    governanceTraceFiles: (projectId, paths, worktreeId) => invoke("governance_trace_files", {
      projectId,
      worktreeId: worktreeId ?? null,
      paths,
    }),
    meshSnapshot: (projectId, focusProjectId) => invoke("mesh_snapshot", {
      projectId: projectId ?? null,
      focusProjectId: focusProjectId ?? null,
    }),
    meshConnectMcp: (agent, connect, projectId) => invoke("mesh_connect_mcp", {
      agent,
      connect,
      projectId: projectId ?? null,
    }),
    meshConnectHooks: (agent, projectId, connect) => invoke("mesh_connect_hooks", {
      agent,
      projectId,
      connect,
    }),
    meshPickMcpConfig: (agent, projectId) => invoke("mesh_pick_mcp_config", {
      agent,
      projectId: projectId ?? null,
    }),
    meshResetMcpConfigOverride: (agent, projectId) => invoke("mesh_reset_mcp_config_override", {
      agent,
      projectId: projectId ?? null,
    }),
    meshPickCustomAgentFile: () => invoke("mesh_pick_custom_agent_file", {}),
    meshUpsertCustomAgent: (label, configPath, format, projectId) => invoke("mesh_upsert_custom_agent", {
      label,
      configPath,
      format,
      projectId: projectId ?? null,
    }),
    meshRemoveCustomAgent: (agent, projectId) => invoke("mesh_remove_custom_agent", {
      agent,
      projectId: projectId ?? null,
    }),
    meshOpenReview: (projectId, options) => invoke("mesh_open_review", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      profile: options?.profile ?? null,
      playbookId: options?.playbookId ?? null,
      title: options?.title ?? null,
      goal: options?.goal ?? null,
      sessionId: options?.sessionId ?? null,
    }),
    meshCancelReview: (projectId, sessionId, reason) => invoke("mesh_cancel_review", {
      projectId,
      sessionId,
      reason: reason ?? null,
    }),
    meshDeleteReview: (projectId, sessionId) => invoke("mesh_delete_review", {
      projectId,
      sessionId,
    }),
    meshCleanupDirective: (projectId) => invoke("mesh_cleanup_directive", {
      projectId,
    }),
    meshCleanOrphanCargo: () => invoke("mesh_clean_orphan_cargo", {}),
    meshImportPlaybook: () => invoke("mesh_import_playbook", {}),
    meshOpenPlaybooksDir: () => invoke("mesh_open_playbooks_dir", {}),
    meshScorecardEvaluate: (input) => invoke("mesh_scorecard_evaluate", {
      input,
    }),
    meshLaunchAgentTerminal: (projectId, agent, options) => invoke("mesh_launch_agent_terminal", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      agent,
      resumeSessionId: options?.resumeSessionId ?? null,
    }),
    meshRevision: () => invoke("mesh_revision", {}),
    meshWorkspaceList: (options) => invoke("mesh_workspace_list", {
      projectId: options?.projectId ?? null,
      targetPage: options?.targetPage ?? null,
      kind: options?.kind ?? null,
      includeClosed: options?.includeClosed ?? true,
    }),
    meshWorkspaceUpsert: (projectId, payload) => invoke("mesh_workspace_upsert", {
      projectId,
      payload,
    }),
    meshWorkspaceRespond: (projectId, itemId, options) => invoke("mesh_workspace_respond", {
      projectId,
      itemId,
      action: options.action,
      status: options.status ?? null,
      chosenOptionId: options.chosenOptionId ?? null,
      userNote: options.userNote ?? null,
      stepId: options.stepId ?? null,
      done: options.done ?? null,
    }),
    meshWorkspaceDelete: (projectId, itemId) => invoke("mesh_workspace_delete", {
      projectId,
      itemId,
    }),
    meshStyleGet: () => invoke("mesh_style_get", {}),
    meshStyleSet: (profile, projectId) => invoke("mesh_style_set", {
      projectId: projectId ?? null,
      profile,
    }),
    meshStyleReset: (projectId) => invoke("mesh_style_reset", {
      projectId: projectId ?? null,
    }),
    meshStyleApplyProposal: (proposalId, apply, projectId) => invoke("mesh_style_apply_proposal", {
      proposalId,
      apply,
      projectId: projectId ?? null,
    }),
    meshSyncSkills: (targetId, options) => invoke("mesh_sync_skills", {
      targetId,
      projectId: options?.projectId ?? null,
      forceOverwrite: options?.forceOverwrite ?? false,
    }),
    meshInstallCliShim: () => invoke("mesh_install_cli_shim", {}),
    meshViewResolve: (viewId, projectId) => invoke("mesh_view_resolve", {
      viewId,
      projectId: projectId ?? null,
    }),
    meshViewConfirm: (viewId, pin) => invoke("mesh_view_confirm", {
      viewId,
      pin: pin ?? null,
    }),
    meshViewPin: (viewId, pinned) => invoke("mesh_view_pin", {
      viewId,
      pinned,
    }),
    meshViewDelete: (viewId) => invoke("mesh_view_delete", {
      viewId,
    }),
    meshViewImportTemplate: (projectId, templateId) => invoke("mesh_view_import_template", {
      projectId,
      templateId,
    }),
    meshContextHealth: options => invoke("mesh_context_health", {
      projectId: options?.projectId ?? null,
      agent: options?.agent ?? null,
      hours: options?.hours ?? null,
    }),
    meshSessionBloat: sessionKey => invoke("mesh_session_bloat", {
      sessionKey,
    }),
    meshHandoffBuild: (projectId, options) => invoke("mesh_handoff_build", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      sessionKey: options?.sessionKey ?? null,
      targetAgent: options?.targetAgent ?? null,
      sections: options?.sections ?? null,
      writeFile: options?.writeFile ?? false,
      markdownOverride: options?.markdownOverride ?? null,
    }),
    meshLessonAdd: input => invoke("mesh_lesson_add", {
      projectId: input.projectId ?? null,
      scope: input.scope ?? null,
      category: input.category,
      triggerPaths: input.triggerPaths ?? [],
      symptom: input.symptom,
      rule: input.rule,
      sourceAgent: input.sourceAgent ?? null,
      sourceSession: input.sourceSession ?? null,
    }),
    meshLessonDelete: lessonId => invoke("mesh_lesson_delete", {
      lessonId,
    }),
    meshVisualGateGet: (projectId, options) => invoke("mesh_visual_gate_get", {
      projectId,
      worktreeId: options?.worktreeId ?? null,
      scan: options?.scan ?? true,
    }),
    meshVisualGateSet: (projectId, patch) => invoke("mesh_visual_gate_set", {
      projectId,
      mode: patch.mode ?? null,
      stopHookEnabled: patch.stopHookEnabled ?? null,
      autoRecordLesson: patch.autoRecordLesson ?? null,
      disabledRules: patch.disabledRules ?? null,
      ignorePaths: patch.ignorePaths ?? null,
    }),
    meshCompareList: projectId => invoke("mesh_compare_list", {
      projectId: projectId ?? null,
    }),
    meshCompareUpsert: input => invoke("mesh_compare_upsert", {
      id: input.id ?? null,
      projectId: input.projectId,
      title: input.title ?? null,
      beforeLabel: input.beforeLabel ?? null,
      afterLabel: input.afterLabel ?? null,
      beforeUrl: input.beforeUrl === null ? "" : (input.beforeUrl ?? null),
      afterUrl: input.afterUrl === null ? "" : (input.afterUrl ?? null),
      viewportPreset: input.viewportPreset ?? null,
      layoutMode: input.layoutMode ?? null,
      playbackRate: input.playbackRate ?? null,
      syncScroll: input.syncScroll ?? null,
      syncClick: input.syncClick ?? null,
    }),
    meshCompareDelete: sessionId => invoke("mesh_compare_delete", {
      sessionId,
    }),
    meshCompareBridgePrepare: (beforeUrl, afterUrl) => invoke("mesh_compare_bridge_prepare", {
      beforeUrl: beforeUrl ?? null,
      afterUrl: afterUrl ?? null,
    }),
    meshVisualAnnotate: input => invoke("mesh_visual_annotate", {
      projectId: input.projectId,
      worktreeId: input.worktreeId ?? null,
      sessionId: input.sessionId ?? null,
      side: input.side ?? null,
      title: input.title ?? null,
      note: input.note,
      expected: input.expected ?? null,
      category: input.category ?? null,
      selector: input.selector ?? null,
      componentStack: input.componentStack ?? [],
      viewport: input.viewport ?? null,
      beforeAfterRef: input.beforeAfterRef ?? null,
      animationTimestampMs: input.animationTimestampMs ?? null,
      playbackRate: input.playbackRate ?? null,
      computedSummary: input.computedSummary ?? null,
      recordLesson: input.recordLesson ?? false,
      lessonRule: input.lessonRule ?? null,
    }),
    meshFindingPromoteLesson: (projectId, itemId, options) => invoke("mesh_finding_promote_lesson", {
      projectId,
      itemId,
      category: options?.category ?? null,
      rule: options?.rule ?? null,
    }),
    meshPerfList: projectId => invoke("mesh_perf_list", {
      projectId: projectId ?? null,
    }),
    meshPerfRecord: input => invoke("mesh_perf_record", {
      input,
    }),
    meshPerfProbeHttp: input => invoke("mesh_perf_probe_http", {
      projectId: input.projectId,
      url: input.url,
      runs: input.runs ?? null,
      phase: input.phase ?? null,
      groupKey: input.groupKey ?? null,
      title: input.title ?? null,
    }),
    meshPerfDelete: runId => invoke("mesh_perf_delete", {
      runId,
    }),
    meshPerfDispatchFinding: (projectId, groupKey, options) => invoke("mesh_perf_dispatch_finding", {
      projectId,
      groupKey,
      recordLesson: options?.recordLesson ?? false,
    }),
    meshSignalsList: options => invoke("mesh_signals_list", {
      projectId: options?.projectId ?? null,
      includeResolved: options?.includeResolved ?? false,
    }),
    meshSignalsAck: (signalId, options) => invoke("mesh_signals_ack", {
      signalId,
      acked: options?.acked ?? true,
      resolved: options?.resolved ?? null,
    }),
    meshReportUiFault: input => invoke("mesh_report_ui_fault", {
      dedupeKey: input.dedupeKey,
      title: input.title,
      summary: input.summary,
      severity: input.severity ?? "p1",
    }),
    openFolder: (projectId, worktreeId) => invoke("project_open_folder", { projectId, worktreeId: worktreeId ?? null }),
    openUrl: url => invoke("project_open_url", { url }),
  };
  Object.defineProperty(window, "projectBridge", { enumerable: true, value: Object.freeze(projectBridge) });
  const caption = (action: "minimize" | "toggleMaximize" | "close" | "drag") =>
    void invoke<void>("desktop_caption", { action }).catch(() => {
      if (action !== "drag") {
        window.appShell?.toast("窗口操作未完成，请重试。");
      }
    });
  const mountTitlebarControls = () => {
    const titlebar = document.querySelector("#appTitlebar");
    if (!titlebar || (typeof titlebar.querySelector === "function" && titlebar.querySelector(".tauri-caption"))) return;
    const controls = document.createElement("div");
    controls.className = "tauri-caption";
    const minimize = document.createElement("button");
    const maximize = document.createElement("button");
    const close = document.createElement("button");
    for (const [button, action, label] of [
      [minimize, "minimize", "最小化"],
      [maximize, "toggleMaximize", "最大化"],
      [close, "close", "关闭"],
    ] as const) {
      button.type = "button";
      button.dataset.caption = action;
      button.setAttribute("aria-label", label);
      button.addEventListener("click", () => caption(action));
      controls.append(button);
    }
    titlebar.append(controls);
    const showMaximized = (state: T.WindowState) => {
      maximize.dataset.maximized = String(state.maximized);
      maximize.setAttribute("aria-label", state.maximized ? "向下还原" : "最大化");
    };
    const stop = windowBridge.onState(showMaximized);
    void windowBridge.state().then(showMaximized).catch(() => {});
    window.addEventListener("pagehide", stop, { once: true });
    titlebar.addEventListener("mousedown", event => {
      const mouse = event as MouseEvent;
      if (mouse.button !== 0 || !(mouse.target instanceof Element) ||
          mouse.target.closest("button, a, input, select, [role='button'], .titlebar-page, .titlebar-readout, .titlebar-update-wrap, [data-ui-portal]")) return;
      caption(mouse.detail === 2 ? "toggleMaximize" : "drag");
    });
  };
  if (document.readyState === "complete") {
    mountTitlebarControls();
  } else {
    document.addEventListener("DOMContentLoaded", mountTitlebarControls, { once: true });
  }
}

if (import.meta.env.VITE_QUOTADOCK_TAURI_READER === "1" && typeof window !== "undefined" &&
    window.__TAURI__ && !Object.hasOwn(window, "usageTransport")) {
  installTauriReader(window.__TAURI__);
}

// These getters only return the existing objects.
export function getUsageBridge(): UsageBridge { if (!window.usageBridge) throw Error("UI_USAGE_BRIDGE_UNAVAILABLE"); return window.usageBridge; }
export function getQuotaBridge(): QuotaBridge { if (!window.quotaBridge) throw Error("UI_QUOTA_BRIDGE_UNAVAILABLE"); return window.quotaBridge; }
export function getWindowBridge(): WindowBridge { if (!window.windowBridge) throw Error("UI_WINDOW_BRIDGE_UNAVAILABLE"); return window.windowBridge; }

export interface BridgeState<Value> { status: "idle" | "loading" | "ready" | "error"; loading: boolean; data: Value | null; error: Error | null }
interface Run { active: boolean; again: boolean; task: Promise<void> | null }
export interface BridgeOptions { enabled?: boolean; subscribe?: T.Subscribe; requestKey?: string | number }
// read must be an explicitly selected read, not Connect/Refresh/mutation. Wire
// onUpdate/onProviderUpdate/onInstallUpdate through subscribe as appropriate.
// Returned envelopes are not flattened: a fulfilled {ok:false,state:...} stays
// data for the caller to handle, preserving cached state and provider errors.
export function useBridge<Value>(read: () => Promise<Value>, { enabled = true, subscribe, requestKey }: BridgeOptions = {}) {
  const reader = useRef(read), current = useRef<Run | null>(null);
  const lastKey = useRef(requestKey);
  reader.current = read;
  const [state, setState] = useState<BridgeState<Value>>({ status: "idle", loading: false, data: null, error: null });
  const run = useCallback((session: Run): Promise<void> => {
    if (!session.active) return Promise.resolve();
    if (session.task) { session.again = true; return session.task; }
    const task = (async () => {
      do {
        session.again = false;
        setState(previous => ({ status: "loading", loading: true, data: previous.data, error: null }));
        try {
          const data = await reader.current();
          if (session.active) setState({ status: "ready", loading: false, data, error: null });
        } catch (error) {
          if (session.active) setState(previous => ({ status: "error", loading: false, data: previous.data, error: error instanceof Error ? error : Error(String(error)) }));
        }
      } while (session.active && session.again);
    })();
    session.task = task;
    void task.finally(() => { session.task = null; });
    return task;
  }, []);
  const reload = useCallback(() => current.current ? run(current.current) : Promise.resolve(), [run]);
  useEffect(() => {
    // A different selection/account must never inherit the previous key's
    // data. A retry of the same key still retains its last successful value.
    if (lastKey.current !== requestKey) {
      lastKey.current = requestKey;
      setState({ status: "idle", loading: false, data: null, error: null });
    }
    if (!enabled) { setState(previous => ({ ...previous, status: "idle", loading: false, error: null })); return; }
    const session: Run = { active: true, again: false, task: null };
    current.current = session;
    const stop = subscribe?.(() => { void run(session); });
    void run(session);
    return () => { session.active = false; session.again = false; stop?.(); if (current.current === session) current.current = null; };
  }, [enabled, subscribe, requestKey, run]);
  return { ...state, reload };
}
