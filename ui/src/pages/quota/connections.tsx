import { useEffect, useRef, useState } from "react";
import { IconCheck, IconSparkles } from "@tabler/icons-react";
import { Button, CheckboxGroup, Disclosure, Form, Select, Sheet, TextField, toast } from "@ui/kit";
import type { QuotaCapability, QuotaHost, QuotaRoute } from "@ui/data/quota-host";
import { isInteractiveDemoMode } from "../sources/demo-agent-bridge";

export interface ConnectionSuccessInfo {
  agent: string;
  alias: string;
}

/** Shared Codex login form body (used both in standalone Sheet and Onboarding Step 2). */
export function CodexConnectionBody({
  host,
  active,
  embedded = false,
  onSuccess,
  onCancel,
  cancelLabel,
  onStateChange,
}: {
  host: QuotaHost;
  active: boolean;
  embedded?: boolean;
  onSuccess?: (info: ConnectionSuccessInfo) => void;
  onCancel: () => void;
  cancelLabel?: string;
  onStateChange?: (meta: { busy: boolean; pendingLogin: boolean; demoMode: boolean; start: () => void; cancel: () => void }) => void;
}) {
  const [alias, setAlias] = useState(""), [status, setStatus] = useState(""), [demoBusy, setDemoBusy] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const wasPending = useRef(false);
  const canceledRef = useRef(false);
  const initialAccountIds = useRef<Set<string>>(new Set());
  const generation = useRef(0);
  const demoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const snapshot = host.get(), busy = demoBusy || Boolean(snapshot.state.pendingLogin) || snapshot.requesting;
  const demoMode = isInteractiveDemoMode();

  useEffect(() => () => {
    generation.current++;
    if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
  }, []);

  useEffect(() => {
    if (!active) return;
    generation.current++;
    if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
    setAlias(""); setStatus(""); setDemoBusy(false);
    wasPending.current = false;
    canceledRef.current = false;
    initialAccountIds.current = new Set(host.get().state.accounts.map(account => account.id));
    const frame = requestAnimationFrame(() => input.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [active, host]);

  useEffect(() => {
    if (!active || demoMode) return;
    if (snapshot.state.pendingLogin) {
      wasPending.current = true;
      canceledRef.current = false;
      setStatus("请在打开的浏览器页面完成授权，完成后会自动读取额度。");
      return;
    }
    if (wasPending.current && !busy) {
      wasPending.current = false;
      if (canceledRef.current) return;
      const failed = Boolean(snapshot.error) || snapshot.state.accounts.some(account => account.status === "login-failed");
      const added = snapshot.state.accounts.some(account => !initialAccountIds.current.has(account.id) && account.status !== "login-failed");
      if (failed) {
        setStatus(snapshot.error || "登录未完成，请重试。");
      } else if (added) {
        const displayName = alias.trim() || "Codex 账号";
        setStatus("已连接 " + displayName + "，正在读取最新额度。");
        toast.show("已连接 " + displayName);
        onSuccess?.({ agent: "codex", alias: displayName });
      } else {
        setStatus("本次连接已取消。");
      }
    }
  }, [active, demoMode, snapshot.state.pendingLogin, busy, snapshot.error, snapshot.state.accounts, alias, onSuccess]);

  const startLogin = async () => {
    if (busy) return;
    const displayName = alias.trim() || "Codex 账号";
    if (demoMode) {
      const epoch = ++generation.current;
      setDemoBusy(true);
      setStatus("正在连接示例 Codex 账号…");
      demoTimer.current = setTimeout(() => {
        demoTimer.current = null;
        if (epoch !== generation.current) return;
        host.connectDemo?.("codex", displayName);
        setDemoBusy(false);
        setStatus("已连接示例账号 " + displayName + "。");
        toast.show("已连接示例账号 " + displayName);
        onSuccess?.({ agent: "codex", alias: displayName });
      }, 360);
      return;
    }
    if (!host.available) {
      setStatus("当前静态预览不支持登录，请在桌面端连接账号。");
      return;
    }
    initialAccountIds.current = new Set(host.get().state.accounts.map(account => account.id));
    canceledRef.current = false;
    wasPending.current = true;
    await host.login(alias);
  };

  const handleCancel = () => {
    generation.current++;
    if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
    setDemoBusy(false);
    canceledRef.current = true;
    wasPending.current = false;
    void host.closeLogin().then(onCancel);
  };

  const startRef = useRef(startLogin);
  startRef.current = startLogin;
  const cancelRef = useRef(handleCancel);
  cancelRef.current = handleCancel;

  useEffect(() => {
    onStateChange?.({
      busy,
      pendingLogin: Boolean(snapshot.state.pendingLogin),
      demoMode,
      start: () => { void startRef.current(); },
      cancel: () => cancelRef.current(),
    });
  }, [busy, snapshot.state.pendingLogin, demoMode, onStateChange]);

  const actions = (
    <div className="flex w-full items-center justify-end gap-2">
      <Button variant="ghost" onClick={handleCancel}>
        {cancelLabel ?? (snapshot.state.pendingLogin ? "取消本次连接" : "关闭")}
      </Button>
      <Button variant="primary" loading={busy} disabled={busy || (!host.available && !demoMode)} onClick={() => { void startLogin(); }}>
        {demoMode ? "一键体验连接" : "打开官方登录"}
      </Button>
    </div>
  );

  return (
    <div className="flex flex-col gap-4" data-codex-connect-body>
      <div data-quota-alias-field>
        <TextField ref={input} value={alias} onChange={setAlias} maxLength={48} label="账号备注" placeholder="例如：个人 / 工作（可选）" />
      </div>
      <p className="text-caption text-muted-foreground">
        {demoMode
          ? "当前为示例预览，点击下方按钮会立即生成一张示例额度卡片供你体验完整流程。"
          : "授权在官方页面完成，登录信息仅由官方 CLI 保存在本机，随时可断开。"}
      </p>
      {(status || snapshot.error) ? (
        <p role="status" className="text-caption text-muted-foreground" data-quota-login-status>{status || snapshot.error}</p>
      ) : null}
      {embedded ? <div className="pt-2">{actions}</div> : null}
    </div>
  );
}

/** Codex: the official CLI signs in through the system browser; this app only starts and cancels it. */
export function CodexConnection({ host, open, onClose }: { host: QuotaHost; open: boolean; onClose: () => void }) {
  const [meta, setMeta] = useState<{ busy: boolean; pendingLogin: boolean; demoMode: boolean; start: () => void; cancel: () => void }>({
    busy: false,
    pendingLogin: false,
    demoMode: isInteractiveDemoMode(),
    start: () => {},
    cancel: () => { void host.closeLogin().then(onClose); },
  });

  return (
    <Sheet
      open={open}
      onOpenChange={value => { if (!value) meta.cancel(); }}
      title="连接 Codex 账号"
      size="sm"
      scrollable
      footer={
        <>
          <Button variant="ghost" onClick={() => meta.cancel()}>
            {meta.pendingLogin ? "取消本次连接" : "关闭"}
          </Button>
          <Button variant="primary" loading={meta.busy} disabled={meta.busy || (!host.available && !meta.demoMode)} onClick={() => meta.start()}>
            {meta.demoMode ? "一键体验连接" : "打开官方登录"}
          </Button>
        </>
      }
    >
      <CodexConnectionBody
        host={host}
        active={open}
        embedded={false}
        onStateChange={setMeta}
        onCancel={onClose}
        onSuccess={() => onClose()}
      />
    </Sheet>
  );
}

// The ways one adapter can connect, in the order offered (provider-quota-ui.js before M6).
function methodsOf(route: QuotaRoute | undefined) {
  if (!route) return [];
  const fresh = ["claude-oauth", "gemini-code-assist", "antigravity-cli", "zcode-device", "opencode-zen"].includes(route.id);
  return [
    ...(route.clientLogin ? [{ value: "client", label: route.clientMode === "key" ? "复用本机已配置的 API key" : ["zcode-device", "opencode-zen"].includes(route.id) ? "在 Chrome 授权并自动连接" : "复用已有登录／官方登录（推荐）" }] : []),
    ...(route.websiteLogin ? [{ value: "website", label: "在 Chrome 登录后手动连接" }] : []),
    ...(fresh ? [{ value: "client-new", label: "换账号／重新授权" }] : []),
    ...(route.kind === "local-report" || route.clientOnly ? [] : [{ value: "manual", label: "手动提供凭据" }]),
  ];
}
const CONSENT = "我同意读取此账号额度。登录信息仅加密保存在本机，随时可移除。";

function recommendedSummary(route: QuotaRoute | undefined, method: string): string {
  if (!route) return "";
  if (method === "client") {
    if (route.clientMode === "key") return "直接读取本机已配置的 API Key，无需重复粘贴。";
    if (["zcode-device", "opencode-zen"].includes(route.id)) return "在浏览器完成授权后自动接回额度，随时可断开。";
    return "复用本机已有客户端登录态，一键读取剩余额度。";
  }
  if (method === "website") return "在 Chrome 打开官方页面登录后自动读取额度。";
  if (route.kind === "passive") return "通过状态栏配置在本地被动接收额度数据，不发起额外联网请求。";
  return "";
}

/**
 * Reusable provider connection form body (used by both ProviderConnection Sheet and FirstRunGuide Step 2).
 * Secrets live in this form's state only until submit; switching route/method, closing, and submitting all clear them.
 */
export function ProviderConnectionBody({
  host,
  capability,
  id,
  guided = false,
  onSuccess,
  onCancel,
  onOpenSettings,
  formRef,
  onStateChange,
}: {
  host: QuotaHost;
  capability: QuotaCapability;
  id: string | null;
  guided?: boolean;
  onSuccess: (info: ConnectionSuccessInfo) => void;
  onCancel: () => void;
  onOpenSettings?: () => void;
  formRef?: React.RefObject<HTMLDivElement | null>;
  onStateChange?: (meta: { submitLabel: string; pending: boolean; canSubmit: boolean; routeId: string | null }) => void;
}) {
  const row = host.get().providerState?.accounts.find(account => account.id === id);
  const [adapter, setAdapter] = useState(""), [method, setMethod] = useState(""), [alias, setAlias] = useState("");
  const [credential, setCredential] = useState(""), [project, setProject] = useState(""), [userAgent, setUserAgent] = useState(""), [organization, setOrganization] = useState(""), [workspace, setWorkspace] = useState("");
  const [remember, setRemember] = useState(true), [consent, setConsent] = useState(false), [error, setError] = useState("");
  const [enablingExp, setEnablingExp] = useState(false), [demoExpOn, setDemoExpOn] = useState(false), [demoBusy, setDemoBusy] = useState(false);
  const innerForm = useRef<HTMLDivElement>(null), secret = useRef<HTMLInputElement>(null), aliasRef = useRef<HTMLInputElement>(null), generation = useRef(0);
  const demoTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const form = formRef ?? innerForm;
  const demoMode = isInteractiveDemoMode();

  useEffect(() => () => {
    generation.current++;
    if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
  }, []);

  // Experimental routes are offered once the person has turned them on, or for the connection they already have.
  const allowed = demoExpOn || host.get().providerState?.experimentalEnabled === true;
  const offered = capability.adapters.filter(item => allowed || !item.experimental || item.id === row?.adapter);
  const route = offered.find(item => item.id === adapter) ?? capability.adapters.find(item => item.id === adapter);
  const cookie = route?.kind === "cookie", google = route?.kind === "google-internal", website = Boolean(route?.websiteLogin && method === "website");
  const client = Boolean(route?.clientLogin && ["client", "client-new"].includes(method)), hidden = route?.kind === "passive" || website || client;
  const pending = demoBusy || host.get().connecting, workbuddy = route?.id === "workbuddy-web" && !website && !client;
  const methods = methodsOf(route);
  const easyPath = Boolean(route && (client || website || route.kind === "passive"));
  const clear = () => { setCredential(""); setProject(""); setUserAgent(""); setOrganization(""); setWorkspace(""); setConsent(false); };

  useEffect(() => {
    generation.current++;
    if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
    setDemoBusy(false);
    clear(); setError(""); setRemember(true);
    const first = capability.adapters.find(item => item.id === row?.adapter) || offered[0];
    setAdapter(first?.id ?? "");
    setMethod(methodsOf(first)[0]?.value || "");
    setAlias(row?.alias || capability.name);
    return () => {
      generation.current++;
      if (demoTimer.current) { clearTimeout(demoTimer.current); demoTimer.current = null; }
    };
  }, [capability.provider, id, allowed]);

  useEffect(() => {
    if (!offered.length) return;
    const frame = requestAnimationFrame(() => (hidden ? aliasRef.current : secret.current)?.focus());
    return () => cancelAnimationFrame(frame);
  }, [capability.provider, id, hidden, offered.length]);

  const label = route?.id === "deepseek-web" ? "DeepSeek 平台 userToken（不是完整请求或密码）" : cookie ? capability.provider === "mimo" ? "本站 Cookie：api-platform_serviceToken 与 userId（可带 ph / slh）" : "所选网站的会话 Cookie" : google ? "Google OAuth access token（不是 Gemini API key）" : "API key 或已授权 access token";
  const help = website ? "将在 Chrome 中打开登录页，登录完成后回到这里继续。"
    : !hidden && route?.websiteLogin ? route.id === "deepseek-web" ? "登录后从浏览器本地存储中复制 userToken 粘贴到上方。"
      : "登录后从浏览器网络请求中复制 Cookie 粘贴到上方。" + (workbuddy ? " 请同时复制同一请求的 User-Agent。" : "") : "";
  const submitLabel = demoMode ? "一键体验连接" : website ? "打开登录页" : client && route?.clientMode === "key" ? "读取已有 API Key" : client && ["zcode-device", "opencode-zen"].includes(route?.id || "") ? "在浏览器登录并连接" : client ? "一键连接" : route?.kind === "passive" ? "添加状态栏连接" : "连接并读取";

  useEffect(() => {
    onStateChange?.({ submitLabel, pending, canSubmit: offered.length > 0, routeId: route?.id ?? null });
  }, [submitLabel, pending, offered.length, route?.id, onStateChange]);

  const enableExperimentalInline = async () => {
    if (enablingExp) return;
    if (demoMode) {
      setDemoExpOn(true);
      toast.show("已在示例模式开启试验性连接");
      return;
    }
    const bridge = window.quotaBridge;
    if (!bridge?.providerExperimental) {
      setError("当前环境不支持直接开启试验性路线，请在设置中查看。");
      return;
    }
    setEnablingExp(true);
    setError("");
    try {
      const res = await bridge.providerExperimental(true);
      if (res && typeof res === "object" && "ok" in res && (res as { ok?: boolean; error?: string }).ok === false) {
        setError((res as { error?: string }).error || "未能开启试验性路线，请在设置中重试。");
        return;
      }
      await host.loadProviders();
      toast.show("已开启试验性额度路线");
    } catch {
      setError("未能开启试验性路线，请在设置中重试。");
    } finally {
      setEnablingExp(false);
    }
  };

  const submit = async () => {
    if (!route || pending) return;
    const displayName = alias.trim() || capability.name;
    if (demoMode) {
      const epoch = ++generation.current;
      setDemoBusy(true);
      setError("正在连接示例账号…");
      demoTimer.current = setTimeout(() => {
        demoTimer.current = null;
        if (epoch !== generation.current) return;
        host.connectDemo?.(capability.provider, displayName);
        setDemoBusy(false);
        clear();
        toast.show("已连接示例账号 " + displayName);
        onSuccess({ agent: capability.provider, alias: displayName });
      }, 340);
      return;
    }
    if (!host.available) {
      setError("当前静态预览不支持连接账号，请在桌面端操作。");
      return;
    }
    if ((cookie || website || client) && !consent) {
      const required = document.createElement("input"); required.type = "checkbox"; required.required = true;
      setError(required.validationMessage);
      form.current?.querySelector<HTMLElement>('[data-provider-consent] [role="checkbox"]')?.focus();
      return;
    }
    const input = { route, method, id, alias: displayName, credential, project, userAgent, organization, workspace, remember, consent };
    setCredential(""); setProject(""); setUserAgent(""); setOrganization(""); setWorkspace("");
    const epoch = generation.current;
    setError(website ? "正在打开登录页，完成后请回到这里继续。" : client ? "正在连接并读取额度，如弹出登录窗口请按提示完成。" : "");
    const result = await host.connectProvider(input);
    if (epoch !== generation.current) return;
    if (result.ok) {
      clear();
      toast.show("已连接 " + displayName + "，正在读取最新额度");
      onSuccess({ agent: capability.provider, alias: displayName });
      return;
    }
    if (result.manual) { setMethod("manual"); setConsent(false); requestAnimationFrame(() => secret.current?.focus()); }
    setError(result.error);
  };

  const hasOptionalAdvanced = (route?.id === "claude-web" && !website) || (route?.id === "opencode-web" && !website);
  const routeNote = [cookie ? null : capability.login?.note, route?.note].filter(Boolean).join(" ");
  const quickTip = recommendedSummary(route, method);

  // In guided Onboarding mode, fold secondary route/method selectors when an easy default exists so users see 1 clean path first.
  const foldSelectorsInGuide = guided && easyPath && !id;

  const selectorControls = (
    <div className="flex flex-col gap-3">
      <div className="flex flex-col gap-2" data-provider-adapter data-selection={adapter}>
        {offered.length > 1 ? (
          <>
            <span className="text-caption text-muted-foreground">读取服务</span>
            <Select
              value={adapter}
              onChange={value => {
                clear();
                setAdapter(value);
                setMethod(methodsOf(capability.adapters.find(item => item.id === value))[0]?.value || "");
              }}
              options={offered.map(item => ({ value: item.id, label: item.name }))}
              disabled={Boolean(id) || pending}
              aria-label="读取服务"
            />
          </>
        ) : null}
        {routeNote ? <p className="text-caption text-muted-foreground" data-provider-route-note>{routeNote}</p> : null}
      </div>
      {route?.websiteLogin || route?.clientLogin ? (
        <div className="flex flex-col gap-2" data-provider-method data-selection={method}>
          <span className="text-caption text-muted-foreground">连接方式</span>
          <Select value={method} onChange={value => { clear(); setMethod(value); }} options={methods} disabled={pending} aria-label="连接方式" />
        </div>
      ) : null}
    </div>
  );

  return (
    <>
      {!offered.length ? (
        <div className="flex flex-col items-start gap-3 rounded-xl bg-surface-2 p-4" data-provider-experimental-off>
          <p className="text-body text-foreground">{capability.name + " 目前仅支持试验性连接方式，可能随服务商调整失效。"}</p>
          <p className="text-caption text-muted-foreground">开启后可立即在这里完成连接，随时可在设置里关闭。</p>
          <div className="flex flex-wrap items-center gap-2 pt-1">
            <Button variant="primary" size="compact" leadingIcon={IconSparkles} loading={enablingExp} disabled={enablingExp} onClick={() => { void enableExperimentalInline(); }}>
              开启试验性连接并继续
            </Button>
            <Button variant="ghost" size="compact" onClick={() => { if (onOpenSettings) onOpenSettings(); else { onCancel(); window.settingsUi?.openSection("quota"); } }}>
              前往设置查看
            </Button>
          </div>
        </div>
      ) : null}

      <div ref={form} data-provider-connect hidden={!offered.length}>
        <Form onSubmit={() => { void submit(); }} aria-label="连接账号额度">
          <div className="flex flex-col gap-4">
            {foldSelectorsInGuide ? (
              <div className="flex items-start gap-2.5 rounded-xl bg-surface-2 px-3.5 py-3">
                <IconCheck size={16} className="mt-0.5 shrink-0 text-accent-text" aria-hidden="true" />
                <div className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="text-body font-medium text-foreground">{methods.find(m => m.value === method)?.label ?? route?.name}</span>
                  <span className="text-caption text-muted-foreground">{demoMode ? "示例模式将模拟读取该账号额度，不会访问你的本机凭据。" : quickTip || routeNote}</span>
                </div>
              </div>
            ) : selectorControls}

            <div data-provider-field="alias">
              <TextField ref={aliasRef} value={alias} onChange={setAlias} maxLength={48} required label="连接备注" autoComplete="off" disabled={Boolean(id)} />
            </div>

            {hidden || demoMode ? null : (
              <div data-provider-field="credential">
                <TextField ref={secret} value={credential} onChange={setCredential} type="password" label={label} required maxLength={16384} autoComplete="off" spellCheck={false} />
              </div>
            )}
            {google && !client && !demoMode ? (
              <div data-provider-field="project">
                <TextField value={project} onChange={setProject} label="Google Cloud 项目 ID" required pattern="[a-z][a-z0-9-]{4,98}[a-z0-9]" maxLength={100} autoComplete="off" />
              </div>
            ) : null}
            {workbuddy && !demoMode ? (
              <div data-provider-field="user-agent">
                <TextField value={userAgent} onChange={setUserAgent} required label="此网站请求的 User-Agent" maxLength={512} autoComplete="off" spellCheck={false} />
              </div>
            ) : null}

            {hasOptionalAdvanced && !demoMode ? (
              <Disclosure summary="高级选项（多组织 / 工作区）">
                <div className="flex flex-col gap-3 pt-2">
                  {route?.id === "claude-web" && !website ? (
                    <div data-provider-field="organization">
                      <TextField value={organization} onChange={setOrganization} label="组织 ID（多组织账号需填写）" maxLength={36} pattern="[a-fA-F0-9-]{36}" autoComplete="off" />
                    </div>
                  ) : null}
                  {route?.id === "opencode-web" && !website ? (
                    <div data-provider-field="workspace">
                      <TextField value={workspace} onChange={setWorkspace} label="工作区 ID（多工作区账号需填写）" maxLength={104} pattern="(wrk_|org_)[A-Za-z0-9_-]{1,100}" autoComplete="off" />
                    </div>
                  ) : null}
                </div>
              </Disclosure>
            ) : null}

            {foldSelectorsInGuide && (offered.length > 1 || methods.length > 1) ? (
              <Disclosure summary="切换其他连接方式">
                <div className="pt-2">{selectorControls}</div>
              </Disclosure>
            ) : null}

            {help && !demoMode ? <p className="text-caption text-muted-foreground">{help}</p> : null}

            {hidden || demoMode ? null : (
              <div data-provider-remember>
                <CheckboxGroup value={remember ? ["remember"] : []} onChange={value => setRemember(value.includes("remember"))} items={[{ value: "remember", label: "记住登录状态（仅加密保存在本机）" }]} />
              </div>
            )}

            {(cookie || client || website) && !demoMode ? (
              <div className="flex flex-col gap-2 rounded-xl bg-surface-2 p-3" role="group" aria-label={CONSENT} data-provider-consent data-required="true">
                <CheckboxGroup value={consent ? ["consent"] : []} onChange={value => setConsent(value.includes("consent"))} items={[{ value: "consent", label: "我同意读取此账号额度" }]} />
                <p className="text-caption text-muted-foreground">登录信息仅加密保存在本机，随时可移除；非官方接口可能随服务商变动失效。</p>
              </div>
            ) : null}

            <p role={error && !error.startsWith("正在") ? "alert" : "status"} className={error && !error.startsWith("正在") ? "text-caption font-medium text-destructive" : "text-caption text-muted-foreground"} data-provider-connect-error>{error}</p>

            {guided ? (
              <div className="flex items-center justify-between gap-2 pt-2">
                {!demoMode && route ? (
                  <Button variant="ghost" size="compact" onClick={() => { void host.guide(route.id).then(setError); }}>官方说明</Button>
                ) : <span />}
                <div className="flex items-center gap-2">
                  <Button variant="secondary" onClick={onCancel}>返回</Button>
                  <Button variant="primary" type="submit" loading={pending} disabled={pending}>{submitLabel}</Button>
                </div>
              </div>
            ) : null}
          </div>
        </Form>
      </div>
    </>
  );
}

/**
 * Standalone Sheet wrapper for connecting any non-Codex Agent from Overview / Agent Management.
 */
export function ProviderConnection({ host, selection, onClose }: { host: QuotaHost; selection: { capability: QuotaCapability; id: string | null } | null; onClose: () => void }) {
  const formRef = useRef<HTMLDivElement>(null);
  const [meta, setMeta] = useState<{ submitLabel: string; pending: boolean; canSubmit: boolean; routeId: string | null }>({
    submitLabel: "连接并读取",
    pending: false,
    canSubmit: true,
    routeId: null,
  });
  const [guideError, setGuideError] = useState("");
  const current = selection?.capability;
  const demoMode = isInteractiveDemoMode();
  const close = () => { setGuideError(""); host.cancelProvider(); onClose(); };

  return (
    <Sheet
      open={Boolean(selection)}
      onOpenChange={value => { if (!value) close(); }}
      title={(current?.name ? current.name + " · " : "") + "连接账号额度"}
      size="lg"
      scrollable
      footer={
        <>
          {!demoMode && meta.routeId ? (
            <Button variant="ghost" onClick={() => { if (meta.routeId) void host.guide(meta.routeId).then(setGuideError); }}>
              授权与官方说明
            </Button>
          ) : null}
          {meta.canSubmit ? (
            <Button variant="primary" loading={meta.pending} disabled={meta.pending} onClick={() => formRef.current?.querySelector("form")?.requestSubmit()}>
              {meta.submitLabel}
            </Button>
          ) : null}
        </>
      }
    >
      {selection ? (
        <div className="flex flex-col gap-3">
          <ProviderConnectionBody
            host={host}
            capability={selection.capability}
            id={selection.id}
            formRef={formRef}
            onStateChange={setMeta}
            onCancel={close}
            onSuccess={() => onClose()}
          />
          {guideError ? <p className="text-caption text-muted-foreground">{guideError}</p> : null}
        </div>
      ) : null}
    </Sheet>
  );
}
