# gittem design language

gittem looks the way its wordmark is built: **square pixels on a grid, in black and white, on paper**. Everything below follows from the Jersey 25 wordmark and the pixel-drawn branch icon. The landing page (`site/index.html`) is the reference implementation; the web GUI follows it with the differences in section 10.

## 1. Principles

1. **Built from squares.** Corners are square, edges are hard, icons are drawn pixel by pixel. Nothing is rounded, blurred or glossy.
2. **Black, white, grey.** No accent colour. Emphasis comes from contrast, size and the pixel typeface, not from hue.
3. **Paper, not glass.** The page sits on a faint grain, like printed stock. Surfaces on top of it are flat.
4. **Few words, real numbers.** Short lines. Claims carry a measured number or are left out.

## 2. Grid

- Base unit **4 px**. Spacing, padding and sizes are multiples of 4; layout gaps are multiples of 8 (8, 16, 24, 32, 48, 64, 96).
- Content width 1080 px with 24 px gutters.

## 3. Colour

Monochrome tokens. Light is ink on paper; dark is paper ink on black.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--canvas` | `#ececec` | `#111111` | Page background, under the grain |
| `--surface` | `#f7f7f7` | `#1a1a1a` | Cards, panels, diagram |
| `--surface-2` | `#e2e2e2` | `#242424` | Inline code, nested tiles |
| `--line` | `#c6c6c6` | `#353535` | 1 px borders and rules |
| `--ink` | `#0a0a0a` | `#fafafa` | Text, primary fills, hard shadows |
| `--ink-2` | `#3a3a3a` | `#c8c8c8` | Body copy |
| `--muted` | `#6b6b6b` | `#8a8a8a` | Labels, captions |
| `--term` | `#0a0a0a` | `#0a0a0a` | Terminal blocks, dark in both themes |

Black `#0a0a0a` and white `#fafafa` are the brand colours from `brand/README.md`. Status colours (red, green, amber) exist only inside the product, for state.

## 4. Type

| Role | Face | Sizes | Rules |
|---|---|---|---|
| Display | **Jersey 25** | 25, 50, 75, 100 px | Headlines, section titles, big numbers. Use multiples of 25 px so the pixels land on whole device pixels. Five words or fewer. No negative tracking. |
| Body | System sans (`-apple-system`, `Segoe UI`, `Inter`) | 15–20 px | Sentences, card text, sub-headlines. |
| Label | System mono | 12 px, uppercase, `0.08em` tracking | Section labels, nav, metadata. Paired with a 8 px square bullet. |
| Code | System mono | 13–14 px | Commands and identifiers. |

The web font is `site/fonts/jersey25.woff2`, a Latin subset of `brand/fonts/Jersey25-Regular.ttf` (OFL 1.1).

## 5. Shape

- **Radius 0** everywhere.
- **Borders** are 1 px `--line`. Emphasised outlines are 1 px `--ink`.
- **Hard shadow** marks things you can press: `4px 4px 0 var(--ink)`, no blur. On hover it shrinks to 2 px as the element moves 2 px into it; on press it disappears. Only buttons get a shadow.
- **Bullets** are 8 × 8 px filled squares.

## 6. Texture

- The canvas carries a tiled SVG fractal-noise grain (`--grain`), alpha around 3% in light and 2% in dark. It should be visible up close and nearly invisible at reading distance.
- Never put grain on surfaces, text blocks or images.

## 7. Icons

- Drawn on a **16 × 16** pixel grid, one colour (`currentColor`), `shape-rendering="crispEdges"`.
- Shown at whole multiples only: 16, 32 or 48 px.
- Source grids live beside the SVGs in `brand/icons/*.txt` (`#` = filled), like `brand/icon-pixels.txt` for the app icon.

| Icon | Meaning |
|---|---|
| `in-flight` | Branches merging: work in flight and conflicts |
| `codebase` | Code brackets: code intelligence |
| `machines` | Stacked machines: nodes and jobs |
| `health` | Heart: codebase health |
| `agents` | Robot: agents and MCP |

## 8. Motion

- Step, don't ease: animations use `steps()`, like a pixel display.
- The one ambient animation is a blinking block cursor after the headline.
- Everything stops under `prefers-reduced-motion: reduce`.

## 9. Components (landing page)

| Component | Spec |
|---|---|
| Button, primary | `--ink` fill, `--surface` text, 1 px `--ink` border, hard `--muted` shadow |
| Button, secondary | `--surface` fill, 1 px `--ink` border, hard `--ink` shadow |
| Card | `--surface`, 1 px `--line`, no shadow, 24 px padding |
| Stat | Jersey 25 number at 50 px, mono label under it |
| Section title | Mono label with square bullet, then a Jersey 25 title at 50 px |
| Terminal | `--term` background, light mono text, `$` prompt in grey, in both themes |
| Diagram | Square boxes, 1 px lines, the gittem box outlined in `--ink` with its name in Jersey 25 |

## 10. The web GUI

The app in `web/` is a dense tool that people look at all day, so it follows the language where that costs no reading speed. Its tokens and rules live in `web/src/index.css`.

**The same**

- Radius 0, set once for everything, library components included. Dots, avatars, switches and scrollbars are square too.
- The grain behind the panels, never on them.
- Black, white and grey. Hue only for state (`success`, `warning`, `destructive`, `merged`) and, at low chroma, for programming languages.
- Page titles in Jersey 25 at 25 px. Sidebar groups and section titles are labels: small mono capitals after a square (`gm-label`).
- No literal colours and no palette classes such as `text-red-600`: a token, or a new token. `gm check` refuses the rest.

**Different, on purpose**

| | Landing page | GUI | Why |
|---|---|---|---|
| Body face | System sans | Geist, 14 px | Tables and code need even widths and tabular figures |
| Icons | Pixel icons, 32 px and up | Lucide, 14 to 16 px | Dozens of distinct actions, at sizes where a 16-pixel drawing has no room |
| Buttons | 4 px hard shadow | None | Rows hold many buttons; shadows would touch their neighbours |
| Card titles | Jersey 25 | Geist, medium | They name what is in the card, often a file or a branch |
| Motion | `steps()` | Short fades, none under reduced motion | Panels open many times an hour |
