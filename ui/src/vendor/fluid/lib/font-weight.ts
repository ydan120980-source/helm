// Inter (variable) weight tokens for `fontVariationSettings`. Text uses 3:
// `normal` for text, `semibold` for headings and selected items, `bold` for
// the display style only.
//
// Each weight is paired with an optical-size (`opsz`) value so that animating
// between weights keeps the text's advance width nearly constant: a heavier
// `wght` widens the text, and a tighter (higher) `opsz` pulls it back.
//
// The compensation is per-glyph, so any residual multiplies with label
// length — calibrate against a CORPUS of realistic strings (4–40 chars,
// mixed/caps/lowercase-heavy at 13px), minimizing the worst-case |delta|
// centered on zero, never against a single baseline string. Calibrated for crisp
// Windows ClearType + CJK legibility (`normal` at wght 440, `semibold` at 600,
// `bold` at 700) while holding width delta near zero on weight swaps.
//
// Setting `opsz` explicitly here overrides `font-optical-sizing: auto`, which
// is intended — we want weight, not font-size, to drive optical size.
export const fontWeights = {
  normal: "'wght' 440, 'opsz' 14",
  semibold: "'wght' 600, 'opsz' 18",
  bold: "'wght' 700, 'opsz' 25",
} as const;
