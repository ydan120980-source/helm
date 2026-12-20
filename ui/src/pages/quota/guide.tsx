import { useCallback, useEffect, useMemo, useState } from "react";
import { AnimatePresence, motion, useReducedMotion } from "motion/react";
import { IconArrowLeft, IconCheck, IconFolderPlus, IconSparkles } from "@tabler/icons-react";
import { AgentMark, Badge, Button, Disclosure, SettingRow, Sheet, Switch, compactTokens } from "@ui/kit";
import { spring } from "@ui/design/motion";
import { showView, useSourcesHost } from "@ui/data";
import { useDesktopShell } from "@ui/data/shell-host";
import { useUsage } from "@ui/data/widget-data";
import type { QuotaCapability, QuotaHost } from "@ui/data/quota-host";
import { isInteractiveDemoMode } from "../sources/demo-agent-bridge";
import { CodexConnectionBody, ProviderConnectionBody, type ConnectionSuccessInfo } from "./connections";

type Found = { agent: string; installed: boolean; files: number | null };
type Step = "discover" | "connect" | "done";

const OPEN_EVENT = "first-run-guide";
const SCAN_MARKS = ["codex", "claude", "antigravity", "cursor", "deepseek"] as const;
const STEP_LABELS: { id: Step; label: string }[] = [
  { id: "discover", label: "1. 发现本机" },
  { id: "connect", label: "2. 连接额度" },
  { id: "done", label: "3. 实时预览" },
];

export const openGuide = () => window.dispatchEvent(new Event(OPEN_EVENT));

/**
 * Single-container 3-step onboarding flow:
 * Step 1 (Discover): animated scan -> real local usage summary + discovered Agents.
 * Step 2 (Connect): in-place horizontal spring slide into the simplified connection form (no dialog swap!).
 * Step 3 (Done): live newly-connected account preview card + celebratory CheckMark + smooth entry.
 */
export function FirstRunGuide({ host, away }: { host: QuotaHost; connect?: (agent: string) => void; away: boolean }) {
  const shell = useDesktopShell();
  const sources = useSourcesHost(true);
  const usage = useUsage(true);
  const reduced = useReducedMotion();

  const [asked, setAsked] = useState(false);
  const [found, setFound] = useState<Found[] | null>(null);
  const [step, setStep] = useState<Step>("discover");
  const [direction, setDirection] = useState<1 | -1>(1);
  const [selectedAgent, setSelectedAgent] = useState<string | null>(null);
  const [justConnected, setJustConnected] = useState<ConnectionSuccessInfo | null>(null);

  const wanted = asked || shell.state?.guided === false;

  useEffect(() => {
    const open = () => {
      setStep("discover");
      setDirection(-1);
      setSelectedAgent(null);
      setJustConnected(null);
      setAsked(true);
    };
    window.addEventListener(OPEN_EVENT, open);
    return () => window.removeEventListener(OPEN_EVENT, open);
  }, []);

  useEffect(() => {
    if (!wanted || found) return;
    if (window.usageBridge?.sources) {
      void window.usageBridge.sources()
        .then(value => setFound(value.sources as Found[]))
        .catch(() => setFound([]));
      return;
    }
    if (!isInteractiveDemoMode()) {
      setFound([]);
      return;
    }
    // Demo / browser preview: synthesize realistic discovered Agents from demo sources after a brief visual beat.
    const timer = setTimeout(() => {
      const demoSources = sources.get().discovery?.sources ?? [];
      if (demoSources.length) {
        setFound(demoSources.map(item => ({ agent: item.agent, installed: item.installed, files: item.files })));
      } else {
        setFound([
          { agent: "antigravity", installed: true, files: 24 },
          { agent: "codex", installed: true, files: 18 },
          { agent: "claude", installed: true, files: 12 },
          { agent: "deepseek", installed: true, files: 6 },
        ]);
      }
    }, 260);
    return () => clearTimeout(timer);
  }, [wanted, found, sources]);

  const finish = useCallback(() => {
    host.cancelProvider();
    void host.closeLogin();
    setAsked(false);
    setStep("discover");
    setSelectedAgent(null);
    setJustConnected(null);
    if (shell.state?.guided === false) shell.set({ guided: true });
  }, [host, shell]);

  const goDiscover = useCallback(() => {
    host.cancelProvider();
    void host.closeLogin();
    setDirection(-1);
    setStep("discover");
    setSelectedAgent(null);
  }, [host]);

  const goConnect = useCallback((agent: string) => {
    setDirection(1);
    setSelectedAgent(agent);
    setStep("connect");
  }, []);

  const handleConnectSuccess = useCallback((info: ConnectionSuccessInfo) => {
    setDirection(1);
    setJustConnected(info);
    setStep("done");
  }, []);

  // Clicking × / backdrop closes the guide cleanly; Escape on Step 2 steps smoothly back to Step 1.
  const handleOpenChange = useCallback((open: boolean) => {
    if (!open) finish();
  }, [finish]);

  const handleEscapeKeyDown = useCallback((event: KeyboardEvent) => {
    if (step === "connect") {
      event.preventDefault();
      goDiscover();
    }
  }, [step, goDiscover]);

  const m = host.model;
  const accounts = m.accounts();
  const connectedSet = useMemo(() => new Set(accounts.map(account => account.agent)), [accounts]);
  const capabilities = m.capabilities();
  const facts = useMemo(() => new Map((found ?? []).map(item => [item.agent, item])), [found]);
  const here = (agent: string) => {
    const fact = facts.get(agent);
    return Boolean(fact?.installed || fact?.files);
  };
  const known = capabilities.filter(item => here(item.provider));
  const others = capabilities.filter(item => !here(item.provider));

  const localSummary = useMemo(() => {
    const totalTokens = usage?.rows?.reduce((sum, row) => sum + (row.totalTokens || 0), 0) ?? 0;
    const totalFiles = (found ?? []).reduce((sum, item) => sum + (item.files ?? 0), 0);
    return { totalTokens, totalFiles };
  }, [usage, found]);

  const selectedCapability: QuotaCapability | null = selectedAgent
    ? capabilities.find(item => item.provider === selectedAgent) ?? null
    : null;

  const livePreviewAccount = useMemo(() => {
    if (!justConnected) return null;
    const matching = accounts.filter(acc => acc.agent === justConnected.agent);
    return matching.find(acc => acc.alias === justConnected.alias) ?? matching[matching.length - 1] ?? null;
  }, [accounts, justConnected]);

  if (!wanted) return null;

  const slideVariants = reduced
    ? { initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 } }
    : {
        initial: (dir: number) => ({ opacity: 0, x: dir > 0 ? 22 : -22 }),
        animate: { opacity: 1, x: 0 },
        exit: (dir: number) => ({ opacity: 0, x: dir > 0 ? -22 : 22 }),
      };

  const title = step === "discover"
    ? "欢迎使用 Helm"
    : step === "connect"
      ? `连接 ${selectedCapability?.name ?? selectedAgent ?? "账号"}`
      : "连接已就绪";

  const description = step === "discover"
    ? "本机用量会自动统计，连接账号后可实时查看剩余额度与恢复时间。"
    : step === "connect"
      ? "完成授权后将立即在概览展示剩余额度，登录信息仅加密留在你的电脑。"
      : "你的账号已加入概览实时看板，后续无需再手动配置。";

  const row = (capability: (typeof capabilities)[number]) => {
    const fact = facts.get(capability.provider);
    const codex = capability.provider === "codex";
    const usable = codex || capability.adapters.length > 0;
    const isConnected = connectedSet.has(capability.provider);
    const codexDisabled = codex && host.available && !host.canAdd();

    return (
      <div
        key={capability.provider}
        className="flex min-h-12 items-center gap-3 border-b border-border py-2.5 last:border-b-0"
        data-guide-agent={capability.provider}
      >
        <AgentMark agent={capability.provider} variant="icon" />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="text-body font-medium text-foreground">{capability.name}</span>
          {fact?.files ? (
            <span className="text-caption text-muted-foreground tabular-nums">{"本机有 " + fact.files + " 份用量记录"}</span>
          ) : fact?.installed ? (
            <span className="text-caption text-muted-foreground">{"已安装，开始使用后会自动统计"}</span>
          ) : null}
        </div>
        {isConnected ? (
          <Badge tone="neutral">
            <span className="inline-flex items-center gap-1">
              <IconCheck size={12} aria-hidden="true" />
              {"已连接"}
            </span>
          </Badge>
        ) : usable ? (
          <span data-guide-connect>
            <Button variant="secondary" size="compact" disabled={codexDisabled} onClick={() => goConnect(capability.provider)}>
              {"连接额度"}
            </Button>
          </span>
        ) : (
          <span className="shrink-0 text-caption text-muted-foreground">
            {capability.mode === "planned" ? "读取待接入" : "仅统计本地用量"}
          </span>
        )}
      </div>
    );
  };

  const footer = step === "discover" ? (
    <div className="flex w-full items-center justify-between gap-3">
      <span className="text-caption text-muted-foreground tabular-nums">
        {accounts.length > 0 ? `已连接 ${accounts.length} 个额度账号` : "也可以稍后在概览随时连接"}
      </span>
      <span data-guide-finish className="flex items-center gap-2">
        {accounts.length > 0 ? (
          <Button variant="primary" onClick={finish}>{"进入 Helm"}</Button>
        ) : (
          <Button variant="primary" onClick={finish}>{"跳过，直接进入"}</Button>
        )}
      </span>
    </div>
  ) : step === "done" ? (
    <div className="flex w-full items-center justify-between gap-3">
      <Button variant="secondary" onClick={goDiscover}>{"继续连接其他 Agent"}</Button>
      <span data-guide-finish>
        <Button variant="primary" onClick={finish}>{"进入 Helm"}</Button>
      </span>
    </div>
  ) : undefined;

  const previewParts = livePreviewAccount?.quota ? m.parts(livePreviewAccount.quota) : null;
  const primaryMeter = previewParts?.percent?.[0] ?? null;
  const primaryPercent = primaryMeter ? m.percentOf(primaryMeter.item) : null;
  const primaryMoney = previewParts?.money?.[0] ?? null;

  return (
    <Sheet
      open={!away}
      onOpenChange={handleOpenChange}
      onEscapeKeyDown={handleEscapeKeyDown}
      title={title}
      description={description}
      size="lg"
      scrollable
      footer={footer}
    >
      <div className="flex flex-col gap-5" data-guide data-guide-step={step}>
        {/* Compact 3-Step Spatial Progress Bar */}
        <nav className="flex items-center gap-2" aria-label="引导步骤">
          {STEP_LABELS.map((item, idx) => {
            const currentIdx = STEP_LABELS.findIndex(s => s.id === step);
            const active = item.id === step;
            const passed = idx < currentIdx;
            const clickable = item.id === "discover" && step !== "discover";
            return (
              <button
                key={item.id}
                type="button"
                disabled={!clickable}
                aria-current={active ? "step" : undefined}
                onClick={() => { if (clickable) goDiscover(); }}
                className={
                  "inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-caption font-medium transition-colors " +
                  (active
                    ? "bg-foreground text-card"
                    : passed
                      ? "bg-surface-2 text-foreground hover:bg-hover cursor-pointer"
                      : "bg-surface-2 text-muted-foreground")
                }
              >
                {passed ? <IconCheck size={12} aria-hidden="true" /> : null}
                <span>{item.label}</span>
              </button>
            );
          })}
        </nav>

        <AnimatePresence mode="wait" custom={direction} initial={false}>
          {step === "discover" ? (
            <motion.div
              key="discover"
              custom={direction}
              variants={slideVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              transition={spring.fast}
              className="flex flex-col gap-5"
            >
              {!found ? (
                <div className="flex flex-col items-center gap-4 rounded-2xl bg-surface-2 px-6 py-8 text-center" role="status" aria-busy="true">
                  <div className="flex items-center gap-3" aria-hidden="true">
                    {SCAN_MARKS.map((id, i) => (
                      <motion.span
                        key={id}
                        className="flex h-10 w-10 items-center justify-center rounded-xl bg-card shadow-card"
                        animate={reduced ? undefined : { opacity: [0.45, 1, 0.45], scale: [0.96, 1.03, 0.96] }}
                        transition={reduced ? undefined : { duration: 1.4, repeat: Infinity, delay: i * 0.14 }}
                      >
                        <AgentMark agent={id} variant="icon" size={20} />
                      </motion.span>
                    ))}
                  </div>
                  <div className="flex flex-col gap-1">
                    <span className="text-body font-medium text-foreground">{"正在扫描本机已安装的 Agent…"}</span>
                    <span className="text-caption text-muted-foreground">{"仅读取目录名和用量统计，不会上传或修改原文件"}</span>
                  </div>
                </div>
              ) : (
                <>
                  {/* Immediate Value Banner: show local usage already captured before connecting any account */}
                  {known.length > 0 ? (
                    <div className="flex flex-wrap items-center justify-between gap-3 rounded-2xl bg-surface-2 px-4 py-3.5" data-guide-local-summary>
                      <div className="flex flex-col gap-0.5">
                        <span className="text-body font-semibold text-foreground tabular-nums">
                          {`已发现 ${known.length} 个本机 Agent`}
                          {localSummary.totalTokens > 0 ? ` · 已统计 ${compactTokens(localSummary.totalTokens)} Token` : ""}
                        </span>
                        <span className="text-caption text-muted-foreground">
                          {localSummary.totalFiles > 0
                            ? `已定位 ${localSummary.totalFiles} 份本地记录，挑选常用账号连接剩余额度即可实时追踪。`
                            : "本地用量会自动记录；连接账号后，还可同步查看额度窗口与重置倒计时。"}
                        </span>
                      </div>
                    </div>
                  ) : null}

                  {known.length ? (
                    <div data-guide-found>{known.map(row)}</div>
                  ) : (
                    <div className="flex flex-col items-start gap-3 rounded-2xl bg-surface-2 p-5" data-guide-empty>
                      <div className="flex flex-col gap-1">
                        <span className="text-body font-semibold text-foreground">{"这台电脑还没有检测到已安装的 Agent"}</span>
                        <span className="text-caption text-muted-foreground">{"你可以先打开示例数据体验完整界面，或手动添加自定义日志目录。"}</span>
                      </div>
                      <div className="flex flex-wrap items-center gap-2 pt-1">
                        {isInteractiveDemoMode() && !host.get().example ? (
                          <Button
                            variant="primary"
                            size="compact"
                            leadingIcon={IconSparkles}
                            onClick={() => {
                              host.toggleExample();
                              finish();
                            }}
                          >
                            {"加载示例数据体验"}
                          </Button>
                        ) : null}
                        <Button
                          variant="secondary"
                          size="compact"
                          leadingIcon={IconFolderPlus}
                          onClick={() => {
                            finish();
                            showView("sources");
                          }}
                        >
                          {"前往 Agent 管理添加目录"}
                        </Button>
                      </div>
                    </div>
                  )}

                  {others.length ? (
                    <div data-guide-others>
                      <Disclosure summary={known.length ? "另外 " + others.length + " 个可连接的 Agent" : "全部 " + others.length + " 个 Agent"}>
                        <div>{others.map(row)}</div>
                      </Disclosure>
                    </div>
                  ) : null}
                </>
              )}
            </motion.div>
          ) : step === "connect" && selectedAgent ? (
            <motion.div
              key={"connect-" + selectedAgent}
              custom={direction}
              variants={slideVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              transition={spring.fast}
              className="flex flex-col gap-4"
            >
              <div className="flex items-center justify-between gap-3 border-b border-border pb-3">
                <Button variant="ghost" size="compact" leadingIcon={IconArrowLeft} onClick={goDiscover}>
                  {"返回列表"}
                </Button>
                <div className="flex items-center gap-2">
                  <AgentMark agent={selectedAgent} variant="icon" size={20} />
                  <span className="text-body font-semibold text-foreground">{selectedCapability?.name ?? selectedAgent}</span>
                </div>
              </div>

              {selectedAgent === "codex" ? (
                <CodexConnectionBody
                  host={host}
                  active
                  embedded
                  cancelLabel="返回"
                  onCancel={goDiscover}
                  onSuccess={handleConnectSuccess}
                />
              ) : selectedCapability ? (
                <ProviderConnectionBody
                  host={host}
                  capability={selectedCapability}
                  id={null}
                  guided
                  onCancel={goDiscover}
                  onOpenSettings={() => { finish(); window.settingsUi?.openSection("quota"); }}
                  onSuccess={handleConnectSuccess}
                />
              ) : null}
            </motion.div>
          ) : (
            <motion.div
              key="done"
              custom={direction}
              variants={slideVariants}
              initial="initial"
              animate="animate"
              exit="exit"
              transition={spring.fast}
              className="flex flex-col gap-5"
              data-guide-done
            >
              <div className="flex flex-col items-center gap-2 pt-2 text-center">
                <div className="flex h-12 w-12 items-center justify-center rounded-full bg-accent-text/15 text-accent-text">
                  <IconCheck size={24} aria-hidden="true" />
                </div>
                <h3 className="text-title font-semibold text-foreground">
                  {justConnected ? `已成功连接 ${justConnected.alias}` : "设置已完成"}
                </h3>
                <p className="text-caption text-muted-foreground">
                  {"概览看板已同步最新额度状态，随时可以继续连接其他账号。"}
                </p>
              </div>

              {/* Live Preview Card of the newly connected account */}
              {justConnected ? (
                <div className="flex flex-col gap-3 rounded-2xl bg-surface-2 p-4" data-guide-preview-card>
                  <div className="flex items-center justify-between gap-3">
                    <div className="flex items-center gap-2.5">
                      <AgentMark agent={justConnected.agent} variant="icon" size={24} />
                      <div className="flex flex-col">
                        <span className="text-body font-semibold text-foreground">{justConnected.alias}</span>
                        <span className="text-caption text-muted-foreground">
                          {livePreviewAccount?.status.text || "已连接 · 正在同步"}
                        </span>
                      </div>
                    </div>
                    {primaryPercent && !primaryPercent.unknown ? (
                      <span className="text-title font-semibold tabular-nums text-foreground">{primaryPercent.text}</span>
                    ) : primaryMoney ? (
                      <span className="text-title font-semibold tabular-nums text-foreground">{m.amount(primaryMoney.item)}</span>
                    ) : (
                      <Badge tone="neutral">{"同步中"}</Badge>
                    )}
                  </div>
                  {primaryPercent && !primaryPercent.unknown ? (
                    <div className="flex flex-col gap-1.5">
                      <div className="h-1.5 w-full overflow-hidden rounded-full bg-track">
                        <div
                          className="h-full rounded-full bg-accent-text transition-[width] duration-300"
                          style={{ width: `${Math.max(4, Math.min(100, primaryPercent.value))}%` }}
                        />
                      </div>
                      <span className="text-caption text-muted-foreground">
                        {primaryMeter ? [primaryMeter.label, m.windowNote(primaryMeter.item)].filter(Boolean).join(" · ") : "额度窗口已就绪"}
                      </span>
                    </div>
                  ) : null}
                </div>
              ) : null}

              {shell.state ? (
                <div className="border-t border-border pt-3" data-guide-options>
                  <SettingRow
                    title="额度低于 20% 时提醒我"
                    description="可随时在设置 → 额度中调整阈值或关闭"
                    control={
                      <Switch
                        labelHidden
                        label="额度低于 20% 时提醒我"
                        checked={shell.state.watch.enabled}
                        onChange={value => shell.set({ watch: { enabled: value } })}
                      />
                    }
                  />
                </div>
              ) : null}
            </motion.div>
          )}
        </AnimatePresence>
      </div>
    </Sheet>
  );
}
