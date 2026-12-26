import { useMemo, useState } from "react";
import { IconBook, IconPlus, IconX } from "@tabler/icons-react";
import {
  AgentMark,
  Button,
  EmptyState,
  HairlineRow,
  InlineConfirmAction,
  Segmented,
  Select,
  TextField,
  toast,
} from "@ui/kit";
import {
  getProjectBridge,
  type LessonCategory,
  type LessonEntry,
  type LessonScope,
} from "@ui/data";
import { formatRunWhen } from "./governance-panels";

const CATEGORY_LABELS: Record<LessonCategory, string> = {
  ui: "界面视觉",
  motion: "动效交互",
  backend: "后端引擎",
  context: "上下文与缓存",
  workflow: "研发流程",
};

const CATEGORY_OPTIONS: { value: LessonCategory; label: string }[] = [
  { value: "ui", label: "界面视觉（ui）" },
  { value: "motion", label: "动效交互（motion）" },
  { value: "backend", label: "后端引擎（backend）" },
  { value: "context", label: "上下文与缓存（context）" },
  { value: "workflow", label: "研发流程（workflow）" },
];

const SCOPE_OPTIONS: { value: LessonScope; label: string }[] = [
  { value: "project", label: "仅当前项目" },
  { value: "global", label: "全局生效" },
];

export function LessonsPanel({
  lessons,
  projectId,
  projectName,
  onChanged,
}: {
  lessons: LessonEntry[];
  projectId: string | null;
  projectName?: string | null;
  onChanged: () => Promise<void> | void;
}) {
  const bridge = getProjectBridge();
  const [filterCat, setFilterCat] = useState<"all" | LessonCategory>("all");
  const [adding, setAdding] = useState(false);
  const [category, setCategory] = useState<LessonCategory>("ui");
  const [scope, setScope] = useState<LessonScope>(projectId ? "project" : "global");
  const [triggerInput, setTriggerInput] = useState("");
  const [symptom, setSymptom] = useState("");
  const [rule, setRule] = useState("");
  const [saving, setSaving] = useState(false);
  const [deletingId, setDeletingId] = useState<string | null>(null);

  const effectiveScope: LessonScope = projectId ? scope : "global";
  const scopeOptions = useMemo(
    () => (projectId ? SCOPE_OPTIONS : SCOPE_OPTIONS.filter(o => o.value === "global")),
    [projectId],
  );

  const visibleLessons = useMemo(() => {
    return lessons.filter(l => filterCat === "all" || l.category === filterCat);
  }, [lessons, filterCat]);

  const handleSave = async () => {
    if (!bridge?.meshLessonAdd) return;
    if (!symptom.trim() || !rule.trim()) {
      toast.show("请填写踩坑现象与避坑规则", { tone: "warn" });
      return;
    }
    setSaving(true);
    try {
      const triggerPaths = triggerInput
        .split(",")
        .map(s => s.trim())
        .filter(Boolean);
      const res = await bridge.meshLessonAdd({
        projectId: effectiveScope === "global" ? null : projectId,
        scope: effectiveScope,
        category,
        triggerPaths,
        symptom: symptom.trim(),
        rule: rule.trim(),
        sourceAgent: "user",
      });
      if (res.ok) {
        toast.show("已录入项目错题本，将自动注入上下文与交接包");
        setSymptom("");
        setRule("");
        setTriggerInput("");
        setAdding(false);
        if (filterCat !== "all" && filterCat !== category) {
          setFilterCat("all");
        }
        await onChanged();
      } else {
        toast.show("保存失败，请重试", { tone: "warn" });
      }
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (id: string) => {
    if (!bridge?.meshLessonDelete) return;
    setDeletingId(id);
    try {
      const res = await bridge.meshLessonDelete(id);
      if (res.ok) {
        toast.show("已删除该条错题规则");
        await onChanged();
      }
    } finally {
      setDeletingId(null);
    }
  };

  return (
    <div className="pj-hub-inspector-inner" data-hub-lessons-panel>
      <header className="pj-hub-seat-header">
        <div className="flex flex-col gap-1">
          <div className="flex items-center gap-2">
            <IconBook size={16} className="shrink-0 text-muted-foreground" aria-hidden="true" />
            <h2 className="truncate text-subtitle font-semibold text-foreground">
              {projectName ? `项目错题本 · ${projectName}` : "项目错题本 / 防踩坑库"}
            </h2>
            <span className="pj-pill pj-pill-neutral tabular-nums">{`${lessons.length} 条`}</span>
          </div>
          <p className="text-micro text-muted-foreground">
            {"匹配当前改动路径的活跃错题会自动注入 Agent 上下文（helm_get_project_context）与无损交接包。"}
          </p>
        </div>
        <Button
          variant={adding ? "ghost" : "primary"}
          size="compact"
          leadingIcon={adding ? IconX : IconPlus}
          onClick={() => setAdding(v => !v)}
        >
          {adding ? "收起" : "记录新错题"}
        </Button>
      </header>

      <div className="pj-hub-subbar">
        <Segmented
          size="compact"
          value={filterCat}
          onChange={v => setFilterCat(v as "all" | LessonCategory)}
          aria-label="按错题分类筛选"
          items={[
            { value: "all", label: "全部" },
            { value: "ui", label: "界面视觉" },
            { value: "motion", label: "动效交互" },
            { value: "backend", label: "后端引擎" },
            { value: "context", label: "上下文" },
            { value: "workflow", label: "研发流程" },
          ]}
        />
      </div>

      <div className="pj-hub-inspector-scroll">
        {adding ? (
          <section className="pj-hub-section" data-lesson-form>
            <div className="flex flex-col gap-3 rounded-xl border border-border/50 bg-surface-2/60 p-3 dark:bg-surface-5/50">
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <div className="flex flex-col gap-1">
                  <span className="text-micro text-muted-foreground">{"类别"}</span>
                  <Select
                    value={category}
                    onChange={v => setCategory(v as LessonCategory)}
                    options={CATEGORY_OPTIONS}
                    size="default"
                    aria-label="选择错题类别"
                  />
                </div>
                <div className="flex flex-col gap-1">
                  <span className="text-micro text-muted-foreground">{"作用域"}</span>
                  <Select
                    value={effectiveScope}
                    onChange={v => setScope(v as LessonScope)}
                    options={scopeOptions}
                    size="default"
                    aria-label="选择错题作用域"
                  />
                </div>
              </div>
              <TextField
                label="踩了什么坑（现象）"
                placeholder="例如：在 kit 组件中散写弹簧参数字面量会被设计守卫拦截"
                value={symptom}
                onChange={setSymptom}
                maxLength={300}
                fullWidth
              />
              <TextField
                label="下次必须怎么避开（规则）"
                placeholder="例如：所有弹簧参数集中定义在 ui/src/design/motion.ts 中再引用"
                value={rule}
                onChange={setRule}
                maxLength={500}
                fullWidth
              />
              <TextField
                label="触发路径前缀 / 关键词（可选，英文逗号分隔）"
                placeholder="例如：ui/src/kit/, ui/src/theme/"
                value={triggerInput}
                onChange={setTriggerInput}
                maxLength={240}
                fullWidth
              />
              <div className="flex justify-end gap-2">
                <Button variant="ghost" size="compact" onClick={() => setAdding(false)}>
                  {"取消"}
                </Button>
                <Button
                  variant="primary"
                  size="compact"
                  loading={saving}
                  disabled={!symptom.trim() || !rule.trim()}
                  onClick={() => void handleSave()}
                >
                  {"保存到错题本"}
                </Button>
              </div>
            </div>
          </section>
        ) : null}

        {visibleLessons.length > 0 ? (
          <section className="pj-hub-section">
            <ul role="list" className="m-0 flex list-none flex-col p-0" data-lesson-list>
              {visibleLessons.map(entry => (
                <li key={entry.id} data-lesson-item={entry.id}>
                  <HairlineRow
                    leading={<IconBook size={14} aria-hidden="true" />}
                    title={
                      <span className="inline-flex flex-wrap items-center gap-2">
                        <span>{entry.rule}</span>
                        <span className="kit-status-tag">{CATEGORY_LABELS[entry.category]}</span>
                        {entry.scope === "global" ? (
                          <span className="kit-status-tag">{"全局"}</span>
                        ) : null}
                      </span>
                    }
                    subtitle={`踩坑现象：${entry.symptom}`}
                    meta={
                      <>
                        {entry.sourceAgent ? (
                          <span className="inline-flex items-center gap-1">
                            <AgentMark agent={entry.sourceAgent} variant="icon" size={14} />
                            <span>{entry.sourceAgent}</span>
                          </span>
                        ) : null}
                        {entry.triggerPaths.length > 0 ? (
                          <span className="font-mono">{entry.triggerPaths.join(", ")}</span>
                        ) : null}
                        <span>{formatRunWhen(entry.updatedAt)}</span>
                      </>
                    }
                    trailing={
                      <InlineConfirmAction
                        label="删除"
                        confirmLabel="确认删除"
                        busy={deletingId === entry.id}
                        onConfirm={() => handleDelete(entry.id)}
                      />
                    }
                  />
                </li>
              ))}
            </ul>
          </section>
        ) : (
          <div className="py-6">
            <EmptyState
              message={
                filterCat !== "all"
                  ? "该分类下暂无错题记录。"
                  : "还没有项目防踩坑记录。下次修完棘手问题后顺手记一条，所有外部 Agent 都会自动遵守。"
              }
              action={
                <Button variant="secondary" size="compact" leadingIcon={IconPlus} onClick={() => setAdding(true)}>
                  {"记录第一条错题"}
                </Button>
              }
            />
          </div>
        )}
      </div>
    </div>
  );
}
