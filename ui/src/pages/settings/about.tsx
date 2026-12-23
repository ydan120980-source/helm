import { useEffect, useMemo, useRef, useState } from "react";
import { Badge, Button, Card, SettingRow, TaskStageCard, type TaskStageItem } from "@ui/kit";
import { showView, useViewActive } from "@ui/data";
import { isInteractiveDemoMode } from "@ui/data/demo-mode";
import { updateActions, updateMessage, useUpdate, type UpdateState } from "@ui/data/update-host";
import { Block, Section } from "./search";

const fmtBytes = (bytes: number) => bytes >= 1024 * 1024 ? (bytes / (1024 * 1024)).toFixed(1) + " MB" : Math.round(bytes / 1024) + " KB";
const fmtTime = (value: string | null) => {
  if (!value) return "";
  const at = new Date(value);
  if (Number.isNaN(at.getTime())) return "";
  return (at.getMonth() + 1) + "/" + at.getDate() + " " + String(at.getHours()).padStart(2, "0") + ":" + String(at.getMinutes()).padStart(2, "0");
};

function buildRealUpdateStages(update: UpdateState, percent: number, errorText: string): TaskStageItem[] {
  const s = update.status;
  const checking = s === "checking";
  const downloading = s === "downloading";
  const verifying = s === "verifying";
  const downloaded = s === "downloaded";
  const latest = s === "latest";
  const available = s === "available";
  const failed = s === "error" || Boolean(errorText);
  const errCode = update.error ?? "";
  const failStage = !failed
    ? -1
    : errCode === "UPDATE_INSTALL_FAILED"
      ? 3
      : errCode === "UPDATE_VERIFY_FAILED"
        ? 2
        : update.latest?.version || update.progress !== null
          ? 1
          : 0;
  const transferDetail = update.progress?.total
    ? `${percent}% · ${fmtBytes(update.progress.transferred)} / ${fmtBytes(update.progress.total)}${update.progress.bytesPerSecond > 0 ? " · " + fmtBytes(update.progress.bytesPerSecond) + "/s" : ""}`
    : "正在下载差分更新包";

  return [
    {
      id: "check",
      label: "检查版本",
      detail: checking
        ? "核对发布通道"
        : failStage === 0
          ? errorText
          : update.latest?.version
            ? `发现 ${update.latest.version}`
            : latest
              ? "已是最新"
              : "等待检查",
      status: checking
        ? "active"
        : failStage === 0
          ? "fail"
          : failStage > 0 || downloaded || verifying || downloading || latest || available
            ? "done"
            : "pending",
    },
    {
      id: "download",
      label: "下载安装包",
      detail: downloading
        ? transferDetail
        : failStage === 1
          ? errorText
          : verifying || downloaded || failStage > 1
            ? "安装包已就绪"
            : available
              ? "可前往发布页下载"
              : "等待下载",
      status: downloading
        ? "active"
        : failStage === 1
          ? "fail"
          : verifying || downloaded || failStage > 1
            ? "done"
            : "pending",
      progress: downloading ? Math.max(0.05, percent / 100) : undefined,
    },
    {
      id: "verify",
      label: "校验完整性",
      detail: verifying
        ? "正在核对 SHA-512 校验和…"
        : failStage === 2
          ? errorText
          : downloaded || failStage > 2
            ? "SHA-512 校验通过"
            : "核对区块签名",
      status: verifying
        ? "active"
        : failStage === 2
          ? "fail"
          : downloaded || failStage > 2
            ? "done"
            : "pending",
    },
    {
      id: "ready",
      label: "准备重启",
      detail: failStage === 3
        ? errorText
        : downloaded
          ? `重启后升级至 ${update.latest?.version ?? "新版本"}`
          : "静默退出后安装",
      status: failStage === 3 ? "fail" : downloaded ? "done" : "pending",
    },
  ];
}

// 关于：版本、自动更新、发布日志和入口。
export function About() {
  const bridge = window.usageBridge, active = useViewActive("settings"), [version, setVersion] = useState<string | null>(null);
  const { state: update, actionError } = useUpdate();
  const demoAvailable = !update.supported && isInteractiveDemoMode();
  const [demoStep, setDemoStep] = useState<number>(-1);
  const demoTimerRef = useRef<ReturnType<typeof setInterval> | null>(null);

  useEffect(() => () => { if (demoTimerRef.current) clearInterval(demoTimerRef.current); }, []);

  const stopDemo = () => {
    if (demoTimerRef.current) { clearInterval(demoTimerRef.current); demoTimerRef.current = null; }
    setDemoStep(-1);
  };
  const startDemo = () => {
    if (demoTimerRef.current) clearInterval(demoTimerRef.current);
    setDemoStep(0);
    let step = 0;
    demoTimerRef.current = setInterval(() => {
      step += 1;
      if (step >= 4) {
        if (demoTimerRef.current) { clearInterval(demoTimerRef.current); demoTimerRef.current = null; }
        setDemoStep(4);
      } else {
        setDemoStep(step);
      }
    }, 950);
  };

  const demoRunning = demoStep >= 0 && demoStep < 4;
  const demoDone = demoStep === 4;

  const busy = update.status === "checking" || update.status === "downloading" || update.status === "verifying";
  const percent = Math.round(update.progress?.percent ?? 0);
  const checkedLabel = update.checkedAt ? " · 上次检查 " + fmtTime(update.checkedAt) : "";
  const errorText = actionError || (update.error ? updateMessage(update.error) : "");

  const summary = demoRunning
    ? `演示更新进度 · 第 ${demoStep + 1} / 4 步`
    : demoDone
      ? "示例版本 v0.2.0 已就绪 · 耗时 3.8s"
      : errorText
        ? errorText
        : update.status === "checking" ? "正在检查更新…"
        : update.status === "downloading" ? (update.progress?.total
          ? `正在下载 ${update.latest?.version ?? ""} · ${percent}% (${fmtBytes(update.progress.transferred)} / ${fmtBytes(update.progress.total)}${update.progress.bytesPerSecond > 0 ? " · " + fmtBytes(update.progress.bytesPerSecond) + "/s" : ""})`
          : "正在下载新版本安装包…")
        : update.status === "verifying"
          ? `正在校验 ${update.latest?.version ?? "新版本"} 安装包完整性…`
        : update.status === "downloaded"
          ? `新版本 ${update.latest?.version ?? ""} 已下载完成，重启后安装`
        : update.status === "available"
          ? `发现新版本 ${update.latest?.version ?? ""}${update.latest?.publishedAt ? " · 发布于 " + fmtTime(update.latest.publishedAt) : ""}，可前往发布页下载`
        : update.status === "latest" ? `已是最新版本${checkedLabel}`
        : update.status === "unconfigured" ? updateMessage("UPDATE_NOT_CONFIGURED")
        : update.checkedAt ? "上次检查 " + fmtTime(update.checkedAt) : "点击检查更新";

  const stages: TaskStageItem[] = useMemo(() => {
    if (demoStep >= 0) {
      const specs = [
        { id: "check", label: "检查版本", run: "正在核对发布通道与最新版本清单", pending: "比对当前版本与远端发布清单", done: "已命中 v0.2.0 差分包 · GitHub Releases", dur: "0.9s" },
        { id: "download", label: "下载安装包", run: "正在拉取差分区块 · 支持断点增量校验", pending: "按差分块下载本次更新内容", done: "已完成 1.18 MB 差分区块下载", dur: "1.0s" },
        { id: "verify", label: "校验完整性", run: "正在核对安装包 SHA-512 完整性摘要", pending: "核对安装包 SHA-512 完整性摘要", done: "SHA-512 摘要与字节边界校验通过", dur: "0.9s" },
        { id: "ready", label: "准备重启", run: "正在写入更新指令并准备平滑重启", pending: "写入更新指令并在重启后静默应用", done: "更新指令已就绪 · 重启即可升级", dur: "1.0s" },
      ];
      return specs.map((spec, idx) => ({
        id: spec.id,
        label: spec.label,
        detail: idx < demoStep ? spec.done : idx === demoStep ? spec.run : spec.pending,
        duration: idx < demoStep ? spec.dur : undefined,
        status: idx < demoStep ? "done" : idx === demoStep ? "active" : "pending",
      }));
    }
    return buildRealUpdateStages(update, percent, errorText);
  }, [demoStep, update, percent, errorText]);

  const stagePhase: "idle" | "running" | "done" | "fail" =
    demoRunning || busy
      ? "running"
      : demoDone || update.status === "downloaded" || update.status === "latest"
        ? "done"
        : errorText
          ? "fail"
          : "idle";

  const control = <div className="flex flex-wrap items-center gap-2">
    {demoRunning ? (
      <Button variant="secondary" size="compact" onClick={stopDemo}>取消</Button>
    ) : update.status === "downloaded" ? (
      <Button variant="primary" size="compact" onClick={() => updateActions.install()}>重启并更新</Button>
    ) : update.status === "downloading" || update.status === "checking" || update.status === "verifying" ? (
      <Button variant="secondary" size="compact" disabled={update.status === "verifying"} onClick={() => updateActions.cancel()}>
        {update.status === "checking" ? "取消检查" : update.status === "verifying" ? "正在校验…" : "取消下载"}
      </Button>
    ) : <>
      {update.status === "available" && update.latest?.url
        ? <Button variant="primary" size="compact" onClick={() => updateActions.open(update.latest!.url!)}>打开发布页</Button>
        : null}
      <Button variant={update.status === "error" ? "primary" : "secondary"} size="compact" loading={busy} disabled={!update.supported || busy} onClick={() => updateActions.check()}>
        {update.status === "error" ? "重试检查" : "检查更新"}
      </Button>
      {demoAvailable ? (
        <Button variant="ghost" size="compact" onClick={startDemo}>
          {demoDone ? "重播更新流程" : "体验更新流程"}
        </Button>
      ) : null}
    </>}
    {update.releasesUrl ? <Button variant="ghost" size="compact" onClick={() => updateActions.open(update.releasesUrl!)}>发布历史 ›</Button> : null}
  </div>;

  useEffect(() => { if (active) void bridge?.dataInfo?.().then(info => setVersion(info.version)).catch(() => {}); }, [active, bridge]);
  const displayVersion = version ?? update.current ?? "—";
  const isPreview = displayVersion.includes("-");

  return <Section name="about" title="关于">
    <Block keywords="版本 更新 检查 下载 发布日志">
      <Card title="系统信息">
        <div className="flex flex-col gap-2">
          <SettingRow
            title="应用版本"
            control={<span className="flex items-center gap-2 text-body text-muted-foreground" data-about-version>
              <span className="text-foreground tabular-nums">{displayVersion}</span>
              <Badge tone="neutral">{isPreview ? "预览通道" : "正式通道"}</Badge>
            </span>}
          />
          <div data-about-update={update.status}>
            <TaskStageCard
              data-task-stage="about-update"
              surface="inset"
              layout="update"
              title="应用更新"
              badge={update.latest?.version ?? (demoStep >= 0 ? "v0.2.0" : undefined)}
              subtitle={summary}
              phase={stagePhase}
              stages={stages}
              priority={
                stagePhase === "running"
                  ? { label: "更新中", tone: "high" }
                  : stagePhase === "fail"
                    ? { label: "需处理", tone: "urgent" }
                    : stagePhase === "done"
                      ? { label: "已就绪", tone: "ok" }
                      : { label: "待检查", tone: "normal" }
              }
              action={control}
            />
          </div>
          {update.latest?.notes ? <div className="my-1 rounded-xl bg-surface-2 p-3 text-caption text-muted-foreground">
            <div className="mb-1 font-semibold text-foreground">{"版本 " + update.latest.version + " 更新说明"}</div>
            <p className="whitespace-pre-line break-words">{update.latest.notes}</p>
          </div> : null}
          <SettingRow title="支持的 Agent" control={<Button variant="secondary" size="compact" onClick={() => showView("sources")}>查看 Agent 管理</Button>} />
        </div>
      </Card>
    </Block>
  </Section>;
}
