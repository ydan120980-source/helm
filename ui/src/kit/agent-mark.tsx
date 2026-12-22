import { INLINE_AGENTS, InlineAgentSvg, renderInlineMarkHtml } from "@ui/design/agent-marks";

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
  __helmAgentMarkHtml?: (agent: string, className?: string) => string;
  agentCatalog?: { agents: Record<string, { name: string; icon: string }>; markTone?: Record<string, string> };
};

function escAttr(raw: string): string {
  return String(raw)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

if (typeof window !== "undefined") {
  const win = window as CatalogWindow;
  win.__helmAgentMarkHtml = (agent: string, className = "quota-card-logo") => {
    const inline = renderInlineMarkHtml(agent, className);
    if (inline) return inline;
    const base = win.__HELM_ASSET_BASE__ ?? "";
    const icon = win.agentCatalog?.agents?.[agent]?.icon ?? "ui/layout-grid";
    const tone = win.agentCatalog?.markTone?.[agent] ?? "";
    return `<img class="${escAttr(className + tone)}" src="${escAttr(`${base}assets/${icon}.svg`)}" alt="">`;
  };
}

export function AgentMark({ agent, variant, size = 20 }: { agent: string; variant: "icon" | "dot"; size?: 12 | 14 | 16 | 20 | 24 }) {
  const win = window as CatalogWindow;
  const catalog = win.agentCatalog;
  const meta = catalog?.agents[agent];
  const label = meta?.name ?? agent;
  if (variant === "dot") {
    return <span className={"inline-flex shrink-0 rounded-full " + marks[size] + " " + (dots[agent] ?? "bg-muted")} role="img" aria-label={label} />;
  }
  if (INLINE_AGENTS.has(agent)) {
    return <InlineAgentSvg agent={agent} size={size} className={marks[size] + " text-foreground"} label={label} />;
  }
  const icon = meta?.icon ?? "ui/layout-grid";
  const base = win.__HELM_ASSET_BASE__ ?? "";
  return <img width={size} height={size} decoding="sync" className={marks[size] + " shrink-0 object-contain" + (catalog?.markTone?.[agent] ?? "")} src={`${base}assets/${icon}.svg`} alt={label} />;
}
