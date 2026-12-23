import { IconDots, IconFolderCode, IconPinFilled } from "@tabler/icons-react";
import { AgentAvatarStack, AgentConcentricSpinner, AgentMark, AgentShimmerText, AgentSubagentConnector, Badge, CheckMark, IconButton, Marquee, Menu, StackBar, TreeChevron, Value, ValueButton, type FoldColumn, type FoldGroup, type TaskAgentChip } from "@ui/kit";
import { projectNavigation, type SessionEstimate, type SessionGroup, type SessionParentRef, type SessionRow, type SessionsViewModel } from "@ui/data";
import { DetailAction, FolderAction, ProjectCopy, ResumeAction, SessionOpenWith } from "./actions";

export type SubagentDisplayMode = "nested" | "flat" | "parents";

// Name, last activity, Token, estimate, actions (owner 2026-11-02: the row keeps what tells sessions apart; path,
// model, ID and duration moved to the detail card). Heads and sessions share the columns, so every group lines up.
export const columns: FoldColumn[] = [
  { key: "what", span: 6 }, { key: "when", span: 1, align: "end" },
  { key: "tokens", span: 1, align: "end" }, { key: "cost", span: 2, align: "end" }, { key: "actions", span: 2, align: "end" },
];
const PREVIEW = 5;

export function Estimate({ value }: { value: SessionEstimate }) {
  return <Value value={value.lower === null ? null : value.text} unknown="未定价" />;
}

/** Picking sessions to act on together (UI-SESSIONS-MULTI-20261102.md). */
export interface SessionPicking { has(key: string): boolean; toggle(session: SessionRow): void }
function sessionCells({
  session, group, model, readable, onOpen, onDetail, onOpenParent, picking,
  nestedChild = false, isLastChild = false, parentRef = null, childCount = 0, childAgents = [], childrenOpen = false, onToggleChildren,
}: {
  session: SessionRow; group: SessionGroup; model: SessionsViewModel; readable: boolean;
  onOpen: () => void; onDetail: () => void; onOpenParent?: (parent: SessionParentRef) => void;
  picking: SessionPicking | null;
  nestedChild?: boolean; isLastChild?: boolean; parentRef?: SessionParentRef | null;
  childCount?: number; childAgents?: TaskAgentChip[]; childrenOpen?: boolean; onToggleChildren?: () => void;
}) {
  const view = model.sessionView(session, group);
  // A session without a name reads as its time under its project, and as its project in a list by time.
  const label = session.name || (group.kind === "project" ? view.time : session.project || view.time);
  const action = readable ? "阅读对话" : "查看明细";
  // A primary parent session that owns nested children never displays contradictory subagent labels.
  const isSub = Boolean(session.isSubagent || session.parentKey || session.parentId) && !(childCount > 0 && !nestedChild);
  const parentTitle = parentRef?.name || null;
  const subHint = parentTitle ? `来自「${parentTitle}」` : "来自父会话";
  const rowTooltip = (label === view.time ? view.timeTip : label + "\n" + view.timeTip) + (isSub ? "\n子 Agent · " + subHint : "");
  return {
    what: <span className="flex w-full min-w-0 items-center gap-2" data-session-time data-session-subagent={isSub ? "true" : undefined}>
      {picking ? <CheckMark checked={picking.has(session.key)} onChange={() => picking.toggle(session)} label={"选择 " + label} /> : null}
      {nestedChild ? <AgentSubagentConnector active={view.isRecent} isLast={isLastChild} /> : null}
      <span className="flex shrink-0 items-center gap-1.5" title={view.meta.name} data-session-agent>
        <AgentMark agent={session.agent} variant="icon" size={16} />
        {view.isRecent ? (
          <span title="活跃：最近 1 小时内有活动" aria-label="活跃：最近 1 小时内有活动" className="inline-flex shrink-0 items-center">
            <AgentConcentricSpinner size={12} tone="accent" />
          </span>
        ) : null}
      </span>
      {session.pinned ? <IconPinFilled size={12} className="shrink-0 text-muted-foreground" aria-label="已置顶" data-session-pinned /> : null}
      <span className="flex min-w-0 flex-1 flex-col gap-0.5 py-0.5" data-session-name>
        <span className="flex min-w-0 items-center gap-1.5">
          {isSub && !nestedChild ? <Badge tone="neutral">{"子 Agent"}</Badge> : null}
          <span className="min-w-0 flex-1 truncate text-caption font-medium text-foreground" title={rowTooltip}>
            <ValueButton onClick={onOpen} aria-label={(label === view.time ? view.timeLabel : label + "，" + view.timeLabel) + (isSub ? "，子 Agent，" + subHint : "") + "，" + (picking ? "选择" : action)}>
              <span className="block truncate">{label}</span>
            </ValueButton>
          </span>
          {view.isRecent && !nestedChild ? (
            <span className="ff-session-active-pill shrink-0">
              <AgentShimmerText text="活跃中" active className="text-micro font-medium" />
            </span>
          ) : null}
          {childCount > 0 && onToggleChildren ? (
            <span className="shrink-0" data-session-subagent-toggle={session.key}>
              <button
                type="button"
                className="ff-session-subagent-pill"
                data-open={childrenOpen ? "true" : undefined}
                onClick={event => {
                  event.stopPropagation();
                  onToggleChildren();
                }}
                aria-expanded={childrenOpen}
                aria-label={(childrenOpen ? "收起 " : "展开 ") + childCount + " 个子 Agent"}
              >
                {childAgents.length > 0 ? <AgentAvatarStack items={childAgents} size={16} max={3} decorative /> : null}
                <span className="text-micro font-medium tabular-nums">{childCount + " 子 Agent"}</span>
                <TreeChevron open={childrenOpen} />
              </button>
            </span>
          ) : null}
        </span>
        {isSub && !nestedChild && parentRef ? (
          parentRef.session && onOpenParent ? (
            <span className="min-w-0 max-w-full truncate text-micro text-muted-foreground" data-session-parent-ref title={subHint + " · 点击跳转父会话"}>
              <ValueButton onClick={() => onOpenParent(parentRef)} aria-label={"跳转到父会话 " + parentRef.name}>
                <span className="block truncate">{subHint}</span>
              </ValueButton>
            </span>
          ) : (
            <span className="min-w-0 max-w-full truncate text-micro text-muted-foreground" data-session-parent-ref title={subHint}>{subHint}</span>
          )
        ) : null}
      </span>
    </span>,
    when: label === view.time ? null : <span className="whitespace-nowrap text-caption tabular-nums text-muted-foreground" title={view.timeTip} data-session-ended>{view.ended}</span>,
    tokens: <span className="flex w-full min-w-0 flex-col items-end gap-1" title={view.tokenTitle} data-session-tokens>
      <span className="text-caption text-foreground"><Value value={view.tokens} /></span>
      <span className="w-full" title={view.proportionTitle}>
        <StackBar width="full" height={4} segments={[{ key: session.key, value: view.fraction, tone: "accent", label: view.proportionTitle }]} aria-label={view.proportionTitle} />
      </span>
    </span>,
    cost: <span className="text-caption text-foreground" title={view.costTip} data-session-cost><Estimate value={view.estimate} /></span>,
    actions: picking ? null : <span className="flex items-center gap-1" data-session-actions>
      <DetailAction onClick={onDetail} />
      <ResumeAction session={session} title={session.resumable ? "复制终端恢复命令" : view.reason} />
    </span>,
  };
}

/** One project as a fold group (a plain builder, not a hook): its head row, its first sessions, and the rest behind "展开其余". */
export function projectGroup({
  group, model, open, onOpenChange, drawer, onDrawer, readable, onOpen, onDetail, onOpenParent,
  picking, onRenameGroup, onDissolveGroup, subagentMode = "nested", expandedParents, onToggleParent, pinnedKey,
}: {
  group: SessionGroup; model: SessionsViewModel; open: boolean; onOpenChange: (open: boolean) => void;
  drawer: boolean; onDrawer: (open: boolean) => void; readable: (session: SessionRow) => boolean;
  onOpen: (session: SessionRow) => void; onDetail: (session: SessionRow) => void;
  onOpenParent?: (parent: SessionParentRef) => void;
  picking: SessionPicking | null;
  onRenameGroup: (name: string) => void; onDissolveGroup: (name: string) => void;
  subagentMode?: SubagentDisplayMode;
  expandedParents?: Set<string>;
  onToggleParent?: (parentKey: string) => void;
  pinnedKey?: string | null;
}): FoldGroup {
  const view = model.groupView(group);
  const byKeyInGroup = new Map(group.sessions.map(s => [s.key, s]));
  const childrenByParent = new Map<string, SessionRow[]>();
  const topLevel: SessionRow[] = [];

  const hasCycle = (startKey: string, candidateParent: string): boolean => {
    let cursor: string | null | undefined = candidateParent;
    for (let hop = 0; hop < 8 && cursor; hop++) {
      if (cursor === startKey) return true;
      cursor = byKeyInGroup.get(cursor)?.parentKey;
    }
    return false;
  };

  if (subagentMode === "parents") {
    for (const session of group.sessions) {
      if (!session.isSubagent && !session.parentKey) topLevel.push(session);
    }
  } else if (subagentMode === "nested") {
    for (const session of group.sessions) {
      if (session.parentKey && session.parentKey !== session.key && byKeyInGroup.has(session.parentKey) && !hasCycle(session.key, session.parentKey)) {
        let list = childrenByParent.get(session.parentKey);
        if (!list) childrenByParent.set(session.parentKey, list = []);
        list.push(session);
      } else {
        topLevel.push(session);
      }
    }
  } else {
    topLevel.push(...group.sessions);
  }

  const shownTop = drawer ? topLevel : topLevel.slice(0, PREVIEW);
  const rest = topLevel.length - PREVIEW;
  const nestedSubagentCount = [...childrenByParent.values()].reduce((sum, kids) => sum + kids.length, 0);
  const subagentCount = subagentMode === "nested"
    ? nestedSubagentCount
    : group.sessions.filter(s => s.isSubagent || s.parentKey || s.parentId).length;

  const visibleRows: { session: SessionRow; nestedChild: boolean; isLastChild: boolean; childCount: number; childAgents: TaskAgentChip[] }[] = [];
  if (open) {
    for (const session of shownTop) {
      const kids = subagentMode === "nested" ? (childrenByParent.get(session.key) ?? []) : [];
      const seenChildAgents = new Set<string>();
      const childAgents: TaskAgentChip[] = [];
      for (const kid of kids) {
        if (!seenChildAgents.has(kid.agent)) {
          seenChildAgents.add(kid.agent);
          childAgents.push({ id: kid.agent, agent: kid.agent, label: kid.agent });
        }
      }
      visibleRows.push({ session, nestedChild: false, isLastChild: false, childCount: kids.length, childAgents });
      if (kids.length > 0 && expandedParents?.has(session.key)) {
        kids.forEach((child, kidIdx) => {
          visibleRows.push({
            session: child,
            nestedChild: true,
            isLastChild: kidIdx === kids.length - 1,
            childCount: 0,
            childAgents: [],
          });
        });
      }
    }
  }

  return {
    key: group.id, label: group.name, open, onOpenChange, pinnedKey,
    attributes: { "data-session-group": group.id, "data-group-kind": group.kind, ...(group.unknown ? { "data-unknown": "" } : {}) },
    head: {
      what: <span className="flex min-w-0 items-center gap-2 pr-1">
        <span className="min-w-0 text-body font-semibold text-foreground" data-session-project><Marquee text={group.name} title={view.pathText} /></span>
        <span className="shrink-0 text-caption text-muted-foreground tabular-nums">
          {subagentCount > 0 && subagentMode === "nested"
            ? `${topLevel.length} 主会话 · ${subagentCount} 子 Agent`
            : `${topLevel.length} 会话`}
        </span>
        {view.activeCount ? (
          <span className="ff-session-active-pill shrink-0" data-session-active-count aria-label={view.activeCount + " 个活跃会话"}>
            <AgentConcentricSpinner size={12} tone="accent" />
            <AgentShimmerText text={view.activeCount + " 个活跃"} active className="text-micro font-medium tabular-nums" />
          </span>
        ) : null}
      </span>,
      tokens: <span className="text-caption text-foreground"><Value value={view.tokens} /></span>,
      cost: <span className="text-caption font-semibold text-foreground"><Estimate value={view.estimate} /></span>,
      actions: group.kind === "project" ? <span className="flex items-center gap-1" data-session-group-actions>
        {!group.unknown ? <IconButton icon={IconFolderCode} size="compact" label={"在项目页查看 " + group.name} onClick={() => {
          projectNavigation.focusProject({ cwd: group.cwd, name: group.name });
          window.appShell?.navigate("projects");
        }} /> : null}
        <FolderAction enabled={Boolean(group.cwd)} sessionKey={view.firstKey} kind="project" title={group.cwd ? "在文件资源管理器中打开项目目录：" + group.cwd : "工作目录未记录或来源未确认"} />
        <SessionOpenWith enabled={Boolean(group.cwd)} sessionKey={view.firstKey} targetKind="dir" kind="project" title={group.cwd ? "用本机编辑器打开项目目录：" + group.cwd : "工作目录未记录或来源未确认"} />
        <ProjectCopy cwd={group.cwd} />
      </span> : group.kind === "collection" && !group.unknown ? <span data-session-collection-actions><Menu trigger={<IconButton icon={IconDots} size="compact" label={group.name + " 分组操作"} onClick={() => {}} />} items={[
        { label: "重命名分组", onSelect: () => onRenameGroup(group.name) },
        { label: "解散分组", onSelect: () => onDissolveGroup(group.name) },
      ]} /></span> : null,
    },
    // AnimatePresence keeps the previous body during exit. Closed groups do
    // not need row view models or React elements until the person opens them.
    rows: visibleRows.map(({ session, nestedChild, isLastChild, childCount, childAgents }) => ({
      key: session.key,
      onOpen: () => picking ? picking.toggle(session) : onOpen(session),
      attributes: {
        "data-session": session.key,
        ...(nestedChild ? { "data-session-nested-child": "true" } : {}),
      },
      cells: sessionCells({
        session, group, model,
        readable: readable(session),
        onOpen: () => picking ? picking.toggle(session) : onOpen(session),
        onDetail: () => onDetail(session),
        onOpenParent,
        picking,
        nestedChild,
        isLastChild,
        parentRef: model.parentOf(session),
        childCount,
        childAgents,
        childrenOpen: Boolean(expandedParents?.has(session.key)),
        onToggleChildren: childCount > 0 && onToggleParent ? () => onToggleParent(session.key) : undefined,
      }),
    })),
    footer: rest > 0 ? <span className="text-caption text-muted-foreground" data-session-more data-open={drawer}>
      <ValueButton onClick={() => onDrawer(!drawer)}>{drawer ? "收起" : "展开其余 " + rest + " 个会话"}</ValueButton>
    </span> : undefined,
  };
}
