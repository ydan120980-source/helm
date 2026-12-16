import type { ComponentType } from "react";
import type { WidgetType } from "@ui/data/widgets";
import type { WidgetProps } from "./shared";
import { QuotaNext, QuotaStatus, QuotaUpcoming, QuotaWindows } from "./quota";
import { CostDaily, CostMonth, CostWhere } from "./cost";
import { UsageHeatmap, UsageLive, UsageToday, UsageWeek } from "./usage";
import { SessionsRecent, SessionsWindow } from "./sessions";
import { AgentsGraph } from "./agents";
import { ProjectsBoard, ProjectsGithub, ProjectsGovernance, ProjectsStorage } from "./projects";
import { AgentsHealth, CostBudgets, PerfSpeed, QuotaWallets, UsageModels } from "./perf";

// Every widget type the layout model knows, by name.
export const WIDGETS: Record<WidgetType, ComponentType<WidgetProps>> = {
  "quota.windows": QuotaWindows, "quota.wallets": QuotaWallets, "quota.next": QuotaNext, "quota.upcoming": QuotaUpcoming, "quota.status": QuotaStatus,
  "projects.board": ProjectsBoard, "projects.governance": ProjectsGovernance, "projects.github": ProjectsGithub, "projects.storage": ProjectsStorage,
  "perf.rate": PerfSpeed,
  "cost.month": CostMonth, "cost.daily": CostDaily, "cost.where": CostWhere, "cost.budgets": CostBudgets,
  "usage.today": UsageToday, "usage.models": UsageModels, "usage.heatmap": UsageHeatmap, "usage.week": UsageWeek, "usage.live": UsageLive,
  "sessions.recent": SessionsRecent, "sessions.window": SessionsWindow,
  "agents.graph": AgentsGraph, "agents.health": AgentsHealth,
};
