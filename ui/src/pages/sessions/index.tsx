import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { IconColumns2, IconFolderPlus, IconPin, IconRefresh, IconScale, IconX } from "@tabler/icons-react";
import { ActionBar, AgentFilter, Button, Card, EmptyState, FoldList, IconButton, Menu, PageHeader, SearchField, Segmented, Select, Sheet, SlideIn, TextField, Value, ViewContent } from "@ui/kit";
import {
  createSessionsModel,
  getGlobals,
  getProjectBridge,
  matchProjectForCwd,
  useProjectSelection,
  useSessionsHost,
  useViewActive,
  type ContextHealthSummary,
  type SessionGroup,
  type SessionGrouping,
  type SessionRange,
  type SessionRow,
  type SessionSort,
} from "@ui/data";
import { useInsightsHost } from "@ui/data/insights-host";
import { columns, Estimate, projectGroup, type SubagentDisplayMode } from "./rows";
import { SessionDetail } from "./detail";
import { ContextHealthStrip } from "../projects/context-health-strip";
import { HandoffBundleSheet, SessionBloatSheet } from "../projects/handoff-drawer";
import { PageAgentSurface } from "../projects/page-agent-surface";
import { SessionReader } from "./reader";
import { ContentSearch } from "./search";

const ranges: { value: SessionRange; label: string }[] = [
  { value: "today", label: "今天" }, { value: "7", label: "7 天" }, { value: "30", label: "30 天" }, { value: "all", label: "全部" },
];
const groupings: { value: SessionGrouping; label: string }[] = [{ value: "project", label: "按项目" }, { value: "time", label: "按时间" }, { value: "collection", label: "按分组" }];
const sorts: { value: SessionSort; label: string }[] = [
  { value: "recent", label: "按最近" }, { value: "cost", label: "按成本" }, { value: "tokens", label: "按 Token" },
];
type SearchScope = "sessions" | "content";
const scopes: { value: SearchScope; label: string }[] = [{ value: "sessions", label: "会话" }, { value: "content", label: "对话内容" }];
const subagentModes: { value: SubagentDisplayMode; label: string }[] = [
  { value: "nested", label: "嵌套" },
  { value: "flat", label: "平铺" },
  { value: "parents", label: "仅主会话" },
];
const SUBAGENT_MODE_KEY = "helm.sessions.subagentMode.v1";
const savedSessionFilters: { agent: string; sort: SessionSort; query: string; scope: SearchScope; grouping: SessionGrouping } = {
  agent: "all",
  sort: "recent",
  query: "",
  scope: "sessions",
  grouping: "project",
};
function readSubagentMode(): SubagentDisplayMode {
  try {
    const raw = localStorage.getItem(SUBAGENT_MODE_KEY);
    if (raw === "nested" || raw === "flat" || raw === "parents") return raw;
  } catch { /* ignore */ }
  return "nested";
}

// M5 (owner 2026-10-29), refocused on reading (owner 2026-11-02): range in the page's title row, one search
// box over sessions or conversation text, Agent picker with grouping and sort, then one card that starts
// with the summary line. A row opens its conversation. Figures, groups and wording come from sessions-model.js.
export function SessionsPage() {
  const active = useViewActive("sessions");
  const host = useSessionsHost(active), data = host.get(), insights = useInsightsHost(), catalog = getGlobals().agentCatalog.agents;
  const [agent, setAgent] = useState(savedSessionFilters.agent);
  const [range, setRange] = useState<SessionRange>(() => data.range ?? "today");
  const [sort, setSort] = useState<SessionSort>(savedSessionFilters.sort);
  const [query, setQuery] = useState(savedSessionFilters.query);
  const [scope, setScope] = useState<SearchScope>(savedSessionFilters.scope);
  const [grouping, setGrouping] = useState<SessionGrouping>(savedSessionFilters.grouping);
  savedSessionFilters.agent = agent;
  savedSessionFilters.sort = sort;
  savedSessionFilters.query = query;
  savedSessionFilters.scope = scope;
  savedSessionFilters.grouping = grouping;
  const [subagentMode, setSubagentMode] = useState<SubagentDisplayMode>(readSubagentMode);
  const [expandedParents, setExpandedParents] = useState<Set<string>>(() => new Set());
  const [opened, setOpened] = useState(new Set<string>()), [drawers, setDrawers] = useState(new Set<string>()), [touched, setTouched] = useState(false);
  const [selected, setSelected] = useState<{ session: SessionRow; group: SessionGroup } | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const projectSel = useProjectSelection();
  const [contextHealth, setContextHealth] = useState<ContextHealthSummary | null>(null);
  const [bloatSessionKey, setBloatSessionKey] = useState<string | null>(null);
  const [handoffTarget, setHandoffTarget] = useState<{
    projectId: string | null;
    projectName?: string | null;
    sessionKey?: string | null;
    sessionTitle?: string | null;
  } | null>(null);
  // The phrase being searched in conversation text. A scan reads files, so it starts on the person's Enter or
  // scope choice rather than on each key, and its results stay until the next one.
  const [content, setContent] = useState<string | null>(null);
  // Several sessions picked to act on together, and a group being named.
  const [picking, setPicking] = useState(false), [picked, setPicked] = useState(new Map<string, SessionRow>());
  const [naming, setNaming] = useState<{ from: string | null; keys: string[] } | null>(null), [groupName, setGroupName] = useState("");
  const drill = useRef(0), listTop = useRef(0), wasReading = useRef(false);
  // The reading view replaces the detail card rather than stacking a second dialog on it.
  useEffect(() => { if (data.reading) setSelected(null); }, [data.reading?.key]);
  // Reading and back: the list returns where it was, with focus on the row that opened the conversation.
  const readingKey = data.reading?.key ?? null, away = Boolean(readingKey), lastKey = useRef<string | null>(null);
  useEffect(() => {
    if (!active || away) return;
    const remember = () => { listTop.current = scrollY; };
    window.addEventListener("scroll", remember, { passive: true });
    return () => window.removeEventListener("scroll", remember);
  }, [active, away]);
  useLayoutEffect(() => {
    if (readingKey) lastKey.current = readingKey;
    if (away) { wasReading.current = true; return; }
    if (!wasReading.current) return;
    const root = document.querySelector('[data-sessions-page]'); if (!root) return;
    // Restore against the browser's completed layout, before paint. Doing it
    // inside the mount commit synchronously laid out the entire new list.
    const observer = new ResizeObserver(() => {
      observer.disconnect();
      if (document.scrollingElement) document.scrollingElement.scrollTop = listTop.current;
      root.querySelector<HTMLElement>('[data-session="' + lastKey.current + '"] [data-session-name] button')?.focus({ preventScroll: true });
      wasReading.current = false;
    });
    observer.observe(root); return () => observer.disconnect();
  }, [readingKey, away, active]);
  useEffect(() => { if(active) void host.ensure(range); }, [host, range, active]);
  useEffect(() => {
    if (!active || away || host.snapshotOnly) return;
    const bridge = getProjectBridge();
    if (!bridge?.meshContextHealth) return;
    let alive = true;
    void bridge
      .meshContextHealth({ agent: agent === "all" ? null : agent, hours: 24 })
      .then(res => {
        if (alive && res.ok) setContextHealth(res.summary);
      })
      .catch(() => undefined);
    return () => {
      alive = false;
    };
  }, [active, away, host.snapshotOnly, agent]);
  const listQuery = scope === "sessions" ? query : "";
  const listCoversRange = !data.listRange || data.listRange === range || data.listRange === "all";
  const effectiveList = listCoversRange ? data.list : (data.all ?? null);
  const model = useMemo(() => createSessionsModel({ list: effectiveList, agent, range, sort, query: listQuery, group: grouping, labels: data.labels }), [effectiveList, agent, range, sort, listQuery, grouping, data.labels]);
  const [everActive, setEverActive] = useState(active);
  if (active && !everActive) setEverActive(true);
  const lastSummaryRef = useRef<ReturnType<typeof model.pageSummary> | null>(null);
  const summary = useMemo(() => {
    if (!everActive) return null;
    if (!active && lastSummaryRef.current) return lastSummaryRef.current;
    const next = model.pageSummary();
    lastSummaryRef.current = next;
    return next;
  }, [model, active, everActive]), list = summary?.list ?? [];
  const hasAnySubagents = useMemo(() => list.some(g => g.sessions.some(s => s.isSubagent || s.parentKey || s.parentId)), [list]);
  const effectiveSubagentMode: SubagentDisplayMode = listQuery.trim() && subagentMode === "nested" ? "flat" : subagentMode;
  const changeSubagentMode = (next: SubagentDisplayMode) => {
    setSubagentMode(next);
    try { localStorage.setItem(SUBAGENT_MODE_KEY, next); } catch { /* ignore */ }
  };
  const toggleParent = (parentKey: string) => {
    setExpandedParents(prev => {
      const next = new Set(prev);
      if (!next.delete(parentKey)) next.add(parentKey);
      return next;
    });
  };
  const readableSiblings = useMemo(() => summary?.list.flatMap(group => group.sessions.filter(session => host.readable(session.agent))) ?? [], [host, summary]);
  const agentOptions = useMemo(() => {
    const recorded = new Set<string>();
    for (const session of effectiveList?.sessions ?? []) recorded.add(session.agent);
    return Object.entries(catalog).map(([id, meta]) => ({ id, name: meta.name, recorded: recorded.has(id) }));
  }, [catalog, effectiveList]);
  // The first project starts open until the person folds or opens something themselves.
  const isOpen = (id: string) => opened.has(id) || !touched && !opened.size && list[0]?.id === id;
  const reset = () => { setOpened(new Set()); setDrawers(new Set()); setTouched(false); };
  useEffect(() => {
    const request = data.drill;
    if (!request || request.seq === drill.current) return;
    drill.current = request.seq;
    if (request.agent === "all" || catalog[request.agent]) setAgent(request.agent);
    if (ranges.some(item => item.value === request.range)) setRange(request.range as SessionRange);
    if (typeof request.query === "string") { setQuery(request.query); setScope("sessions"); setContent(null); }
    reset();
  }, [data.drill, catalog]);
  // Before first visit nothing is derived or drawn; once visited keep the list warm inside its hidden <section>
  // so menu switches back to Sessions render immediately with zero flash or remount cost.
  if (!everActive || !summary) return <ViewContent active={false}>{null}</ViewContent>;
  const toggle = (id: string, open: boolean) => {
    setOpened(previous => {
      const next = new Set(previous);
      if (!touched && !previous.size && list[0]) next.add(list[0].id);
      if (open) next.add(id); else next.delete(id);
      return next;
    });
    setTouched(true);
  };
  const allOpen = list.length > 0 && list.every(group => isOpen(group.id));
  const notice = insights.notices("sessions"), status = insights.get();
  const chooseScope = (next: SearchScope) => { setScope(next); setContent(next === "content" && query.trim() ? query.trim() : null); reset(); };
  const searchKey = (event: KeyboardEvent<HTMLDivElement>) => { if (scope === "content" && event.key === "Enter" && !event.nativeEvent.isComposing && query.trim()) { event.preventDefault(); setContent(query.trim()); } };
  if (data.reading) return <ViewContent active={active}><SlideIn key="reader" from="right"><SessionReader active={active} siblings={readableSiblings} /></SlideIn></ViewContent>;
  const stopPicking = () => { setPicking(false); setPicked(new Map()); };
  const chosen = [...picked.values()], readable = chosen.filter(session => host.readable(session.agent));
  const each = async (patch: Parameters<typeof host.label>[1], keys = chosen.map(session => session.key)) => { for (const key of keys) await host.label(key, patch); };
  const allPinned = chosen.length > 0 && chosen.every(session => data.labels[session.key]?.pinned);
  const names = picking ? model.collections().map(item => item.name) : [];
  const refreshList = async () => {
    if (refreshing) return;
    setRefreshing(true);
    try {
      await Promise.resolve(window.usageHost?.refresh?.()).catch(() => undefined);
      await host.load(range);
    } finally {
      setRefreshing(false);
    }
  };
  const saveName = async () => {
    const name = groupName.trim().slice(0, 40); if (!name || !naming) return;
    if (naming.from) await host.renameGroup(naming.from, name); else { await each({ group: name }, naming.keys); stopPicking(); }
    setNaming(null); setGroupName("");
  };

  return <ViewContent active={active}><SlideIn key="list" from="left" skip={!wasReading.current}><div className="flex flex-col gap-4" data-sessions-page data-ready={Boolean(data.list) || host.snapshotOnly || data.error}>
    <PageHeader title="会话" actions={
      <div className="flex flex-wrap items-center justify-end gap-3">
        <Segmented value={range} onChange={value => { setRange(value); reset(); }} items={ranges} aria-label="会话时间范围" />
        <div data-session-refresh title={refreshing || data.loading ? "正在刷新会话…" : "刷新会话列表"}>
          <IconButton icon={IconRefresh} label="刷新会话列表" loading={refreshing || data.loading} disabled={refreshing || data.loading} onClick={() => { void refreshList(); }} />
        </div>
      </div>
    } />
    {status.error || status.message ? <p className="text-caption text-muted-foreground" role={status.error ? "alert" : "status"} data-session-insight-status>{status.error || status.message}</p> : null}
    <div className="flex flex-col gap-3" data-session-filters>
      <div className="flex flex-wrap items-center gap-3">
        <div className="min-w-64 flex-1" data-session-search onKeyDown={searchKey}>
          <SearchField variant="filled" value={query} onChange={value => { setQuery(value.slice(0, 120)); if (!value.trim()) setContent(null); }} maxLength={120}
            placeholder={scope === "content" ? "搜索对话内容，回车开始" : "搜索名称、项目、目录、模型或会话 ID"} aria-label={scope === "content" ? "搜索对话内容" : "搜索会话"} />
        </div>
        {host.snapshotOnly ? null : <div data-session-search-scope><Segmented value={scope} onChange={chooseScope} items={scopes} aria-label="搜索范围" /></div>}
      </div>
      <div className="flex items-center justify-between gap-3" data-session-filter-bar>
        <div className="min-w-0 flex-1">
          <AgentFilter scrollable display="icon" aria-label="会话 Agent 筛选" value={agent} onChange={id => { setAgent(id); reset(); }}
            agents={agentOptions} />
        </div>
        {content ? null : <div className="flex shrink-0 items-center gap-2">
          <Segmented value={grouping} onChange={value => { setGrouping(value); reset(); }} items={groupings} aria-label="会话分组" />
          <div data-session-sort><Select value={sort} onChange={setSort} options={sorts} aria-label="会话排序" /></div>
        </div>}
      </div>
    </div>
    {content && effectiveList ? <Card><ContentSearch phrase={content} range={range} agent={agent} rangeLabel={summary.label + " · " + summary.agent} sessions={effectiveList.sessions} onClose={() => { setContent(null); setScope("sessions"); setQuery(""); }} /></Card> : null}
    {!content && !host.snapshotOnly ? (
      <ContextHealthStrip
        summary={contextHealth}
        onInspectBloat={item => setBloatSessionKey(item.sessionKey)}
        onHandoff={item => {
          const matched = matchProjectForCwd(projectSel.projects, item.cwd);
          const fallbackProj = projectSel.projects[0] ?? null;
          setHandoffTarget({
            projectId: matched?.id ?? fallbackProj?.id ?? null,
            projectName: matched?.name ?? item.projectName ?? fallbackProj?.name ?? null,
            sessionKey: item.sessionKey,
            sessionTitle: item.title,
          });
        }}
      />
    ) : null}
    {content && effectiveList ? null : <Card>
      {effectiveList && !host.snapshotOnly ? <div className="flex flex-wrap items-center justify-between gap-3">
      <p className="text-caption text-muted-foreground" role="status" data-session-summary>
        <b className="font-semibold tabular-nums text-foreground">{summary.sessions}</b>{" 个会话 · "}
        {grouping === "project" ? <><b className="font-semibold tabular-nums text-foreground">{list.filter(group => group.kind === "project").length}</b>{" 个项目 · "}</> : null}<Value value={summary.tokens} />{" Token · "}<Estimate value={summary.estimate} />
        {summary.missing ? <span title="这些记录未关联到具体会话，已计入总用量">{" · 另有 " + summary.missing + " 条未归入会话"}</span> : null}
      </p>
      <div className="flex flex-wrap items-center gap-2.5">
        {notice.count ? <span className="flex items-center gap-2 text-caption text-muted-foreground" data-session-notice>
          {notice.text}<Button variant="tertiary" size="compact" onClick={() => insights.openAttention("sessions")}>{"在 Agent 管理中处理"}</Button>
        </span> : null}
        {hasAnySubagents ? <div data-session-subagent-mode><Segmented size="compact" value={subagentMode} onChange={changeSubagentMode} items={subagentModes} aria-label="子会话显示方式" /></div> : null}
        {list.length ? <span data-session-pick><Button variant={picking ? "primary" : "secondary"} size="compact" onClick={() => picking ? stopPicking() : setPicking(true)}>{picking ? "完成" : "选择"}</Button></span> : null}
        {list.length ? <Button variant="secondary" size="compact" onClick={() => { setTouched(true); setOpened(allOpen ? new Set() : new Set(list.map(group => group.id))); }}>
          {allOpen ? "全部折叠" : "全部展开"}
        </Button> : null}
      </div>
    </div> : null}
      <div data-session-groups>
        {host.snapshotOnly ? <EmptyState message="当前预览不包含会话列表，请在桌面应用查看。" /> :
          data.error && !effectiveList ? <EmptyState message="会话列表读取失败，请稍后刷新重试。" /> :
          !effectiveList || (data.loading && !listCoversRange) ? <EmptyState message="正在读取会话…" /> :
          !list.length ? <EmptyState message={listQuery ? "没有匹配“" + listQuery + "”的会话。" : summary.label + "没有会话记录。"}
            action={listQuery ? <Button variant="tertiary" onClick={() => setQuery("")}>{"清空搜索条件"}</Button> : undefined} /> :
          <FoldList aria-label={grouping === "time" ? "按时间分组的会话" : "按项目分组的会话"} columns={columns} groups={list.map(group => projectGroup({
            group, model, open: isOpen(group.id), onOpenChange: open => toggle(group.id, open),
            drawer: drawers.has(group.id), readable: session => host.readable(session.agent), onDetail: session => setSelected({ session, group }),
            onOpenParent: parent => {
              if (!parent.session) return;
              if (host.readable(parent.session.agent)) host.read(parent.session);
              else setSelected({ session: parent.session, group: model.groupFor(parent.session.key) ?? group });
            },
            subagentMode: effectiveSubagentMode,
            expandedParents,
            onToggleParent: toggleParent,
            picking: picking ? { has: key => picked.has(key), toggle: session => setPicked(previous => { const next = new Map(previous); if (next.has(session.key)) next.delete(session.key); else next.set(session.key, session); return next; }) } : null,
            onRenameGroup: name => { setGroupName(name); setNaming({ from: name, keys: [] }); }, onDissolveGroup: name => { void host.renameGroup(name, null); },
            onOpen: session => { if (host.readable(session.agent)) host.read(session); else setSelected({ session, group }); },
            onDrawer: open => setDrawers(previous => { const next = new Set(previous); if (open) next.add(group.id); else next.delete(group.id); return next; }),
            pinnedKey: lastKey.current,
          }))} />}
      </div>
    </Card>}
    <ActionBar open={picking && chosen.length > 0} aria-label="选中的会话">
      <span className="px-2 text-caption tabular-nums text-muted-foreground" role="status" data-session-picked>{"已选 " + chosen.length + " 个"}</span>
      <span title={readable.length < 2 ? "选两到三个能阅读的会话" : readable.length > 3 ? "最多并排三个" : undefined} data-session-side-by-side><Button variant="secondary" size="compact" leadingIcon={IconColumns2} disabled={readable.length < 2 || readable.length > 3} onClick={() => { host.read(readable[0]); for (const session of readable.slice(1)) host.readAlso(session); stopPicking(); }}>{"并排阅读"}</Button></span>
      <span title={!readable.length ? "至少选一个能阅读的会话" : chosen.length < 2 ? "选两到三个会话" : chosen.length > 3 ? "最多对比三个" : undefined} data-session-compare-open><Button variant="secondary" size="compact" leadingIcon={IconScale} disabled={!readable.length || chosen.length < 2 || chosen.length > 3} onClick={() => { const first = readable[0]; host.read(first); host.compare(chosen.filter(session => session.key !== first.key).map(session => session.key)); stopPicking(); }}>{"对比"}</Button></span>
      <span data-session-move><Menu trigger={<Button variant="secondary" size="compact" leadingIcon={IconFolderPlus} onClick={() => {}}>{"移到分组"}</Button>} items={[
        ...names.map(name => ({ label: name, onSelect: () => { void each({ group: name }).then(stopPicking); } })),
        { label: "新建分组…", onSelect: () => { setGroupName(""); setNaming({ from: null, keys: chosen.map(session => session.key) }); } },
        { label: "移出分组", onSelect: () => { void each({ group: null }).then(stopPicking); } },
      ]} /></span>
      <span data-session-pin-picked><Button variant="secondary" size="compact" leadingIcon={IconPin} onClick={() => { void each({ pinned: !allPinned }).then(stopPicking); }}>{allPinned ? "取消置顶" : "置顶"}</Button></span>
      <IconButton icon={IconX} size="compact" label="取消选择" onClick={stopPicking} />
    </ActionBar>
    <Sheet open={Boolean(naming)} onOpenChange={open => { if (!open) setNaming(null); }} size="sm" title={naming?.from ? "重命名分组" : "新建分组"} footer={<div className="flex justify-end gap-2" data-session-group-sheet>
      <Button variant="tertiary" onClick={() => setNaming(null)}>{"取消"}</Button>
      <Button variant="primary" disabled={!groupName.trim()} onClick={() => { void saveName(); }}>{"保存"}</Button>
    </div>}><TextField label="分组名称" value={groupName} onChange={setGroupName} onCommit={() => { if (groupName.trim()) void saveName(); }} maxLength={40} /></Sheet>
    <SessionDetail selected={selected} model={model} onClose={() => setSelected(null)} />
    <SessionBloatSheet
      open={Boolean(bloatSessionKey)}
      onOpenChange={open => {
        if (!open) setBloatSessionKey(null);
      }}
      sessionKey={bloatSessionKey}
      onStartHandoff={(sk, title) => {
        const hit = contextHealth?.items.find(i => i.sessionKey === sk);
        const matched = matchProjectForCwd(projectSel.projects, hit?.cwd);
        const fallbackProj = projectSel.projects[0] ?? null;
        setHandoffTarget({
          projectId: matched?.id ?? fallbackProj?.id ?? null,
          projectName: matched?.name ?? hit?.projectName ?? fallbackProj?.name ?? null,
          sessionKey: sk,
          sessionTitle: title,
        });
      }}
    />
    <HandoffBundleSheet
      open={Boolean(handoffTarget)}
      onOpenChange={open => {
        if (!open) setHandoffTarget(null);
      }}
      projectId={handoffTarget?.projectId ?? null}
      projectName={handoffTarget?.projectName ?? null}
      sessionKey={handoffTarget?.sessionKey ?? null}
      sessionTitle={handoffTarget?.sessionTitle ?? null}
    />
    <PageAgentSurface page="sessions" />
  </div></SlideIn></ViewContent>;
}
