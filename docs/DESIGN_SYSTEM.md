# DESIGN_SYSTEM

**Style:** dark-first, technical, quiet. Precision tool for teams: dense UI chrome, one accent color, hairline borders, no gradients.
**Base:** adapted from the `linear.app` DESIGN.md on https://opendesignmd.com (MIT-licensed file; see https://opendesignmd.com/licenses/).
We take the *token structure and principles* (surface ladder, hairline borders, single accent, tight tracking), not the brand: no Linear
logos, names, copy or proprietary fonts. https://vibrant.design is used only for section inspiration (pricing, login, 404, changelog).

## 1. Tokens (single source: `web/src/styles/tokens.css`, CSS variables; Tailwind maps to them)

### Color: dark theme (default)
| Token | Hex | Use |
|---|---|---|
| `--canvas` | `#010102` | App background |
| `--surface-1` | `#0f1011` | Panels, cards, toolbar |
| `--surface-2` | `#141516` | Hover, selected, popovers |
| `--surface-3` | `#18191a` | Menus, sub-nav |
| `--surface-4` | `#191a1b` | Deepest lifted layer |
| `--hairline` | `#23252a` | 1px borders |
| `--hairline-strong` | `#34343a` | Input borders, emphasis |
| `--ink` | `#f7f8f8` | Primary text |
| `--ink-muted` | `#d0d6e0` | Secondary text |
| `--ink-subtle` | `#8a8f98` | Tertiary, placeholders |
| `--ink-disabled` | `#62666d` | Disabled |
| `--accent` | `#5e6ad2` | Primary action, focus ring, links, selection |
| `--accent-hover` | `#828fff` | Hover |
| `--accent-pressed` | `#5e69d1` | Pressed |
| `--success` | `#27a644` | Saved / connected |
| `--warning` | `#e5a50a` | Offline, near limit |
| `--danger` | `#e5484d` | Destructive, errors |

### Color: light theme (same token names)
`--canvas #ffffff`, `--surface-1 #f6f7f7`, `--surface-2 #eef0f1`, `--surface-3 #e6e8ea`, `--hairline #e1e3e6`, `--hairline-strong #c9ccd1`,
`--ink #0b0c0e`, `--ink-muted #3d4148`, `--ink-subtle #6b7078`, `--accent #4f5bc4` (AA on white), `--danger #c9262c`.
Theme switch via `data-theme` on `<html>`; default follows `prefers-color-scheme`.

### Board canvas (separate from UI theme)
Background: light `#fbfbfc` or dark `#121316`, optional dot grid (`1px`, 24px spacing, 8% ink). Selection box: `--accent` 1.5px + 8px
handles (white fill). Object palette (8): ink `#1b1c1f`, red `#e5484d`, orange `#f76b15`, yellow `#f5d90a`, green `#30a46c`,
blue `#3e63dd`, purple `#8e4ec6`, gray `#8b8d98`. Sticky pastels: `#fff3b0 #ffd6d6 #d6f5e3 #d6e6ff #e8dcff`.

### Presence colors (8, WCAG ≥ 3:1 on both canvases; assigned by `hash(userId) % 8`)
`#e5484d #f76b15 #d6a400 #30a46c #12a594 #3e63dd #8e4ec6 #d6409f`. Cursor label text uses white or black chosen by contrast.

### Typography
Fonts (self-hosted via `@fontsource`): **Inter Variable** (UI), **JetBrains Mono** (IDs, code, metrics). Fallback `system-ui, sans-serif`.
| Token | Size/line | Weight | Tracking |
|---|---|---|---|
| `display` | 48/52 | 600 | -1.2px |
| `h1` | 32/38 | 600 | -0.7px |
| `h2` | 24/30 | 600 | -0.5px |
| `h3` | 18/26 | 500 | -0.2px |
| `body` | 14/21 | 400 | 0 |
| `body-lg` | 16/24 | 400 | -0.05px |
| `caption` | 12/17 | 400 | 0 |
| `button` | 14/17 | 500 | 0 |
| `mono` | 13/20 | 400 | 0 |
Canvas text objects use Inter at user-chosen sizes (14–96 px).

### Spacing, radius, elevation, motion
Spacing base 4px: `4 8 12 16 24 32 48 96`. Radius: `xs 4` (chips) · `md 8` (buttons, inputs) · `lg 12` (cards, dialogs) · `xl 16` (large panels) ·
`pill 9999`. Elevation by **surface ladder + hairline**, not shadows (menus may use `0 8px 24px rgb(0 0 0 / .4)`).
Motion: `120ms` (hover), `180ms` (panels), easing `cubic-bezier(.2,.8,.2,1)`; respects `prefers-reduced-motion`.

## 2. Components

| Component | Spec |
|---|---|
| Button primary | bg `--accent`, text white, 8px×14px, radius md, hover `--accent-hover`, pressed `--accent-pressed`, focus ring 2px accent @ 50% offset 2px |
| Button secondary | bg `--surface-1`, 1px `--hairline`, text `--ink` |
| Button ghost | transparent, text `--ink-muted`, hover `--surface-2` |
| Button destructive | bg `--danger`, white text; always behind a confirm dialog |
| Icon button | 32×32 (40×40 on touch), radius md, tooltip ≥ 500 ms |
| Input / textarea | bg `--surface-1`, 1px `--hairline-strong`, 8px×12px, radius md, focus ring accent; error = `--danger` border + message below |
| Card (board tile) | bg `--surface-1`, 1px `--hairline`, radius lg, 16px padding, thumbnail area 16:10, hover `--surface-2` |
| Dialog / popover | `--surface-3`, hairline, radius lg, scrim `rgb(0 0 0 / .6)`, focus-trapped (Radix) |
| Toolbar (editor) | floating, `--surface-1`, hairline, radius xl, 40px tool buttons, active tool = accent tint bg + accent icon |
| Avatar stack | 28px circles, presence-color ring, `+N` overflow chip |
| Badge / pill | `--surface-2`, caption, radius pill, 2px×8px |
| Toast | bottom-center, `--surface-3`, auto-dismiss 5 s (errors persist until dismissed) |
| Pricing card | `--surface-1`, hairline, radius lg, featured tier = `--surface-2` + accent top hairline |
| Skeleton | `--surface-2` shimmer (disabled under reduced motion) |

## 3. Iconography and imagery
`lucide-react`, 1.5px stroke, 16/20/24 sizes. No stock illustrations; empty states use a small line drawing made from the same icon set.
Product screenshots/GIFs in the README come from the real app only.

## 4. Do / Don't
**Do:** use accent sparingly (primary action, focus, selection, links) · lift with surfaces + hairlines · keep chrome minimal so the board is the hero.
**Don't:** add a second chromatic accent in UI chrome · use gradients or glow · pill-round primary buttons · hard-code hex values in components ·
use color alone to convey state (pair with icon/text).
