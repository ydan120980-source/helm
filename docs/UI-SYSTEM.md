# Helm Frontend & Kit UI Standard Library

This document is the canonical specification for Helm's unified Kit UI library (`ui/src/kit/`), theme tokens (`design/desktop-reference/tokens.css`, `ui/src/theme/`), Apple-aligned typography & surface standards, and motion system (`ui/src/design/motion.ts`). Both the main desktop window (`agent-ui`) and the tray mini-window (`mini-ui`) share this single source of truth.

## 1. Architecture & Strict Layering

```text
design/desktop-reference/tokens.css       ← Single source of truth for all colors, type scale, optical tracking, radii, elevation, and motion tokens
ui/src/theme/index.css & mini-entry.css   ← Scoped token bridge (:where([data-ui-root], [data-ui-portal])) & Tailwind v4 @theme inline utilities
ui/src/vendor/fluid/                      ← Vendored fluid-functionalism primitives (Radix / Base UI + Motion)
ui/src/design/motion.ts                   ← Apple HIG spring & gesture tokens (the only motion values allowed in UI code)
ui/src/kit/                               ← Unified Helm Kit UI library (all pages import exclusively from @ui/kit)
ui/src/pages/                             ← Composition-only pages (zero raw literals, zero hover:/style={}, zero direct Radix/Motion imports)
```

- Rebuild committed bundles whenever `ui/` changes:
  - Main window: `npm run build:ui` → `design/desktop-reference/ui/agent-ui.{js,css}`
  - Mini window: `npm run build:mini` → `design/desktop-reference/tray/mini-ui.{js,css}`
- Byte-exact parity is enforced by `tests/m1/ui-bundle.test.js` and `tests/m1/mini-window-bundle.test.js`.

## 2. Typography Standard (Apple Style, Windows-Sharp)

- **Font Stack**:
  - Interface (`--ui-font`): `Inter` (v4.1 variable) + `'Noto Sans SC'` (variable, GB2312 + UI subset) + system fallback.
  - Monospace / Code (`--mono-font`): `'Geist Mono'` + system monospace fallback.
- **Weight & Anti-Aliasing Calibration (Windows ClearType + CJK)**:
  - Base weight: `440` (`fontWeights.normal: "'wght' 440, 'opsz' 14"`), `semibold`: `600` (`fontWeights.semibold: "'wght' 600, 'opsz' 18"`), `bold` (display only): `700`. Quota hero figures use `500` (never wispy `300`).
  - Disable faux bold: `font-synthesis-weight: none`.
  - OpenType legibility: `font-feature-settings: "cv05" 1, "cv11" 1`.
  - Subpixel rendering: light mode keeps crisp Windows ClearType (`-webkit-font-smoothing: auto; text-rendering: auto`); dark mode enables `-webkit-font-smoothing: antialiased` on dark substrates so white strokes do not bloom. Never set `text-rendering: optimizeLegibility` globally.
  - Never apply `[text-box:trim-both_cap_alphabetic]` to CJK/mixed-script controls (causes vertical clipping and baseline drift on Windows).
- **Optical Tracking & Tabular Figures**:
  - Six interface roles (`text-display`, `text-title`, `text-subtitle`, `text-body`, `text-caption`, `text-micro`) map directly to `--fs-*`, `--lh-*`, and Apple optical tracking tokens (`--tracking-display: -0.02em` down to `--tracking-micro: 0.005em`) in `@theme inline`.
  - Four figure scales (`text-figure-xl`, `text-figure-lg`, `text-figure-md`, `text-figure-sm`) plus `text-figure-cost-hero` always pair with `tabular-nums`. Every numeric readout, chart axis, KPI, badge count, and table cell must use `tabular-nums`.
- **Contrast**:
  - Secondary text (`--muted` / `text-muted-foreground`) uses deep Apple graphite `#505258` in light mode (`>= 6.5:1` across canvas/panel/card/track) and `#b2b2b8` in dark mode. Never dim copy with arbitrary low opacity.

## 3. Surfaces, Elevation & Control Surface Standard

- **Three-Tier Neutral Canvas**:
  1. Window chrome (`--bg` / `--sidebar`): `#ececee` (light) / `#08080a` (obsidian dark).
  2. Inset rounded page panel (`--panel`, 16px superellipse): `#f5f5f7` (light) / `#0e0e11` (obsidian dark).
  3. Lifted cards (`--card`, `bg-card shadow-card`): `#ffffff` (light) / `#141418` (obsidian dark). Never nest a card inside a card; non-overview analytical pages use borderless `Card surface="plain"` sections directly on `--panel` separated by spacing and feathered hairlines.
- **Borderless Smooth Surfaces**:
  - Main inset page panels (`.panel-frame`) and mini-window panels (`.mini-panel`) separate from `--bg` purely by tonal contrast (`--panel-edge: transparent;`, zero boxy 1px perimeter borders).
  - Cards lift via diffused borderless `--card-edge` shadows rather than harsh 1px wireframes.
  - Shadowed cards must use `overflow: clip`, never `contain: paint` (which clips outer elevation shadows).
  - Continuous Apple corners (`corner-shape: superellipse(1.25)`) apply to panels, cards, controls, tabs, and popovers; pills and circles stay `rounded-full`.
- **Unified Segmented Controls (`Segmented`, `AgentFilter`, `.range-tabs`, mini-window tabs, Projects storage tabs)**:
  - Borderless matte recessed track (`bg-track` → `--ff-track`, `--ff-track-edge: none`) + softly floating active thumb (`bg-thumb shadow-thumb` → `--ff-thumb`, `--ff-thumb-shadow`). Supports optional quiet tabular `count` badges inside `Segmented` items without width shift.
  - Inside dark dialogs (`body.dark [role="dialog"]`), `--ff-track` darkens (`rgba(0,0,0,.24)`) and `--ff-thumb` lifts (`#46464d`), rebound via `:where([data-ui-root], [data-ui-portal]) [role="dialog"] { --track: var(--ff-track); --thumb: var(--ff-thumb); }` in both `index.css` and `mini-entry.css` so thumb > dialog > track luminance always holds.
- **Interactive Controls & Visual Distinction**:
  - `Select` / `Combobox`: borderless matte trigger (`bg-track/85 hover:bg-track`), focus ring `--focus-ring`, error state via `ring-1 ring-inset ring-destructive/70` (forwarded via `Select`'s `error` prop).
  - `Switch`: explicit semantic tokens `--switch-on`, `--switch-off`, `--switch-off-disabled`, and `--switch-thumb-shadow` so disabled switches remain clearly legible.
  - `Badge`: static borderless capsule (`rounded-full`, zero inset outline) using `--badge-neutral-bg` / `--badge-neutral-text` or `--badge-warn-bg` / `--badge-warn-text` — visually distinct from clickable `secondary` rectangular (`rounded-lg`) buttons.
  - Quota progress bars (`WidgetCells` / `.quota-segments`): sleek continuous rounded-pill tracks (`--ff-track`) with satin-sheen Agent-toned pill fills and whisper-soft muted diagonal stale capsules (never chunky vertical segmented ticks).
  - Agent marks (`design/desktop-reference/assets/agents/*.svg`): transparent backgrounds only (no opaque sticker boxes).
  - SVG charts & widgets: measure container width natively with `ResizeObserver` (`useMeasuredWidth`); never stretch charts containing text, circles, or rounded strokes with `preserveAspectRatio="none"`.
- **Dynamic Theme Tokens (`@theme inline`)**:
  - Always declare theme-varying tokens on `body` / `body.dark` in `tokens.css` (and root dark ground `--bg` + scrollbar tokens on `:root:has(body.dark)` to prevent resize white flashes) and map them inside `@theme inline` so dark-mode overrides resolve dynamically.

## 4. Apple Motion & Spring Standard (`ui/src/design/motion.ts`)

| Tier | Enter | Exit | Intended Use |
| --- | --- | --- | --- |
| `spring.fast` | `0.10s`, `bounce: 0` | `0.08s` | Instant feedback, focus rings, fills, fades, hover highlights, mini tab swaps |
| `spring.moderate` | `0.26s`, `bounce: 0` | `0.14s` | Segmented indicators, switch thumbs, dropdowns, disclosures, toasts (critically damped, zero overshoot) |
| `spring.slow` | `0.32s`, `bounce: 0.12` | `0.20s` | Centered sheets, large panels, carousels |
| `spring.edge` | `0.32s`, `bounce: 0` | `0.20s` | Edge-attached sheets (zero overshoot against window edge) |
| `spring.momentum` | `0.40s`, `bounce: 0.15` | `0.20s` | Gesture release velocity carry only (`Carousel`, `Sortable`) |
| `data.enter` / `update` / `sweep` / `reshape` / `follow` | `0.5s` / `0.3s` / `0.9s` / `0.5s` / `0.15s`, `bounce: 0` | — | Charts and `Figure` digits only |

- **Motion Modes (`body[data-motion="full" | "reduced" | "off"]`)**:
  - `reduced`: no spatial sliding/displacement; cross-fade (`reducedFade`) or snap geometry immediately. Fluid indicator components (`TabsList`, `TabsSubtle`) read both OS `useReducedMotion()` and `MotionConfigContext.reducedMotion === "always"`.
  - `off`: zero transitions and animations across the entire DOM, enforced by unscoped global rules in `ui/src/theme/shell.css` and `ui/src/theme/mini.css`.

## 5. Unified `@ui/kit` Entry Points

Pages import exclusively from `@ui/kit` (`ui/src/kit/index.ts`):

- **Controls (`controls.tsx`, `extended-controls.tsx`)**: `Button`, `IconButton`, `Segmented`, `SubTabs`, `Select` (supports `error`), `Combobox`, `Menu`, `Switch`, `CheckboxGroup`, `RadioGroup`, `Slider`, `TextField`, `SearchField`, `TextArea`, `Form`, `FileButton`, `AgentFilter`, `CopyButton`, `StatusDot`, `CheckMark`, `CarouselDots`.
- **Surfaces & Data (`surfaces.tsx`, `data-display.tsx`, `composed-surfaces.tsx`, `fold-list.tsx`, `inspector-modal.tsx`, `hairline-list.tsx`, `inline-confirm.tsx`, `decision-row.tsx`, `plan-track.tsx`, `token-swatch-board.tsx`, `surface-blocks.tsx`, `style-profile-provider.tsx`)**: `Card`, `Sheet` (supports `size="reader"` wide two-pane layout), `InspectorModal`, `HairlineSection`, `HairlineRow`, `InlineConfirmAction`, `DecisionRow`, `PlanTrack`, `TodoChecklist`, `TokenSwatchBoard`, `DeclarativeSurfaceRenderer`, `StyleProfileProvider`, `applyGlobalStyleProfile`, `Disclosure`, `Badge`, `Banner`, `DataTable` (`Column.align?: "left" | "right"` aligns both header and tabular cells), `ListRow`, `ResultRow`, `OutlineNav`, `SettingRow`, `PageHeader`, `SectionHeader`, `Value`, `Figure`, `ValueButton`, `AgentMark`, `Avatar`, `Meter`, `EmptyState`, `CodeBlock`, `ScrollArea`, `Toast`, `toast`, `FoldList`, `OpenRow`, `SidePanel`, `SlideOver`, `ResizableBox`, `PaneGroup`, `ActionBar`, `CompareGrid`, `CompareRow`.
- **Charts & Widgets (`charts/*`, `widgets.tsx`, `mini-shell.tsx`)**: `RingChart`, `BarChart`, `LineChart`, `StackBar`, `StepChart`, `Timeline`, `Heatmap`, `ChartLegend`, `WidgetCard`, `WidgetLine`, `WidgetColumns`, `WidgetMonthLine`, `WidgetShares`, `WidgetHeat`, `WidgetLanes`, `WidgetSpans`, `WidgetGraph`, `MiniFrame`, `MiniTabPanel`, `MiniAgentPillBar`, `MiniQuotaBar`, `MiniCostBars`, `MiniActivityHeatmap`, `MiniInteractiveRow`, `MiniFigure`, `MiniEyeToggle`.

## 6. Automated Guards & Verification

Every rule above is mechanically guarded — do not weaken guards or add raw literals:

- `tests/m1/ui-design-guard.test.js`: enforces token-only styling, `@ui/kit`-only page imports, and zero inline styles/transitions/literals in `ui/src/`.
- `tests/m1/desktop-polish-guard.test.js`: enforces transparent agent icons, zero CJK `text-box:trim-both`, Windows ClearType + `440` weight + optical tracking + `@theme inline` + dialog `--track`/`--thumb` parity across both main and mini themes, borderless tracks, `spring.moderate.bounce: 0`, `Select` error ring, `DataTable` right alignment, native SVG width measurement, and global `motion=off`.
- `tests/m1/architecture-guards.test.js`: enforces zero circular imports, Agent catalog SSOT parity, single `document.body` MutationObservers, and monotonic CSS debt caps (`!important <= 20`, raw hex `<= 24` in `ui/src/theme/`).
- `tests/m1/ui-bundle.test.js` & `tests/m1/mini-window-bundle.test.js`: enforce byte-exact build output parity.
- Live Electron Playwright verification: `scripts/m1/desktop-polish-ui-test.js`, `scripts/m1/ui-geometry-ui-test.js`, `scripts/m1/mini-window-ui-test.js`, and `scripts/m1/ui-kit-gallery-ui-test.js`.
