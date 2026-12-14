const dots: Record<string, string> = {
  codex: "bg-agent-codex", claude: "bg-agent-claude", opencode: "bg-agent-opencode", workbuddy: "bg-agent-workbuddy", mimo: "bg-agent-mimo",
  gemini: "bg-agent-gemini", cursor: "bg-agent-cursor", zcode: "bg-agent-zcode", deepseek: "bg-agent-deepseek", antigravity: "bg-agent-antigravity",
  copilot: "bg-agent-copilot", cline: "bg-agent-cline", pi: "bg-agent-pi", "continue": "bg-agent-continue", kilo: "bg-agent-kilo", qwen: "bg-agent-qwen", kimi: "bg-agent-kimi", qoder: "bg-agent-qoder",
};
const marks = {
  12: "h-3 w-3 min-w-3 max-w-none",
  14: "h-3.5 w-3.5 min-w-3.5 max-w-none",
  16: "h-4 w-4 min-w-4 max-w-none",
  20: "h-5 w-5 min-w-5 max-w-none",
  24: "h-6 w-6 min-w-6 max-w-none",
};
type CatalogWindow = Window & {
  __HELM_ASSET_BASE__?: string;
  agentCatalog?: { agents: Record<string, { name: string; icon: string }>; markTone?: Record<string, string> };
};

export function AgentMark({ agent, variant, size = 20 }: { agent: string; variant: "icon" | "dot"; size?: 12 | 14 | 16 | 20 | 24 }) {
  const win = window as CatalogWindow;
  const catalog = win.agentCatalog;
  const meta = catalog?.agents[agent];
  const icon = meta?.icon ?? "ui/layout-grid";
  const base = win.__HELM_ASSET_BASE__ ?? "";
  return variant === "dot" ? <span className={"inline-flex shrink-0 rounded-full " + marks[size] + " " + (dots[agent] ?? "bg-muted")} role="img" aria-label={meta?.name ?? agent} />
    : <img width={size} height={size} className={marks[size] + " shrink-0 object-contain" + (catalog?.markTone?.[agent] ?? "")} src={`${base}assets/${icon}.svg`} alt={meta?.name ?? agent} />;
}
