import { useRef, useSyncExternalStore } from "react";
import type { PerfView, Session, SessionDay, SessionLabels, SessionList, SessionSelection, SessionSummary, NullableNumber, Transcript, TranscriptFacts, TranscriptSearch, TranscriptPart, TranscriptPartRequest, TranscriptFind } from "./types";
export type SessionRange = "today" | "7" | "30" | "all";
export type SessionSort = "cost" | "tokens" | "recent";
export type SessionGrouping = "project" | "time" | "collection";
export interface SessionsViewState { list: SessionList | null; agent: string; range: SessionRange; sort: SessionSort; query: string; group?: SessionGrouping; labels?: SessionLabels }
export interface SessionTotals { total: number; records: number; cost: NullableNumber; upper: NullableNumber; savings: NullableNumber; priced: number }
export interface SessionRow extends Session { totals: SessionTotals; name: string | null; pinned: boolean; group?: string | null }
export interface SessionGroup { id: string; kind: "project" | "time" | "pinned" | "collection"; cwd: string | null; name: string; unknown: boolean; sessions: SessionRow[]; total: number; cost: NullableNumber; upper: NullableNumber; coverage: NullableNumber; latest: string }
export interface SessionEstimate { text: string; lower: NullableNumber; upper: NullableNumber; partial: boolean }
export interface SessionView { meta: { name: string }; models: string[]; coverage: NullableNumber; reason: string; isRecent: boolean; ratio: number; fraction: number; badge: string; timeTip: string; costTip: string; time: string; ended: string; timeLabel: string; duration: string; tokens: string; tokenTitle: string; proportionTitle: string; estimate: SessionEstimate }
export interface SessionGroupView { firstKey?: string; activeCount: number; pathText: string; tokens: string | null; estimate: SessionEstimate }
export interface SessionPart { value: NullableNumber; partial: boolean }
export interface SessionBreakdown { days: SessionDay[]; inputUncached: SessionPart; output: SessionPart; cacheRead: SessionPart; cacheWrite: SessionPart; reasoning: SessionPart }
export type SessionDuration = { unit: "s" | "m"; value: number } | { unit: "h"; hours: number; minutes: number } | { unit: "d"; days: number; hours: number };
export interface SessionModelDetail { key: string; provider: string; model: string; rawModel: string; tokens: string; records: string; output: string | null; cacheRate: string | null; estimate: SessionEstimate; perf: PerfView | null }
export interface SessionInspector extends SessionView { parts: SessionBreakdown; rate: NullableNumber; totals: SessionTotals; perf?: PerfView | null; modelDetails?: SessionModelDetail[]; project: string; metadata: string; coverageText: string; rateText: string | null; rangeLabel: string; partsRows: { key: string; label: string; note: string; part: SessionPart; text: string }[]; days: (SessionDay & { tokens: string; estimate: SessionEstimate })[] }
export interface SessionsSummaryView { list: SessionGroup[]; sessions: number; cost: NullableNumber; upper: NullableNumber; total: number; label: string; start: string; end: string; missing: number; coverage: NullableNumber; tokens: string; agent: string; estimate: SessionEstimate }
export interface SessionParentRef { key: string | null; id: string | null; name: string; session: SessionRow | null }
export interface SessionsViewModel {
 sessionName(session: Session): string | null; pinned(session: Session): boolean; collections(): { name: string; count: number }[];
 parentOf(session: Session): SessionParentRef | null; childrenOf(sessionKey: string): SessionRow[];
 demoList(): SessionList; within(session: Session, start: string, end: string): SessionTotals | null; format(time: string, withDate: boolean): string; span(session: Session): string;
 durationParts(ms: number): SessionDuration; durationText(start: string | null, end: string | null): string; durationBadge(start: string | null, end: string | null): string;
 breakdown(session: Session): SessionBreakdown; cacheRate(parts: SessionBreakdown): NullableNumber; tokenTip(session: SessionRow): string; groups(): SessionGroup[]; groupFor(key: string): SessionGroup | null;
 agentSummary(sessions: Session[]): string; groupModelsSummary(sessions: Session[]): string; short(value: NullableNumber | undefined): string; timezone(): string; today(): string; rangeStart(): string;
 fieldText(part: SessionPart, format?: (value: number) => string): string; shortId(id: string | null): string; displayModel(model: string): string; recent(session: Session): boolean;
 costValue(lower: NullableNumber, upper: NullableNumber, coverage: NullableNumber): SessionEstimate; pageSummary(): SessionsSummaryView; sessionView(session: SessionRow, group: SessionGroup): SessionView; groupView(group: SessionGroup): SessionGroupView; inspectorView(session: SessionRow, group: SessionGroup): SessionInspector;
}
export interface SessionsModel { create(state: SessionsViewState, globals: Window, options?: { now?: () => number; escape?: (value: unknown) => string }): SessionsViewModel }
export interface SessionsDrill { agent: string; range: string; query?: string | null; seq: number }
export interface SessionReading { key: string; slot: number; agent: string; name: string | null; project: string | null; start: string; end: string; find: string | null; file: string | null; itemIndex?: number | null; turn?: number | null }
export interface SessionFileHit { key: string; exact: boolean; path: string; added: number; removed: number; calls: number }
export interface SessionFileHistory { schemaVersion: "TranscriptFileHistoryV1"; results: SessionFileHit[]; searched: number; total: number; next: number | null }
export interface SessionsHost { holdAll(): () => void; fileHistory(request: { key: string; path: string; offset: number }): Promise<SessionFileHistory>; wantRecent(): void; recentFailed(): boolean; read(session: (Session & { name?: string | null; find?: string | null; file?: string | null; itemIndex?: number | null; turn?: number | null }) | null): void; readAlso(session: Session & { name?: string | null; file?: string | null }): void; readInSlot(slot: number, session: Session & { name?: string | null; file?: string | null }): void; closePane(key: string): void; compare(keys: string[] | null): void; facts(key: string): Promise<TranscriptFacts>; renameGroup(from: string, to: string | null): Promise<void>; readable(agent: string): boolean; position(key: string, turn: number): Promise<void>; transcript(key: string, previous?: Transcript): Promise<Transcript>; stamp(key: string): Promise<{ stamp: string }>; search(request: { query: string; range: string; agent: string; offset: number }): Promise<TranscriptSearch>; part(key: string, request: TranscriptPartRequest): Promise<TranscriptPart>; find(key: string, request: { stamp: string; query: string }): Promise<TranscriptFind>; copyTurns(key: string, request: { stamp: string; from: number; to: number; plain?: boolean }): Promise<boolean>; exportMarkdown(key: string, request: { stamp: string; from: number; to: number; name: string }): Promise<boolean>; openLink(url: string): Promise<boolean>; labels(): SessionLabels; label(key: string, patch: { alias?: string | null; pinned?: boolean; group?: string | null }): Promise<boolean>; get(): { list: SessionList | null; listRange?: SessionRange | null; range?: SessionRange; error: boolean; loading: boolean; stale: boolean; drill: SessionsDrill | null; labels: SessionLabels; reading: SessionReading | null; also: SessionReading[]; compare: string[] | null; all: SessionList | null }; drillDown(agent?: string, range?: string, query?: string | null): void; list(): SessionList | null; load(range?: SessionRange): Promise<void>; ensure(range?: SessionRange): Promise<void>; reloadAll?: () => Promise<void>; recent(): SessionList | null; loadRecent(): Promise<void>; summary(date?: string, model?: string): SessionSummary | null; count(selection?: SessionSelection): number | null; snapshotOnly: boolean; copyText(text: string, kind?: "project" | "id" | "inspector"): Promise<boolean>; copyResume(key: string): Promise<boolean>; openFolder(key: string, kind?: "row" | "project" | "inspector"): Promise<boolean>; trimMemory?(): void }
// The pre-migration reader (sessions-host.js) other pages and widgets still use.
export interface SessionsUi { drillDown(agent?: string, range?: string, query?: string | null): void; readonly loaded: boolean; reload(): Promise<void>; list(): SessionList | null; count(selection?: SessionSelection): number | null }
declare global { interface Window { sessionsHost: SessionsHost; sessionsUi?: SessionsUi; sessionsModel: SessionsModel } }
let revision = 0;
let wired = false;
const listeners = new Set<() => void>();
const events = ["sessions-change", "source-catalog"];
function changed() { revision++; for (const listener of listeners) listener(); }
function ensureWired() {
  if (wired) return;
  wired = true;
  for (const name of events) window.addEventListener(name, changed);
}
function subscribe(listener: () => void) {
  ensureWired();
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
const noopSubscribe = () => () => {};
export function useSessionsHost(active = true) {
  ensureWired();
  const frozen = useRef<number | null>(null);
  useSyncExternalStore(
    active ? subscribe : noopSubscribe,
    () => {
      if (active) {
        frozen.current = revision;
        return revision;
      }
      return frozen.current ?? (frozen.current = revision);
    },
  );
  return window.sessionsHost;
}
export function createSessionsModel(state:SessionsViewState){return window.sessionsModel.create(state,window);}
// The original session model column disappears at this viewport breakpoint.
export function useSessionNarrow(){return useSyncExternalStore(listener=>{const media=matchMedia("(max-width: 700px)");media.addEventListener("change",listener);return ()=>media.removeEventListener("change",listener);},()=>matchMedia("(max-width: 700px)").matches);}
