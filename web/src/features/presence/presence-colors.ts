import type { ToolId } from "../editor/editor-store";

/**
 * 8 accessible presence colors from `docs/DESIGN_SYSTEM.md` (WCAG >= 3:1 on both canvases).
 */
export const PRESENCE_COLORS = [
  "#e5484d",
  "#f76b15",
  "#d6a400",
  "#30a46c",
  "#12a594",
  "#3e63dd",
  "#8e4ec6",
  "#d6409f",
] as const;

const textEncoder = new TextEncoder();

/**
 * Unsigned 32-bit FNV-1a hash matching `inkroom_realtime::presence::fnv1a_32`.
 */
export function hashStringFnv1a32(value: string): number {
  const bytes = textEncoder.encode(value);
  let hash = 0x811c_9dc5;
  for (let i = 0; i < bytes.length; i += 1) {
    hash ^= bytes[i] ?? 0;
    hash = Math.imul(hash, 0x0100_0193) >>> 0;
  }
  return hash >>> 0;
}

/**
 * Assign a canonical `DESIGN_SYSTEM.md` presence color via `hash(userId) % 8`.
 */
export function presenceColorForUser(userId: string): string {
  const idx = hashStringFnv1a32(userId.toLowerCase()) % PRESENCE_COLORS.length;
  return PRESENCE_COLORS[idx] ?? PRESENCE_COLORS[0];
}

function parseHexRgb(hex: string): readonly [number, number, number] | null {
  const clean = hex.trim();
  const match = /^#([0-9a-fA-F]{6})$/.exec(clean);
  if (match === null) {
    return null;
  }
  const digits = match[1];
  if (digits === undefined) {
    return null;
  }
  const r = Number.parseInt(digits.slice(0, 2), 16);
  const g = Number.parseInt(digits.slice(2, 4), 16);
  const b = Number.parseInt(digits.slice(4, 6), 16);
  return [r, g, b];
}

function linearizeChannel(channel: number): number {
  const srgb = channel / 255;
  return srgb <= 0.04045 ? srgb / 12.92 : ((srgb + 0.055) / 1.055) ** 2.4;
}

/**
 * Compute relative luminance according to WCAG 2.x.
 */
export function relativeLuminance(hex: string): number | null {
  const rgb = parseHexRgb(hex);
  if (rgb === null) {
    return null;
  }
  const r = linearizeChannel(rgb[0]);
  const g = linearizeChannel(rgb[1]);
  const b = linearizeChannel(rgb[2]);
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/**
 * Choose `#ffffff` or `#000000` cursor label text for maximum WCAG contrast against `bgHex`.
 */
export function contrastLabelColor(bgHex: string): "#ffffff" | "#000000" {
  const lum = relativeLuminance(bgHex);
  if (lum === null) {
    return "#ffffff";
  }
  const contrastWhite = 1.05 / (lum + 0.05);
  const contrastBlack = (lum + 0.05) / 0.05;
  return contrastWhite >= contrastBlack ? "#ffffff" : "#000000";
}

/**
 * Compute a non-zero 32-bit hash for a board object ID (`0` is reserved for empty selection).
 */
export function hashObjectId(id: string): number {
  const h = hashStringFnv1a32(id);
  return h === 0 ? 1 : h;
}

/**
 * Compute the `u32 selectionHash` for the local user's active selection (`0` if empty).
 */
export function hashSelectionIds(selectedIds: ReadonlySet<string>): number {
  let primary = "";
  let hasPrimary = false;
  for (const id of selectedIds) {
    if (!hasPrimary || id < primary) {
      primary = id;
      hasPrimary = true;
    }
  }
  return hasPrimary ? hashObjectId(primary) : 0;
}

export const TOOL_WIRE_CODES: Readonly<Record<ToolId, number>> = {
  select: 0,
  pen: 1,
  rect: 2,
  ellipse: 3,
  line: 4,
  arrow: 5,
  text: 6,
  sticky: 7,
  hand: 8,
};

export function toolToWireCode(tool: ToolId): number {
  return TOOL_WIRE_CODES[tool];
}
