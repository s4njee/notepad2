# Blackbird design tokens

`tokens.json` is an unmodified copy of the Blackbird design system's tokens. `build.rs` turns its colors and pixel sizes into Rust constants (`theme::colors`, `theme::values`), so no color is ever copied by hand.

| File | Source | SHA-256 |
|---|---|---|
| `tokens.json` | `~/Projects/blackbird/design/tokens.json`, copied 2026-12-04 | `43e9dfc1bd8d06e4c248f7830548a3413e5806edc0daa263c495c74ad463269d` |

To update: replace `tokens.json`, update this table, and rebuild.

## Deviations

- **Font.** Blackbird uses IBM Plex; Notepad2 uses Inter 4.0 (see `plan.md`, "Blackbird tokens"). The bundled `assets/fonts/Inter-*.ttf` are static instances of `InterVariable.ttf` made by `tools/instance_inter.py` with fonttools 4.69.1.
- **Editor text selection** is `#2a3566`, stronger than `indigo/selection`, which is tuned for selected table rows and is too faint behind body text.
