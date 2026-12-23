// Canvas-safe CSS color parsing & RGB interpolation helpers for dot-matrix visualizations.
// Lives in ui/src/design/ so ui/src/kit/ never embeds colour literals directly.

export interface RgbColor {
  r: number;
  g: number;
  b: number;
  a: number;
}

export const TASK_SHEET_FALLBACK = "#121216";

export function parseColor(raw: string, fallback: RgbColor): RgbColor {
  const s = raw.trim();
  if (!s) return fallback;
  if (s.startsWith("#")) {
    const hex = s.slice(1);
    if (hex.length === 3) {
      return {
        r: parseInt(hex[0] + hex[0], 16),
        g: parseInt(hex[1] + hex[1], 16),
        b: parseInt(hex[2] + hex[2], 16),
        a: 1,
      };
    }
    if (hex.length === 6 || hex.length === 8) {
      return {
        r: parseInt(hex.slice(0, 2), 16),
        g: parseInt(hex.slice(2, 4), 16),
        b: parseInt(hex.slice(4, 6), 16),
        a: hex.length === 8 ? parseInt(hex.slice(6, 8), 16) / 255 : 1,
      };
    }
  }
  const m = /^rgba?\(\s*([\d.]+)[,\s]+([\d.]+)[,\s]+([\d.]+)(?:[\s,/]+([\d.]+%?))?\s*\)$/i.exec(s);
  if (m) {
    const rawA = m[4];
    const a = rawA ? (rawA.endsWith("%") ? parseFloat(rawA) / 100 : parseFloat(rawA)) : 1;
    return {
      r: Number(m[1]),
      g: Number(m[2]),
      b: Number(m[3]),
      a: Number.isFinite(a) ? Math.max(0, Math.min(1, a)) : 1,
    };
  }
  return fallback;
}

export function mixRgb(a: RgbColor, b: RgbColor, t: number): RgbColor {
  const k = Math.max(0, Math.min(1, t));
  return {
    r: a.r + (b.r - a.r) * k,
    g: a.g + (b.g - a.g) * k,
    b: a.b + (b.b - a.b) * k,
    a: a.a + (b.a - a.a) * k,
  };
}

export function rgbaStr(c: RgbColor): string {
  return `rgba(${Math.round(c.r)},${Math.round(c.g)},${Math.round(c.b)},${Math.max(0, Math.min(1, c.a)).toFixed(3)})`;
}
