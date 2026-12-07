export const APP_CONTENT = {
  title: "Inkroom",
  tagline: "Collaborative whiteboard workspace",
} as const;

export const NAV_CONTENT = {
  skipToContent: "Skip to content",
  boards: "Boards",
  pricing: "Pricing",
  signIn: "Sign in",
  signUp: "Sign up",
  newBoard: "New board",
  share: "Share",
  exportLabel: "Export",
  versionHistory: "Version history",
  settings: "Settings",
  signOut: "Sign out",
  cancel: "Cancel",
  save: "Save",
  deleteLabel: "Delete",
  retry: "Retry",
  copyLink: "Copy link",
  upgrade: "Upgrade",
  seePlans: "See plans",
  themeLight: "Switch to light theme",
  themeDark: "Switch to dark theme",
  loadingSession: "Loading your workspace...",
} as const;

export const AUTH_CONTENT = {
  signInTitle: "Sign in to Inkroom",
  signInSubtitle: "Continue to your collaborative boards.",
  signUpTitle: "Create your Inkroom account",
  signUpSubtitle: "Start a board and invite your team.",
  notConfiguredTitle: "Authentication is not configured",
  notConfiguredDetail:
    "Set VITE_CLERK_PUBLISHABLE_KEY in your local environment to enable sign-in and sign-up.",
  backHome: "Back to home",
} as const;

export const LANDING_CONTENT = {
  heroH1: "A whiteboard that stays fast when everyone is on it.",
  heroSub:
    "Draw, sketch and plan together in real time. Works offline, merges cleanly when you reconnect, and keeps every version.",
  primaryCta: "Start a board",
  secondaryCta: "See pricing",
  featuresHeading: "Built for real-time clarity",
  features: [
    {
      title: "Instant by design",
      body: "Your strokes appear under your pen before the network is involved. Everyone else sees them a moment later.",
    },
    {
      title: "Never lose work",
      body: "Lose your connection mid-session and keep drawing. Changes merge automatically when you're back.",
    },
    {
      title: "Undo that's yours",
      body: "Undo only reverts your own changes, never a teammate's.",
    },
    {
      title: "Control who can do what",
      body: "Owners, editors and viewers, plus share links that expire.",
    },
    {
      title: "Go back in time",
      body: "Name a version, preview it, and restore it without disturbing anyone's work.",
      badge: "Team",
    },
    {
      title: "Built for big boards",
      body: "Pan and zoom across thousands of objects smoothly.",
    },
    {
      title: "Take it with you",
      body: "Export to PNG, SVG or PDF.",
    },
  ],
  closingCta: "Open a blank board and invite your team.",
  closingButton: "Start for free",
  footerText: "Inkroom is an open-source portfolio project.",
  footerLinks: {
    github: "GitHub",
    security: "Security",
    privacy: "Privacy",
  },
} as const;

export const PRICING_CONTENT = {
  heading: "Pricing",
  subheading: "Simple plans with clear limits. Start free and upgrade when your team grows.",
  note: "Billing runs in Stripe test mode in this demo. No real charges are made.",
  loadingPlans: "Loading plans",
  tiers: {
    free: {
      name: "Free",
      price: "$0",
      tagline: "For trying it out",
      cta: "Start for free",
    },
    pro: {
      name: "Pro",
      price: "$8 / month",
      tagline: "For individuals and small groups",
      cta: "Upgrade to Pro",
    },
    team: {
      name: "Team",
      price: "$15 / member / month",
      tagline: "For teams that need control",
      cta: "Upgrade to Team",
    },
    enterprise: {
      name: "Enterprise",
      price: "Self-hosted",
      tagline: "For organizations that run their own infrastructure",
      cta: "Deploy with Docker",
    },
  },
  bullets: {
    unlimitedBoards: "Unlimited boards",
    maxBoards: (n: number) => `${String(n)} boards`,
    maxCollaborators: (n: number) => `Up to ${String(n)} people per board`,
    configurableCollaborators: "Configurable collaborator limits",
    maxObjects: (n: number) => `${n.toLocaleString("en-US")} objects per board`,
    configurableObjects: "Configurable object limits",
    exportFormats: (formats: readonly string[]) => {
      const upper = formats.map((f) => f.toUpperCase());
      if (upper.length <= 1) {
        return `Export ${upper.join("")}`;
      }
      return `Export ${upper.slice(0, -1).join(", ")} and ${upper[upper.length - 1] ?? ""}`;
    },
    versionHistory: (days: number) => `${String(days)}-day version history`,
    workspacesAndAudit: "Workspaces and admin roles · Audit log",
    enterpriseBullets: [
      "Deploy with Docker Compose",
      "Configurable limits",
      "Your data stays on your servers",
    ],
  },
} as const;

export const DASHBOARD_CONTENT = {
  title: "Your boards",
  loadingBoards: "Loading boards",
  loadMore: "Load more",
  tabs: {
    all: "All",
    owned: "Owned by me",
    shared: "Shared with me",
  },
  emptyOwned: "No boards yet. Create your first board and start sketching.",
  emptyShared: "Nothing shared with you yet. When someone invites you, their board shows up here.",
  newBoardDialog: {
    title: "New board",
    defaultTitle: "Untitled board",
    label: "Board title",
    submit: "Create board",
    cancel: "Cancel",
    validationEmpty: "Enter a board title.",
    validationTooLong: "Board title must be 120 characters or fewer.",
  },
  renameDialog: {
    title: "Rename board",
    label: "Board title",
    submit: "Save",
    cancel: "Cancel",
  },
  deleteDialog: {
    title: (title: string) => `Delete "${title}"?`,
    description: "You can undo this for a few seconds.",
    submit: "Delete board",
    cancel: "Cancel",
  },
  card: {
    editedPrefix: "Edited",
    openBoard: "Open board",
    renameAction: "Rename board",
    deleteAction: "Delete board",
    roles: {
      owner: "Owner",
      admin: "Admin",
      editor: "Editor",
      viewer: "Viewer",
    },
  },
  toast: {
    deleted: "Board deleted.",
    undo: "Undo",
    restored: "Board restored.",
    created: "Board created.",
    renamed: "Board renamed.",
  },
  limits: {
    boardLimit: "You've reached the 3-board limit on the Free plan. Upgrade to create more boards.",
  },
} as const;

export const ERROR_CONTENT = {
  generic: "Something went wrong on our side. Please try again.",
  network: "We can't reach the server. Check your connection and try again.",
  notFound: "This board doesn't exist, or you don't have access to it.",
  sessionExpired: "Your session expired. Sign in again to continue.",
  linkInvalid: "This link is invalid, expired or has been revoked.",
  rateLimited: "Too many requests. Wait a moment and try again.",
  detailsToggle: "Details",
  requestIdLabel: "Request ID",
} as const;

export const EDITOR_PLACEHOLDER_CONTENT = {
  statusChip: "Board workspace",
  heading: "Canvas editor arrives in Phase 07",
  description: "This board route is wired and protected. Drawing and real-time sync come next.",
  boardIdLabel: "Board ID",
  backToBoards: "Go to your boards",
} as const;

export const NOT_FOUND_CONTENT = {
  title: "Page not found",
  body: "The page you're looking for doesn't exist or has moved.",
  button: "Go to your boards",
} as const;

export const LEGAL_CONTENT = {
  privacy:
    "We store your Clerk user ID and display name, and your boards. We don't store your email address.",
  terms: "This is a demonstration project provided as is.",
} as const;
