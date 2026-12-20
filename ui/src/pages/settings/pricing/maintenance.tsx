import { useState } from "react";
import { Button, Disclosure } from "@ui/kit";
import { getGlobals, useBridge, useViewActive } from "@ui/data";

// Re-estimate the saved history at the current prices (moved from insights-ui.js) and the Codex
// usage rebuild (moved from codex-maintenance.js). The page only asks; main writes and backs up.
export function Reprice() {
  const bridge = window.usageBridge ?? null, active = useViewActive("settings");
  const general = useBridge(() => bridge!.workbench({ period: "total", project: "all" }), { enabled: active && Boolean(bridge) });
  const [busy, setBusy] = useState(false), [message, setMessage] = useState("");
  const total = general.data?.total;
  const run = async () => {
    if (busy) return; setBusy(true); setMessage("");
    if (!bridge) {
      await new Promise(resolve => setTimeout(resolve, 220));
      setMessage("示例费用已按当前价格重新估算。");
      setBusy(false);
      return;
    }
    try { await bridge.reprice(); setMessage("已按当前价格重新估算。"); }
    catch { setMessage("重新估算失败，请重试。"); }
    finally { setBusy(false); void general.reload(); }
  };
  const basisText = total
    ? "已定价 " + total.pricedRecords + " 条 · 未定价 " + total.unpricedRecords + " 条"
    : !bridge ? "示例数据：已定价 402 条 · 待补充 18 条" : "";
  return <section className="flex items-start justify-between gap-3" data-reprice>
    <div className="flex flex-col gap-2">
      <span className="text-subtitle font-semibold text-foreground">历史费用估算</span>
      <p className="text-caption text-muted-foreground" data-price-basis>{basisText}</p>
      <p className="text-caption text-foreground empty:hidden" role="status" data-reprice-status>{message}</p>
    </div>
    <Button variant="secondary" loading={busy} disabled={busy} onClick={() => void run()}>重新估算</Button>
  </section>;
}

export function CodexMaintenance() {
  const bridge = window.usageBridge ?? null;
  const [candidate, setCandidate] = useState<{ id: string } | null>(null), [scanning, setScanning] = useState(false), [applying, setApplying] = useState(false), [message, setMessage] = useState("");
  const preview = async () => {
    setCandidate(null); setScanning(true); setMessage("正在扫描…");
    if (!bridge) {
      await new Promise(resolve => setTimeout(resolve, 240));
      setMessage("示例扫描完成：共核对 18 份 Codex 会话记录，统计结果一致。");
      setScanning(false);
      return;
    }
    try {
      const value = await bridge.previewCodex();
      if (!value) throw Error("NO_PREVIEW");
      setMessage(getGlobals().codexMaintenanceModel.previewText(value));
      setCandidate(value);
    } catch { setCandidate(null); setMessage("扫描未完成，请稍后重试。"); }
    finally { setScanning(false); }
  };
  const apply = async () => {
    if (!candidate || !bridge) return; setApplying(true);
    try { const result = await bridge.applyCodex(candidate.id); setMessage("applied" in result && result.applied ? "已重建完成，原始记录未改动。" : "已取消，统计未修改。"); }
    catch { setMessage("预览已过期或重建失败，请重新扫描。"); }
    finally { setCandidate(null); setApplying(false); }
  };
  return <Disclosure flush summary={<span className="text-subtitle font-semibold text-foreground">Codex 用量维护</span>}>
    <div className="flex flex-col gap-3" data-codex-maintenance>
      <Disclosure summary="重建说明"><p className="text-caption text-muted-foreground">预览差额后重建可重读的 Codex 历史，不影响原始文件和其他来源。</p></Disclosure>
      <div className="flex flex-wrap items-center gap-3">
        <Button variant="secondary" loading={scanning} disabled={scanning} onClick={() => void preview()}>扫描并预览重建</Button>
        <Button variant="primary" loading={applying} disabled={!candidate || applying} onClick={() => void apply()}>备份并应用重建</Button>
      </div>
      <p className="text-caption text-foreground empty:hidden" role="status" data-codex-status>{message}</p>
    </div>
  </Disclosure>;
}
