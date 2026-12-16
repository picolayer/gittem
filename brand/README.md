# gittem brand

The brand is the **wordmark** alone: "gittem" set in **Jersey 25**, a blocky, pixel-grid display face, in black or white. There's no separate logo.

| File | Use |
|---|---|
| `wordmark.svg` | Wordmark as outlines in `currentColor`; inline it so it follows the theme |
| `wordmark-black.svg`, `wordmark-white.svg` | Fixed colours for light and dark backgrounds |
| `favicon.svg`, `icon.svg` | The app icon for places that need a square (browser tab, macOS icon): a pixel-drawn git branch on a black tile, matching the pixel grid of the type |
| `glyph.svg` | The branch alone in `currentColor` (menu-bar tray icon) |
| `icon-pixels.txt` | The icon's pixel grid, which the SVGs are generated from |
| `icons/*.svg` | Pixel icons on the same 16 × 16 grid, one per feature group; each is generated from the `.txt` grid beside it |
| `fonts/Jersey25-Regular.ttf` | The typeface, by The Soft Type Project, under the SIL Open Font License 1.1 (`fonts/OFL.txt`) |

The SVGs are outlines, so they render the same everywhere without loading the font. Regenerate them from the TTF with fontTools if the wordmark ever changes.

Colours: black `#0a0a0a`, white `#fafafa`, and greys. No accent colour.

The full design language (grid, colour tokens, type, shape, texture, icons, motion) is in [LANGUAGE.md](LANGUAGE.md).
