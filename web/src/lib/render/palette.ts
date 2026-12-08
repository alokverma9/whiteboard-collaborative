export interface PaletteSwatch {
  readonly id: string;
  readonly label: string;
  readonly hex: string;
  readonly cssVar: string;
}

/** 8-color object palette from docs/DESIGN_SYSTEM.md. */
export const OBJECT_PALETTE: readonly PaletteSwatch[] = [
  { id: "ink", label: "Ink", hex: "#1b1c1f", cssVar: "var(--palette-ink)" },
  { id: "red", label: "Red", hex: "#e5484d", cssVar: "var(--palette-red)" },
  { id: "orange", label: "Orange", hex: "#f76b15", cssVar: "var(--palette-orange)" },
  { id: "yellow", label: "Yellow", hex: "#f5d90a", cssVar: "var(--palette-yellow)" },
  { id: "green", label: "Green", hex: "#30a46c", cssVar: "var(--palette-green)" },
  { id: "blue", label: "Blue", hex: "#3e63dd", cssVar: "var(--palette-blue)" },
  { id: "purple", label: "Purple", hex: "#8e4ec6", cssVar: "var(--palette-purple)" },
  { id: "gray", label: "Gray", hex: "#8b8d98", cssVar: "var(--palette-gray)" },
];

/** 5 pastel sticky note backgrounds from docs/DESIGN_SYSTEM.md. */
export const STICKY_PALETTE: readonly PaletteSwatch[] = [
  { id: "sticky-yellow", label: "Butter", hex: "#fff3b0", cssVar: "var(--sticky-yellow)" },
  { id: "sticky-pink", label: "Rose", hex: "#ffd6d6", cssVar: "var(--sticky-pink)" },
  { id: "sticky-green", label: "Mint", hex: "#d6f5e3", cssVar: "var(--sticky-green)" },
  { id: "sticky-blue", label: "Sky", hex: "#d6e6ff", cssVar: "var(--sticky-blue)" },
  { id: "sticky-purple", label: "Lavender", hex: "#e8dcff", cssVar: "var(--sticky-purple)" },
];

export const DEFAULT_INK_HEX = "#1b1c1f";
export const DEFAULT_STICKY_HEX = "#fff3b0";

export interface CanvasThemeColors {
  readonly isDark: boolean;
  readonly background: string;
  readonly dot: string;
  readonly inkOnCanvas: string;
  readonly stickyInk: string;
  readonly accent: string;
  readonly accentTint: string;
  readonly handleFill: string;
  readonly fontSans: string;
}

const DARK_FALLBACK: CanvasThemeColors = {
  isDark: true,
  background: "#121316",
  dot: "rgba(247, 248, 248, 0.08)",
  inkOnCanvas: "#f7f8f8",
  stickyInk: "#1b1c1f",
  accent: "#5e6ad2",
  accentTint: "rgba(94, 106, 210, 0.14)",
  handleFill: "#ffffff",
  fontSans: '"Inter Variable", system-ui, -apple-system, sans-serif',
};

/**
 * Read active board canvas tokens from computed CSS variables on `element`.
 */
export function resolveCanvasThemeColors(element: HTMLElement | null): CanvasThemeColors {
  if (element === null || typeof window === "undefined") {
    return DARK_FALLBACK;
  }

  const styles = window.getComputedStyle(element);
  const bg = styles.getPropertyValue("--board-canvas").trim() || DARK_FALLBACK.background;
  const dot = styles.getPropertyValue("--board-dot").trim() || DARK_FALLBACK.dot;
  const accent = styles.getPropertyValue("--accent").trim() || DARK_FALLBACK.accent;
  const accentTint = styles.getPropertyValue("--accent-tint").trim() || DARK_FALLBACK.accentTint;
  const inkOnDark =
    styles.getPropertyValue("--board-ink-on-dark").trim() || DARK_FALLBACK.inkOnCanvas;
  const stickyInk = styles.getPropertyValue("--palette-ink").trim() || DEFAULT_INK_HEX;
  const handleFill =
    styles.getPropertyValue("--board-handle-fill").trim() || DARK_FALLBACK.handleFill;
  const fontSans = styles.getPropertyValue("--font-sans").trim() || DARK_FALLBACK.fontSans;

  const isDark =
    bg.toLowerCase() === "#121316" || document.documentElement.dataset["theme"] !== "light";

  return {
    isDark,
    background: bg,
    dot,
    inkOnCanvas: isDark ? inkOnDark : stickyInk,
    stickyInk,
    accent,
    accentTint,
    handleFill,
    fontSans,
  };
}

/**
 * Adapt canonical `#1b1c1f` ink to light foreground when rendering directly
 * on the dark `#121316` board canvas so default drawings remain legible.
 */
export function resolveCanvasDisplayColor(hex: string, theme: CanvasThemeColors): string {
  if (hex === "transparent") {
    return "transparent";
  }
  if (theme.isDark && hex.toLowerCase() === DEFAULT_INK_HEX) {
    return theme.inkOnCanvas;
  }
  return hex;
}
