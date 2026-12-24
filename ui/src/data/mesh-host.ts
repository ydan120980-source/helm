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
  | "open"
  | "awaiting_fix"
  | "awaiting_reverify"
  | "signed_off"
  | "escalated";
export type SignoffVerdict = "go" | "conditional_go" | "no_go";

export interface AgentMcpStatus {
  agent: string;
  label: string;
  scope: "user" | "project";
  installed: boolean;
  mcpConnected: boolean;
  hookSupported: boolean;
  hookConnected: boolean;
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
  orphanCargo: {
    count: number;
    bytes: number;
  };
  visualRubric: {
    markdown: string;
    domProbeJs: string;
  };
}
