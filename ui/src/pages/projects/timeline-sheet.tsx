import { useEffect, useMemo, useState } from "react";
import {
  IconAlertCircle,
  IconCheck,
  IconCircleCheck,
  IconClock,
  IconCopy,
  IconExternalLink,
  IconGitCommit,
  IconMessageCircle,
  IconShieldCheck,
  IconX,
} from "@tabler/icons-react";
import { AgentMark, Button, EmptyState, Sheet, toast } from "@ui/kit";
import {
  getProjectBridge,
  type CommitAttributionItem,
  type ProjectEntry,
  type ProjectTimelineState,
  type WorkspaceEventItem,
} from "@ui/data";
import { sanitizePromptText } from "./agent-handoff";

export interface TimelineSheetTarget {
  projectId: string;
  projectName: string;
  title: string;
  worktreeId?: string | null;
  branch?: string | null;
  prNumber?: number | null;
  prUrl?: string | null;
  primaryAgent?: string | null;
}

function formatCompactTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (value >= 1e6) return `${(value / 1e6).toFixed(1)}M`;
  if (value >= 1e3) return `${(value / 1e3).toFixed(1)}K`;
  return String(Math.round(value));
}

function formatShortTime(iso: string): string {
  if (!iso) return "";
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso.slice(11, 16);
  const mm = String(at.getMonth() + 1).padStart(2, "0");
  const dd = String(at.getDate()).padStart(2, "0");
  const hh = String(at.getHours()).padStart(2, "0");
  const mi = String(at.getMinutes()).padStart(2, "0");
  return `${mm}/${dd} ${hh}:${mi}`;
}

function EventIcon({ event }: { event: WorkspaceEventItem }) {
  if (event.severity === "error") {
    return <IconAlertCircle size={15} className="pj-tl-icon pj-tl-icon-err" aria-hidden="true" />;
  }
  if (event.severity === "good") {
    return <IconCircleCheck size={15} className="pj-tl-icon pj-tl-icon-ok" aria-hidden="true" />;
  }
  if (event.kind === "review_comment") {
    return <IconMessageCircle size={15} className="pj-tl-icon" aria-hidden="true" />;
  }
  if (event.kind === "gate_run") {
    return <IconShieldCheck size={15} className="pj-tl-icon" aria-hidden="true" />;
  }
  if (event.kind === "commit_push") {
    return <IconGitCommit size={15} className="pj-tl-icon" aria-hidden="true" />;
  }
  return <IconClock size={15} className="pj-tl-icon" aria-hidden="true" />;
}

function buildTimelineFactReport(
  target: TimelineSheetTarget,
  data: ProjectTimelineState,
): string {
  const lines: string[] = [
    `[Helm 闭环事件与提交归因报告]`,
    `项目：${target.projectName}`,
    ...(target.branch ? [`分支：\`${target.branch}\``] : []),
    ...(target.prNumber ? [`PR：#${target.prNumber}${target.prUrl ? ` (${target.prUrl})` : ""}`] : []),
    `统计：关联提交 ${data.summary.commitCount} 条（已归因 ${data.summary.attributedCount} 条） · Token ${formatCompactTokens(data.summary.totalTokens)} · 估算费用 $${data.summary.estimatedCostUsd.toFixed(2)}`,
    "说明：以下为 Helm 本地观测到的真实事件流与提交成本归因，不包含预设解决方案。",
  ];
  if (data.events.length) {
    lines.push("", "【近期事件时间线】");
    for (const ev of data.events.slice(0, 15)) {
      lines.push(`- ${formatShortTime(ev.createdAt)} · ${ev.title}${ev.detail ? ` — ${ev.detail}` : ""}`);
    }
  }
  if (data.commits.length) {
    lines.push("", "【提交与成本归因】");
    for (const c of data.commits.slice(0, 15)) {
      const costText = c.confidence === "unattributed"
        ? "未归因"
        : `${c.agent || "agent"} · ${formatCompactTokens(c.tokens)} · $${c.costUsd.toFixed(2)}`;
      lines.push(`- \`${c.sha.slice(0, 7)}\` (${c.branch || "-"}) · ${costText}`);
    }
  }
  return sanitizePromptText(lines.join("\n")).text;
}

export function TimelineSheet({
  target,
  project,
  onClose,
}: {
  target: TimelineSheetTarget | null;
  project?: ProjectEntry | null;
  onClose: () => void;
}) {
  const bridge = getProjectBridge();
  const [data, setData] = useState<ProjectTimelineState | null>(null);
  const [loading, setLoading] = useState(false);
  const [copied, setCopied] = useState(false);

  const open = Boolean(target);

  useEffect(() => {
    if (!target || !bridge?.timeline) {
      setData(null);
      setLoading(false);
      return;
    }
    let cancelled = false;
    setLoading(true);
    void bridge
      .timeline(target.projectId, {
        worktreeId: target.worktreeId ?? null,
        branch: target.branch ?? null,
        prNumber: target.prNumber ?? null,
      })
      .then(reply => {
        if (cancelled) return;
        setLoading(false);
        if (reply.ok) setData(reply);
        else setData(null);
      })
      .catch(() => {
        if (!cancelled) {
          setLoading(false);
          setData(null);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [bridge, target?.projectId, target?.worktreeId, target?.branch, target?.prNumber]);

  const subtitle = useMemo(() => {
    if (!target) return "";
    const parts: string[] = [];
    if (target.branch) parts.push(target.branch);
    if (target.prNumber) parts.push(`#${target.prNumber}`);
    if (data?.summary.primaryAgent || target.primaryAgent) {
      parts.push(data?.summary.primaryAgent || target.primaryAgent || "");
    }
    return parts.filter(Boolean).join(" · ") || project?.name || target.projectName;
  }, [target, data?.summary.primaryAgent, project?.name]);

  const handleCopyReport = async () => {
    if (!target || !data) return;
    const text = buildTimelineFactReport(target, data);
    try {
      if (window.usageBridge?.copyText) {
        await window.usageBridge.copyText(text);
      } else if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(text);
      } else {
        toast.show("当前环境不支持剪贴板写入", { tone: "warn" });
        return;
      }
      setCopied(true);
      toast.show("已复制事件时间线与归因事实报告");
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      toast.show("复制到剪贴板失败，请重试", { tone: "warn" });
    }
  };

  const commits: CommitAttributionItem[] = data?.commits ?? [];
  const events: WorkspaceEventItem[] = data?.events ?? [];

  return (
    <Sheet
      open={open}
      onOpenChange={next => {
        if (!next) onClose();
      }}
      title={target?.title ?? "时间线与成本归因"}
      description={subtitle}
      size="lg"
    >
      {target ? (
        <div className="pj-tl-wrap" data-timeline-sheet>
          <div className="pj-tl-metrics" aria-label="归因汇总指标">
            <div className="pj-tl-metric">
              <span className="pj-tl-metric-k">{"关联提交"}</span>
              <span className="pj-tl-metric-v">{data ? data.summary.commitCount : "—"}</span>
            </div>
            <div className="pj-tl-metric">
              <span className="pj-tl-metric-k">{"估算费用"}</span>
              <span className="pj-tl-metric-v">
                {data ? `$${data.summary.estimatedCostUsd.toFixed(2)}` : "—"}
              </span>
            </div>
            <div className="pj-tl-metric">
              <span className="pj-tl-metric-k">{"归因 Token"}</span>
              <span className="pj-tl-metric-v">
                {data ? formatCompactTokens(data.summary.totalTokens) : "—"}
              </span>
            </div>
            <div className="pj-tl-metric">
              <span className="pj-tl-metric-k">{"闭环事件"}</span>
              <span className="pj-tl-metric-v">{data ? data.summary.eventCount : "—"}</span>
            </div>
          </div>

          <section className="pj-tl-section" aria-label="闭环事件时间线">
            <div className="pj-tl-sec-hd">{"事件时间线"}</div>
            {loading && !data ? (
              <EmptyState message="正在读取时间线与归因记录…" />
            ) : events.length ? (
              <div className="pj-tl-list">
                {events.slice(0, 30).map((ev, idx) => (
                  <div
                    key={ev.seq}
                    className="pj-tl-row"
                    data-active={idx === 0 ? "true" : undefined}
                  >
                    <EventIcon event={ev} />
                    <div className="pj-tl-content">
                      <div className="pj-tl-top">
                        <span className="pj-tl-msg" title={ev.title}>{ev.title}</span>
                        <span className="pj-tl-meta">
                          {ev.refSha ? <code className="font-mono">{ev.refSha}</code> : null}
                          <span>{formatShortTime(ev.createdAt)}</span>
                        </span>
                      </div>
                      {ev.detail ? (
                        <span className="pj-tl-sub">{ev.detail}</span>
                      ) : null}
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <EmptyState message="当前分支暂无已记录的门禁、CI 或审查事件，运行一次质量门禁或刷新 GitHub 后会自动沉淀。" />
            )}
          </section>

          <section className="pj-tl-section" aria-label="提交与成本归因">
            <div className="pj-tl-sec-hd">{"提交与成本归因"}</div>
            {commits.length ? (
              <div className="pj-tl-commits">
                {commits.slice(0, 20).map(commit => (
                  <div key={commit.sha} className="pj-tl-commit">
                    <div className="pj-tl-commit-l">
                      <code className="pj-tl-sha">{commit.sha.slice(0, 7)}</code>
                      <span className="pj-tl-cmsg">
                        {commit.branch || "HEAD"}
                        {commit.model ? ` · ${commit.model}` : ""}
                      </span>
                    </div>
                    <div className="pj-tl-commit-r">
                      {commit.agent ? <AgentMark agent={commit.agent} variant="icon" size={14} /> : null}
                      <span>
                        {commit.confidence === "unattributed"
                          ? "未归因"
                          : formatCompactTokens(commit.tokens)}
                      </span>
                      <span className="pj-tl-commit-cost">
                        {commit.confidence === "unattributed"
                          ? "—"
                          : `$${commit.costUsd.toFixed(2)}`}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <EmptyState message="暂无可归因的近期提交记录。" />
            )}
          </section>

          <div className="pj-tl-foot">
            {target.prUrl ? (
              <Button
                variant="secondary"
                size="compact"
                leadingIcon={IconExternalLink}
                onClick={() => void bridge?.openUrl(target.prUrl!)}
              >
                {"在 GitHub 查看"}
              </Button>
            ) : null}
            <Button
              variant="primary"
              size="compact"
              leadingIcon={copied ? IconCheck : IconCopy}
              disabled={!data}
              onClick={() => void handleCopyReport()}
            >
              {copied ? "已复制" : "复制事实报告"}
            </Button>
            <Button variant="ghost" size="compact" leadingIcon={IconX} onClick={onClose}>
              {"关闭"}
            </Button>
          </div>
        </div>
      ) : null}
    </Sheet>
  );
}
