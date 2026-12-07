# UI_UX_GUIDELINES

## 1. Skills to install for the agent (https://www.skills.sh, local-only, gitignored)
Install with `npx skills add <owner/repo>` (pick your agent when prompted). Review each skill's source before installing.

| Skill | Why |
|---|---|
| `anthropics/skills` → `frontend-design` | Distinctive, intentional UI instead of generic defaults |
| `vercel-labs/agent-skills` → `web-design-guidelines` | Automated UI/accessibility review against web interface guidelines |
| `vercel-labs/agent-skills` → `vercel-react-best-practices` | React performance patterns (memoization, rendering, bundle) |
| `vercel-labs/agent-skills` → `vercel-composition-patterns` | Component composition for the design-system primitives |
| `supabase/agent-skills` → `supabase-postgres-best-practices` | Postgres schema/index/RLS review (used in P02 and P21) |
| `nextlevelbuilder/ui-ux-pro-max-skill` → `ui-ux-pro-max` | Optional: extra UX heuristics and checklists |

Install only what the current phase needs (P05/P07 for UI skills, P02/P21 for Postgres). Installed skill folders (`.agents/`, `.claude/skills/`) are never committed.

## 2. Responsive behavior
| Breakpoint | Width | Layout |
|---|---|---|
| `sm` | ≥ 480 | Single column dashboard; editor read/pan/zoom + basic draw |
| `md` | ≥ 768 | 2-column board grid; editor toolbar bottom-center |
| `lg` | ≥ 1024 | 3-column grid; side panels (members, history) as drawers |
| `xl` | ≥ 1280 | Max content width 1280; panels docked |
Editor is desktop-first. On touch: one finger draws (pen tool) or pans (hand tool), two fingers pan/zoom, tap targets ≥ 44 px, no hover-only affordances.

## 3. Accessibility (WCAG 2.2 AA)
- Contrast ≥ 4.5:1 text, ≥ 3:1 UI components and focus indicators (verify both themes + presence colors).
- Everything outside the canvas is keyboard-operable with visible focus; skip link; logical tab order; Radix primitives for dialogs/menus.
- Canvas shortcuts (all discoverable via `?` dialog): `V` select, `P` pen, `R` rect, `O` ellipse, `L` line, `T` text, `N` sticky, `Space` pan,
  `Ctrl/Cmd+Z/Shift+Z` undo/redo, `Ctrl/Cmd+D` duplicate, `Delete` remove, `[` `]` z-order, `+/-/0` zoom, `Esc` cancel.
- Canvas has an `aria-label`, and a live region (`aria-live="polite"`) announces: user joined/left, connection state, limit reached.
- Never rely on color alone (cursor labels include names; status uses icon + text).
- Respect `prefers-reduced-motion` and `prefers-color-scheme`. Minimum target size 24×24 (44×44 on touch).
- Automated: `axe` in Playwright on dashboard, pricing, dialogs.

## 4. States (every data view implements all four)
| State | Pattern |
|---|---|
| Loading | Skeletons matching final layout; no spinner-only screens; board load shows progress text after 2 s |
| Empty | Icon + one-line explanation + primary action (copy in CONTENT.md) |
| Error | Inline message with cause in plain words + `Retry`; never raw error text; request ID shown in a "Details" disclosure |
| Offline / degraded | Persistent banner chip in the editor (`Offline — changes are saved on this device`); toast on reconnect (`Back online — synced`) |
| Limit reached | Non-blocking panel explaining the limit with an upgrade action; never silently fail |
| Read-only | Toolbar replaced by `You have view-only access`; cursor tool restricted to pan/select |

## 5. Connection and sync feedback
Status chip in the editor header: `Connected` (success dot) · `Reconnecting…` (warning) · `Offline` (warning) · `Syncing` (accent, brief).
Local edits are never blocked on network state. Draw latency budget: pointer-down to first pixel ≤ 1 frame.

## 6. Interaction rules
- Destructive actions (delete board, remove member, restore version) → confirm dialog naming the object; delete board is a soft delete with an `Undo` toast.
- Optimistic UI for REST mutations with rollback + toast on failure.
- Remote cursors interpolate (no jumping), fade after 5 s idle, labels hide when crowded (> 12 users) except on hover.
- Selection by another user shows a thin presence-colored outline and their name tag.

## 7. Animation
Subtle only: 120–180 ms fades/slides for panels, toolbar tool-change highlight, toast entry. No animation inside the canvas except cursor
interpolation and zoom easing (≤ 150 ms). All disabled under `prefers-reduced-motion`.

## 8. Pages
`/` landing · `/pricing` · `/sign-in`, `/sign-up` (Clerk) · `/boards` dashboard · `/b/:id` editor · `/s/:token` share-link redeem ·
`/settings` · `/workspaces/:id` (Team) · `*` 404. Layout: top nav 56px, content max 1280.
