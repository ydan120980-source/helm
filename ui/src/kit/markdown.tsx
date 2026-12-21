import { Fragment, memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "motion/react";
import { IconPhoto, IconX } from "@tabler/icons-react";
import { instant, reducedFade, spring } from "@ui/design/motion";
import { portalRoot } from "@/lib/portal-root";
import { CopyButton } from "./extended-controls";
import { codeTokens } from "./code-tokens";
import { useKitMotion } from "./motion-mode";

// Markdown as the Agents write it (SESSIONS-READER-20261101.md), rendered to elements: never parsed as HTML.
// An http(s) link, written as one or bare, is opened through onLink when clicked (the address in its title);
// without onLink it stays text. Only images carried in the record itself (a data URL of a raster type) are
// shown; any other image reads as its alt text. A find phrase is marked in every text run.
type Block =
  | { kind: "code"; lang: string; text: string }
  | { kind: "heading"; level: number; text: string }
  | { kind: "quote"; text: string }
  | { kind: "list"; ordered: boolean; start: number; items: string[] }
  | { kind: "table"; head: string[]; rows: string[][] }
  | { kind: "video"; src: string; poster?: string }
  | { kind: "rule" }
  | { kind: "paragraph"; text: string };

const FENCE = /^\s{0,3}(`{3,}|~{3,})\s*([\w+#.-]*)/, HEADING = /^\s{0,3}(#{1,6})\s+(.*?)\s*#*\s*$/, RULE = /^\s{0,3}([-*_])(\s*\1){2,}\s*$/;
const QUOTE = /^\s{0,3}>\s?/, BULLET = /^\s{0,3}([-*+]|\d{1,9}[.)])\s+/, DIVIDER = /^\s*\|?\s*:?-{2,}:?\s*(\|\s*:?-{2,}:?\s*)*\|?\s*$/;
const VIDEO_TOKEN = /^@@QD_VIDEO@@([^|@]+)(?:\|([^@]*))?@@$/;
const STANDALONE_MEDIA_URL = /^https:\/\/(?:github\.com\/user-attachments\/assets\/[a-f0-9-]+|[^\s<>"]+\.(?:mp4|webm|mov)(?:\?[^\s<>"]*)?)$/i;
const REF_DEF = /^\s{0,3}\[([^\]]+)\]:\s*<?([^\s>]+)>?(?:\s+(?:"[^"]*"|'[^']*'|\([^)]*\)))?\s*$/;
const starts = (line: string, next: string | undefined) => FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line) || BULLET.test(line) || VIDEO_TOKEN.test(line.trim()) || STANDALONE_MEDIA_URL.test(line.trim()) || (line.includes("|") && next !== undefined && DIVIDER.test(next));
const cells = (row: string) => row.trim().replace(/^\||\|$/g, "").split("|").map(cell => cell.trim());

function decodeEntities(text: string): string {
  return text
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, "\"")
    .replace(/&#39;|&apos;/g, "'")
    .replace(/&nbsp;/g, " ");
}

const ATTR_RE = new Map<string, RegExp>();
function readAttr(attrs: string, name: string): string {
  const key = name.toLowerCase();
  let re = ATTR_RE.get(key);
  if (!re) {
    re = new RegExp(`(?:^|\\s)${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s"'=<>` + "`" + `]+))`, "i");
    ATTR_RE.set(key, re);
  }
  const m = re.exec(attrs);
  return decodeEntities((m?.[1] ?? m?.[2] ?? m?.[3] ?? "").trim());
}

/** Normalize common GitHub README HTML constructs into pure Markdown outside fenced code blocks,
 *  so React renders crisp elements without ever invoking innerHTML or dumping raw tags. */
function normalizeHtmlSegment(segment: string): string {
  if (!segment.includes("<")) return segment;
  let out = segment;
  // Strip HTML comments
  out = out.replace(/<!--[\s\S]*?-->/g, "");
  // Convert <video ...>...</video> into a safe media block marker (extracts src or <source src>)
  out = out.replace(/<video\b([^>]*)>([\s\S]*?)<\/video>/gi, (_, vAttrs: string, inner: string) => {
    let src = readAttr(vAttrs, "src");
    if (!src) {
      const sourceMatch = /<source\b([^>]*)>/i.exec(inner);
      if (sourceMatch) src = readAttr(sourceMatch[1], "src");
    }
    const poster = readAttr(vAttrs, "poster");
    return src ? `\n@@QD_VIDEO@@${src}|${poster}@@\n` : "";
  });
  out = out.replace(/<video\b([^>]*)\/?>/gi, (_, vAttrs: string) => {
    const src = readAttr(vAttrs, "src");
    const poster = readAttr(vAttrs, "poster");
    return src ? `\n@@QD_VIDEO@@${src}|${poster}@@\n` : "";
  });
  // Unwrap <picture>...</picture> keeping its <img> fallback (or first <source srcset> if <img> has no src)
  out = out.replace(/<picture\b[^>]*>([\s\S]*?)<\/picture>/gi, (_, inner: string) => {
    const img = /<img\b([^>]*)>/i.exec(inner);
    if (img) {
      const existingSrc = readAttr(img[1], "src");
      if (existingSrc) return img[0];
    }
    const source = /<source\b([^>]*)>/i.exec(inner);
    const srcset = source ? readAttr(source[1], "srcset").split(/[\s,]+/)[0] : "";
    const alt = img ? readAttr(img[1], "alt") : "";
    return srcset ? `![${alt}](${srcset})` : "";
  });
  // Convert <a href="..."><img .../></a> into nested Markdown linked-badge syntax [![alt](src)](href)
  out = out.replace(/<a\b([^>]*)>\s*<img\b([^>]*)>\s*<\/a>/gi, (_, aAttrs: string, imgAttrs: string) => {
    const href = readAttr(aAttrs, "href");
    const src = readAttr(imgAttrs, "src");
    const alt = readAttr(imgAttrs, "alt") || readAttr(aAttrs, "title");
    if (href && src) return `[![${alt || "Link"}](${src})](${href})`;
    if (href && alt) return `[${alt}](${href})`;
    return src ? `![${alt}](${src})` : "";
  });
  // Convert <a href="...">text</a> into [text](href)
  out = out.replace(/<a\b([^>]*)>([\s\S]*?)<\/a>/gi, (_, aAttrs: string, inner: string) => {
    const href = readAttr(aAttrs, "href");
    const clean = decodeEntities(inner.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim());
    if (href && clean) return `[${clean}](${href})`;
    return clean;
  });
  // Convert standalone <img .../> into ![alt](src)
  out = out.replace(/<img\b([^>]*)>/gi, (_, imgAttrs: string) => {
    const src = readAttr(imgAttrs, "src");
    const alt = readAttr(imgAttrs, "alt");
    if (!alt && !src) return "";
    return `![${alt}](${src || "#"})`;
  });
  // Convert HTML headings <h1..h6>...</h1..h6>
  out = out.replace(/<h([1-6])\b[^>]*>([\s\S]*?)<\/h\1>/gi, (_, lvl: string, inner: string) => {
    const clean = decodeEntities(inner.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim());
    return clean ? `\n${"#".repeat(Number(lvl))} ${clean}\n` : "";
  });
  // Convert <summary>...</summary> to bold label
  out = out.replace(/<summary\b[^>]*>([\s\S]*?)<\/summary>/gi, (_, inner: string) => {
    const clean = decodeEntities(inner.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim());
    return clean ? `\n**${clean}**\n` : "";
  });
  // Convert <br> and <hr>
  out = out.replace(/<br\s*\/?>/gi, "\n");
  out = out.replace(/<hr\s*\/?>/gi, "\n---\n");
  // Convert inline semantic tags
  out = out.replace(/<(strong|b)\b[^>]*>([\s\S]*?)<\/\1>/gi, (_, _t: string, inner: string) => `**${inner.trim()}**`);
  out = out.replace(/<(em|i)\b[^>]*>([\s\S]*?)<\/\1>/gi, (_, _t: string, inner: string) => `*${inner.trim()}*`);
  out = out.replace(/<(code|kbd)\b[^>]*>([\s\S]*?)<\/\1>/gi, (_, _t: string, inner: string) => "`" + decodeEntities(inner.replace(/<[^>]+>/g, "").trim()) + "`");
  // Convert <li>...</li> inside HTML lists
  out = out.replace(/<li\b[^>]*>([\s\S]*?)<\/li>/gi, (_, inner: string) => {
    const clean = inner.replace(/<\/?(?:p|div|span)\b[^>]*>/gi, " ").replace(/\s+/g, " ").trim();
    return clean ? `\n- ${clean}` : "";
  });
  // Strip remaining purely structural/presentational HTML wrapper tags
  out = out.replace(/<\/?(?:div|p|span|center|section|article|header|footer|main|aside|nav|details|figure|figcaption|ul|ol|table|thead|tbody|tr|td|th|sub|sup|small|font|source|align|colgroup|col)\b[^>]*>/gi, "\n");
  // Collapse adjacent badge-only / image-only lines onto one horizontal row just like GitHub Web
  out = out.replace(/(^[ \t]*(?:\[!\[[^\]]*\]\([^)]+\)\]\([^)]+\)|!\[[^\]]*\]\([^)]+\))[ \t]*)\n+(?=[ \t]*(?:\[!\[[^\]]*\]\([^)]+\)\]\([^)]+\)|!\[[^\]]*\]\([^)]+\))[ \t]*$)/gm, "$1 ");
  return decodeEntities(out);
}

function resolveRefLinks(segment: string, refs: Map<string, string>): string {
  if (!refs.size || !segment.includes("[")) return segment;
  let out = segment;
  const lookup = (id: string) => refs.get(id.trim().toLowerCase());
  // 1. [![alt][img-id]][href-id]
  out = out.replace(/\[!\[([^\]]*)\]\[([^\]]*)\]\]\[([^\]]*)\]/g, (full, alt: string, imgId: string, hrefId: string) => {
    const imgUrl = lookup(imgId || alt);
    const hrefUrl = lookup(hrefId || alt);
    return imgUrl && hrefUrl ? `[![${alt}](${imgUrl})](${hrefUrl})` : full;
  });
  // 2. [![alt](img-url)][href-id]
  out = out.replace(/\[!\[([^\]]*)\]\(([^)\s]+)\)\]\[([^\]]*)\]/g, (full, alt: string, imgUrl: string, hrefId: string) => {
    const hrefUrl = lookup(hrefId || alt);
    return hrefUrl ? `[![${alt}](${imgUrl})](${hrefUrl})` : full;
  });
  // 3. [![alt][img-id]](href-url)
  out = out.replace(/\[!\[([^\]]*)\]\[([^\]]*)\]\]\(([^)\s]+)\)/g, (full, alt: string, imgId: string, hrefUrl: string) => {
    const imgUrl = lookup(imgId || alt);
    return imgUrl ? `[![${alt}](${imgUrl})](${hrefUrl})` : full;
  });
  // 4. ![alt][img-id]
  out = out.replace(/!\[([^\]]*)\]\[([^\]]*)\]/g, (full, alt: string, imgId: string) => {
    const imgUrl = lookup(imgId || alt);
    return imgUrl ? `![${alt}](${imgUrl})` : full;
  });
  // 5. [text][id]
  out = out.replace(/(?<!!)\[([^\]]+)\]\[([^\]]*)\]/g, (full, text: string, id: string) => {
    const url = lookup(id || text);
    return url ? `[${text}](${url})` : full;
  });
  // Collapse adjacent resolved badge lines onto one horizontal row
  out = out.replace(/(^[ \t]*(?:\[!\[[^\]]*\]\([^)]+\)\]\([^)]+\)|!\[[^\]]*\]\([^)]+\))[ \t]*)\n+(?=[ \t]*(?:\[!\[[^\]]*\]\([^)]+\)\]\([^)]+\)|!\[[^\]]*\]\([^)]+\))[ \t]*$)/gm, "$1 ");
  return out;
}

function preprocessMarkdown(source: string): string {
  const lines = source.replace(/\r\n?/g, "\n").split("\n");
  // Pass 1: collect reference-style link/image definitions outside fenced code blocks
  const refs = new Map<string, string>();
  const kept: string[] = [];
  let inFence: string | null = null;
  for (const line of lines) {
    if (inFence) {
      kept.push(line);
      if (line.trimStart().startsWith(inFence)) inFence = null;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      inFence = fence[1];
      kept.push(line);
      continue;
    }
    const def = REF_DEF.exec(line);
    if (def) {
      refs.set(def[1].trim().toLowerCase(), decodeEntities(def[2].trim()));
      continue;
    }
    kept.push(line);
  }
  // Pass 2: normalize HTML and resolve reference links outside fenced code blocks
  const chunks: string[] = [];
  let plain: string[] = [];
  inFence = null;
  const flushPlain = () => {
    if (!plain.length) return;
    chunks.push(resolveRefLinks(normalizeHtmlSegment(plain.join("\n")), refs));
    plain = [];
  };
  for (const line of kept) {
    if (inFence) {
      chunks.push(line);
      if (line.trimStart().startsWith(inFence)) inFence = null;
      continue;
    }
    const fence = FENCE.exec(line);
    if (fence) {
      flushPlain();
      inFence = fence[1];
      chunks.push(line);
    } else {
      plain.push(line);
    }
  }
  flushPlain();
  return chunks.join("\n");
}

// Bounded pure-function parse LRU so scrolled-back turns skip redundant regex & block parsing.
const MD_LRU_MAX = 256;
const MD_LRU_MAX_CHARS = 32_768;
const mdCache = new Map<string, Block[]>();

export function clearMarkdownCache(): void {
  mdCache.clear();
}

export function parseMarkdown(source: string): Block[] {
  const cacheable = source.length > 0 && source.length <= MD_LRU_MAX_CHARS;
  if (cacheable) {
    const hit = mdCache.get(source);
    if (hit) {
      mdCache.delete(source);
      mdCache.set(source, hit);
      return hit;
    }
  }
  const blocks = parseMarkdownUncached(source);
  if (cacheable) {
    if (mdCache.size >= MD_LRU_MAX) {
      const oldest = mdCache.keys().next().value;
      if (oldest !== undefined) mdCache.delete(oldest);
    }
    mdCache.set(source, blocks);
  }
  return blocks;
}

function parseMarkdownUncached(source: string): Block[] {
  const lines = preprocessMarkdown(source).replace(/\r\n?/g, "\n").split("\n"), blocks: Block[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i], fence = FENCE.exec(line);
    if (fence) {
      const body: string[] = []; i++;
      while (i < lines.length && !lines[i].trimStart().startsWith(fence[1])) body.push(lines[i++]);
      i++; blocks.push({ kind: "code", lang: fence[2], text: body.join("\n") }); continue;
    }
    if (!line.trim()) { i++; continue; }
    const videoMatch = VIDEO_TOKEN.exec(line.trim());
    if (videoMatch) {
      blocks.push({ kind: "video", src: videoMatch[1], poster: videoMatch[2] || undefined });
      i++;
      continue;
    }
    if (STANDALONE_MEDIA_URL.test(line.trim())) {
      blocks.push({ kind: "video", src: line.trim() });
      i++;
      continue;
    }
    const heading = HEADING.exec(line);
    if (heading) { blocks.push({ kind: "heading", level: heading[1].length, text: heading[2] }); i++; continue; }
    if (RULE.test(line)) { blocks.push({ kind: "rule" }); i++; continue; }
    if (QUOTE.test(line)) { const quote: string[] = []; while (i < lines.length && QUOTE.test(lines[i])) quote.push(lines[i++].replace(QUOTE, "")); blocks.push({ kind: "quote", text: quote.join("\n") }); continue; }
    if (BULLET.test(line)) {
      const ordered = /^\s{0,3}\d/.test(line), items: string[] = [];
      while (i < lines.length && (BULLET.test(lines[i]) || (items.length > 0 && /^\s{2,}\S/.test(lines[i])))) {
        if (BULLET.test(lines[i])) items.push(lines[i].replace(BULLET, "")); else items[items.length - 1] += "\n" + lines[i].trim();
        i++;
      }
      blocks.push({ kind: "list", ordered, start: ordered ? parseInt(line.trim(), 10) || 1 : 1, items }); continue;
    }
    if (line.includes("|") && i + 1 < lines.length && DIVIDER.test(lines[i + 1])) {
      const head = cells(line), rows: string[][] = []; i += 2;
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) rows.push(cells(lines[i++]));
      blocks.push({ kind: "table", head, rows }); continue;
    }
    const paragraph: string[] = [line]; i++;
    while (i < lines.length && lines[i].trim() && !starts(lines[i], lines[i + 1])) paragraph.push(lines[i++]);
    blocks.push({ kind: "paragraph", text: paragraph.join("\n") });
  }
  return blocks;
}

/** Text with every occurrence of query (lower case) marked; the current find result is marked strongest. */
export function Highlight({ text, query, current }: { text: string; query: string; current?: boolean }) {
  if (!query) return <>{text}</>;
  const lower = text.toLowerCase(), parts: ReactNode[] = [];
  let from = 0, at = lower.indexOf(query), n = 0;
  while (at >= 0 && n < 400) {
    parts.push(text.slice(from, at));
    parts.push(<mark key={"m" + n} data-find-mark data-find-current={current || undefined} className={"rounded-lg px-0.5 " + (current ? "bg-foreground text-background" : "bg-selected text-inherit")}>{text.slice(at, at + query.length)}</mark>);
    from = at + query.length; at = lower.indexOf(query, from); n++;
  }
  parts.push(text.slice(from));
  return <>{parts.map((part, index) => <Fragment key={index}>{part}</Fragment>)}</>;
}

export interface MarkdownHeading {
  id: string;
  level: number;
  text: string;
}

export function extractMarkdownHeadings(source: string): MarkdownHeading[] {
  const blocks = parseMarkdown(source);
  const out: MarkdownHeading[] = [];
  let idx = 0;
  for (const block of blocks) {
    if (block.kind === "heading") {
      const plain = block.text.replace(/[`*_~[\]()]/g, "").trim();
      out.push({ id: `md-h-${idx}`, level: block.level, text: plain || block.text });
      idx++;
    }
  }
  return out;
}

const INLINE = /(`+)([^`]|[^`][\s\S]*?[^`])\1(?!`)|\[!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|!\[([^\]]*)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|\[([^\]]+)\]\(([^)\s]+)(?:\s+"[^"]*")?\)|\*\*(?=\S)([\s\S]+?)\*\*|~~(?=\S)([\s\S]+?)~~|\*(?=[^\s*])([^*]+?)\*|(?<![\w])_(?=[^\s_])([^_]+?)_(?![\w])|(https?:\/\/[^\s<>()\[\]"'`]+[^\s<>()\[\]"'`.,;:!?。，；：！？）])/g;
type Link = ((url: string) => void) | undefined;
const WEB = /^https?:\/\//i;
function isRelativeHref(url: string): boolean {
  const trimmed = url.trim();
  return Boolean(trimmed) && !trimmed.startsWith("#") && !/^[a-z][a-z0-9+.-]*:/i.test(trimmed);
}
function LinkText({ url, onLink, onRelativeLink, children }: { url: string; onLink: Link; onRelativeLink?: Link; children: ReactNode }) {
  if (onLink && WEB.test(url)) {
    return <button type="button" title={url} onClick={() => onLink(url)} data-md-link
      className="inline cursor-pointer rounded-lg text-left text-inherit underline underline-offset-4 outline-none hover:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring">{children}</button>;
  }
  if (onRelativeLink && isRelativeHref(url)) {
    return <button type="button" title={url} onClick={() => onRelativeLink(url)} data-md-rel-link
      className="inline cursor-pointer rounded-lg text-left text-inherit underline underline-offset-4 outline-none hover:text-muted-foreground focus-visible:ring-1 focus-visible:ring-ring">{children}</button>;
  }
  return <span title={url} className="underline underline-offset-4">{children}</span>;
}
function safeDecodeLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "";
  try {
    return decodeURIComponent(trimmed);
  } catch {
    return trimmed;
  }
}

function resolveImageUrl(src: string, imageBaseUrl?: string): string | null {
  const trimmed = src.trim();
  if (!trimmed) return null;
  if (/^https:\/\//i.test(trimmed)) {
    // Rewrite GitHub blob/raw pages to raw.githubusercontent.com so images render directly instead of HTML 200s
    const ghBlob = /^https:\/\/github\.com\/([^/]+\/[^/]+)\/(?:blob|raw)\/([^?#]+)(?:\?[^#]*)?$/i.exec(trimmed);
    if (ghBlob) return `https://raw.githubusercontent.com/${ghBlob[1]}/${ghBlob[2]}`;
    return trimmed;
  }
  if (/^\/\//.test(trimmed)) return "https:" + trimmed;
  if (imageBaseUrl && !/^[a-z][a-z0-9+.-]*:/i.test(trimmed)) {
    const base = imageBaseUrl.replace(/\/+$/, "");
    const rel = trimmed.replace(/^\.?\//, "");
    return `${base}/${rel}`;
  }
  return null;
}

function isLikelyBadge(url: string, alt: string): boolean {
  const lower = url.toLowerCase();
  return (
    lower.includes("shields.io") ||
    lower.includes("badge") ||
    lower.includes("trendshift.io") ||
    lower.includes("star-history.com") ||
    lower.includes("codecov.io") ||
    lower.includes("coveralls.io") ||
    lower.includes("travis-ci") ||
    lower.includes("badgen.net") ||
    (lower.includes("github.com") && lower.includes("/badge.svg")) ||
    (alt.length > 0 && alt.length <= 24 && lower.endsWith(".svg"))
  );
}

function RemoteImage({ src, alt, href, onLink, onPreview }: { src: string; alt: string; href?: string; onLink?: Link; onPreview?: (src: string, alt: string) => void }) {
  const [mode, setMode] = useState<"img" | "video" | "fallback">("img");
  const label = safeDecodeLabel(alt);
  if (mode === "video") {
    return (
      <video
        src={src}
        controls
        playsInline
        preload="metadata"
        onError={() => setMode("fallback")}
        className="my-2 max-h-96 w-full max-w-2xl rounded-xl bg-surface-2"
      />
    );
  }
  if (mode === "fallback") {
    return <BadgeChip label={label || "查看图片"} url={href ?? src} onLink={onLink} />;
  }
  const badge = isLikelyBadge(src, label);
  const img = (
    <img
      src={src}
      alt={label}
      loading="lazy"
      decoding="async"
      referrerPolicy="no-referrer"
      onError={() => {
        if (/github\.com\/user-attachments\/assets\/|\.(?:mp4|webm|mov)(?:$|\?)/i.test(src)) {
          setMode("video");
        } else {
          setMode("fallback");
        }
      }}
      className={badge ? "mr-1.5 my-0.5 inline-block max-h-14 w-auto max-w-full rounded-lg align-middle" : "my-1.5 inline-block max-h-96 max-w-full rounded-xl bg-surface-1 object-contain align-middle ring-1 ring-border/40"}
    />
  );
  if (href && onLink && WEB.test(href)) {
    return (
      <button
        type="button"
        title={href}
        onClick={() => onLink(href)}
        data-md-link
        className="inline-block cursor-pointer rounded-lg align-middle outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        {img}
      </button>
    );
  }
  if (!badge && onPreview) {
    return (
      <button
        type="button"
        title={label ? `${label} · 点击查看大图` : "点击查看大图"}
        onClick={() => onPreview(src, label)}
        data-md-image-zoom
        className="inline-block cursor-zoom-in rounded-xl align-middle outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        {img}
      </button>
    );
  }
  return img;
}

const LOCAL_IMG_CACHE = new Map<string, string | null>();
const MAX_LOCAL_IMG_CACHE = 160;
function cacheLocalImage(key: string, value: string | null) {
  if (LOCAL_IMG_CACHE.size >= MAX_LOCAL_IMG_CACHE) {
    const first = LOCAL_IMG_CACHE.keys().next().value;
    if (first !== undefined) LOCAL_IMG_CACHE.delete(first);
  }
  LOCAL_IMG_CACHE.set(key, value);
}

function LocalImage({
  src,
  alt,
  href,
  cachePrefix,
  resolveLocalImage,
  onLink,
  onRelativeLink,
  onPreview,
}: {
  src: string;
  alt: string;
  href?: string;
  cachePrefix: string;
  resolveLocalImage: (src: string) => Promise<string | null>;
  onLink?: Link;
  onRelativeLink?: Link;
  onPreview?: (src: string, alt: string) => void;
}) {
  const cacheKey = `${cachePrefix}\0${src}`;
  const [dataUrl, setDataUrl] = useState<string | null | undefined>(() =>
    LOCAL_IMG_CACHE.has(cacheKey) ? LOCAL_IMG_CACHE.get(cacheKey) : undefined,
  );

  useEffect(() => {
    if (LOCAL_IMG_CACHE.has(cacheKey)) {
      setDataUrl(LOCAL_IMG_CACHE.get(cacheKey));
      return;
    }
    let live = true;
    setDataUrl(undefined);
    void resolveLocalImage(src).then(
      url => {
        cacheLocalImage(cacheKey, url);
        if (live) setDataUrl(url);
      },
      () => {
        cacheLocalImage(cacheKey, null);
        if (live) setDataUrl(null);
      },
    );
    return () => { live = false; };
  }, [cacheKey, src, resolveLocalImage]);

  const label = safeDecodeLabel(alt);
  if (dataUrl === undefined) {
    return (
      <span className="my-1.5 inline-flex items-center gap-1.5 rounded-xl bg-surface-2 px-3 py-2 text-micro text-muted-foreground" data-md-local-img="loading">
        <IconPhoto size={14} aria-hidden="true" />
        <span>{label || src}</span>
      </span>
    );
  }
  if (!dataUrl) {
    if (href && onLink && WEB.test(href)) {
      return <BadgeChip label={label || src} url={href} onLink={onLink} />;
    }
    if (href && onRelativeLink && isRelativeHref(href)) {
      return (
        <button
          type="button"
          title={href}
          onClick={() => onRelativeLink(href)}
          className="mr-1.5 inline-flex cursor-pointer items-center gap-1 rounded-lg bg-surface-2 px-2 py-0.5 text-micro font-medium text-foreground"
        >
          {label || src}
        </button>
      );
    }
    return <BadgeChip label={label || src} onLink={undefined} />;
  }
  const badge = isLikelyBadge(src, label);
  const img = (
    <img
      src={dataUrl}
      alt={label || src}
      loading="lazy"
      decoding="async"
      data-md-local-img="ready"
      className={badge ? "mr-1.5 my-0.5 inline-block max-h-14 w-auto max-w-full rounded-lg align-middle" : "my-1.5 inline-block max-h-96 max-w-full rounded-xl bg-surface-1 object-contain align-middle ring-1 ring-border/40"}
    />
  );
  if (href && onLink && WEB.test(href)) {
    return (
      <button type="button" title={href} onClick={() => onLink(href)} data-md-link className="inline-block cursor-pointer rounded-lg align-middle outline-none focus-visible:ring-1 focus-visible:ring-ring">
        {img}
      </button>
    );
  }
  if (!badge && onPreview) {
    return (
      <button
        type="button"
        title={(label || src) + " · 点击查看大图"}
        onClick={() => onPreview(dataUrl, label || src)}
        data-md-image-zoom
        className="inline-block cursor-zoom-in rounded-xl align-middle outline-none focus-visible:ring-1 focus-visible:ring-ring"
      >
        {img}
      </button>
    );
  }
  return img;
}

function RemoteVideo({ src, poster, imageBaseUrl, onLink }: { src: string; poster?: string; imageBaseUrl?: string; onLink?: Link }) {
  const resolved = resolveImageUrl(src, imageBaseUrl);
  const resolvedPoster = poster ? resolveImageUrl(poster, imageBaseUrl) ?? undefined : undefined;
  const [mode, setMode] = useState<"video" | "img" | "fallback">("video");
  if (!resolved) return null;
  if (mode === "img") {
    return <RemoteImage src={resolved} alt="预览媒体" href={resolved} onLink={onLink} />;
  }
  if (mode === "fallback") {
    return <LinkText url={resolved} onLink={onLink}>{resolved}</LinkText>;
  }
  return (
    <div className="my-1" data-md-video>
      <video
        src={resolved}
        poster={resolvedPoster}
        controls
        playsInline
        preload="metadata"
        onError={() => setMode(/github\.com\/user-attachments\/assets\//i.test(resolved) ? "img" : "fallback")}
        className="max-h-96 w-full max-w-2xl rounded-xl bg-surface-2"
      />
    </div>
  );
}

function BadgeChip({ label, url, onLink }: { label: string; url?: string; onLink: Link }) {
  const text = safeDecodeLabel(label) || "链接";
  const cls = "mr-1.5 inline-flex items-center gap-1 rounded-lg bg-surface-2 px-2 py-0.5 align-baseline text-micro font-medium text-foreground no-underline";
  return url && onLink && WEB.test(url)
    ? <button type="button" title={url} onClick={() => onLink(url)} data-md-link className={cls + " cursor-pointer hover:bg-hover outline-none focus-visible:ring-1 focus-visible:ring-ring"}>{text}</button>
    : <span title={url} className={cls}>{text}</span>;
}

interface InlineOpts {
  onLink?: Link;
  onRelativeLink?: Link;
  allowRemoteImages?: boolean;
  imageBaseUrl?: string;
  resolveLocalImage?: (src: string) => Promise<string | null>;
  localImageKey?: string;
  onPreview?: (src: string, alt: string) => void;
}

const RASTER = /^data:image\/(png|jpeg|gif|webp|svg\+xml);base64,[A-Za-z0-9+/=]+$/;
function inline(text: string, query: string, current: boolean | undefined, key = "", opts: InlineOpts = {}): ReactNode[] {
  const { onLink, onRelativeLink, allowRemoteImages = false, imageBaseUrl, resolveLocalImage, localImageKey = "", onPreview } = opts;
  const out: ReactNode[] = []; let from = 0, n = 0;
  for (const match of text.matchAll(INLINE)) {
    const at = match.index ?? 0, k = key + "." + n++;
    if (at > from) out.push(<Highlight key={k + "t"} text={text.slice(from, at)} query={query} current={current} />);
    if (match[1]) out.push(<code key={k} className="rounded-lg bg-surface-2 px-1 font-mono text-caption"><Highlight text={match[2]} query={query} current={current} /></code>);
    else if (match[5] !== undefined) {
      // Linked badge/image [![alt](img)](url)
      const label = safeDecodeLabel(match[3]);
      if (RASTER.test(match[4])) {
        out.push(<LinkText key={k} url={match[5]} onLink={onLink} onRelativeLink={onRelativeLink}><img src={match[4]} alt={label} className="inline-block max-h-96 rounded-xl" /></LinkText>);
      } else if (resolveLocalImage && isRelativeHref(match[4])) {
        out.push(<LocalImage key={k} src={match[4]} alt={label} href={match[5]} cachePrefix={localImageKey} resolveLocalImage={resolveLocalImage} onLink={onLink} onRelativeLink={onRelativeLink} onPreview={onPreview} />);
      } else if (allowRemoteImages) {
        const resolved = resolveImageUrl(match[4], imageBaseUrl);
        out.push(resolved
          ? <RemoteImage key={k} src={resolved} alt={label} href={match[5]} onLink={onLink} onPreview={onPreview} />
          : <BadgeChip key={k} label={label || "查看链接"} url={match[5]} onLink={onLink} />);
      } else {
        out.push(<BadgeChip key={k} label={label || "查看链接"} url={match[5]} onLink={onLink} />);
      }
    }
    else if (match[7] !== undefined) {
      // Standalone image ![alt](src)
      const alt = safeDecodeLabel(match[6]);
      if (RASTER.test(match[7])) {
        out.push(
          onPreview ? (
            <button key={k} type="button" title={(alt || "图片") + " · 点击查看大图"} onClick={() => onPreview(match[7], alt)} className="inline-block cursor-zoom-in rounded-xl align-middle">
              <img src={match[7]} alt={alt} className="inline-block max-h-96 rounded-xl" />
            </button>
          ) : (
            <img key={k} src={match[7]} alt={alt} className="inline-block max-h-96 rounded-xl" />
          ),
        );
      } else if (resolveLocalImage && isRelativeHref(match[7])) {
        out.push(<LocalImage key={k} src={match[7]} alt={alt} cachePrefix={localImageKey} resolveLocalImage={resolveLocalImage} onLink={onLink} onRelativeLink={onRelativeLink} onPreview={onPreview} />);
      } else if (allowRemoteImages) {
        const resolved = resolveImageUrl(match[7], imageBaseUrl);
        if (resolved) out.push(<RemoteImage key={k} src={resolved} alt={alt} onLink={onLink} onPreview={onPreview} />);
        else if (alt) out.push(<BadgeChip key={k} label={alt} onLink={undefined} />);
      } else if (alt) {
        out.push(<BadgeChip key={k} label={alt} onLink={undefined} />);
      }
    }
    else if (match[8] !== undefined) out.push(<LinkText key={k} url={match[9]} onLink={onLink} onRelativeLink={onRelativeLink}>{inline(match[8], query, current, k, { ...opts, onLink: undefined, onRelativeLink: undefined })}</LinkText>);
    else if (match[10] !== undefined) out.push(<strong key={k} className="font-semibold">{inline(match[10], query, current, k, opts)}</strong>);
    else if (match[11] !== undefined) out.push(<s key={k}>{inline(match[11], query, current, k, opts)}</s>);
    else if (match[14] !== undefined) out.push(<LinkText key={k} url={match[14]} onLink={onLink} onRelativeLink={onRelativeLink}><Highlight text={match[14]} query={query} current={current} /></LinkText>);
    else out.push(<em key={k}>{inline(match[12] ?? match[13] ?? "", query, current, k, opts)}</em>);
    from = at + match[0].length;
  }
  if (from < text.length) out.push(<Highlight key={key + "end"} text={text.slice(from)} query={query} current={current} />);
  return out;
}

// Code keeps its colours off while a find marks it, and past this size. Only blocks near the view are coloured and a
// block far away goes back to plain text: colouring every block of a 300-turn session measured 118 MB of renderer
// memory (docs/m2/UI-READER-PARSING-20261102.md). The text is the same either way, so nothing moves.
const COLOUR_LIMIT = 64 * 1024;
const TOKEN_CLASS = { keyword: "ff-code-keyword", string: "ff-code-string", comment: "ff-code-comment", number: "ff-code-number" } as const;
const codeVisCallbacks = new Map<Element, (near: boolean) => void>();
let sharedCodeObserver: IntersectionObserver | undefined;
function observeCodeVisible(element: Element, onChange: (near: boolean) => void) {
  sharedCodeObserver ??= new IntersectionObserver(entries => {
    for (const entry of entries) codeVisCallbacks.get(entry.target)?.(entry.isIntersecting);
  }, { rootMargin: "400px 0px" });
  codeVisCallbacks.set(element, onChange);
  sharedCodeObserver.observe(element);
  return () => {
    sharedCodeObserver?.unobserve(element);
    codeVisCallbacks.delete(element);
    if (!codeVisCallbacks.size) {
      sharedCodeObserver?.disconnect();
      sharedCodeObserver = undefined;
    }
  };
}
function CodeText({ text, lang, query, current }: { text: string; lang: string; query: string; current?: boolean }) {
  const box = useRef<HTMLSpanElement>(null), [near, setNear] = useState(false);
  useEffect(() => {
    const element = box.current; if (!element || query || !lang || text.length > COLOUR_LIMIT) return;
    return observeCodeVisible(element, setNear);
  }, [text, lang, query]);
  const tokens = useMemo(() => near && !query ? codeTokens(text, lang) : null, [near, text, lang, query]);
  return <span ref={box}>{tokens ? tokens.map((token, index) => token.kind ? <span key={index} className={TOKEN_CLASS[token.kind]} data-code-token={token.kind}>{token.text}</span> : <Fragment key={index}>{token.text}</Fragment>) : <Highlight text={text} query={query} current={current} />}</span>;
}
function BlockView({ block, query, current, opts, onCopyCode, headingId }: { block: Block; query: string; current?: boolean; opts: InlineOpts; onCopyCode?: (text: string) => Promise<boolean>; headingId?: string }) {
  switch (block.kind) {
    case "code": return <div className="flex min-w-0 flex-col overflow-hidden rounded-xl bg-surface-2 ring-1 ring-border/40" data-md-code>
      {block.lang || onCopyCode ? <span className="flex min-h-8 items-center justify-between gap-2 border-b border-border/50 bg-surface-1/60 px-3">
        <span className="font-mono text-micro text-muted-foreground">{block.lang || "text"}</span>
        {onCopyCode ? <CopyButton size="compact" label="复制代码" onCopy={() => onCopyCode(block.text)} /> : null}
      </span> : null}
      <pre className="max-h-96 overflow-auto whitespace-pre-wrap break-all p-4 font-mono text-caption text-foreground"><CodeText text={block.text} lang={block.lang} query={query} current={current} /></pre>
    </div>;
    case "heading": return <p id={headingId} data-md-heading={headingId} className={(block.level <= 2 ? "text-subtitle" : "text-body") + " scroll-mt-4 font-semibold text-foreground"} role="heading" aria-level={block.level}>{inline(block.text, query, current, "", opts)}</p>;
    case "quote": return <blockquote className="whitespace-pre-wrap break-words border-l-2 border-border pl-3 text-muted-foreground">{inline(block.text, query, current, "", opts)}</blockquote>;
    case "rule": return <hr className="border-border" />;
    case "list": {
      const items = block.items.map((item, index) => <li key={index} className="whitespace-pre-wrap break-words pl-1">{inline(item, query, current, "l" + index, opts)}</li>);
      return block.ordered ? <ol start={block.start} className="flex list-decimal flex-col gap-1 pl-6">{items}</ol> : <ul className="flex list-disc flex-col gap-1 pl-6">{items}</ul>;
    }
    case "video": return opts.allowRemoteImages
      ? <RemoteVideo src={block.src} poster={block.poster} imageBaseUrl={opts.imageBaseUrl} onLink={opts.onLink} />
      : <p className="whitespace-pre-wrap break-words"><LinkText url={block.src} onLink={opts.onLink} onRelativeLink={opts.onRelativeLink}>{block.src}</LinkText></p>;
    case "table": return <div className="max-w-full overflow-x-auto" data-md-table>
      <table className="text-caption">
        <thead><tr>{block.head.map((cell, index) => <th key={index} className="border-b border-border px-2 py-1 text-left font-medium text-foreground">{inline(cell, query, current, "", opts)}</th>)}</tr></thead>
        <tbody>{block.rows.map((row, at) => <tr key={at}>{row.map((cell, index) => <td key={index} className="border-b border-border px-2 py-1 align-top">{inline(cell, query, current, "", opts)}</td>)}</tr>)}</tbody>
      </table>
    </div>;
    default: return <p className="whitespace-pre-wrap break-words">{inline(block.text, query, current, "", opts)}</p>;
  }
}

/** A message's text as Markdown; query (lower case) marks the find phrase, current marks it as the current result;
 * onLink opens an http(s) link the person clicks. allowRemoteImages is opt-in (for online GitHub README previews). */
export const Markdown = memo(function Markdown({
  text,
  query = "",
  current,
  onLink,
  onRelativeLink,
  onCopyCode,
  allowRemoteImages = false,
  imageBaseUrl,
  resolveLocalImage,
  localImageKey = "",
  headingIds = false,
}: {
  text: string;
  query?: string;
  current?: boolean;
  onLink?: (url: string) => void;
  onRelativeLink?: (href: string) => void;
  onCopyCode?: (text: string) => Promise<boolean>;
  allowRemoteImages?: boolean;
  imageBaseUrl?: string;
  resolveLocalImage?: (src: string) => Promise<string | null>;
  localImageKey?: string;
  headingIds?: boolean;
}) {
  const blocks = useMemo(() => parseMarkdown(text), [text]);
  const [lightbox, setLightbox] = useState<{ src: string; alt: string } | null>(null);
  const [lightboxMounted, setLightboxMounted] = useState(false);
  const { full, fade } = useKitMotion();

  useEffect(() => {
    if (!lightbox) return;
    setLightboxMounted(true);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.stopPropagation();
        setLightbox(null);
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [lightbox]);

  const onPreview = useMemo(
    () => (src: string, alt: string) => {
      setLightboxMounted(true);
      setLightbox({ src, alt });
    },
    [],
  );

  const opts = useMemo<InlineOpts>(
    () => ({ onLink, onRelativeLink, allowRemoteImages, imageBaseUrl, resolveLocalImage, localImageKey, onPreview }),
    [onLink, onRelativeLink, allowRemoteImages, imageBaseUrl, resolveLocalImage, localImageKey, onPreview],
  );

  let headingCursor = 0;
  return (
    <>
      <div className="flex min-w-0 flex-col gap-3 text-body text-foreground" data-markdown>
        {blocks.map((block, index) => {
          const hid = headingIds && block.kind === "heading" ? `md-h-${headingCursor++}` : undefined;
          return <BlockView key={index} block={block} query={query} current={current} opts={opts} onCopyCode={onCopyCode} headingId={hid} />;
        })}
      </div>
      {lightboxMounted && typeof document !== "undefined" ? createPortal(
        <AnimatePresence onExitComplete={() => setLightboxMounted(false)}>
          {lightbox ? (
            <motion.div
              key="md-lightbox"
              className="ff-md-lightbox fixed inset-0 z-50 flex items-center justify-center p-6"
              role="dialog"
              aria-modal="true"
              aria-label={lightbox.alt || "预览图片"}
              data-md-lightbox
              initial={full || fade ? { opacity: 0 } : false}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              transition={full || fade ? reducedFade : instant}
              onClick={() => setLightbox(null)}
            >
              <motion.div
                className="relative flex max-h-full max-w-full flex-col items-center gap-2"
                initial={full ? { opacity: 0, scale: 0.94, y: 6 } : fade ? { opacity: 0 } : false}
                animate={{ opacity: 1, scale: 1, y: 0 }}
                exit={full ? { opacity: 0, scale: 0.96, y: 4, transition: spring.fast.exit } : fade ? { opacity: 0, transition: reducedFade } : undefined}
                transition={full ? spring.fast : fade ? reducedFade : instant}
                onClick={e => e.stopPropagation()}
              >
                <button
                  type="button"
                  aria-label="关闭大图预览"
                  onClick={() => setLightbox(null)}
                  className="absolute -right-2 -top-2 flex size-8 cursor-pointer items-center justify-center rounded-full bg-popover text-foreground shadow-card"
                >
                  <IconX size={16} aria-hidden="true" />
                </button>
                <img src={lightbox.src} alt={lightbox.alt} className="ff-md-lightbox-img rounded-2xl bg-card object-contain shadow-card" />
                {lightbox.alt ? <span className="rounded-lg bg-popover/90 px-3 py-1 text-caption text-foreground">{lightbox.alt}</span> : null}
              </motion.div>
            </motion.div>
          ) : null}
        </AnimatePresence>,
        portalRoot(),
      ) : null}
    </>
  );
});
