import { useEffect, useRef, useState } from "react";
import { IconDownload } from "@tabler/icons-react";
import { Button, Card, SettingRow } from "@ui/kit";
import { useViewActive } from "@ui/data";
import { Block, Section } from "./search";

const pillars = [
  { title: "仅保存在本机", body: "用量统计只在本机计算和保存，没有遥测。仅在更新价格、查询额度、检查更新或你主动同步 GitHub 时联网。" },
  { title: "凭据由你决定", body: "不读取无关认证文件。凭据仅加密保存在本机，只在你授权后读取并直连对应服务。" },
  { title: "不改写原文件", body: "用量统计不修改任何 Agent 的数据与配置；配置修改前可预览，并可随时撤销。" },
];

export function Privacy({ onExport }: { onExport: () => void }) {
  const bridge = window.usageBridge, active = useViewActive("settings");
  const [data, setData] = useState<{ path: string; bytes: number } | null>(null), [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => { if (active) void bridge?.dataInfo?.().then(setData).catch(() => {}); }, [active, bridge]);
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);
  const copyDiagnostics = async () => {
    if (!bridge) return;
    try {
      const ok = await bridge.copyText(JSON.stringify(await bridge.statisticsDiagnostics(), null, 2));
      if (!ok?.copied) {
        window.usageData?.toast?.("复制失败，请稍后重试。");
        return;
      }
      setCopied(true);
      if (timer.current) clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(false), 2000);
    } catch {
      window.usageData?.toast?.("复制失败，当前环境无法写入剪贴板。");
    }
  };
  const openDataDir = () => {
    void bridge?.openData().catch(() => {
      window.usageData?.toast?.("无法打开数据目录，请检查本机权限。");
    });
  };
  return <Section name="privacy" title="数据与安全">
    <Block>
      <Card title="统计数据">
        <div>
          <SettingRow title="导出统计" control={<Button variant="secondary" leadingIcon={IconDownload} onClick={onExport}>导出</Button>} />
          {data ? <SettingRow title={"数据目录 · " + (data.bytes >= 1073741824 ? (data.bytes / 1073741824).toFixed(1) + " GB" : Math.max(1, Math.round(data.bytes / 1048576)) + " MB")} control={<Button variant="secondary" size="compact" onClick={openDataDir}>打开</Button>} /> : null}
          {bridge ? <SettingRow title="诊断信息" control={<Button variant="secondary" size="compact" onClick={() => copyDiagnostics()}>{copied ? "已复制" : "复制"}</Button>} /> : null}
        </div>
      </Card>
    </Block>
    <Block>
      <Card title="隐私">
        <div className="grid grid-cols-1 gap-6 md:grid-cols-3" data-privacy>
          {pillars.map(pillar => <div key={pillar.title} className="flex flex-col gap-2"><span className="text-subtitle font-semibold text-foreground">{pillar.title}</span><p className="text-caption text-muted-foreground">{pillar.body}</p></div>)}
        </div>
      </Card>
    </Block>
  </Section>;
}
