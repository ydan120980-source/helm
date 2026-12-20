import { IconSparkles } from "@tabler/icons-react";
import { Button, Combobox, Disclosure, SectionHeader, Select, SettingRow, Sheet, TextArea, TextField, Value } from "@ui/kit";
import { sourcesModel, useSourcesHost } from "@ui/data";

export function CustomSheet({
  open,
  onClose,
}: {
  open: boolean;
  onClose(): void;
}) {
  const host = useSourcesHost(open),
    custom = host.custom(),
    form = custom.form,
    model = sourcesModel(),
    change = host.customField,
    summary = custom.preview?.summary;

  const mapped = form?.template === "mapped";
  const allSteps = ["格式与目录", "记录字段", "计数方式", "解析预览", "保存启用"];
  const visibleIndex = mapped
    ? custom.step
    : custom.step === 0 ? 0 : custom.step === 3 ? 1 : 2;
  const visibleTotal = mapped ? 5 : 3;
  const primaryLabel = custom.step === 4
    ? "保存并启用"
    : (!mapped && custom.step === 0) || (mapped && custom.step === 2)
      ? "生成解析预览"
      : "下一步";

  return (
    <Sheet
      scrollable
      open={open}
      onOpenChange={next => {
        if (!next && !custom.busy) onClose();
      }}
      title={"第 " + (visibleIndex + 1) + " / " + visibleTotal + " 步 · " + allSteps[custom.step]}
      description={custom.editing ? "编辑来源规则" : "添加我的 Agent"}
      size="lg"
      footer={
        <>
          <p role="status" className="text-caption text-muted-foreground" data-custom-status>
            {custom.message}
          </p>
          <div className="flex gap-2">
            {custom.step > 0 ? (
              <Button
                variant="secondary"
                disabled={custom.busy}
                onClick={() => {
                  void host.customAction("back");
                }}
              >
                上一步
              </Button>
            ) : null}
            <Button
              variant="primary"
              loading={custom.busy}
              disabled={custom.busy || !form}
              onClick={() => {
                void host.customAction("next");
              }}
            >
              {primaryLabel}
            </Button>
          </div>
        </>
      }
    >
      {form ? (
        <div aria-busy={custom.busy} className="flex flex-col gap-3.5">
          {custom.step === 0 ? (
            <>
              <SectionHeader title="选择日志目录与格式" />
              <TextField
                label="来源名称"
                value={form.name}
                onChange={value => change("name", value)}
                placeholder="例如：我的 CLI Agent"
                maxLength={80}
                required
                disabled={custom.busy}
              />
              <div className="flex flex-col gap-2">
                <div className="flex flex-wrap items-center gap-2">
                  <Button
                    variant="secondary"
                    disabled={custom.busy}
                    onClick={() => {
                      void host.customAction("choose");
                    }}
                  >
                    选择本地用量目录
                  </Button>
                  {!custom.editing ? (
                    <Button
                      variant="ghost"
                      size="compact"
                      disabled={custom.busy}
                      onClick={() => {
                        void host.customAction("import");
                      }}
                    >
                      导入已有配置…
                    </Button>
                  ) : null}
                </div>
                <p className="text-caption text-muted-foreground" data-custom-location role="status">
                  {custom.location}
                </p>
                {custom.sniffHint ? (
                  <p className="inline-flex items-center gap-1.5 rounded-xl bg-surface-2 px-3 py-2 text-caption text-foreground" data-custom-sniff>
                    <IconSparkles size={14} className="shrink-0 text-accent" aria-hidden="true" />
                    <span>{custom.sniffHint}</span>
                  </p>
                ) : null}
              </div>
              <div className="flex flex-col gap-1.5">
                <span className="text-caption text-muted-foreground">日志格式（选完目录会自动识别，也可手动切换）</span>
                <Select
                  aria-label="记录格式"
                  value={form.template}
                  onChange={value => change("template", value)}
                  options={[
                    { value: "standard", label: "标准用量事件 JSONL" },
                    { value: "claude", label: "Claude JSONL 格式" },
                    { value: "mapped", label: "自定义字段映射（高级）" },
                  ]}
                  disabled={custom.busy}
                />
              </div>
              <p className="text-caption text-muted-foreground">
                完成预览确认后才会开始统计，全程只读不改写原文件。
              </p>
            </>
          ) : null}

          {custom.step === 1 ? (
            <>
              <SectionHeader title="映射记录字段" />
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  disabled={custom.busy}
                  onClick={() => {
                    void host.customAction("sample");
                  }}
                >
                  {custom.fields.length ? "重新读取字段结构" : "读取字段结构"}
                </Button>
                <p className="text-caption text-muted-foreground" data-custom-sample-info>
                  {custom.sampleInfo}
                </p>
              </div>
              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                {Object.entries(model.labels).map(([key, label]) => (
                  <div key={key} data-custom-map={key} className="flex flex-col gap-1.5">
                    <span className="text-caption text-muted-foreground">{label}</span>
                    <Combobox
                      value={form.mapping[key] || null}
                      allowCustom
                      onChange={value => change("mapping:" + key, value)}
                      options={custom.fields.map(field => ({
                        value: field.path,
                        label: field.path,
                        description: field.type + (field.example === null ? "" : " · " + field.example),
                      }))}
                      aria-label={label}
                      placeholder="选择字段路径"
                      searchPlaceholder="搜索或输入字段路径"
                      emptyText="没有匹配字段"
                      disabled={custom.busy}
                    />
                  </div>
                ))}
              </div>
              <Disclosure summary="记录过滤（高级，可选）">
                <div className="flex flex-col gap-2 pt-2">
                  <p className="text-caption text-muted-foreground">
                    只保留满足全部条件的行，格式为 JSON 条件数组。
                  </p>
                  <TextArea
                    label="记录过滤配置"
                    value={form.filters}
                    onChange={value => change("filters", value)}
                    rows={4}
                    mono
                    spellCheck={false}
                    disabled={custom.busy}
                  />
                  <p className="font-mono text-micro text-muted-foreground">
                    示例：[{`{"path":"role","values":["assistant"]}`}]
                  </p>
                </div>
              </Disclosure>
            </>
          ) : null}

          {custom.step === 2 ? (
            <>
              <SectionHeader title="确认计数口径" />
              <p className="text-caption text-muted-foreground">
                当前采用每次调用独立计次，请确认输入与输出字段的统计口径。
              </p>
              <Select
                aria-label="输入 Token 是否包含缓存？"
                value={form.input || "unselected"}
                onChange={value => change("input", value === "unselected" ? "" : value)}
                options={[
                  { value: "unselected", label: "请选择输入 Token 口径" },
                  { value: "inclusive", label: "已经包含缓存读取和写入" },
                  { value: "exclusive", label: "不包含缓存，分别相加" },
                ]}
                disabled={custom.busy}
              />
              <Select
                aria-label="输出 Token 是否包含推理？"
                value={form.reason || "unselected"}
                onChange={value => change("reason", value === "unselected" ? "" : value)}
                options={[
                  { value: "unselected", label: "请选择输出 Token 口径" },
                  { value: "yes", label: "已经包含推理" },
                  { value: "no", label: "不包含推理，分别相加" },
                ]}
                disabled={custom.busy}
              />
              <Select
                aria-label="时间格式"
                value={form.time}
                onChange={value => change("time", value)}
                options={[
                  { value: "iso", label: "带时区的 ISO 日期" },
                  { value: "ms", label: "Unix 毫秒" },
                  { value: "s", label: "Unix 秒" },
                ]}
                disabled={custom.busy}
              />
              <p className="text-caption text-muted-foreground">
                未报告的字段保持为空，不按 0 填充；费用统一按模型单价估算。
              </p>
            </>
          ) : null}

          {custom.step === 3 && summary ? (
            <>
              <SectionHeader title="核对解析预览" />
              <div data-custom-preview>
                {model.previewRows(summary).map(([label, value]) => (
                  <SettingRow
                    key={label}
                    title={label}
                    control={<Value value={value === null ? null : model.count(value)} />}
                  />
                ))}
              </div>
              {summary.errors.length ? (
                <p className="text-caption text-warn-text">{summary.errors.join(" · ")}</p>
              ) : null}
              <p className="text-caption text-muted-foreground">
                确认解析出的记录数与 Token 无误后，即可进入下一步保存启用。
              </p>
            </>
          ) : null}

          {custom.step === 4 && summary ? (
            <>
              <SectionHeader title="保存并启用" />
              <div className="rounded-xl bg-surface-2 p-4">
                <p className="text-body font-medium text-foreground tabular-nums">
                  {form.name}：{model.count(summary.records)} 次调用，{model.count(summary.totalTokens)} Token
                </p>
                <p className="mt-1 text-caption text-muted-foreground">
                  启用后将自动按周期同步新记录，仅读取所选目录、不改写原文件，随时可停用或移除。
                </p>
              </div>
            </>
          ) : null}
        </div>
      ) : null}
    </Sheet>
  );
}
