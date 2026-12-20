import { useEffect, useRef, useState } from "react";
import { Button, Form, Sheet, TextField } from "@ui/kit";
import { useSourcesHost } from "@ui/data";

export function DemoSheet({
  open,
  onClose,
  demoAgent,
}: {
  open: boolean;
  onClose(): void;
  demoAgent: string;
}) {
  const host = useSourcesHost(open),
    agentName = host.catalog()[demoAgent]?.name ?? demoAgent,
    [demoName, setDemoName] = useState(""),
    demoInput = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (!open) return;
    setDemoName(demoAgent ? `~/.${demoAgent}/sessions` : "~/work/agent-logs");
    const frame = requestAnimationFrame(() => demoInput.current?.focus());
    return () => cancelAnimationFrame(frame);
  }, [open, demoAgent]);

  return (
    <Sheet
      open={open}
      onOpenChange={next => {
        if (!next) onClose();
      }}
      title={"添加示例读取位置 · " + agentName}
      size="sm"
    >
      <Form
        onInvalid={() => demoInput.current?.setCustomValidity("请输入目录路径或名称")}
        onSubmit={() => {
          const clean = demoName.trim();
          if (!clean) return;
          host.addDemoPath?.(demoAgent, clean);
          onClose();
          window.usageData?.toast("已将 “" + clean + "” 加入 " + agentName + " 示例来源列表。");
        }}
      >
        <div className="flex flex-col gap-4">
          <p className="text-caption text-muted-foreground">
            添加后会立即出现在 {agentName} 的读取位置列表中，支持开关、移除与重置，不会访问真实本机磁盘。
          </p>
          <TextField
            ref={demoInput}
            label="示例目录路径"
            value={demoName}
            onChange={value => {
              setDemoName(value);
              demoInput.current?.setCustomValidity("");
            }}
            placeholder="例如：~/work/sessions"
            required
            maxLength={80}
            pattern=".*\S.*"
          />
          <div className="flex justify-end gap-2 pt-1">
            <Button variant="ghost" type="button" onClick={onClose}>取消</Button>
            <Button variant="primary" type="submit">添加到来源列表</Button>
          </div>
        </div>
      </Form>
    </Sheet>
  );
}
