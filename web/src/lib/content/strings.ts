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
  removedFromBoard:
    "You no longer have access to this board. Your local copy stays on this device until you close it.",
  collaboratorLimitReached:
    "This board has reached its collaborator limit. Upgrade to invite more.",
  serverRestarting: "Reconnecting… the server is restarting.",
  objectLimitReached:
    "This board has reached its object limit. Delete some objects or upgrade to keep drawing.",
  detailsToggle: "Details",
  requestIdLabel: "Request ID",
} as const;

export const EDITOR_CONTENT = {
  canvasAriaLabel: "Interactive whiteboard canvas",
  toolbarAriaLabel: "Drawing tools",
  inspectorAriaLabel: "Object properties",
  viewOnlyBanner: "You have view-only access to this board.",
  viewOnlyToggleLabel: "View-only preview",
  offlineBanner:
    "You're offline. Changes are saved on this device and will sync when you reconnect.",
  backOnlineToast: "Back online. Your changes are synced.",
  exportLocalCopy: "Download local copy",
  localCopyDownloaded: "Local copy downloaded.",
  docLimitWarning:
    "This board exceeds your plan limit. Some changes may not sync until you reduce its size or upgrade.",
  docLimitUpgrade: "Upgrade",
  statusChip: {
    ariaLabel: "Sync status",
    connected: "Connected",
    syncing: "Syncing",
    reconnecting: "Reconnecting…",
    offline: "Offline",
  },
  emptyHint: "Pick a tool and start drawing. Press ? for shortcuts.",
  presenceSelfFallback: "You",
  textPlaceholder: "Type something",
  textInputLabel: "Edit canvas text",
  zoomIn: "Zoom in (+)",
  zoomOut: "Zoom out (-)",
  zoomReset: "Reset zoom to 100% (0)",
  toggleGrid: "Toggle dot grid",
  shortcutsButton: "Keyboard shortcuts (?)",
  undoLabel: "Undo (Ctrl+Z)",
  redoLabel: "Redo (Ctrl+Shift+Z)",
  tools: {
    select: "Select (V)",
    pen: "Pen (P)",
    rect: "Rectangle (R)",
    ellipse: "Ellipse (O)",
    line: "Line (L)",
    arrow: "Arrow (A)",
    text: "Text (T)",
    sticky: "Sticky note (N)",
    hand: "Hand (Space)",
  },
  inspector: {
    strokeColor: "Color",
    fillColor: "Fill",
    fillTransparent: "Transparent",
    stickyColor: "Note color",
    strokeWidth: "Stroke width",
    fontSize: "Text size",
    actions: "Selection actions",
    duplicate: "Duplicate (Ctrl+D)",
    bringForward: "Bring forward (])",
    sendBackward: "Send backward ([)",
    bringToFront: "Bring to front (Shift+])",
    sendToBack: "Send to back (Shift+[)",
    deleteSelection: "Delete (Del)",
  },
  announcements: {
    toolSelected: (label: string) => `${label} tool selected.`,
    readOnlyOn: "View-only mode enabled.",
    readOnlyOff: "Editing mode enabled.",
    deletedObjects: (count: number) =>
      count === 1 ? "Deleted 1 object." : `Deleted ${String(count)} objects.`,
    duplicatedObjects: (count: number) =>
      count === 1 ? "Duplicated 1 object." : `Duplicated ${String(count)} objects.`,
    zoomChanged: (pct: number) => `Zoom ${String(pct)}%.`,
    userJoined: (name: string) => `${name} joined.`,
    userLeft: (name: string) => `${name} left.`,
    connectionStatusChanged: (label: string) => `Connection status: ${label}.`,
    limitReached:
      "This board has reached its object limit. Delete some objects or upgrade to keep drawing.",
  },
  perfOverlay: {
    title: "Perf",
    fpsLabel: "FPS",
    frameLabel: "Frame",
    visibleLabel: "Visible",
    cacheLabel: "Cache",
    cacheHit: "hit",
    cacheMiss: "miss",
    seed20k: "Seed 20k",
  },
  shortcutsDialog: {
    title: "Keyboard shortcuts",
    description: "Navigate, draw, and arrange objects without leaving the keyboard.",
    groups: [
      {
        heading: "Tools",
        items: [
          { keys: "V", label: "Select" },
          { keys: "P", label: "Pen" },
          { keys: "R", label: "Rectangle" },
          { keys: "O", label: "Ellipse" },
          { keys: "L", label: "Line" },
          { keys: "A", label: "Arrow" },
          { keys: "T", label: "Text" },
          { keys: "N", label: "Sticky note" },
          { keys: "Space", label: "Hold to pan (or Hand tool)" },
        ],
      },
      {
        heading: "Editing & arrange",
        items: [
          { keys: "Ctrl / Cmd + Z", label: "Undo" },
          { keys: "Ctrl / Cmd + Shift + Z", label: "Redo" },
          { keys: "Ctrl / Cmd + D", label: "Duplicate selection" },
          { keys: "Delete / Backspace", label: "Remove selection" },
          { keys: "[ / ]", label: "Send backward / Bring forward" },
          { keys: "Shift + [ / ]", label: "Send to back / Bring to front" },
        ],
      },
      {
        heading: "View",
        items: [
          { keys: "+ / -", label: "Zoom in / out" },
          { keys: "0", label: "Reset zoom to 100%" },
          { keys: "Esc", label: "Cancel or clear selection" },
          { keys: "?", label: "Show keyboard shortcuts" },
        ],
      },
    ],
  },
} as const;

export const SHARE_CONTENT = {
  button: "Share",
  dialogTitle: (title: string) => `Share "${title}"`,
  dialogDescription: "Manage people and invite links for this board.",
  peopleHeading: "People with access",
  loadingPeople: "Loading people with access",
  youTag: "You",
  roleLabel: (name: string) => `Role for ${name}`,
  roleOptions: {
    editor: "Can edit",
    viewer: "Can view",
  },
  roleUpdatedToast: (name: string, roleLabel: string) => `${name} is now ${roleLabel}.`,
  removeMemberButton: (name: string) => `Remove ${name}`,
  removeConfirmTitle: (name: string) => `Remove ${name}?`,
  removeConfirmDescription:
    "They will immediately lose access to this board and any open session will close.",
  removeConfirmSubmit: "Remove member",
  memberRemovedToast: (name: string) => `Removed ${name} from this board.`,
  shareLinkHeading: "Share link",
  shareLinkNote: "Anyone with this link can join with the role you choose.",
  linkRoleLabel: "Link access",
  expiryLabel: "Expiry",
  expiryOptions: {
    never: "Never",
    oneDay: "1 day",
    sevenDays: "7 days",
    thirtyDays: "30 days",
  },
  maxUsesLabel: "Max uses",
  maxUsesPlaceholder: "Unlimited",
  maxUsesValidation: "Enter a whole number between 1 and 10,000.",
  createLinkButton: "Create link",
  creatingLinkButton: "Creating link…",
  onceWarning: "This link is shown once. Copy it now.",
  createdLinkLabel: "Share link URL",
  copyLinkButton: "Copy link",
  copiedButton: "Copied",
  linkCopiedToast: "Share link copied to clipboard.",
  existingLinksHeading: "Active and past links",
  loadingLinks: "Loading share links",
  noLinks: "No share links created yet.",
  usesSummary: (uses: number, maxUses: number | null) =>
    maxUses === null ? `${String(uses)} uses` : `${String(uses)} / ${String(maxUses)} uses`,
  statusActive: "Active",
  statusExpired: "Expired",
  statusExhausted: "Max uses reached",
  statusRevoked: "Revoked",
  neverExpires: "No expiry",
  revokeLinkButton: "Revoke",
  linkRevokedToast: "Share link revoked.",
  redeem: {
    title: "Joining board…",
    subtitle: "Checking your invite link.",
    invalidTitle: "Invite link unavailable",
    limitTitle: "Board collaborator limit reached",
    goToBoards: "Go to your boards",
  },
} as const;

export const VERSION_HISTORY_CONTENT = {
  button: "Version history",
  panelTitle: "Version history",
  closePanel: "Close version history",
  saveVersionButton: "Save version",
  savingVersionButton: "Saving…",
  versionNameLabel: "Version name",
  versionNamePlaceholder: "Version name",
  versionNameValidation: "Enter a version name between 1 and 120 characters.",
  versionSavedToast: (label: string) => `Saved version "${label}".`,
  loadingVersions: "Loading version history",
  emptyVersions: "No saved versions yet. Checkpoints are created automatically while you edit.",
  autoCheckpointLabel: "Auto checkpoint",
  preRestoreLabel: "Before restore",
  rowMeta: (label: string, time: string, count: number) =>
    `${label} · ${time} · ${String(count)} objects`,
  previewButton: "Preview",
  exitPreviewButton: "Exit preview",
  previewBanner: (label: string) => `Previewing "${label}" (read-only)`,
  previewLoading: "Loading version preview…",
  restoreButton: "Restore",
  restoreConfirmTitle: (label: string) => `Restore "${label}"?`,
  restoreConfirmBody:
    "Everyone on the board will see the board return to this version. We'll save the current state first so you can go back.",
  restoreConfirmSubmit: "Restore version",
  restoringSubmit: "Restoring…",
  restoreConfirmCancel: "Cancel",
  restoredToast: (label: string) => `Restored board to "${label}".`,
  planGatedTitle: "Version history is available on Team.",
  planGatedBody:
    "Upgrade to Team to browse automatic checkpoints, save named versions, preview past states, and restore in one click.",
  seePlansButton: "See plans",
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

export const EXPORT_CONTENT = {
  title: "Export board",
  description: "Download a crisp vector or raster copy of this board.",
  formatLabel: "Format",
  formats: {
    png: "PNG",
    svg: "SVG",
    pdf: "PDF",
  },
  proBadge: "Pro",
  pdfUpgradeHint: "PDF export is available on Pro and Team plans.",
  upgradeLink: "View plans",
  backgroundLabel: "Background",
  backgrounds: {
    white: "Light",
    dark: "Dark",
    transparent: "Transparent",
  },
  scaleLabel: "Scale",
  scales: [1, 2, 3] as const,
  download: "Download",
  exporting: "Exporting…",
  cancel: "Cancel",
  successToast: (format: string) => `Exported ${format.toUpperCase()} file.`,
  busyError: "Export workers are busy. Please try again in a moment.",
  pixelCapError: "Export dimensions exceed the 40 MP limit. Try a smaller scale.",
  genericError: "Export failed. Please try again.",
} as const;

export const LIMIT_CONTENT = {
  boardLimit: "You've reached the 3-board limit on the Free plan. Upgrade to create more boards.",
  collaboratorLimit: (n: number) =>
    `This board has reached its limit of ${String(n)} people. Upgrade to invite more.`,
  objectLimit: (n: number) =>
    `This board has reached its ${String(n)}-object limit. Delete some objects or upgrade to keep drawing.`,
  planGatedFeature: (feature: string, plan: string) => `${feature} is available on ${plan}.`,
  readOnlyDowngrade:
    "This board is read-only because it exceeds your current plan's board limit.",
  upgradeCta: "Upgrade",
  seePlansCta: "See plans",
} as const;

export const BILLING_CONTENT = {
  manageBilling: "Manage billing",
  openingCheckout: "Opening checkout…",
  openingPortal: "Opening billing portal…",
  checkoutSuccessToast: "Subscription updated. Your plan will reflect shortly.",
  checkoutCanceledToast: "Checkout canceled. No charges were made.",
  checkoutError: "Unable to start checkout. Please try again.",
  portalError: "Unable to open billing portal. Please try again.",
  selectWorkspaceLabel: "Upgrade workspace",
  personalAccountOption: "Personal account",
} as const;

export const WORKSPACE_CONTENT = {
  navLabel: "Workspaces",
  pageTitle: "Workspaces",
  pageSubtitle: "Manage team workspaces, members, billing, and audit logs.",
  createHeading: "New workspace",
  nameLabel: "Workspace name",
  namePlaceholder: "Acme Design",
  slugLabel: "Workspace slug",
  slugPlaceholder: "acme-design",
  createButton: "Create workspace",
  creatingButton: "Creating…",
  createdToast: (name: string) => `Created workspace "${name}".`,
  emptyTitle: "No workspaces yet",
  emptyBody: "Create a workspace to share boards with your team and manage roles.",
  membersHeading: "Members",
  addMemberHeading: "Add member",
  userIdLabel: "User ID",
  userIdPlaceholder: "Paste user UUID",
  roleLabel: "Role",
  roles: {
    admin: "Admin",
    member: "Member",
  },
  addMemberButton: "Save member",
  removeMemberButton: "Remove",
  memberSavedToast: "Workspace member updated.",
  memberRemovedToast: "Member removed from workspace.",
  auditHeading: "Audit log",
  auditEmpty: "No audit events recorded yet.",
  auditLoadMore: "Load more",
  auditActorFallback: "System",
  upgradeTeamButton: "Upgrade to Team",
  manageBillingButton: "Manage billing",
} as const;
