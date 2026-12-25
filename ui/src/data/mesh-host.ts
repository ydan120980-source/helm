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
  | { type: "actions"; items: SurfaceAction[] };

export interface FindingPayload {
  category?: string | null;
  file?: string | null;
  line?: number | null;
  observed?: string | null;
  expected?: string | null;
  suggestedFix?: string | null;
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

export interface MeshSnapshot {
  ok: true;
  mcpBinary: string;
  agents: AgentMcpStatus[];
  sessions: ReviewSession[];
  activities: MeshActivityEvent[];
  playbooks: PlaybookEntry[];
  playbooksDir: string;
  workspaceItems?: WorkspaceItem[];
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
