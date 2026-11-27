import { useEffect, useState } from "react";
import { Badge, Button, Card, Meter, SettingRow } from "@ui/kit";
import { showView, useViewActive } from "@ui/data";
import { updateActions, updateMessage, useUpdate } from "@ui/data/update-host";
import { Block, Section } from "./search";

const fmtBytes = (bytes: number) => bytes >= 1024 * 1024 ? (bytes / (1024 * 1024)).toFixed(1) + " MB" : Math.round(bytes / 1024) + " KB";
const fmtTime = (value: string | null) => {
  if (!value) return "";
  const at = new Date(value);
  if (Number.isNaN(at.getTime())) return "";
  return (at.getMonth() + 1) + "/" + at.getDate() + " " + String(at.getHours()).padStart(2, "0") + ":" + String(at.getMinutes()).padStart(2, "0");
};

// 关于：版本、自动更新、发布日志、统计引擎和入口。
export function About() {
  const bridge = window.usageBridge, active = useViewActive("settings"), [version, setVersion] = useState<string | null>(null);
  const { state: update, actionError } = useUpdate();
  const busy = update.status === "checking" || update.status === "downloading";
  const percent = Math.round(update.progress?.percent ?? 0);
  const checkedLabel = update.checkedAt ? " · 上次检查 " + fmtTime(update.checkedAt) : "";
  const summary = actionError ? actionError
    : update.error ? updateMessage(update.error)
    : update.status === "checking" ? "正在向 GitHub Releases 检查更新…"
    : update.status === "downloading" ? (update.progress?.total
      ? `正在下载 ${update.latest?.version ?? ""} · ${percent}% (${fmtBytes(update.progress.transferred)} / ${fmtBytes(update.progress.total)}${update.progress.bytesPerSecond > 0 ? " · " + fmtBytes(update.progress.bytesPerSecond) + "/s" : ""})`
      : "正在下载新版本安装包…")
    : update.status === "downloaded" ? (update.verified === false
      ? `新版本 ${update.latest?.version ?? ""} 已下载（未签名预览包，缺少校验摘要），请确认后重启安装或前往发布页核对`
      : `新版本 ${update.latest?.version ?? ""} 已下载并校验完成，点击重启安装`)
    : update.status === "available" ? `发现新版本 ${update.latest?.version ?? ""}${update.latest?.publishedAt ? " · 发布于 " + fmtTime(update.latest.publishedAt) : ""}`
    : update.status === "latest" ? `已是最新版本${checkedLabel}`
    : update.status === "unconfigured" ? updateMessage("UPDATE_NOT_CONFIGURED")
    : `启动后自动检查更新${checkedLabel}`;

  const control = <div className="flex flex-wrap items-center gap-2">
    {update.status === "downloaded"
      ? <Button variant="primary" size="compact" onClick={() => { void updateActions.install(); }}>重启并更新</Button>
      : update.status === "downloading" || update.status === "checking"
        ? <Button variant="secondary" size="compact" onClick={() => { void updateActions.cancel(); }}>{update.status === "checking" ? "取消检查" : "取消下载"}</Button>
        : <>
          {update.status === "available" && update.latest?.url
            ? <Button variant="primary" size="compact" onClick={() => updateActions.open(update.latest!.url!)}>打开发布页</Button>
            : null}
          <Button variant={update.status === "error" ? "primary" : "secondary"} size="compact" loading={busy} disabled={!update.supported || busy} onClick={() => { void updateActions.check(); }}>
            {update.status === "error" ? "重试检查" : "检查更新"}
          </Button>
        </>}
    {update.releasesUrl ? <Button variant="ghost" size="compact" onClick={() => updateActions.open(update.releasesUrl!)}>发布历史 ›</Button> : null}
  </div>;

  useEffect(() => { if (active) void bridge?.dataInfo?.().then(info => setVersion(info.version)).catch(() => {}); }, [active, bridge]);
  const displayVersion = version ?? update.current ?? "—";
  const isPreview = displayVersion.includes("-");

  return <Section name="about" title="关于">
    <Block keywords="版本 更新 检查 下载 发布日志">
      <Card title="系统信息">
        <div className="flex flex-col">
          <SettingRow
            title="应用版本"
            control={<span className="flex items-center gap-2 text-body text-muted-foreground" data-about-version>
              <span className="font-mono text-foreground">{displayVersion}</span>
              <Badge tone="neutral">{isPreview ? "预览通道" : "正式通道"}</Badge>
            </span>}
          />
          <span data-about-update={update.status}>
            <SettingRow title="应用更新" description={summary} control={control} />
          </span>
          {update.status === "downloading" ? <div className="mb-2">
            <Meter
              aria-label="更新下载进度"
              segments={[{ value: Math.max(0.04, percent / 100), tone: "done", label: `${percent}%` }]}
            />
          </div> : null}
          {update.latest?.notes ? <div className="my-2 rounded-xl bg-hover p-3 text-caption text-muted-foreground">
            <div className="mb-1 font-semibold text-foreground">{"版本 " + update.latest.version + " 更新说明"}</div>
            <p className="whitespace-pre-line break-words">{update.latest.notes}</p>
          </div> : null}
          <SettingRow title="统计引擎" control={<span className="text-body text-muted-foreground">{(import.meta.env.VITE_QUOTADOCK_TAURI_READER === "1" || (typeof window !== "undefined" && "__TAURI__" in window)) ? "Helm 原生 Rust 引擎（usage-engine）· 本地只读采集" : "tokscale 4.17.0 · 每次启动前校验 SHA-256"}</span>} />
          <SettingRow title="支持的 Agent" control={<Button variant="secondary" size="compact" onClick={() => showView("sources")}>查看 Agent 管理</Button>} />
        </div>
      </Card>
    </Block>
  </Section>;
}
