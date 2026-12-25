import { useCallback, useEffect, useMemo, useState } from "react";
import { ProductTour, type ProductTourStep } from "@ui/kit";
import { projectNavigation, showView } from "@ui/data";
import { appShell } from "../../app-store";
import { openGuide } from "../quota/guide";
import { PRODUCT_TOUR_EVENT } from "./trigger";

const STEPS: readonly ProductTourStep[] = [
  {
    id: "overview-board",
    chapter: "概览",
    title: "用量与额度一屏掌握",
    summary: "本机 AI 工具的消耗、剩余额度与恢复时间都在这里，数据全程留在本地。",
    tips: [
      "卡片支持拖拽重排，也可点右上角「编辑」自由组合首页小组件",
      "最右侧工具栏随时展开「概要」栏，不用离开当前页面即可核对明细",
    ],
    selector: "[data-quota-toolbar], [data-widget-board]",
    placement: "bottom",
    prepare: () => {
      showView("quota");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "stats-center",
    chapter: "统计",
    title: "Token、费用走势与请求日志",
    summary: "按天、按模型、按工具追踪消耗变化，点任意日期柱条即可联动查看明细。",
    tips: [
      "顶部可切换「用量 / 费用 / 请求日志」，支持按时间范围与 Agent 筛选",
    ],
    selector: "[data-stats-page] header, [data-stats-page]",
    placement: "bottom",
    prepare: () => {
      appShell.setStatsTab("usage");
      showView("stats");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "projects-workbench",
    chapter: "项目工作台",
    title: "代码检查与过期产物瘦身",
    summary: "在仓库工作台直接跑本机自检、发起 Agent 专项审查，或清理数 GB 的过期编译缓存。",
    tips: [
      "「代码检查」支持本机检查与 Agent 审查，随时可取消或查看详情",
      "「空间与产物」自动扫描可清理的构建缓存，两步确认不误删源码",
    ],
    selector: "[data-projects-rail], [data-projects-page]",
    placement: "right",
    prepare: () => {
      showView("projects");
      projectNavigation.setTab("governance");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "projects-board",
    chapter: "协同看板",
    title: "与本机 Agent 实时协同",
    summary: "连接本机 AI 工具后，工作中的新发现、计划、待办、共识风格与待你拍板的决定都会同步到这里。",
    tips: [
      "你可以直接在看板里拍板选择方案、勾选步骤，结果会立即回流给 Agent",
      "点右上角「规范与风格」可阅读审查规范，或切换界面风格并随时还原原生",
    ],
    selector: "[data-agent-board] .pj-mesh-pulse, [data-agent-board]",
    placement: "bottom",
    prepare: () => {
      window.__helmPendingOpenBoard = true;
      showView("projects");
      requestAnimationFrame(() => {
        window.dispatchEvent(new Event("projects-open-board"));
      });
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "sessions-reader",
    chapter: "会话",
    title: "跨工具全文检索与并排对比",
    summary: "把所有 AI 编程工具的历史对话统一归档，随时按关键词或 Ctrl + K 快速直达。",
    tips: [
      "进入阅读页后，拖动标题或会话行即可并排开多栏对比",
    ],
    selector: "[data-sessions-page] header, [data-sessions-page], [data-reader]",
    placement: "bottom",
    prepare: () => {
      window.sessionsHost?.read(null);
      showView("sessions");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "sources-settings",
    chapter: "管理与设置",
    title: "扩展管理、定价与随时重温",
    summary: "集中管理本机 Agent 的 Skills、MCP、Hooks 与指令文件，并在设置里校准模型定价与更新。",
    tips: [
      "今后随时可在「设置 → 常规」重新体验本导览或打开欢迎连接向导",
    ],
    selector: "[data-settings-page] header, [data-settings-page]",
    placement: "bottom",
    prepare: () => {
      showView("settings");
      requestAnimationFrame(() => {
        window.settingsUi?.openSection("general");
      });
    },
  },
];

export function HelmProductTour() {
  const [open, setOpen] = useState(true);
  const [index, setIndex] = useState(0);

  useEffect(() => {
    const start = () => {
      setIndex(0);
      setOpen(true);
    };
    window.addEventListener(PRODUCT_TOUR_EVENT, start);
    return () => window.removeEventListener(PRODUCT_TOUR_EVENT, start);
  }, []);

  const handleClose = useCallback((reason: "finish" | "dismiss") => {
    setOpen(false);
    if (reason === "finish") {
      showView("quota");
      window.scrollTo({ top: 0 });
    }
  }, []);

  const finalAction = useMemo(() => ({
    label: "连接额度账号",
    onClick: () => {
      setOpen(false);
      showView("quota");
      requestAnimationFrame(() => {
        openGuide();
      });
    },
  }), []);

  return (
    <ProductTour
      open={open}
      steps={STEPS}
      index={index}
      onIndexChange={setIndex}
      onClose={handleClose}
      finalAction={finalAction}
    />
  );
}
