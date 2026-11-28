---
name: ViTCozy-Monoline-Doodle
colors:
  canvas: "#FAF2E6"
  sidebar: "#EED7B8"
  surface-card: "#FFFDF8"
  surface-active: "#EEF7E6"
  surface-threshold: "#FFF3D6"
  surface-band: "#F6E7D2"
  surface-input: "#FFF9F0"
  ink-primary: "#342923"
  ink-secondary: "#66554A"
  ink-muted: "#8E7A6C"
  border-subtle: "#CBB59B"
  accent-honey: "#F7CA63"
  accent-honey-hover: "#FAD67F"
  accent-honey-pressed: "#E6B548"
  accent-matcha: "#7DB36B"
  accent-matcha-soft: "#BFE4B0"
  accent-sky: "#7AB8E8"
  accent-sky-soft: "#CBE6FB"
  accent-peach: "#F2A679"
  accent-peach-soft: "#FDE9DA"
  accent-coral: "#E46B7A"
  accent-coral-soft: "#F7B4BE"
  mascot-butter: "#FFF9CC"
  mascot-caramel: "#D9A47B"
typography:
  ui: { fontFamily: "Segoe UI", fontSize: "13px" }
  title: { fontFamily: "Segoe UI", fontSize: "19px", fontWeight: 700 }
  mono: { fontFamily: "Cascadia Mono, Consolas, monospace", fontSize: "12px" }
radii:
  card: 18px
  nav-tile: 14px
  button: 11px
  input: 11px
  pill: 12px
strokes:
  card: 2.5px
  active-card: 3px
  button: 2px
  mascot: 2.6px
---

## Overview & Visual Atmosphere
ViTanti adopts a **Cozy Monoline Doodle / Kawaii Bento** aesthetic inspired by warm hand-inked storybook widgets: a warm milk-cream canvas (`#FAF2E6`), a biscuit-toned left icon rail (`#EED7B8`), ivory paper cards (`#FFFDF8`), and friendly rounded monoline borders in warm espresso charcoal (`#342923`). Instead of blurred drop shadows or harsh neon accents, depth comes from flat two-tone warm pastel bands and crisp ink border weight contrast.

## Color Roles & Semantic Intent
- **Canvas & Rail:** `#FAF2E6` carries the main workspace; `#EED7B8` anchors the 96px left navigation rail separated by a `2.5px` `#342923` line.
- **Ink Strokes:** `#342923` is used for all primary borders, rounded icons, and headings — never use stark `#000000` or dark-slate tones.
- **Semantic States:**
  - `Đang mở` (Running): Soft Matcha (`#BFE4B0` badge, `#EEF7E6` card tint, `#342923` text).
  - `Sẵn sàng` (Ready): Sky Pastel (`#CBE6FB` badge, `#FFFDF8` card tint).
  - `Đã chạm ngưỡng` (Threshold): Warm Honey/Peach (`#FAD586` / `#F7B4BE` badge, `#FFF3D6` card tint).
- **Primary Actions:** Honey Gold (`#F7CA63`) with `2px` `#342923` border and dark `#342923` label for maximum legibility.

## Guardrails (Anti-Slop Directives)
- Zero blurred drop shadows or offset brutalist black blocks.
- Zero em-dashes (`—`) in visible UI strings.
- Zero dark-slate (`#0f172a`, `#1e293b`) or neon-cyan (`#38bdf8`) leftovers.
- Preserve all security compliance guardrails and explicit 1-click user confirmation flows.
