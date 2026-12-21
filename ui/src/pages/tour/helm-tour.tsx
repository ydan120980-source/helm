import { useCallback, useEffect, useMemo, useState } from "react";
import { ProductTour, type ProductTourStep } from "@ui/kit";
import { showView } from "@ui/data";
import { appShell } from "../../app-store";
import { openGuide } from "../quota/guide";
import { PRODUCT_TOUR_EVENT } from "./trigger";

const STEPS: readonly ProductTourStep[] = [
  {
    id: "overview-toolbar",
    chapter: "概览",
    title: "本地 AI 编程监控中枢",
    summary: "打开 Helm 即可掌握本机所有 AI 工具的消耗与额度，数据全程留在本地，不上传对话内容。",
    tips: [
      "右上角切换「剩余 / 已用」读数，并随时开启自动刷新或点击「全部刷新」",
      "下方每张方形额度卡片均可拖拽重排，点击「详情」查看完整窗口与资源包明细",
    ],
    selector: "[data-quota-toolbar]",
    placement: "bottom",
    prepare: () => {
      showView("quota");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "overview-widgets",
    chapter: "小组件",
    title: "自由编排你的首页看板",
    summary: "把每天最常看的花费走势、用量日历、额度窗口与最近会话排在首屏，随手一眼看清全局。",
    tips: [
      "点右上角「编辑」可拖拽换位、切换 S / M / L 卡片尺寸，或一键切换场景组合",
      "任意核心读数都能固定到顶部标题栏，切到其他页面时依然保持可见",
    ],
    selector: "[data-widget-board]",
    placement: "bottom",
    prepare: () => {
      showView("quota");
    },
  },
  {
    id: "right-rail",
    chapter: "右侧工具栏",
    title: "额度连接与快捷概要合一",
    summary: "所有额度连接、积分余额与多账号双环进度都收纳在最右侧工具栏，主画面保持安静清爽。",
    tips: [
      "点顶部总览圆环，统一管理全部已连接账号、查看累计积分余额并连接新额度",
      "中间五个视图图标随时唤出或收起右侧「概要」栏，不用离开当前页面就能交叉核对",
    ],
    selector: ".right-rail, #summaryPanel, [data-quota-toolbar]",
    placement: "left",
    padding: 6,
    prepare: () => {
      showView("quota");
    },
  },
  {
    id: "stats-center",
    chapter: "统计",
    title: "用量、费用与逐条请求日志",
    summary: "从 Token 结构、估算费用与单次响应速度三个维度追踪每一笔消耗，快速定位高耗模型。",
    tips: [
      "顶部切页可在「用量 / 费用 / 请求日志」间无缝切换，并按时间范围与 Agent 联动筛选",
      "点选任意日期柱条、模型或明细行，右侧概要栏会自动聚焦展开当天和该模型的细项",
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
    chapter: "项目",
    title: "按仓库归集 Git 与代码治理",
    summary: "把每个代码仓库的 AI 花费、工作树分支与规则变更放到同一个工作台，边开发边控边界。",
    tips: [
      "左侧按仓库和分支切换，直观浏览工作区未提交变动、提交图谱与分支健康状态",
      "切到「代码检查」和「空间与产物」标签，及时核查规则变动、敏感修改并清理冗余记录",
    ],
    selector: "[data-projects-rail], [data-projects-page]",
    placement: "right",
    prepare: () => {
      showView("projects");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "sessions-reader",
    chapter: "会话",
    title: "跨工具全文检索与多窗阅读",
    summary: "将所有 AI 编程工具的历史对话统一归档，回查命令输出、代码改写与子 Agent 过程更省力。",
    tips: [
      "顶栏支持按会话标题或全文搜索；在任意页面按 Ctrl + K 都能秒速跳转目标会话",
      "进入阅读页后，拖动标题栏或会话行可并排开多栏对比，右侧栏一键直达报错与改动文件",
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
    id: "sources-admin",
    chapter: "Agent 管理",
    title: "本地扩展与指令配置中心",
    summary: "自动识别本机已安装的 AI 工具，集中管理它们的 Skills、MCP、Hooks、插件与指令文件。",
    tips: [
      "展开任一 Agent 即可检查扫描目录与已装扩展，并直接在页内查看或修改指令文件",
      "遇到冲突或不需要的扩展支持一键停用，每条停用都会加密留痕、随时一键完整恢复",
    ],
    selector: "[data-sources-page] header, [data-sources-page]",
    placement: "bottom",
    prepare: () => {
      showView("sources");
      window.scrollTo({ top: 0 });
    },
  },
  {
    id: "settings-pricing",
    chapter: "设置",
    title: "定价校准、同步与随时重温",
    summary: "自动跟进官方模型价格表确保费用估算准确，并集中管理外观、导出、更新与 GitHub 同步。",
    tips: [
      "「定价」自动同步 models.dev 价格表，遇到未计价模型点击「一键处理」即可批量补齐",
      "今后随时可在「设置 → 常规」重新体验本引导，或打开账号连接向导接入更多额度",
    ],
    selector: "[data-settings-page] header, [data-settings-page]",
    placement: "bottom",
    prepare: () => {
      showView("settings");
      requestAnimationFrame(() => {
        window.settingsUi?.openSection("pricing");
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
