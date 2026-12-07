# CONTENT

Real copy for the app. Code must read strings from `web/src/lib/content` (mirrors this file). Voice: plain, calm, specific; no hype, no emoji.
**Rules:** no fake testimonials, customer logos, user counts or benchmark numbers anywhere in the public repo. Performance claims on the
landing page/README must come from `docs/PERFORMANCE.md`. Prices are demo prices.

## Landing (`/`)
- **Hero H1:** A whiteboard that stays fast when everyone is on it.
- **Hero sub:** Draw, sketch and plan together in real time. Works offline, merges cleanly when you reconnect, and keeps every version.
- **Primary CTA:** Start a board · **Secondary CTA:** See pricing
- **Feature 1 — Instant by design:** Your strokes appear under your pen before the network is involved. Everyone else sees them a moment later.
- **Feature 2 — Never lose work:** Lose your connection mid-session and keep drawing. Changes merge automatically when you're back.
- **Feature 3 — Undo that's yours:** Undo only reverts your own changes, never a teammate's.
- **Feature 4 — Control who can do what:** Owners, editors and viewers, plus share links that expire.
- **Feature 5 — Go back in time:** Name a version, preview it, and restore it without disturbing anyone's work. (Team)
- **Feature 6 — Built for big boards:** Pan and zoom across thousands of objects smoothly.
- **Feature 7 — Take it with you:** Export to PNG, SVG or PDF.
- **Closing CTA:** Open a blank board and invite your team. · Button: Start for free
- **Footer:** Inkroom is an open-source portfolio project. · Links: GitHub, Security, Privacy

## Pricing (`/pricing`)  _(demo prices, test-mode billing)_
| Plan | Price | Tagline | Bullets |
|---|---|---|---|
| Free | $0 | For trying it out | 3 boards · Up to 3 people per board · 2,000 objects per board · Export PNG and SVG |
| Pro | $8 / month | For individuals and small groups | Unlimited boards · Up to 25 people per board · 20,000 objects per board · Export PNG, SVG and PDF |
| Team | $15 / member / month | For teams that need control | Everything in Pro · Up to 50 people per board · 50,000 objects · Workspaces and admin roles · Audit log · 30-day version history |
| Enterprise | Self-hosted | For organizations that run their own infrastructure | Deploy with Docker Compose · Configurable limits · Your data stays on your servers |
Pricing note: Billing runs in Stripe test mode in this demo. No real charges are made.

## Navigation and buttons
Boards · Pricing · Sign in · Sign up · New board · Share · Export · Version history · Settings · Sign out · Cancel · Save · Delete · Retry · Copy link · Upgrade

## Dashboard
- **Title:** Your boards · **Tabs:** All · Owned by me · Shared with me
- **Empty (owned):** No boards yet. Create your first board and start sketching. → `New board`
- **Empty (shared):** Nothing shared with you yet. When someone invites you, their board shows up here.
- **New board dialog:** Title `Untitled board` · Create board · Cancel
- **Card meta:** `Edited {relative time}` · role chip `Owner` / `Editor` / `Viewer`
- **Delete confirm:** Delete "{title}"? You can undo this for a few seconds. · Delete board · Cancel
- **Toast:** Board deleted. · Undo

## Editor
- **Status chip:** Connected · Reconnecting… · Offline · Syncing
- **Offline banner:** You're offline. Changes are saved on this device and will sync when you reconnect.
- **Back online toast:** Back online. Your changes are synced.
- **View-only:** You have view-only access to this board.
- **Joined/left (live region):** {name} joined. · {name} left.
- **Tool tooltips:** Select (V) · Pen (P) · Rectangle (R) · Ellipse (O) · Line (L) · Text (T) · Sticky note (N) · Hand (Space)
- **Empty canvas hint:** Pick a tool and start drawing. Press ? for shortcuts.
- **Placeholder text object:** Type something
- **Share dialog:** Title `Share "{title}"` · Section `People with access` · Section `Share link` · Role select `Can edit` / `Can view` · Expiry `Never` / `1 day` / `7 days` / `30 days` · Button `Create link` · Note `Anyone with this link can join with the role you choose.` · After create: `Copy link` · Warning `This link is shown once. Copy it now.`
- **History panel:** Version history · `Save version` · Name field `Version name` · Row meta `{label} · {time} · {n} objects` · `Preview` · `Restore`
- **Restore confirm:** Restore "{label}"? Everyone on the board will see the board return to this version. We'll save the current state first so you can go back. · Restore version · Cancel
- **Export dialog:** Export board · Format `PNG` / `SVG` / `PDF` · Area `Whole board` / `Visible area` · Scale `1×` `2×` `3×` · Background `Transparent` `White` `Dark` · Button `Download`

## Limits and upgrade messages
- **Board limit:** You've reached the 3-board limit on the Free plan. Upgrade to create more boards.
- **Collaborator limit:** This board has reached its limit of {n} people. Upgrade to invite more.
- **Object limit:** This board has reached its {n}-object limit. Delete some objects or upgrade to keep drawing.
- **Plan-gated feature:** {Feature} is available on {Plan}. · `See plans`

## Errors (plain words; request ID behind "Details")
- **Generic:** Something went wrong on our side. Please try again. → `Retry`
- **Network:** We can't reach the server. Check your connection and try again.
- **Not found / no access:** This board doesn't exist, or you don't have access to it.
- **Session expired:** Your session expired. Sign in again to continue.
- **Link invalid:** This link is invalid, expired or has been revoked.
- **Rate limited:** Too many requests. Wait a moment and try again.
- **Export busy:** Exports are busy right now. Try again in a few seconds.
- **Export too large:** This export is too large. Choose a smaller area or a lower scale.
- **Removed from board:** You no longer have access to this board. Your local copy stays on this device until you close it.
- **Server restarting:** Reconnecting… the server is restarting.

## 404
- **Title:** Page not found · **Body:** The page you're looking for doesn't exist or has moved. · Button: Go to your boards

## Legal stubs (replace before any real launch)
Privacy: We store your Clerk user ID and display name, and your boards. We don't store your email address. · Terms: This is a demonstration project provided as is.
