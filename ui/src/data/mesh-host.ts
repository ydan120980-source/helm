export type ReviewProfile = "fast" | "frontend" | "backend" | "release" | "custom";
export type ReviewSeverity = "P0" | "P1" | "P2" | "P3";
export type FindingStatus =
  | "open"
  | "fixed_pending_verify"
  | "verified_closed"
  | "reopened"
  | "disputed"
  | "wontfix";
export type ReviewSessionStatus =
  | "waiting_for_agent"
  | "in_progress"
  | "open"
  | "awaiting_fix"
  | "awaiting_reverify"
  | "signed_off"
  | "escalated"
  | "cancelled";
export type SignoffVerdict = "go" | "conditional_go" | "no_go";

export type SurfacePageId =
  | "projects.board"
  | "projects.governance"
  | "projects.storage"
  | "projects.overview"
  | "projects.git"
  | "projects.github"
  | "projects.budget"
  | "overview"
  | "stats"
  | "sessions"
  | "sources"
  | "settings";

export type SurfaceSlot = "top" | "main" | "aside";

export type WorkspaceItemKind =
  | "finding"
  | "plan"
  | "decision"
  | "consensus"
  | "todo"
  | "custom_block";

export type WorkspaceItemStatus =
  | "active"
  | "pending_human"
  | "approved"
  | "deferred"
  | "rejected"
  | "resolved"
  | "completed"
  | "cancelled"
  | "archived";

export type WorkspacePriority = "p0" | "p1" | "p2" | "p3" | "info";

export interface PlanStepItem {
  id: string;
  title: string;
  done: boolean;
  note?: string | null;
  ownerAgent?: string | null;
}

export interface DecisionOption {
  id: string;
  label: string;
  summary?: string | null;
  recommended?: boolean;
}

export interface ConsensusToken {
  name: string;
  value: string;
  previewKind: "color" | "font" | "radius" | "motion" | "spacing" | "text" | string;
  note?: string | null;
}

export interface ChecklistItem {
  id: string;
  text: string;
  done: boolean;
}

export interface MetricDatum {
  label: string;
  value: string;
  delta?: string | null;
  tone?: "neutral" | "ok" | "warn" | "error" | "accent" | string | null;
}

export interface KvRow {
  key: string;
  value: string;
  mono?: boolean;
  file?: string | null;
  line?: number | null;
}

export interface ListItemDatum {
  title: string;
  subtitle?: string | null;
  meta?: string | null;
  badge?: string | null;
  tone?: "neutral" | "ok" | "warn" | "error" | "accent" | string | null;
  file?: string | null;
  line?: number | null;
}

export interface StepDatum {
  label: string;
  status: "done" | "active" | "pending" | "fail" | string;
  detail?: string | null;
}

export interface ComparisonRow {
  label: string;
  left: string;
  right: string;
  tone?: string | null;
}

export interface ProgressItemDatum {
  label: string;
  valueLabel?: string | null;
  percent: number;
  tone?: "neutral" | "ok" | "warn" | "error" | "accent" | string | null;
  detail?: string | null;
}

export interface SurfaceAction {
  label: string;
  intent:
    | "copy_text"
    | "open_file"
    | "navigate_page"
    | "resolve_item"
    | "dismiss_item"
    | "run_governance_tier"
    | "open_storage_cleanup"
    | "open_style_panel"
    | "refresh_view"
    | "build_handoff"
    | "add_lesson"
    | "open_agent_terminal"
    | string;
  value?: string | null;
  line?: number | null;
  variant?: "primary" | "secondary" | "ghost" | string | null;
}

export type SurfaceBlock =
  | { type: "metrics"; title?: string | null; items: MetricDatum[] }
  | { type: "kv"; title?: string | null; rows: KvRow[] }
  | { type: "list"; title?: string | null; items: ListItemDatum[] }
  | { type: "steps"; title?: string | null; steps: StepDatum[] }
  | { type: "swatches"; title?: string | null; tokens: ConsensusToken[] }
  | { type: "comparison"; title?: string | null; leftLabel: string; rightLabel: string; rows: ComparisonRow[] }
  | { type: "markdown"; title?: string | null; content: string }
  | { type: "progress_list"; title?: string | null; items: ProgressItemDatum[] }
  | { type: "callout"; title?: string | null; body: string; tone?: string | null }
  | { type: "actions"; items: SurfaceAction[] };

export interface FindingPayload {
  category?: string | null;
  file?: string | null;
  line?: number | null;
  observed?: string | null;
  expected?: string | null;
  suggestedFix?: string | null;
  selector?: string | null;
  componentStack?: string[];
  viewport?: string | null;
  beforeAfterRef?: string | null;
  animationTimestampMs?: number | null;
  playbackRate?: number | null;
  promotedLessonId?: string | null;
}

export interface PlanPayload {
  goal?: string | null;
  steps: PlanStepItem[];
}

export interface DecisionPayload {
  question?: string | null;
  context?: string | null;
  options: DecisionOption[];
  chosenOptionId?: string | null;
  userNote?: string | null;
  decidedAt?: string | null;
}

export interface ConsensusPayload {
  domain?: string | null;
  rules: string[];
  tokens: ConsensusToken[];
  rationale?: string | null;
}

export interface TodoPayload {
  checklist: ChecklistItem[];
  blockedBy?: string | null;
  handoffNote?: string | null;
}

export interface WorkspaceItem {
  id: string;
  projectId: string;
  projectName?: string | null;
  worktreeId?: string | null;
  targetPage: SurfacePageId;
  slot: SurfaceSlot;
  kind: WorkspaceItemKind;
  title: string;
  summary?: string | null;
  status: WorkspaceItemStatus;
  priority: WorkspacePriority;
  sourceAgent: string;
  sessionRef?: string | null;
  tags: string[];
  pinned: boolean;
  order: number;
  finding?: FindingPayload | null;
  plan?: PlanPayload | null;
  decision?: DecisionPayload | null;
  consensus?: ConsensusPayload | null;
  todo?: TodoPayload | null;
  blocks: SurfaceBlock[];
  createdAt: string;
  updatedAt: string;
}

export type StyleMode = "native" | "custom";
export type StyleDensity = "comfortable" | "compact";
export type StyleRadius = "native" | "crisp" | "soft";
export type StyleSurface = "native" | "hairline";
export type CustomBlockPresentation = "native_hairline" | "native_card" | "minimal_inline";

export interface StyleProfile {
  mode: StyleMode;
  accent: string;
  density: StyleDensity;
  radius: StyleRadius;
  surfaceStyle: StyleSurface;
  customBlockStyle: CustomBlockPresentation;
  label?: string | null;
  updatedAt?: string | null;
}

export interface StyleProposal {
  id: string;
  projectId?: string | null;
  title: string;
  rationale?: string | null;
  sourceAgent: string;
  profile: StyleProfile;
  status: "pending" | "applied" | "dismissed";
  createdAt: string;
}

export interface StyleConfigState {
  global: StyleProfile;
  projects: Record<string, StyleProfile>;
  proposals: StyleProposal[];
}

export type McpConfigFormat =
  | "json_mcp_servers"
  | "json_mcp_servers_stdio"
  | "json_copilot_local"
  | "json_mcp_local"
  | "json_nested_mcp_servers"
  | "toml_codex"
  | "yaml_continue_dropin"
  | "manual_only";

export type McpHealth =
  | "connected"
  | "stale_path"
  | "shadow_config"
  | "disconnected"
  | "manual";

export interface AgentMcpStatus {
  agent: string;
  label: string;
  scope: "user" | "project";
  installed: boolean;
  mcpConnected: boolean;
  health?: McpHealth;
  healthDetail?: string | null;
  shadowConfigPath?: string | null;
  format?: McpConfigFormat;
  customPath?: boolean;
  customAgent?: boolean;
  hookSupported: boolean;
  hookConnected: boolean;
  hookLabel?: string | null;
  hookConfigPath?: string | null;
  canAutoConnect: boolean;
  configPath?: string | null;
  manualSnippet: string;
  note: string;
}

export interface DomAuditMetrics {
  docOverflowX: number;
  offscreenCount: number;
  clippedCount: number;
  layoutTransitionCount: number;
  tinyTextCount: number;
  smallTargetCount: number;
  brokenImageCount: number;
  overlapCount: number;
  nonTabularNumCount: number;
  viewport?: string | null;
  theme?: string | null;
}

export interface ReviewFinding {
  id: string;
  severity: ReviewSeverity;
  dimension: string;
  file?: string | null;
  line?: number | null;
  viewport?: string | null;
  theme?: string | null;
  title: string;
  observed: string;
  expected: string;
  acceptance?: string | null;
  screenshotPath?: string | null;
  status: FindingStatus;
  isRegression?: boolean;
  disputeReason?: string | null;
  rootCauseFix?: string | null;
  siblingSweep?: string | null;
  guardAdded?: string | null;
}

export interface FixReceiptItem {
  findingId: string;
  disposition: string;
  summary: string;
  siblingSweep?: string | null;
  guardAdded?: string | null;
  evidence?: string | null;
}

export interface ReviewRound {
  round: number;
  openedAt: string;
  submittedAt?: string | null;
  reviewerAgent?: string | null;
  subjectSha?: string | null;
  dirtyFingerprint: string;
  findings: ReviewFinding[];
  verifiedScope: string[];
  unverifiedScope: string[];
  domAudits: DomAuditMetrics[];
  screenshots: string[];
  receipts: FixReceiptItem[];
  summary?: string | null;
}

export interface ReviewSignoffRecord {
  verdict: SignoffVerdict;
  signedAt: string;
  signedBy?: string | null;
  summary: string;
  unverifiedScope: string[];
  subjectSha?: string | null;
  dirtyFingerprint: string;
}

export interface ReviewCounts {
  p0: number;
  p1: number;
  p2: number;
  p3: number;
  openBlocking: number;
  reopened: number;
  regression: number;
  verifiedClosed: number;
}

export interface ReviewSession {
  sessionId: string;
  projectId: string;
  projectName: string;
  worktreeId: string;
  worktreePath: string;
  branch?: string | null;
  profile: ReviewProfile;
  playbookId: string;
  title: string;
  goal: string;
  status: ReviewSessionStatus;
  currentRound: number;
  maxRounds: number;
  subjectSha?: string | null;
  dirtyFingerprint: string;
  stale?: boolean;
  escalationReason?: string | null;
  signoff?: ReviewSignoffRecord | null;
  counts: ReviewCounts;
  rounds: ReviewRound[];
  createdAt: string;
  updatedAt: string;
}

export interface MeshActivityEvent {
  id: string;
  timestamp: string;
  source: string;
  agent: string;
  action: string;
  summary: string;
  projectId?: string | null;
  sessionId?: string | null;
  tone?: string | null;
}

export interface PlaybookEntry {
  id: string;
  title: string;
  category: "review" | "visual" | "cleanup" | "workflow" | string;
  description: string;
  builtin: boolean;
  mcpUri: string;
  tags: string[];
  author?: string | null;
  sourceUrl?: string | null;
  filePath?: string | null;
  content: string;
}

export interface McpDirective {
  title: string;
  shortPrompt: string;
  sessionId?: string | null;
  playbookUri: string;
}

export interface ScorecardInput {
  outcomeImpact: number;
  projectValue: number;
  verificationConfidence: number;
  contextCompleteness: number;
  boundaryRisk: number;
  reversibility: number;
  scopeBreadth: number;
}

export interface ScorecardEvaluation {
  mode: "lite" | "standard" | "full" | string;
  allowCodeEdits: boolean;
  requiresIndependentReviewer: boolean;
  requiresRollbackPlan: boolean;
  recommendedProfile: ReviewProfile;
  blockers: string[];
  recommendations: string[];
}

export interface BuiltinSkillSummary {
  id: string;
  title: string;
  summary: string;
  mcpUri: string;
  sha256: string;
}

export type SkillFileStatus = "missing" | "synced" | "outdated" | "modified_locally";

export interface SkillTargetFileState {
  id: string;
  title: string;
  status: SkillFileStatus;
  path: string;
}

export interface SkillSyncTarget {
  targetId: string;
  label: string;
  agentIds: string[];
  skillsDir: string;
  detected: boolean;
  sharedNamespace: boolean;
  syncedCount: number;
  outdatedCount: number;
  missingCount: number;
  modifiedCount: number;
  skills: SkillTargetFileState[];
}

export interface SkillSyncReport {
  targetId: string;
  skillsDir: string;
  written: string[];
  unchanged: string[];
  skippedModified: string[];
  backups: string[];
  errors: string[];
}

export interface CliShimStatus {
  installed: boolean;
  upToDate: boolean;
  shimPath: string;
  binDir: string;
  binaryPath: string;
  directCommand: string;
}

export type ViewScope = "global" | "project";

export type ViewMount =
  | { kind: "page_slot"; page: SurfacePageId; slot: SurfaceSlot }
  | { kind: "standalone_tab" };

export type ViewRefreshMode = "manual" | "on_focus" | "interval";

export interface ViewRefreshPolicy {
  mode: ViewRefreshMode;
  intervalSec?: number | null;
}

export type ViewDataSourceKind =
  | "projects_summary"
  | "git_worktrees"
  | "governance_status"
  | "workspace_items"
  | "context_health"
  | "recent_sessions"
  | "quota_summary"
  | "usage_window"
  | "lessons"
  | "perf_evidence";

export interface ViewDataBinding {
  id: string;
  source: ViewDataSourceKind;
  title?: string | null;
  limit?: number | null;
  scopeProjectId?: string | null;
}

export interface CustomViewSpec {
  id: string;
  title: string;
  description?: string | null;
  icon: string;
  scope: ViewScope;
  projectId?: string | null;
  sourceAgent: string;
  pinned: boolean;
  pendingConfirm: boolean;
  imported: boolean;
  untrusted: boolean;
  mount: ViewMount;
  refresh: ViewRefreshPolicy;
  dataSources: ViewDataBinding[];
  blocks: SurfaceBlock[];
  createdAt: string;
  updatedAt: string;
}

export interface ResolvedCustomView {
  view: CustomViewSpec;
  resolvedAt: string;
  resolvedBlocks: SurfaceBlock[];
  bindingData: Record<string, unknown>;
}

export type ContextHealthLevel = "healthy" | "watch" | "compact_soon" | "critical" | "unknown";

export interface ContextHealthItem {
  sessionKey: string;
  agent: string;
  sessionId?: string | null;
  title: string;
  cwd?: string | null;
  projectName?: string | null;
  model?: string | null;
  updatedAt: string;
  turnCount: number;
  latestContextTokens?: number | null;
  contextWindowLimit?: number | null;
  occupancyPct?: number | null;
  cacheHitRatio?: number | null;
  cacheDropAlert: boolean;
  cacheDropDetail?: string | null;
  level: ContextHealthLevel;
}

export interface ContextHealthSummary {
  hours: number;
  totalSessions: number;
  criticalCount: number;
  compactSoonCount: number;
  watchCount: number;
  cacheDropCount: number;
  items: ContextHealthItem[];
}

export interface BloatCategoryStat {
  category: string;
  label: string;
  chars: number;
  pct: number;
  itemCount: number;
}

export interface HeavyTurnEntry {
  index: number;
  category: string;
  label: string;
  summary: string;
  chars: number;
  pct: number;
}

export interface SessionBloatReport {
  sessionKey: string;
  agent: string;
  title: string;
  model?: string | null;
  transcriptAvailable: boolean;
  totalChars: number;
  categories: BloatCategoryStat[];
  topHeavy: HeavyTurnEntry[];
  fallbackNote?: string | null;
}

export interface HandoffSections {
  includeContract: boolean;
  includeDecisions: boolean;
  includePlansAndFindings: boolean;
  includeWorktreeDiff: boolean;
  includeLessons: boolean;
  includeSessionSummary: boolean;
}

export interface HandoffCounts {
  hasContract: boolean;
  decisions: number;
  pendingDecisions: number;
  plansAndTodos: number;
  openFindings: number;
  consensusRules: number;
  dirtyFiles: number;
  lessons: number;
  hasSessionSummary: boolean;
}

export interface HandoffBundle {
  projectId: string;
  projectName: string;
  projectRoot: string;
  worktreeId: string;
  branch?: string | null;
  headSha?: string | null;
  targetAgent?: string | null;
  generatedAt: string;
  sections: HandoffSections;
  counts: HandoffCounts;
  charCount: number;
  estimatedTokens: number;
  markdown: string;
  writtenPath?: string | null;
}

export type LessonScope = "project" | "global";
export type LessonCategory = "ui" | "motion" | "backend" | "context" | "workflow";

export interface LessonEntry {
  id: string;
  scope: LessonScope;
  projectId?: string | null;
  category: LessonCategory;
  triggerPaths: string[];
  symptom: string;
  rule: string;
  sourceAgent?: string | null;
  sourceSession?: string | null;
  hitCount: number;
  createdAt: string;
  updatedAt: string;
}

export type VisualGateMode = "advisory" | "blocking";

export interface VisualGatePolicy {
  mode: VisualGateMode;
  stopHookEnabled: boolean;
  autoRecordLesson: boolean;
  disabledRules: string[];
  ignorePaths: string[];
  updatedAt?: string | null;
}

export interface VisualRedlineRuleMeta {
  id: string;
  title: string;
  category: string;
  blockingByDefault: boolean;
  summary: string;
}

export type CompareViewportPreset = "desktop_1440" | "laptop_1280" | "mobile_390" | "fluid";
export type CompareLayoutMode = "split" | "curtain" | "single";

export interface CompareSessionSpec {
  id: string;
  projectId: string;
  title: string;
  beforeLabel: string;
  afterLabel: string;
  beforeUrl?: string | null;
  afterUrl?: string | null;
  viewportPreset: CompareViewportPreset;
  layoutMode: CompareLayoutMode;
  playbackRate: number;
  syncScroll: boolean;
  syncClick: boolean;
  sourceAgent: string;
  createdAt: string;
  updatedAt: string;
}

export interface PreparedCompareBridge {
  origin: string;
  beforeOrigin?: string;
  afterOrigin?: string;
  beforeIframeUrl: string;
  afterIframeUrl: string;
  beforeMode: string;
  afterMode: string;
}

export interface VisualAnnotationResult {
  finding: WorkspaceItem;
  lesson?: LessonEntry | null;
  agentPrompt: string;
}

export interface LiveDomAuditReport {
  viewport: string;
  docOverflowX: number;
  clipped: number;
  layoutTransitions: number;
  smallTargets: number;
  brokenImages: number;
  samples: string[];
}

export type PerfDomain = "frontend" | "backend" | "fullstack";
export type PerfPhase = "before" | "after" | "baseline" | "spot";
export type PerfProvenance = "measured" | "agent_reported" | "synthetic";
export type MemoryLeakVerdict = "stable" | "watch" | "leaking" | "unknown";
export type PerfEvidenceVerdict =
  | "verified_faster"
  | "mixed"
  | "regressed"
  | "insufficient_evidence";

export interface PerfHotspot {
  name: string;
  kind: string;
  location?: string | null;
  count?: number | null;
  avgMs?: number | null;
  maxMs?: number | null;
  impactSummary: string;
}

export interface MemorySamplePoint {
  elapsedSec: number;
  rssMb: number;
}

export interface FrontendPerfMetrics {
  avgFps?: number | null;
  p5Fps?: number | null;
  droppedFrames?: number | null;
  longTaskCount?: number | null;
  maxLongTaskMs?: number | null;
  totalBlockingTimeMs?: number | null;
  clsScore?: number | null;
  inpMs?: number | null;
  domMutationsPerSec?: number | null;
  jsHeapMb?: number | null;
  jsHeapDeltaMb?: number | null;
}

export interface BackendPerfMetrics {
  targetLabel?: string | null;
  sampleCount?: number | null;
  p50Ms?: number | null;
  p95Ms?: number | null;
  p99Ms?: number | null;
  maxMs?: number | null;
  errorRatePct?: number | null;
  throughputRps?: number | null;
  payloadBytes?: number | null;
  dbQueryCount?: number | null;
  nPlusOneCount?: number | null;
  ioWaitMs?: number | null;
}

export interface MemoryAutopsySummary {
  sampleCount: number;
  durationSec: number;
  startMb: number;
  endMb: number;
  peakMb: number;
  slopeMbPerHour?: number | null;
  verdict: MemoryLeakVerdict;
  summary: string;
}

export interface PerfAutopsyRun {
  id: string;
  projectId: string;
  groupKey: string;
  title: string;
  domain: PerfDomain;
  phase: PerfPhase;
  provenance: PerfProvenance;
  branch?: string | null;
  commitSha?: string | null;
  sourceAgent: string;
  urlOrCommand?: string | null;
  notes?: string | null;
  frontend?: FrontendPerfMetrics | null;
  backend?: BackendPerfMetrics | null;
  memorySamples: MemorySamplePoint[];
  memorySummary?: MemoryAutopsySummary | null;
  hotspots: PerfHotspot[];
  createdAt: string;
  updatedAt: string;
}

export interface RecordPerfAutopsyInput {
  id?: string | null;
  projectId: string;
  groupKey?: string | null;
  title?: string | null;
  domain?: PerfDomain;
  phase?: PerfPhase;
  provenance?: PerfProvenance;
  branch?: string | null;
  commitSha?: string | null;
  sourceAgent?: string | null;
  urlOrCommand?: string | null;
  notes?: string | null;
  frontend?: FrontendPerfMetrics | null;
  backend?: BackendPerfMetrics | null;
  memorySamples?: MemorySamplePoint[];
  hotspots?: PerfHotspot[];
}

export interface PerfMetricDelta {
  id: string;
  label: string;
  unit: string;
  before?: number | null;
  after?: number | null;
  deltaPct?: number | null;
  lowerIsBetter: boolean;
  status: "improved" | "regressed" | "neutral" | "unknown" | string;
}

export interface AntiBluffFlag {
  id: string;
  severity: "critical" | "warn" | "info" | string;
  title: string;
  detail: string;
}

export interface PerfEvidenceCard {
  groupKey: string;
  projectId: string;
  title: string;
  domain: PerfDomain;
  verdict: PerfEvidenceVerdict;
  headline: string;
  plainSummary: string;
  beforeRunId?: string | null;
  afterRunId?: string | null;
  beforeProvenance?: PerfProvenance | null;
  afterProvenance?: PerfProvenance | null;
  deltas: PerfMetricDelta[];
  antiBluffFlags: AntiBluffFlag[];
  memorySummary?: MemoryAutopsySummary | null;
  topHotspots: PerfHotspot[];
  agentFixPrompt: string;
  updatedAt: string;
}

export interface PerfDispatchResult {
  finding: WorkspaceItem;
  lesson?: LessonEntry | null;
  agentPrompt: string;
}

export interface MeshSnapshot {
  ok: true;
  mcpBinary: string;
  agents: AgentMcpStatus[];
  builtinSkills?: BuiltinSkillSummary[];
  skillTargets?: SkillSyncTarget[];
  cliShim?: CliShimStatus;
  sessions: ReviewSession[];
  activities: MeshActivityEvent[];
  playbooks: PlaybookEntry[];
  playbooksDir: string;
  workspaceItems?: WorkspaceItem[];
  customViews?: ResolvedCustomView[];
  projectViewTemplates?: CustomViewSpec[];
  lessons?: LessonEntry[];
  compareSessions?: CompareSessionSpec[];
  visualGatePolicy?: VisualGatePolicy;
  visualGateRules?: VisualRedlineRuleMeta[];
  perfRuns?: PerfAutopsyRun[];
  perfEvidenceCards?: PerfEvidenceCard[];
  contextHealth?: ContextHealthSummary;
  styleConfig?: StyleConfigState;
  revision?: string;
  customSurfaceSchema?: string;
  orphanCargo: {
    count: number;
    bytes: number;
  };
  visualRubric: {
    markdown: string;
    domProbeJs: string;
  };
}
