import { useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { IconAlertTriangle, IconPlus, IconRefresh, IconSettings2 } from "@tabler/icons-react";
import {
  AgentMark,
  Badge,
  Button,
  Collapse,
  Disclosure,
  Figure,
  Sheet,
  StackBar,
  TextField,
  TreeChevron,
  Value,
  type ChartTone,
} from "@ui/kit";
import type { QuotaAccount, QuotaCapability, QuotaEntry, QuotaHost } from "@ui/data/quota-host";
import { refreshQuota } from "./shared";
import type { ReadLine } from "@ui/data/shell-host";
import { isInteractiveDemoMode } from "../sources/demo-agent-bridge";

const SMOOTH = () => (document.body.dataset.motion === "full" ? ("smooth" as const) : ("auto" as const));

const ABNORMAL_LIFECYCLE: Record<string, string> = {
  exhausted: "已用尽",
  disabled: "已禁用",
  unavailable: "暂不可用",
  expired: "已到期",
  "not-yet-valid": "尚未生效",
  unlimited: "不限额",
};

const ABNORMAL_FRESHNESS: Record<string, string> = {
  stale: "数据已过期 · 请刷新",
  cached: "上次记录",
  missing: "暂无数据",
};

function shortClock(iso: string | null | undefined): string {
  if (!iso) return "";
  const d = new Date(iso);
  if (!Number.isFinite(d.getTime())) return "";
  return d.toLocaleString("zh-CN", {
    hour12: false,
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

function sumDecimalStrings(values: string[]): string | null {
  const parsed = values.map(v => /^(-?)(\d+)(?:\.(\d+))?$/.exec(String(v).trim()));
  if (!parsed.length || parsed.some(m => !m)) return null;
  const scale = Math.max(0, ...parsed.map(m => (m![3] || "").length));
  const sum = parsed.reduce((acc, m) => {
    const sign = m![1] === "-" ? -1n : 1n;
    const mag = BigInt(m![2] + (m![3] || "").padEnd(scale, "0"));
    return acc + sign * mag;
  }, 0n);
  const neg = sum < 0n;
  const absStr = (neg ? -sum : sum).toString().padStart(scale + 1, "0");
  const out = scale ? absStr.slice(0, -scale) + "." + absStr.slice(-scale) : absStr;
  return neg ? "-" + out : out;
}

function cleanResourceMeta(host: QuotaHost, entry: QuotaEntry, grouped: boolean): string {
  const m = host.model;
  const item = entry.item;
  const parts: string[] = [];
  if (grouped && entry.detail && entry.detail !== entry.label && entry.detail !== "积分包") {
    parts.push(entry.detail);
  }
  const life =
    ABNORMAL_LIFECYCLE[item.state] ??
    (item.availability === "unavailable" ? "暂不可用" : undefined);
  if (life) parts.push(life);
  const fresh = item.freshness?.state ? ABNORMAL_FRESHNESS[item.freshness.state] : undefined;
  if (fresh) parts.push(fresh);
  if (item.resetsAt) {
    const ms = Date.parse(item.resetsAt);
    if (Number.isFinite(ms)) parts.push("重置 " + m.clock(ms));
  } else if (item.expiresAt) {
    const exp = shortClock(item.expiresAt);
    if (exp) parts.push("有效至 " + exp);
  }
  if (item.unit === "percent") {
    const rhythm = m.pace(item);
    if (rhythm) parts.push(rhythm.word);
  }
  return parts.join(" · ");
}

/** The card's own settings: its name, its place and whether the overview shows it. */
function CardSettings({
  host,
  id,
  fallback,
  movable,
}: {
  host: QuotaHost;
  id: string;
  fallback: string;
  movable: boolean;
}) {
  const [value, setValue] = useState(host.get().prefs.names[id] || "");
  const [saved, setSaved] = useState(false);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => {
    setValue(host.get().prefs.names[id] || "");
    setSaved(false);
  }, [host, id]);
  useEffect(() => () => {
    if (saveTimer.current) clearTimeout(saveTimer.current);
  }, []);
  const saveName = () => {
    host.rename(id, value);
    setSaved(true);
    if (saveTimer.current) clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => setSaved(false), 1800);
  };
  const hidden = host.get().prefs.hidden.includes(id);
  return (
    <div className="flex flex-col gap-3 pt-1" data-quota-card-settings={id}>
      <TextField
        value={value}
        onChange={next => {
          setValue(next);
          if (saved) setSaved(false);
        }}
        onCommit={saveName}
        label="卡片名称"
        maxLength={32}
        placeholder={fallback}
        autoComplete="off"
        spellCheck={false}
        fullWidth
      />
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="secondary" size="compact" onClick={saveName}>
          {saved ? "已保存" : "保存名称"}
        </Button>
        {movable ? (
          <>
            <Button variant="ghost" size="compact" onClick={() => host.move(id, -1)} aria-label="卡片前移">
              {"前移"}
            </Button>
            <Button variant="ghost" size="compact" onClick={() => host.move(id, 1)} aria-label="卡片后移">
              {"后移"}
            </Button>
          </>
        ) : null}
        <Button variant="ghost" size="compact" onClick={() => host.toggleHidden(id)}>
          {hidden ? "在概览显示" : "在概览隐藏"}
        </Button>
      </div>
    </div>
  );
}

function formatCompactAmount(m: QuotaHost["model"], item: QuotaEntry["item"]): string {
  if (item.state === "unlimited") return "无限";
  const unit = m.unitOf(item);
  const fmt = (v: string | number | null | undefined) => m.decimal(v ?? 0, item.unit === "currency");
  if (!m.known(item.remaining)) {
    return "未知" + (m.known(item.total) ? " / " + fmt(item.total) + (unit ? " " + unit : "") : "");
  }
  return fmt(item.remaining) + (m.known(item.total) ? " / " + fmt(item.total) : "") + (unit ? " " + unit : "");
}

/** One resource with its full exact reading and concise, noise-free status metadata. */
function Resource({
  host,
  entry,
  grouped,
  agent,
  compact = false,
}: {
  host: QuotaHost;
  entry: QuotaEntry;
  grouped: boolean;
  agent: string;
  compact?: boolean;
}) {
  const m = host.model;
  const view = m.resourceView(entry, grouped);
  const quiet = m.BLOCKING.has(entry.item.state) || m.isStale(entry.item);
  const heading = grouped ? entry.label : entry.item.label || entry.detail || entry.label;
  const meta = cleanResourceMeta(host, entry, grouped);
  const formattedVal = entry.item.unit === "percent" ? view.value : formatCompactAmount(m, entry.item);
  return (
    <div
      data-quota-resource
      className={"flex w-full min-w-0 flex-col gap-1.5 border-b border-border/35 last:border-b-0 " + (compact ? "py-2.5" : "py-3")}
    >
      <div className="flex w-full min-w-0 items-baseline justify-between gap-3">
        <span className="min-w-0 truncate text-caption font-medium text-foreground" title={entry.item.label || entry.label}>
          {heading}
        </span>
        <span
          className={"shrink-0 text-caption font-semibold tabular-nums " + (quiet ? "text-muted-foreground" : "text-foreground")}
          title={view.value}
        >
          <Value value={formattedVal} />
        </span>
      </div>
      {view.fraction === null ? null : (
        <div className="w-full">
          <StackBar
            height={4}
            aria-label={view.value}
            segments={[{ key: entry.item.id, value: view.fraction, tone: quiet ? "muted" : `agent:${agent}`, label: view.value }]}
          />
        </div>
      )}
      {meta ? <span className="text-micro text-muted-foreground tabular-nums">{meta}</span> : null}
    </div>
  );
}

type PackedSegment =
  | { kind: "single"; key: string; entry: QuotaEntry }
  | {
      kind: "bundle";
      key: string;
      label: string;
      entries: QuotaEntry[];
      totalRemaining: string | null;
      totalCap: string | null;
      unit: string;
      isCurrency: boolean;
      fraction: number | null;
      dateRange: string;
    };

/** Groups >= 4 identical credit-pack rows (e.g. WorkBuddy / Qoder repetitive promo packs) into one clean expandable bundle. */
function packIdenticalEntries(host: QuotaHost, entries: QuotaEntry[], grouped: boolean): PackedSegment[] {
  if (!grouped || entries.length < 4) {
    return entries.map(entry => ({ kind: "single", key: entry.pool.id + "/" + entry.item.id, entry }));
  }
  const m = host.model;
  const out: PackedSegment[] = [];
  let i = 0;
  while (i < entries.length) {
    const head = entries[i];
    const headLabel = head.label;
    let j = i + 1;
    while (
      j < entries.length &&
      entries[j].label === headLabel &&
      entries[j].item.unit === head.item.unit &&
      entries[j].item.unit !== "percent"
    ) {
      j++;
    }
    const run = entries.slice(i, j);
    if (run.length >= 4) {
      const unit = m.unitOf(head.item);
      const isCurrency = head.item.unit === "currency";
      const remVals = run.map(e => e.item.remaining).filter(v => m.known(v));
      const capVals = run.map(e => e.item.total).filter(v => m.known(v));
      const totalRemaining = remVals.length === run.length ? sumDecimalStrings(remVals.map(String)) : null;
      const totalCap = capVals.length === run.length ? sumDecimalStrings(capVals.map(String)) : null;
      const fraction =
        totalRemaining !== null && totalCap !== null && Number(totalCap) > 0
          ? Math.max(0, Math.min(1, Number(totalRemaining) / Number(totalCap)))
          : null;
      const expStamps = run
        .map(e => (e.item.expiresAt ? Date.parse(e.item.expiresAt) : NaN))
        .filter(Number.isFinite)
        .sort((a, b) => a - b);
      const firstExp = expStamps.length ? shortClock(new Date(expStamps[0]).toISOString()) : "";
      const lastExp = expStamps.length > 1 ? shortClock(new Date(expStamps[expStamps.length - 1]).toISOString()) : "";
      const dateRange =
        firstExp && lastExp && firstExp !== lastExp
          ? `最早 ${firstExp} 到期 · 最晚 ${lastExp}`
          : firstExp
            ? `有效至 ${firstExp}`
            : "";
      out.push({
        kind: "bundle",
        key: `bundle:${headLabel}:${i}`,
        label: headLabel,
        entries: run,
        totalRemaining,
        totalCap,
        unit,
        isCurrency,
        fraction,
        dateRange,
      });
    } else {
      for (const entry of run) {
        out.push({ kind: "single", key: entry.pool.id + "/" + entry.item.id, entry });
      }
    }
    i = j;
  }
  return out;
}

function ResourceBundleRow({
  host,
  bundle,
  grouped,
  agent,
}: {
  host: QuotaHost;
  bundle: Extract<PackedSegment, { kind: "bundle" }>;
  grouped: boolean;
  agent: string;
}) {
  const [open, setOpen] = useState(false);
  const panelId = useId();
  const m = host.model;
  const amountText =
    bundle.totalRemaining !== null
      ? m.decimal(bundle.totalRemaining, bundle.isCurrency) +
        (bundle.totalCap !== null ? " / " + m.decimal(bundle.totalCap, bundle.isCurrency) : "") +
        (bundle.unit ? " " + bundle.unit : "")
      : `${bundle.entries.length} 个`;
  return (
    <div className="border-b border-border/35 py-2.5 last:border-b-0" data-quota-bundle>
      <button
        type="button"
        onClick={() => setOpen(v => !v)}
        aria-expanded={open}
        aria-controls={panelId}
        className="flex w-full min-w-0 cursor-pointer flex-col gap-1.5 rounded-lg py-0.5 text-left outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        <div className="flex w-full min-w-0 items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-1.5">
            <TreeChevron open={open} />
            <span className="min-w-0 truncate text-caption font-medium text-foreground" title={bundle.label}>
              {bundle.label}
            </span>
            <span className="shrink-0 rounded-full bg-surface-2 px-1.5 py-0.5 text-micro font-medium tabular-nums text-muted-foreground">
              {`×${bundle.entries.length}`}
            </span>
          </div>
          <span className="shrink-0 text-caption font-semibold tabular-nums text-foreground">
            {amountText}
          </span>
        </div>
        {bundle.fraction !== null ? (
          <div className="w-full pl-5">
            <StackBar
              height={4}
              aria-label={amountText}
              segments={[{ key: bundle.key, value: bundle.fraction, tone: `agent:${agent}`, label: amountText }]}
            />
          </div>
        ) : null}
        {bundle.dateRange ? (
          <span className="pl-5 text-micro text-muted-foreground tabular-nums">
            {bundle.dateRange + (open ? " · 点击收起明细" : " · 点击展开明细")}
          </span>
        ) : null}
      </button>
      <Collapse open={open} id={panelId} aria-label={`${bundle.label} 明细`}>
        <div className="mt-2 ml-4 border-l border-border/50 pl-3">
          {bundle.entries.map(entry => (
            <Resource key={entry.pool.id + "/" + entry.item.id} host={host} entry={entry} grouped={grouped} agent={agent} compact />
          ))}
        </div>
      </Collapse>
    </div>
  );
}

const stamp = (at: string) =>
  new Date(at).toLocaleString("zh-CN", {
    hour12: false,
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });

function readLine(line: ReadLine) {
  const times = line.count && line.count > 1 ? "连续 " + line.count + " 次" : "";
  if (line.ok) return ["成功", times].filter(Boolean).join(" · ");
  return [
    line.message?.replace(/。$/, "") ?? "读取失败" + (line.code ? "（" + line.code + "）" : ""),
    times,
    line.quiet ? "会自动重试" : "",
  ]
    .filter(Boolean)
    .join(" · ");
}

/** What became of this connection's recent reads. */
function ReadHistoryList({ id, busy }: { id: string; busy: boolean }) {
  const [lines, setLines] = useState<ReadLine[] | null>(null);
  const [open, setOpen] = useState(false);
  const load = useCallback(() => {
    void window.shellBridge
      ?.readHistory(id)
      .then(setLines)
      .catch(() => setLines([]));
  }, [id]);
  useEffect(() => {
    if (!busy) load();
  }, [load, busy]);
  if (!window.shellBridge || !lines) return null;
  const failed = lines.filter(line => !line.ok).reduce((sum, line) => sum + (line.count ?? 1), 0);
  return (
    <div data-quota-read-history={id}>
      <Disclosure
        flush
        open={open}
        onOpenChange={setOpen}
        summary={
          <span className="flex items-center gap-2 text-caption text-muted-foreground">
            {"最近读取记录"}
            {failed ? <Badge tone="warn">{failed + " 次失败"}</Badge> : null}
          </span>
        }
      >
        {lines.length ? (
          <ul className="flex flex-col gap-1.5 pt-1">
            {lines.map(line => (
              <li
                key={line.at}
                className="flex min-w-0 items-baseline gap-3 text-micro"
                data-read-line={line.ok ? "ok" : "failed"}
              >
                <time className="shrink-0 tabular-nums text-muted-foreground">{stamp(line.at)}</time>
                <span className={"min-w-0 break-words " + (line.ok ? "text-muted-foreground" : "text-foreground")}>
                  {readLine(line)}
                </span>
              </li>
            ))}
          </ul>
        ) : (
          <p className="text-micro text-muted-foreground">{"还没有读取记录"}</p>
        )}
      </Disclosure>
    </div>
  );
}

const LADDER_TONES: ChartTone[] = ["warn", "cost:input", "agent:antigravity", "muted"];

function AccountDetails({
  host,
  account,
  capability,
  cardKey,
  multiAccount,
}: {
  host: QuotaHost;
  account: QuotaAccount;
  capability: QuotaCapability;
  cardKey: string | null;
  multiAccount: boolean;
}) {
  const m = host.model;
  const quota = account.quota;
  const row = account.row;
  const { leading, events } = m.factsView(account);
  const { percent, money } = m.parts(quota);
  const sum = m.creditTotal(account, money) || m.addonCreditTotal?.(account, money) || null;
  const ladder = sum ? m.ladderView(sum) : null;
  const accountTitle = m.displayName(account.id, account.alias || capability.name);
  const showAccountTitle = multiAccount || accountTitle !== capability.name;

  // Complementary first summary column so we don't repeat the hero figure verbatim.
  const firstFact = (() => {
    if (sum && m.known(sum.item.total)) {
      const unit = m.unitOf(sum.item);
      return {
        label: "总上限",
        value: m.decimal(sum.item.total ?? 0, sum.item.unit === "currency") + (unit ? " " + unit : ""),
        note: `${sum.reported?.length ?? money.length} 个有效包`,
      };
    }
    if (percent.length > 1) {
      const second = percent[1];
      const sp = m.percentOf(second.item);
      const val = sp.unknown || second.item.state === "unlimited" ? sp.text : `${sp.word} ${sp.text}%`;
      return {
        label: second.label,
        value: val,
        note: second.item.resetsAt && Number.isFinite(Date.parse(second.item.resetsAt)) ? m.clock(Date.parse(second.item.resetsAt)) + " 重置" : "",
      };
    }
    if (percent.length === 1) {
      const rhythm = m.pace(percent[0].item);
      return {
        label: "消耗节奏",
        value: rhythm ? rhythm.word : "平稳",
        note: `${percent.length} 个监控窗口`,
      };
    }
    return { label: leading[0], value: leading[1], note: "" };
  })();

  const facts = [
    firstFact,
    {
      label: "接下来",
      value: events[0] ? m.clock(events[0].at) : "暂无变动",
      note: events[0]?.text ?? "",
    },
    {
      label: "最近同步",
      value: quota ? m.age(quota) : "尚未读取",
      note: quota ? shortClock(quota.fetchedAt) : "",
    },
  ];

  // Format hero figure with clean spacing between value & unit (e.g. `3,298` + `积分`, `76%` + `剩余`).
  const heroSplit = (() => {
    const raw = leading[1];
    const pctMatch = /^(剩余|已用)\s+([\d.,]+%)$/.exec(raw);
    if (pctMatch) return { text: pctMatch[2], unit: pctMatch[1] };
    const unitMatch = /^([¥$€£]?[\d.,]+)\s+([^\d\s].*)$/.exec(raw);
    if (unitMatch) return { text: unitMatch[1], unit: unitMatch[2] };
    return { text: raw, unit: undefined };
  })();

  const metaItems = [
    quota?.entitlement?.plan ? { label: "当前套餐", value: quota.entitlement.plan } : null,
    quota?.entitlement?.validUntil ? { label: "会员有效期", value: shortClock(quota.entitlement.validUntil) } : null,
    quota?.resetCredits != null ? { label: "可用重置次数", value: String(quota.resetCredits) } : null,
    quota?.fetchedAt ? { label: "最近成功", value: m.at(quota.fetchedAt) } : null,
    account.agent === "codex" && row.lastAttempt ? { label: "最近尝试", value: m.at(row.lastAttempt) } : null,
  ].filter((x): x is { label: string; value: string } => x !== null);

  const groups = m.resourcesView(account, capability);

  // Build clean expiry distribution bar for multi-pack credit accounts (WorkBuddy / Qoder).
  const ladderSegments = useMemo(() => {
    if (!ladder || ladder.all <= 0) return [];
    return ladder.names
      .map((name, idx) => ({
        key: `ladder-${idx}`,
        value: ladder.fractions[idx] ?? 0,
        tone: LADDER_TONES[idx] ?? ("muted" as ChartTone),
        label: `${name} ${m.decimal(ladder.values[idx], false)}`,
        count: ladder.counts[idx] ?? 0,
        display: m.decimal(ladder.values[idx], false),
        name,
      }))
      .filter(seg => seg.value > 0);
  }, [ladder, m]);

  // Lead percent bar for percentage-window accounts.
  const leadBar = percent[0] ? m.barView(percent[0], false) : null;

  return (
    <section className="flex flex-col gap-5" data-quota-account={account.id}>
      {/* Clean Hero Band — elevated soft surface, zero boxy nested cards */}
      <div className="ff-quota-detail-hero flex flex-col gap-3.5 rounded-2xl bg-surface-1 p-4">
        <div className="flex items-start justify-between gap-3">
          <div className="flex min-w-0 flex-col gap-1">
            {showAccountTitle ? (
              <div className="flex min-w-0 items-center gap-2">
                <h3 className="truncate text-subtitle font-semibold text-foreground">{accountTitle}</h3>
                {quota?.entitlement?.plan ? (
                  <span className="shrink-0 rounded-full bg-surface-2 px-2 py-0.5 text-micro font-medium text-muted-foreground">
                    {quota.entitlement.plan}
                  </span>
                ) : null}
              </div>
            ) : null}
            <span className="text-micro text-muted-foreground">{leading[0].replace(/\(([^)]+)\)/g, "（$1）")}</span>
            <div className="flex min-w-0 flex-wrap items-baseline gap-2">
              <Figure text={heroSplit.text} unit={heroSplit.unit} size="md" />
              {sum ? (
                <span
                  className="text-micro text-muted-foreground tabular-nums"
                  title={sum.item.label || undefined}
                  data-quota-sheet-total
                >
                  {sum.item.label + " · "}
                  <Value value={formatCompactAmount(m, sum.item)} />
                </span>
              ) : null}
            </div>
          </div>
          <Badge tone={account.status.warn ? "warn" : "neutral"}>{account.status.text}</Badge>
        </div>

        {/* Visual distribution / primary meter */}
        {ladderSegments.length > 0 ? (
          <div className="flex flex-col gap-1.5" data-quota-expiry-bar>
            <StackBar
              height={6}
              aria-label={ladder?.title ?? "到期分布"}
              segments={ladderSegments.map(s => ({ key: s.key, value: s.value, tone: s.tone, label: s.label }))}
            />
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-micro text-muted-foreground tabular-nums">
              {ladderSegments.map(seg => (
                <span key={seg.key} className="inline-flex items-center gap-1.5">
                  <span className="size-1.5 shrink-0 rounded-full bg-foreground/40" data-ladder-dot={seg.key} aria-hidden="true" />
                  <span>{`${seg.name} ${seg.display}`}</span>
                </span>
              ))}
            </div>
          </div>
        ) : leadBar && leadBar.fraction !== null ? (
          <div className="w-full">
            <StackBar
              height={6}
              aria-label={leading[1]}
              segments={[
                {
                  key: percent[0].item.id,
                  value: leadBar.fraction,
                  tone: leadBar.stale || m.BLOCKING.has(percent[0].item.state) ? "muted" : `agent:${account.agent}`,
                  label: leading[1],
                },
              ]}
            />
          </div>
        ) : null}

        {/* Hairline 3-column summary strip (preserves [data-quota-facts] > div contract cleanly) */}
        <div
          className="grid grid-cols-3 gap-3 border-t border-border/45 pt-3"
          data-quota-facts
        >
          {facts.map(fact => (
            <div key={fact.label} className="flex min-w-0 flex-col gap-0.5">
              <span className="text-micro text-muted-foreground">{fact.label}</span>
              <span title={fact.value} className="truncate text-caption font-semibold tabular-nums text-foreground">
                {fact.value}
              </span>
              {fact.note ? (
                <span className="line-clamp-2 break-words text-micro text-muted-foreground" title={fact.note}>
                  {fact.note}
                </span>
              ) : null}
            </div>
          ))}
        </div>

        {account.status.title ? (
          <div className="flex items-start gap-2 rounded-xl bg-destructive-light/50 px-3 py-2 text-micro text-destructive">
            <IconAlertTriangle size={14} className="mt-0.5 shrink-0" aria-hidden="true" />
            <span className="min-w-0 break-words">{account.status.title}</span>
          </div>
        ) : null}
      </div>

      {/* Resource Breakdown Groups — pack identical runs BEFORE applying group.limit so identical packs never fragment */}
      {groups.length ? (
        <div className="flex flex-col gap-4">
          {groups.map(group => {
            const packedAll = packIdenticalEntries(host, group.items, group.grouped);
            const packedVisible = group.closed ? packedAll : packedAll.slice(0, group.limit);
            const packedOverflow = group.closed ? [] : packedAll.slice(group.limit);
            const overflowEntryCount = packedOverflow.reduce(
              (acc, seg) => acc + (seg.kind === "bundle" ? seg.entries.length : 1),
              0,
            );
            const renderPacked = (segments: PackedSegment[]) =>
              segments.map(seg =>
                seg.kind === "bundle" ? (
                  <ResourceBundleRow
                    key={seg.key}
                    host={host}
                    bundle={seg}
                    grouped={group.grouped}
                    agent={account.agent}
                  />
                ) : (
                  <Resource
                    key={seg.key}
                    host={host}
                    entry={seg.entry}
                    grouped={group.grouped}
                    agent={account.agent}
                  />
                ),
              );

            return (
              <div key={group.title} className="flex flex-col gap-2" data-quota-resource-group>
                {group.closed ? (
                  <div className="rounded-xl bg-surface-1/60 px-3.5 py-1" data-quota-more>
                    <Disclosure flush summary={group.title}>
                      <div className="pt-1">{renderPacked(packedVisible)}</div>
                    </Disclosure>
                  </div>
                ) : (
                  <>
                    <h4 className="flex items-baseline justify-between gap-2 px-0.5 text-caption font-semibold text-foreground">
                      <span>
                        {group.title === capability.name
                          ? group.items.some(e => e.item.unit === "percent")
                            ? "额度窗口"
                            : "可用余额"
                          : group.title}
                      </span>
                      {group.summary ? (
                        <span className="text-micro font-normal tabular-nums text-muted-foreground">
                          {" " + group.summary}
                        </span>
                      ) : null}
                    </h4>
                    <div className="rounded-xl bg-surface-1/70 px-3.5">
                      {renderPacked(packedVisible)}
                    </div>
                    {overflowEntryCount > 0 ? (
                      <div className="rounded-xl bg-surface-1/50 px-3.5 py-0.5" data-quota-more>
                        <Disclosure flush summary={`展开其余 ${overflowEntryCount} 项`}>
                          <div className="pt-1">{renderPacked(packedOverflow)}</div>
                        </Disclosure>
                      </div>
                    ) : null}
                  </>
                )}
              </div>
            );
          })}
        </div>
      ) : (
        <p className="rounded-xl bg-surface-1/60 px-4 py-3 text-caption text-muted-foreground">
          {quota ? "当前服务未返回可展示的额度项。" : "尚未读到额度数据，可点击下方「刷新」尝试获取。"}
        </p>
      )}

      {/* Connection Meta & Disclosures */}
      <div className="flex flex-col gap-2.5 border-t border-border/45 pt-4">
        <div className="flex items-center justify-between gap-2">
          <span className="text-caption font-semibold text-foreground">{"连接信息"}</span>
          {quota?.entitlement?.verificationRequired ? <Badge tone="warn">{"资格需重新核验"}</Badge> : null}
        </div>
        {metaItems.length > 0 ? (
          <div className="grid grid-cols-2 gap-x-4 gap-y-2 rounded-xl bg-surface-1/60 px-3.5 py-2.5">
            {metaItems.map(item => (
              <div key={item.label} className="flex min-w-0 flex-col gap-0.5">
                <span className="text-micro text-muted-foreground">{item.label}</span>
                <span className="truncate text-caption text-foreground tabular-nums" title={item.value}>
                  {item.value}
                </span>
              </div>
            ))}
          </div>
        ) : null}
        {row.remembered ? (
          <p className="text-micro text-muted-foreground">
            {"登录凭据仅加密保存在本机，移除连接时会同步清除。"}
          </p>
        ) : null}
        {quota?.partial ? (
          <p className="text-micro text-muted-foreground">
            {"部分额度项或账户资格信息暂未由服务返回。"}
          </p>
        ) : null}
        {row.duplicateKnown ? (
          <p className="rounded-lg bg-surface-2/70 px-3 py-2 text-micro text-muted-foreground" data-duplicate-note>
            {m.duplicateNote(account)}
          </p>
        ) : null}
        <ReadHistoryList id={account.id} busy={account.busy} />
        {cardKey !== null ? (
          <Disclosure
            flush
            summary={
              <span className="inline-flex items-center gap-1.5 text-caption text-muted-foreground">
                <IconSettings2 size={14} aria-hidden="true" />
                {"卡片名称与概览显示"}
              </span>
            }
          >
            <CardSettings host={host} id={cardKey} fallback={account.alias || capability.name} movable />
          </Disclosure>
        ) : null}
      </div>
    </section>
  );
}

/** Every connection of one Agent, its resources and actions; opened from a card, a tile or the summary. */
export function QuotaDetails({
  host,
  selection,
  onClose,
  connect,
}: {
  host: QuotaHost;
  selection: { agent: string; account?: string } | null;
  onClose: () => void;
  connect: (agent: string, id?: string) => void;
}) {
  const m = host.model;
  const capability = m.capabilities().find(item => item.provider === selection?.agent);
  const list = m.accounts().filter(account => account.agent === selection?.agent);
  const body = useRef<HTMLDivElement>(null);
  const keys = new Map<string, string | null>();
  // A shared card keeps one name, under its first connection.
  for (const card of m.cardsOf(list)) {
    card.members.forEach((member, index) => keys.set(member.id, index ? null : card.key));
  }

  const [focusedAccount, setFocusedAccount] = useState<string>(selection?.account ?? list[0]?.id ?? "");
  const activeFocusedAccount = list.some(a => a.id === focusedAccount) ? focusedAccount : (list[0]?.id ?? "");

  // Scrolls the sheet's own body to a connection; scrollIntoView would also scroll the window behind it.
  const jump = useCallback((id: string) => {
    setFocusedAccount(id);
    const target = body.current?.querySelector<HTMLElement>(`[data-quota-account="${CSS.escape(id)}"]`);
    const scroller = body.current?.closest<HTMLElement>("[data-sheet-body]");
    if (!target || !scroller) return;
    scroller.scrollTo({
      top: scroller.scrollTop + target.getBoundingClientRect().top - scroller.getBoundingClientRect().top - 8,
      behavior: SMOOTH(),
    });
  }, []);

  useEffect(() => {
    if (!selection) return;
    const nextId = selection.account || list[0]?.id || "";
    setFocusedAccount(nextId);
    if (!selection.account) return;
    const frame = requestAnimationFrame(() => jump(selection.account!));
    return () => cancelAnimationFrame(frame);
  }, [selection, jump]);

  const snapshot = host.get();
  const interactiveDemo = isInteractiveDemoMode();

  const headerSubtitle = useMemo(() => {
    if (!capability) return undefined;
    if (!list.length) return "尚未连接";
    if (list.length > 1) {
      const warnCount = list.filter(a => a.status.warn).length;
      return warnCount > 0 ? `${list.length} 个账号 · ${warnCount} 个需处理` : `${list.length} 个已连接账号`;
    }
    const only = list[0];
    const parts = [only.status.text, only.quota ? m.age(only.quota) : null].filter(Boolean);
    return parts.join(" · ");
  }, [capability, list, m]);

  const canConnectMore = Boolean(
    capability && (capability.provider === "codex" || capability.adapters.length > 0),
  );

  const connectButton = capability ? (
    capability.provider === "codex" && host.available && !snapshot.state.executableAvailable ? (
      <Button variant="secondary" size="compact" onClick={host.choose}>
        {"选择 codex.exe…"}
      </Button>
    ) : canConnectMore ? (
      <span data-provider-connect={capability.provider}>
        <Button
          variant={list.length ? "secondary" : "primary"}
          size="compact"
          leadingIcon={list.length ? IconPlus : undefined}
          disabled={capability.provider === "codex" && (host.available ? !host.canAdd() : !interactiveDemo)}
          onClick={() => connect(capability.provider)}
        >
          {list.length ? "添加账号" : capability.provider === "codex" ? "连接 Codex" : "连接额度"}
        </Button>
      </span>
    ) : null
  ) : null;

  const renderAccountActions = (account: QuotaAccount, showName: boolean) => {
    if (!capability) return null;
    return (
      <div
        key={account.id}
        className="flex flex-wrap items-center justify-between gap-2"
        data-quota-account-actions={account.id}
      >
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          {showName ? (
            <span className="max-w-36 truncate pr-1 text-micro font-medium text-muted-foreground">
              {m.displayName(account.id, account.alias || capability.name)}
            </span>
          ) : null}
          <span data-quota-sheet-refresh={account.id}>
            <Button
              variant="secondary"
              size="compact"
              leadingIcon={IconRefresh}
              disabled={account.refresh.disabled && !interactiveDemo}
              loading={account.busy}
              onClick={() => refreshQuota(host, account)}
            >
              {account.row.passive ? "立即读取" : "刷新"}
            </Button>
          </span>
          {account.agent !== "codex" ? (
            <Button
              variant="ghost"
              size="compact"
              disabled={account.busy}
              onClick={() =>
                account.row.passive
                  ? host.providerAction("passive-guide", account.id)
                  : connect(account.agent, account.id)
              }
            >
              {account.row.passive
                ? "复制状态栏配置"
                : capability.adapters.some(route => route.clientLogin || route.websiteLogin)
                  ? "重新连接"
                  : "更新凭据"}
            </Button>
          ) : null}
          {account.busy && account.agent !== "codex" ? (
            <Button variant="ghost" size="compact" onClick={() => host.providerAction("cancel", account.id)}>
              {"取消"}
            </Button>
          ) : null}
          <span data-quota-remove={account.id}>
            <Button
              variant="ghost"
              tone="danger"
              size="compact"
              disabled={
                account.agent === "codex" &&
                ((!host.available && !interactiveDemo) || (host.available && snapshot.example) || account.busy)
              }
              onClick={() => (account.agent === "codex" ? host.remove(account.id) : host.providerAction("remove", account.id))}
            >
              {"移除"}
            </Button>
          </span>
        </div>
        {!showName ? connectButton : null}
      </div>
    );
  };

  const footer = capability ? (
    <div className="flex w-full flex-col gap-2.5">
      {list.length === 1 ? (
        renderAccountActions(list[0], false)
      ) : list.length > 1 ? (
        <>
          <div className="flex flex-col gap-2">
            {list.map(account => renderAccountActions(account, true))}
          </div>
          {connectButton ? <div className="flex justify-end border-t border-border/40 pt-2">{connectButton}</div> : null}
        </>
      ) : (
        <div className="flex justify-end">{connectButton}</div>
      )}
    </div>
  ) : undefined;

  const readMethodContent = capability ? (
    <div className="flex flex-col gap-2 pt-1 text-micro text-muted-foreground">
      <p>{capability.reason}</p>
      {capability.adapters.map(route => (
        <p key={route.id}>
          <span className="font-medium text-foreground">{route.name}</span>
          {" · " + route.note}
        </p>
      ))}
      <p>
        {capability.provider === "codex"
          ? "额度归属于对应账号，不同账号与资源池分开计算。"
          : "登录信息仅加密保存在本机，查看本页不会主动发起请求。"}
      </p>
      {capability.provider === "codex" && host.available ? (
        <div>
          <Button variant="ghost" size="compact" onClick={host.choose}>
            {"Codex CLI 不在默认位置？选择 codex.exe…"}
          </Button>
        </div>
      ) : null}
    </div>
  ) : null;

  return (
    <Sheet
      open={Boolean(selection && capability)}
      onOpenChange={open => {
        if (!open) onClose();
      }}
      placement="right"
      floating
      size="lg"
      scrollable
      title={capability?.name || "额度详情"}
      subtitle={headerSubtitle}
      icon={capability ? <AgentMark agent={capability.provider} variant="icon" size={24} /> : undefined}
      footer={footer}
    >
      {capability ? (
        <div ref={body} className="flex flex-col gap-6 pb-2" data-quota-details>
          {list.length > 1 ? (
            <nav className="flex flex-wrap items-center gap-1.5" aria-label="连接">
              {list.map(account => {
                const isCurrent = activeFocusedAccount === account.id;
                return (
                  <Button
                    key={account.id}
                    variant={isCurrent ? "secondary" : "ghost"}
                    size="compact"
                    onClick={() => jump(account.id)}
                  >
                    {m.displayName(account.id, account.alias || capability.name)}
                  </Button>
                );
              })}
            </nav>
          ) : null}

          {list.length ? (
            list.map((account, idx) => (
              <div key={account.id} className={idx > 0 ? "border-t border-border/50 pt-6" : undefined}>
                <AccountDetails
                  host={host}
                  account={account}
                  capability={capability}
                  cardKey={keys.get(account.id) ?? null}
                  multiAccount={list.length > 1}
                />
              </div>
            ))
          ) : (
            <div className="flex flex-col gap-4">
              <div className="rounded-2xl bg-surface-1 p-4 text-caption text-muted-foreground">
                {"尚未连接此服务的额度账号，连接后将在此展示各窗口余量、积分包到期与同步记录。"}
              </div>
              <CardSettings host={host} id={"agent:" + capability.provider} fallback={capability.name} movable={false} />
            </div>
          )}

          {list.length ? (
            <div className="border-t border-border/45 pt-3">
              <Disclosure flush summary={<span className="text-caption text-muted-foreground">{"读取方式与隐私说明"}</span>}>
                {readMethodContent}
              </Disclosure>
            </div>
          ) : (
            <section className="flex flex-col gap-2 border-t border-border/45 pt-4">
              <h3 className="text-caption font-semibold text-foreground">{"读取方式"}</h3>
              {readMethodContent}
            </section>
          )}
        </div>
      ) : null}
    </Sheet>
  );
}
