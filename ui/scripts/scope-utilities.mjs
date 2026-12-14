// Limits every rule of Tailwind's utilities layer to React roots and portals using native CSS @scope
// (zero specificity overhead, ~50KB smaller CSS, and faster selector matching than repeating 1,200+
// descendant `:where([data-ui-root],[data-ui-portal])` prefixes).
// Keyframe/property declarations inside @layer utilities are hoisted outside @scope so they remain
// resolvable globally within the utilities layer.
export const SCOPE = ":where([data-ui-root],[data-ui-portal])";
export const SCOPE_AT_RULE = "@scope ([data-ui-root],[data-ui-portal])";

function close(text, open) {
  let depth = 0, quote = null;
  for (let i = open; i < text.length; i++) {
    const c = text[i];
    if (quote) { if (c === "\\") i++; else if (c === quote) quote = null; continue; }
    if (c === '"' || c === "'") quote = c;
    else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return i;
  }
  throw new Error("UI_SCOPE_UNBALANCED");
}

export function splitSelectors(text) {
  const out = [];
  let depth = 0, quote = null, start = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) { if (c === "\\") i++; else if (c === quote) quote = null; continue; }
    if (c === "\\") { i++; continue; }
    if (c === '"' || c === "'") quote = c;
    else if (c === "(" || c === "[") depth++;
    else if (c === ")" || c === "]") depth--;
    else if (c === "," && depth === 0) { out.push(text.slice(start, i)); start = i + 1; }
  }
  out.push(text.slice(start));
  return out.map(s => s.trim()).filter(Boolean);
}

// Partition top-level utility statements: hoist global definitions (@keyframes, @property, @font-face)
// beside @scope while wrapping all style rules and conditional at-rules inside a single @scope block.
function partitionUtilities(body) {
  let hoisted = "", scoped = "", i = 0;
  while (i < body.length) {
    const open = body.indexOf("{", i);
    if (open < 0) { scoped += body.slice(i); break; }
    const head = body.slice(i, open).trim(), end = close(body, open);
    const block = body.slice(i, end + 1);
    if (/^@(?:keyframes|property|font-face)\b/.test(head)) hoisted += block;
    else scoped += block;
    i = end + 1;
  }
  return { hoisted, scoped };
}

export function scopeUtilities(css) {
  const marker = "@layer utilities{", at = css.indexOf(marker);
  if (at < 0) throw new Error("UI_SCOPE_NO_UTILITIES");
  const open = at + marker.length - 1, end = close(css, open);
  const { hoisted, scoped } = partitionUtilities(css.slice(open + 1, end));
  return css.slice(0, open + 1) + hoisted + SCOPE_AT_RULE + "{" + scoped + "}" + css.slice(end);
}
