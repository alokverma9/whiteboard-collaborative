import type { BoardObject } from "../crdt/schema";
import {
  getObjectBBox,
  getResizeHandles,
  getSelectionRect,
  getVisibleWorldBounds,
  resolveStrokeWorldPoints,
  worldToScreen,
  type Camera,
  type Rect,
} from "../geometry";
import { BoardSpatialIndex } from "../geometry/spatial-index";
import type { Point } from "../geometry/stroke-points";
import {
  resolveCanvasDisplayColor,
  resolveCanvasThemeColors,
  type CanvasThemeColors,
} from "./palette";
import { StrokePointCache, drawSmoothedStroke } from "./stroke";

export const DOT_GRID_SPACING = 24;
export const MAX_DRAWN_OBJECTS_PER_FRAME = 2_500;
export const MAX_REMOTE_LIVE_STROKES_PER_FRAME = 64;
export const DEFAULT_MAX_FRAME_DRAW_MS = 32;
const HANDLE_SIZE_PX = 8;

export interface RemoteLiveStrokeDraft {
  readonly points: readonly Point[];
  readonly color: string;
  readonly width: number;
}

export interface RemoteCursorOverlay {
  readonly connId: number;
  readonly name: string;
  readonly color: string;
  readonly labelTextColor: "#ffffff" | "#000000";
  readonly x: number;
  readonly y: number;
  readonly opacity: number;
  readonly showLabel: boolean;
}

export interface RemoteSelectionOverlay {
  readonly object: BoardObject;
  readonly name: string;
  readonly color: string;
  readonly labelTextColor: "#ffffff" | "#000000";
}

export type EphemeralDraft =
  | {
      readonly kind: "stroke";
      readonly points: readonly Point[];
      readonly color: string;
      readonly width: number;
    }
  | {
      readonly kind: "rect" | "ellipse";
      readonly rect: Rect;
      readonly fill: string;
      readonly stroke: string;
      readonly strokeWidth: number;
    }
  | {
      readonly kind: "line" | "arrow";
      readonly from: Point;
      readonly to: Point;
      readonly stroke: string;
      readonly strokeWidth: number;
    };

export interface RenderSceneState {
  readonly objects: readonly BoardObject[];
  readonly spatialIndex: BoardSpatialIndex;
  readonly camera: Camera;
  readonly selectedIds: ReadonlySet<string>;
  readonly editingObjectId: string | null;
  readonly marqueeRect: Rect | null;
  readonly draft: EphemeralDraft | null;
  readonly remoteLiveStrokes?: readonly RemoteLiveStrokeDraft[];
  readonly remoteCursors?: readonly RemoteCursorOverlay[];
  readonly remoteSelections?: readonly RemoteSelectionOverlay[];
  readonly keepAnimating?: boolean;
  readonly maxDrawnObjectsPerFrame?: number;
  readonly maxFrameDrawMs?: number;
  readonly showGrid: boolean;
}

function wrapLines(ctx: CanvasRenderingContext2D, text: string, maxWidth: number): string[] {
  const safeMax = Math.max(24, maxWidth);
  const paragraphs = text.split("\n");
  const lines: string[] = [];

  for (const para of paragraphs) {
    if (para.length === 0) {
      lines.push("");
      continue;
    }
    const words = para.split(" ");
    let current = "";
    for (const word of words) {
      const candidate = current.length === 0 ? word : `${current} ${word}`;
      if (ctx.measureText(candidate).width <= safeMax) {
        current = candidate;
      } else {
        if (current.length > 0) {
          lines.push(current);
          current = word;
        } else {
          // Break single very long word by characters
          let slice = "";
          for (const ch of word) {
            if (ctx.measureText(slice + ch).width > safeMax && slice.length > 0) {
              lines.push(slice);
              slice = ch;
            } else {
              slice += ch;
            }
          }
          current = slice;
        }
      }
    }
    lines.push(current);
  }

  return lines;
}

function drawArrowhead(
  ctx: CanvasRenderingContext2D,
  from: Point,
  to: Point,
  strokeWidth: number,
  color: string,
): void {
  const angle = Math.atan2(to.y - from.y, to.x - from.x);
  const headLen = Math.max(10, strokeWidth * 4);
  const spread = Math.PI / 7;

  ctx.beginPath();
  ctx.moveTo(to.x, to.y);
  ctx.lineTo(to.x - headLen * Math.cos(angle - spread), to.y - headLen * Math.sin(angle - spread));
  ctx.moveTo(to.x, to.y);
  ctx.lineTo(to.x - headLen * Math.cos(angle + spread), to.y - headLen * Math.sin(angle + spread));
  ctx.strokeStyle = color;
  ctx.lineWidth = strokeWidth;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.stroke();
}

function drawDotGrid(
  ctx: CanvasRenderingContext2D,
  camera: Camera,
  viewportW: number,
  viewportH: number,
  dotColor: string,
): void {
  if (camera.zoom < 0.35) {
    return;
  }

  const visible = getVisibleWorldBounds(camera, viewportW, viewportH, DOT_GRID_SPACING);
  const startX = Math.floor(visible.minX / DOT_GRID_SPACING) * DOT_GRID_SPACING;
  const startY = Math.floor(visible.minY / DOT_GRID_SPACING) * DOT_GRID_SPACING;

  const dotSize = Math.max(1, 1.25 / camera.zoom);
  const half = dotSize / 2;

  ctx.fillStyle = dotColor;
  ctx.beginPath();
  for (let wx = startX; wx <= visible.maxX; wx += DOT_GRID_SPACING) {
    for (let wy = startY; wy <= visible.maxY; wy += DOT_GRID_SPACING) {
      ctx.rect(wx - half, wy - half, dotSize, dotSize);
    }
  }
  ctx.fill();
}

function drawObject(
  ctx: CanvasRenderingContext2D,
  obj: BoardObject,
  theme: CanvasThemeColors,
  strokeCache: StrokePointCache,
  isEditing: boolean,
): void {
  switch (obj.type) {
    case "stroke": {
      const cached = strokeCache.getRelativePoints(obj.id, obj.points);
      if (cached === null) {
        return;
      }
      const worldPoints = resolveStrokeWorldPoints(obj, cached.points, cached.span);
      const displayColor = resolveCanvasDisplayColor(obj.color, theme);
      drawSmoothedStroke(ctx, worldPoints, obj.width, displayColor);
      return;
    }
    case "rect": {
      if (obj.fill !== "transparent") {
        ctx.fillStyle = resolveCanvasDisplayColor(obj.fill, theme);
        ctx.fillRect(obj.x, obj.y, obj.w, obj.h);
      }
      if (obj.strokeWidth > 0) {
        ctx.strokeStyle = resolveCanvasDisplayColor(obj.stroke, theme);
        ctx.lineWidth = obj.strokeWidth;
        ctx.lineJoin = "miter";
        ctx.strokeRect(obj.x, obj.y, obj.w, obj.h);
      }
      return;
    }
    case "ellipse": {
      const rx = obj.w / 2;
      const ry = obj.h / 2;
      const cx = obj.x + rx;
      const cy = obj.y + ry;
      ctx.beginPath();
      ctx.ellipse(cx, cy, Math.max(0.5, rx), Math.max(0.5, ry), 0, 0, Math.PI * 2);
      if (obj.fill !== "transparent") {
        ctx.fillStyle = resolveCanvasDisplayColor(obj.fill, theme);
        ctx.fill();
      }
      if (obj.strokeWidth > 0) {
        ctx.strokeStyle = resolveCanvasDisplayColor(obj.stroke, theme);
        ctx.lineWidth = obj.strokeWidth;
        ctx.stroke();
      }
      return;
    }
    case "line":
    case "arrow": {
      const p1 = { x: obj.x + obj.x1 * obj.w, y: obj.y + obj.y1 * obj.h };
      const p2 = { x: obj.x + obj.x2 * obj.w, y: obj.y + obj.y2 * obj.h };
      const color = resolveCanvasDisplayColor(obj.stroke, theme);
      ctx.beginPath();
      ctx.moveTo(p1.x, p1.y);
      ctx.lineTo(p2.x, p2.y);
      ctx.strokeStyle = color;
      ctx.lineWidth = obj.strokeWidth;
      ctx.lineCap = "round";
      ctx.stroke();
      if (obj.type === "arrow") {
        drawArrowhead(ctx, p1, p2, obj.strokeWidth, color);
      }
      return;
    }
    case "text": {
      if (isEditing) {
        return;
      }
      const displayColor = resolveCanvasDisplayColor(obj.color, theme);
      ctx.fillStyle = displayColor;
      ctx.font = `400 ${String(obj.fontSize)}px ${theme.fontSans}`;
      ctx.textBaseline = "top";
      const lineHeight = obj.fontSize * 1.3;
      const lines = wrapLines(ctx, obj.text, Math.max(40, obj.w));
      for (let i = 0; i < lines.length; i += 1) {
        const line = lines[i];
        if (line !== undefined && line.length > 0) {
          ctx.fillText(line, obj.x, obj.y + i * lineHeight);
        }
      }
      return;
    }
    case "sticky": {
      const radius = 8;
      ctx.beginPath();
      ctx.roundRect(obj.x, obj.y, obj.w, obj.h, radius);
      ctx.fillStyle = obj.color;
      ctx.fill();
      ctx.strokeStyle = "rgba(0, 0, 0, 0.14)";
      ctx.lineWidth = 1;
      ctx.stroke();

      if (!isEditing && obj.text.length > 0) {
        const pad = 12;
        const fontSize = 15;
        const lineHeight = 21;
        ctx.save();
        ctx.beginPath();
        ctx.rect(
          obj.x + pad,
          obj.y + pad,
          Math.max(0, obj.w - pad * 2),
          Math.max(0, obj.h - pad * 2),
        );
        ctx.clip();
        ctx.fillStyle = theme.stickyInk;
        ctx.font = `400 ${String(fontSize)}px ${theme.fontSans}`;
        ctx.textBaseline = "top";
        const lines = wrapLines(ctx, obj.text, Math.max(24, obj.w - pad * 2));
        for (let i = 0; i < lines.length; i += 1) {
          const line = lines[i];
          if (line !== undefined && line.length > 0) {
            ctx.fillText(line, obj.x + pad, obj.y + pad + i * lineHeight);
          }
        }
        ctx.restore();
      }
      return;
    }
  }
}

function drawDraft(
  ctx: CanvasRenderingContext2D,
  draft: EphemeralDraft,
  theme: CanvasThemeColors,
): void {
  switch (draft.kind) {
    case "stroke": {
      const color = resolveCanvasDisplayColor(draft.color, theme);
      drawSmoothedStroke(ctx, draft.points, draft.width, color);
      return;
    }
    case "rect": {
      if (draft.fill !== "transparent") {
        ctx.fillStyle = resolveCanvasDisplayColor(draft.fill, theme);
        ctx.fillRect(draft.rect.x, draft.rect.y, draft.rect.w, draft.rect.h);
      }
      ctx.strokeStyle = resolveCanvasDisplayColor(draft.stroke, theme);
      ctx.lineWidth = draft.strokeWidth;
      ctx.strokeRect(draft.rect.x, draft.rect.y, draft.rect.w, draft.rect.h);
      return;
    }
    case "ellipse": {
      const rx = draft.rect.w / 2;
      const ry = draft.rect.h / 2;
      ctx.beginPath();
      ctx.ellipse(
        draft.rect.x + rx,
        draft.rect.y + ry,
        Math.max(0.5, rx),
        Math.max(0.5, ry),
        0,
        0,
        Math.PI * 2,
      );
      if (draft.fill !== "transparent") {
        ctx.fillStyle = resolveCanvasDisplayColor(draft.fill, theme);
        ctx.fill();
      }
      ctx.strokeStyle = resolveCanvasDisplayColor(draft.stroke, theme);
      ctx.lineWidth = draft.strokeWidth;
      ctx.stroke();
      return;
    }
    case "line":
    case "arrow": {
      const color = resolveCanvasDisplayColor(draft.stroke, theme);
      ctx.beginPath();
      ctx.moveTo(draft.from.x, draft.from.y);
      ctx.lineTo(draft.to.x, draft.to.y);
      ctx.strokeStyle = color;
      ctx.lineWidth = draft.strokeWidth;
      ctx.lineCap = "round";
      ctx.stroke();
      if (draft.kind === "arrow") {
        drawArrowhead(ctx, draft.from, draft.to, draft.strokeWidth, color);
      }
      return;
    }
  }
}

function drawSelectionOverlay(
  ctx: CanvasRenderingContext2D,
  selectedObjects: readonly BoardObject[],
  camera: Camera,
  theme: CanvasThemeColors,
): void {
  const selRect = getSelectionRect(selectedObjects);
  if (selRect === null) {
    return;
  }

  const invZoom = 1 / camera.zoom;
  const lineWidth = 1.5 * invZoom;
  const handleWorldSize = HANDLE_SIZE_PX * invZoom;
  const halfHandle = handleWorldSize / 2;

  ctx.strokeStyle = theme.accent;
  ctx.lineWidth = lineWidth;
  ctx.strokeRect(selRect.x, selRect.y, selRect.w, selRect.h);

  const handles = getResizeHandles(selRect);
  for (const h of handles) {
    ctx.fillStyle = theme.handleFill;
    ctx.fillRect(h.x - halfHandle, h.y - halfHandle, handleWorldSize, handleWorldSize);
    ctx.strokeStyle = theme.accent;
    ctx.lineWidth = lineWidth;
    ctx.strokeRect(h.x - halfHandle, h.y - halfHandle, handleWorldSize, handleWorldSize);
  }
}

/**
 * DPR-aware Canvas2D renderer driven by `requestAnimationFrame` + dirty flag.
 * Renders only objects intersecting the visible camera bounds via `BoardSpatialIndex`.
 */
export class BoardRenderer {
  private canvas: HTMLCanvasElement;
  private ctx: CanvasRenderingContext2D | null;
  private getState: () => RenderSceneState;
  private strokeCache = new StrokePointCache();
  private themeColors: CanvasThemeColors;

  private viewportWidth = 0;
  private viewportHeight = 0;
  private dpr = 1;
  private dirty = true;
  private rafId: number | null = null;
  private lastRenderMs = 0;

  constructor(canvas: HTMLCanvasElement, getState: () => RenderSceneState) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d");
    this.getState = getState;
    this.themeColors = resolveCanvasThemeColors(canvas);
  }

  refreshTheme(): void {
    this.themeColors = resolveCanvasThemeColors(this.canvas);
    this.markDirty();
  }

  resize(widthCss: number, heightCss: number, devicePixelRatio: number): void {
    const safeW = Math.max(1, Math.floor(widthCss));
    const safeH = Math.max(1, Math.floor(heightCss));
    const safeDpr = Math.max(1, Math.min(3, devicePixelRatio || 1));

    if (safeW === this.viewportWidth && safeH === this.viewportHeight && safeDpr === this.dpr) {
      return;
    }

    this.viewportWidth = safeW;
    this.viewportHeight = safeH;
    this.dpr = safeDpr;
    this.canvas.width = Math.round(safeW * safeDpr);
    this.canvas.height = Math.round(safeH * safeDpr);
    this.markDirty();
  }

  markDirty(): void {
    this.dirty = true;
    this.scheduleFrame();
  }

  pruneCache(activeIds: ReadonlySet<string>): void {
    this.strokeCache.prune(activeIds);
  }

  getStrokeCache(): StrokePointCache {
    return this.strokeCache;
  }

  getLastRenderMs(): number {
    return this.lastRenderMs;
  }

  start(): void {
    this.markDirty();
  }

  stop(): void {
    if (this.rafId !== null) {
      cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
  }

  /** Render one frame synchronously (also usable in benchmarks/tests). */
  renderNow(): number {
    const start = performance.now();
    this.dirty = false;

    const ctx = this.ctx;
    if (ctx === null || this.viewportWidth <= 0 || this.viewportHeight <= 0) {
      return 0;
    }

    const state = this.getState();
    const theme = this.themeColors;

    // 1. Clear full backing buffer in screen space
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.fillStyle = theme.background;
    ctx.fillRect(0, 0, this.viewportWidth, this.viewportHeight);

    // 2. Apply camera transform into world space
    ctx.save();
    ctx.scale(state.camera.zoom, state.camera.zoom);
    ctx.translate(-state.camera.x, -state.camera.y);

    if (state.showGrid) {
      drawDotGrid(ctx, state.camera, this.viewportWidth, this.viewportHeight, theme.dot);
    }

    // 3. Viewport cull via R-tree and draw in canonical z-order, capped per frame
    const visibleBounds = getVisibleWorldBounds(
      state.camera,
      this.viewportWidth,
      this.viewportHeight,
      32 / state.camera.zoom,
    );
    const visibleIds = state.spatialIndex.queryBBox(visibleBounds);
    const selectedObjects: BoardObject[] = [];
    const maxObjects = state.maxDrawnObjectsPerFrame ?? MAX_DRAWN_OBJECTS_PER_FRAME;
    const maxFrameMs = state.maxFrameDrawMs ?? DEFAULT_MAX_FRAME_DRAW_MS;
    let drawnCount = 0;

    for (const obj of state.objects) {
      if (state.selectedIds.has(obj.id)) {
        selectedObjects.push(obj);
      }
      if (!visibleIds.has(obj.id)) {
        continue;
      }
      if (drawnCount >= maxObjects) {
        continue;
      }
      if (drawnCount > 0 && (drawnCount & 63) === 0 && performance.now() - start >= maxFrameMs) {
        drawnCount = maxObjects;
        continue;
      }
      drawObject(ctx, obj, theme, this.strokeCache, state.editingObjectId === obj.id);
      drawnCount += 1;
    }

    if (state.remoteLiveStrokes !== undefined && state.remoteLiveStrokes.length > 0) {
      const limit = Math.min(state.remoteLiveStrokes.length, MAX_REMOTE_LIVE_STROKES_PER_FRAME);
      for (let i = 0; i < limit; i += 1) {
        const ls = state.remoteLiveStrokes[i];
        if (ls === undefined || ls.points.length === 0) {
          continue;
        }
        const displayColor = resolveCanvasDisplayColor(ls.color, theme);
        drawSmoothedStroke(ctx, ls.points, ls.width, displayColor);
      }
    }

    if (state.draft !== null) {
      drawDraft(ctx, state.draft, theme);
    }

    if (state.remoteSelections !== undefined && state.remoteSelections.length > 0) {
      const invZoom = 1 / state.camera.zoom;
      const pad = 3 * invZoom;
      ctx.lineWidth = 1.5 * invZoom;
      for (const sel of state.remoteSelections) {
        const bbox = getObjectBBox(sel.object);
        ctx.strokeStyle = sel.color;
        ctx.strokeRect(
          bbox.minX - pad,
          bbox.minY - pad,
          bbox.maxX - bbox.minX + pad * 2,
          bbox.maxY - bbox.minY + pad * 2,
        );
      }
    }

    if (selectedObjects.length > 0) {
      drawSelectionOverlay(ctx, selectedObjects, state.camera, theme);
    }

    if (state.marqueeRect !== null) {
      const invZoom = 1 / state.camera.zoom;
      ctx.fillStyle = theme.accentTint;
      ctx.fillRect(
        state.marqueeRect.x,
        state.marqueeRect.y,
        state.marqueeRect.w,
        state.marqueeRect.h,
      );
      ctx.strokeStyle = theme.accent;
      ctx.lineWidth = 1.5 * invZoom;
      ctx.strokeRect(
        state.marqueeRect.x,
        state.marqueeRect.y,
        state.marqueeRect.w,
        state.marqueeRect.h,
      );
    }

    ctx.restore();

    if (state.remoteSelections !== undefined && state.remoteSelections.length > 0) {
      drawRemoteSelectionTags(ctx, state.remoteSelections, state.camera, theme);
    }
    if (state.remoteCursors !== undefined && state.remoteCursors.length > 0) {
      drawRemoteCursors(
        ctx,
        state.remoteCursors,
        state.camera,
        this.viewportWidth,
        this.viewportHeight,
        theme,
      );
    }
    if (state.keepAnimating === true) {
      this.markDirty();
    }

    this.lastRenderMs = performance.now() - start;
    return this.lastRenderMs;
  }

  private scheduleFrame(): void {
    if (this.rafId !== null) {
      return;
    }
    this.rafId = requestAnimationFrame(() => {
      this.rafId = null;
      if (this.dirty) {
        this.renderNow();
      }
    });
  }
}

function drawRoundedPill(
  ctx: CanvasRenderingContext2D,
  x: number,
  y: number,
  w: number,
  h: number,
  r: number,
): void {
  ctx.beginPath();
  ctx.roundRect(x, y, w, h, r);
}

function drawRemoteSelectionTags(
  ctx: CanvasRenderingContext2D,
  selections: readonly RemoteSelectionOverlay[],
  camera: Camera,
  theme: CanvasThemeColors,
): void {
  ctx.save();
  ctx.font = `500 11px ${theme.fontSans}`;
  ctx.textBaseline = "middle";
  for (const sel of selections) {
    if (sel.name.length === 0) {
      continue;
    }
    const bbox = getObjectBBox(sel.object);
    const topLeft = worldToScreen(camera, bbox.minX, bbox.minY);
    const padX = 6;
    const pillH = 18;
    const textW = ctx.measureText(sel.name).width;
    const pillW = textW + padX * 2;
    const pillX = topLeft.x - 3;
    const pillY = topLeft.y - 3 - pillH - 2;

    drawRoundedPill(ctx, pillX, pillY, pillW, pillH, 4);
    ctx.fillStyle = sel.color;
    ctx.fill();

    ctx.fillStyle = sel.labelTextColor;
    ctx.fillText(sel.name, pillX + padX, pillY + pillH / 2);
  }
  ctx.restore();
}

function drawRemoteCursors(
  ctx: CanvasRenderingContext2D,
  cursors: readonly RemoteCursorOverlay[],
  camera: Camera,
  viewportW: number,
  viewportH: number,
  theme: CanvasThemeColors,
): void {
  const edgeStroke = theme.isDark ? "#121316" : "#ffffff";
  for (const cursor of cursors) {
    if (cursor.opacity <= 0.01) {
      continue;
    }
    const screen = worldToScreen(camera, cursor.x, cursor.y);
    if (
      screen.x < -160 ||
      screen.y < -80 ||
      screen.x > viewportW + 160 ||
      screen.y > viewportH + 80
    ) {
      continue;
    }

    ctx.save();
    ctx.globalAlpha = Math.max(0, Math.min(1, cursor.opacity));

    ctx.beginPath();
    ctx.moveTo(screen.x, screen.y);
    ctx.lineTo(screen.x, screen.y + 16);
    ctx.lineTo(screen.x + 4.5, screen.y + 12.5);
    ctx.lineTo(screen.x + 8.5, screen.y + 19.5);
    ctx.lineTo(screen.x + 10.8, screen.y + 18.3);
    ctx.lineTo(screen.x + 6.8, screen.y + 11.3);
    ctx.lineTo(screen.x + 12, screen.y + 11.3);
    ctx.closePath();

    ctx.fillStyle = cursor.color;
    ctx.fill();
    ctx.lineWidth = 1.5;
    ctx.lineJoin = "round";
    ctx.strokeStyle = edgeStroke;
    ctx.stroke();

    if (cursor.showLabel && cursor.name.length > 0) {
      ctx.font = `500 12px ${theme.fontSans}`;
      ctx.textBaseline = "middle";
      const padX = 7;
      const pillH = 20;
      const textW = ctx.measureText(cursor.name).width;
      const pillW = textW + padX * 2;
      const pillX = screen.x + 12;
      const pillY = screen.y + 15;

      drawRoundedPill(ctx, pillX, pillY, pillW, pillH, 6);
      ctx.fillStyle = cursor.color;
      ctx.fill();

      ctx.fillStyle = cursor.labelTextColor;
      ctx.fillText(cursor.name, pillX + padX, pillY + pillH / 2);
    }

    ctx.restore();
  }
}
