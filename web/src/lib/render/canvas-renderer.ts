import { compareZIndex } from "../crdt/fractional-index";
import type { BoardObject } from "../crdt/schema";
import {
  getObjectBBox,
  getResizeHandles,
  getSelectionRect,
  getVisibleWorldBounds,
  resolveStrokeWorldPoints,
  worldToScreen,
  type BBox,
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
import { StrokePointCache, drawSmoothedStroke, drawSmoothedStrokeLod } from "./stroke";
import { wrapLines } from "./text-metrics";

export const DOT_GRID_SPACING = 24;
export const MAX_DRAWN_OBJECTS_PER_FRAME = 2_500;
export const MAX_REMOTE_LIVE_STROKES_PER_FRAME = 64;
export const DEFAULT_MAX_FRAME_DRAW_MS = 32;
const HANDLE_SIZE_PX = 8;
const MAX_DIRTY_REGIONS = 16;

export interface RenderFrameStats {
  readonly frameMs: number;
  readonly visibleCount: number;
  readonly totalCount: number;
  readonly staticCacheHit: boolean;
}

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
  readonly objects?: readonly BoardObject[];
  readonly objectsById?: ReadonlyMap<string, BoardObject>;
  readonly transformOverrides?: ReadonlyMap<string, Rect & { readonly fontSize?: number }>;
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
  visible: BBox,
  dotColor: string,
): void {
  if (camera.zoom < 0.35) {
    return;
  }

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
  zoom: number,
): void {
  switch (obj.type) {
    case "stroke": {
      const cached = strokeCache.getRelativePoints(obj.id, obj.points);
      if (cached === null) {
        return;
      }
      const worldPoints = resolveStrokeWorldPoints(obj, cached.points, cached.span);
      const displayColor = resolveCanvasDisplayColor(obj.color, theme);
      drawSmoothedStrokeLod(ctx, worldPoints, obj.width, displayColor, zoom, obj.w, obj.h);
      return;
    }
    case "rect": {
      if (obj.w * zoom < 1.5 && obj.h * zoom < 1.5) {
        const color =
          obj.fill !== "transparent"
            ? resolveCanvasDisplayColor(obj.fill, theme)
            : resolveCanvasDisplayColor(obj.stroke, theme);
        ctx.fillStyle = color;
        ctx.fillRect(obj.x, obj.y, Math.max(obj.w, 1 / zoom), Math.max(obj.h, 1 / zoom));
        return;
      }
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
      if (obj.w * zoom < 4 && obj.h * zoom < 4) {
        const color =
          obj.fill !== "transparent"
            ? resolveCanvasDisplayColor(obj.fill, theme)
            : resolveCanvasDisplayColor(obj.stroke, theme);
        ctx.fillStyle = color;
        ctx.fillRect(obj.x, obj.y, Math.max(obj.w, 1 / zoom), Math.max(obj.h, 1 / zoom));
        return;
      }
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
      if (obj.type === "arrow" && Math.hypot(p2.x - p1.x, p2.y - p1.y) * zoom >= 6) {
        drawArrowhead(ctx, p1, p2, obj.strokeWidth, color);
      }
      return;
    }
    case "text": {
      if (isEditing || obj.fontSize * zoom < 4) {
        return;
      }
      const displayColor = resolveCanvasDisplayColor(obj.color, theme);
      ctx.fillStyle = displayColor;
      ctx.font = `400 ${String(obj.fontSize)}px ${theme.fontSans}`;
      ctx.textBaseline = "top";
      const lineHeight = obj.fontSize * 1.3;
      const lines = wrapLines(ctx, obj.text, Math.max(24, obj.w), obj.fontSize);
      for (let i = 0; i < lines.length; i += 1) {
        const line = lines[i];
        if (line !== undefined && line.length > 0) {
          ctx.fillText(line, obj.x, obj.y + i * lineHeight);
        }
      }
      return;
    }
    case "sticky": {
      if (obj.w * zoom < 6 || obj.h * zoom < 6) {
        ctx.fillStyle = obj.color;
        ctx.fillRect(obj.x, obj.y, Math.max(obj.w, 1 / zoom), Math.max(obj.h, 1 / zoom));
        return;
      }
      const radius = 8;
      ctx.beginPath();
      ctx.roundRect(obj.x, obj.y, obj.w, obj.h, radius);
      ctx.fillStyle = obj.color;
      ctx.fill();
      ctx.strokeStyle = "rgba(0, 0, 0, 0.14)";
      ctx.lineWidth = 1;
      ctx.stroke();

      if (!isEditing && obj.text.length > 0 && 15 * zoom >= 4) {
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
        const lines = wrapLines(ctx, obj.text, Math.max(24, obj.w - pad * 2), fontSize);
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

function resolveEffectiveObject(
  obj: BoardObject,
  overrides: ReadonlyMap<string, Rect & { readonly fontSize?: number }> | undefined,
): BoardObject {
  if (overrides === undefined || overrides.size === 0) {
    return obj;
  }
  const ov = overrides.get(obj.id);
  return ov !== undefined ? { ...obj, ...ov } : obj;
}

function queryVisibleObjects(
  state: RenderSceneState,
  bounds: BBox,
): { readonly items: BoardObject[]; readonly totalCount: number } {
  if (state.objectsById !== undefined) {
    const ids = state.spatialIndex.queryBBoxIds(bounds);
    const items: BoardObject[] = [];
    for (const id of ids) {
      const obj = state.objectsById.get(id);
      if (obj !== undefined) {
        items.push(resolveEffectiveObject(obj, state.transformOverrides));
      }
    }
    items.sort((a, b) => compareZIndex(a.z, b.z));
    return { items, totalCount: state.objectsById.size };
  }

  const objects = state.objects ?? [];
  const visibleIds = state.spatialIndex.queryBBox(bounds);
  const items: BoardObject[] = [];
  for (const obj of objects) {
    if (visibleIds.has(obj.id)) {
      items.push(resolveEffectiveObject(obj, state.transformOverrides));
    }
  }
  return { items, totalCount: objects.length };
}

function resolveSelectedObjects(state: RenderSceneState): BoardObject[] {
  if (state.selectedIds.size === 0) {
    return [];
  }
  const selected: BoardObject[] = [];
  if (state.objectsById !== undefined) {
    for (const id of state.selectedIds) {
      if (id === state.editingObjectId) continue;
      const obj = state.objectsById.get(id);
      if (obj !== undefined) {
        selected.push(resolveEffectiveObject(obj, state.transformOverrides));
      }
    }
    if (selected.length > 1) {
      selected.sort((a, b) => compareZIndex(a.z, b.z));
    }
    return selected;
  }
  for (const obj of state.objects ?? []) {
    if (state.selectedIds.has(obj.id) && state.editingObjectId !== obj.id) {
      selected.push(resolveEffectiveObject(obj, state.transformOverrides));
    }
  }
  return selected;
}

function buildOverrideSignature(
  overrides: ReadonlyMap<string, Rect & { readonly fontSize?: number }> | undefined,
): string {
  if (overrides === undefined || overrides.size === 0) {
    return "";
  }
  let sig = "";
  for (const [id, r] of overrides) {
    sig += `${id}:${String(r.x)},${String(r.y)},${String(r.w)},${String(r.h)},${String(r.fontSize ?? "")};`;
  }
  return sig;
}

/**
 * DPR-aware Canvas2D renderer driven by `requestAnimationFrame` + dirty flag.
 * Renders only objects intersecting the visible camera bounds via `BoardSpatialIndex`,
 * caches the static layer (grid + committed objects) into an offscreen bitmap with
 * region invalidation and pan-shift blitting, and applies zoom-aware LOD.
 */
export class BoardRenderer {
  private canvas: HTMLCanvasElement;
  private ctx: CanvasRenderingContext2D | null;
  private getState: () => RenderSceneState;
  private strokeCache = new StrokePointCache();
  private themeColors: CanvasThemeColors;

  private staticCanvas: HTMLCanvasElement | null = null;
  private staticCtx: CanvasRenderingContext2D | null = null;
  private panScratchCanvas: HTMLCanvasElement | null = null;
  private panScratchCtx: CanvasRenderingContext2D | null = null;
  private staticCacheSupported = true;
  private staticFullDirty = true;
  private dirtyWorldRegions: BBox[] = [];
  private cachedCamera: Camera | null = null;
  private cachedShowGrid: boolean | null = null;
  private cachedEditingId: string | null = null;
  private cachedOverrideSig = "";
  private cachedThemeKey = "";

  private viewportWidth = 0;
  private viewportHeight = 0;
  private dpr = 1;
  private dirty = true;
  private rafId: number | null = null;
  private lastRenderMs = 0;
  private lastVisibleCount = 0;
  private lastTotalCount = 0;
  private lastStaticCacheHit = false;

  constructor(canvas: HTMLCanvasElement, getState: () => RenderSceneState) {
    this.canvas = canvas;
    this.ctx = canvas.getContext("2d");
    this.getState = getState;
    this.themeColors = resolveCanvasThemeColors(canvas);
  }

  refreshTheme(): void {
    this.themeColors = resolveCanvasThemeColors(this.canvas);
    this.invalidateAll();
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
    this.staticFullDirty = true;
    this.dirtyWorldRegions.length = 0;
    this.markDirty();
  }

  markDirty(): void {
    this.dirty = true;
    this.scheduleFrame();
  }

  invalidateAll(): void {
    this.staticFullDirty = true;
    this.dirtyWorldRegions.length = 0;
    this.markDirty();
  }

  invalidateWorldRegion(bbox: BBox): void {
    if (!this.staticFullDirty) {
      if (this.dirtyWorldRegions.length >= MAX_DIRTY_REGIONS) {
        this.staticFullDirty = true;
        this.dirtyWorldRegions.length = 0;
      } else {
        this.dirtyWorldRegions.push(bbox);
      }
    }
    this.markDirty();
  }

  pruneCache(activeIds: ReadonlySet<string>): void {
    this.strokeCache.prune(activeIds);
  }

  pruneObject(id: string): void {
    this.strokeCache.pruneOne(id);
  }

  getStrokeCache(): StrokePointCache {
    return this.strokeCache;
  }

  getLastRenderMs(): number {
    return this.lastRenderMs;
  }

  getLastRenderStats(): RenderFrameStats {
    return {
      frameMs: this.lastRenderMs,
      visibleCount: this.lastVisibleCount,
      totalCount: this.lastTotalCount,
      staticCacheHit: this.lastStaticCacheHit,
    };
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

  private ensureStaticLayers(): boolean {
    if (!this.staticCacheSupported || typeof document === "undefined") {
      return false;
    }
    const targetW = this.canvas.width;
    const targetH = this.canvas.height;
    if (this.staticCanvas === null) {
      this.staticCanvas = document.createElement("canvas");
      this.staticCtx = this.staticCanvas.getContext("2d");
      if (this.staticCtx === null) {
        this.staticCacheSupported = false;
        this.staticCanvas = null;
        return false;
      }
    }
    if (this.staticCanvas.width !== targetW || this.staticCanvas.height !== targetH) {
      this.staticCanvas.width = targetW;
      this.staticCanvas.height = targetH;
      this.staticFullDirty = true;
    }
    return true;
  }

  private ensurePanScratch(): CanvasRenderingContext2D | null {
    if (this.staticCanvas === null || typeof document === "undefined") {
      return null;
    }
    if (this.panScratchCanvas === null) {
      this.panScratchCanvas = document.createElement("canvas");
      this.panScratchCtx = this.panScratchCanvas.getContext("2d");
      if (this.panScratchCtx === null) {
        return null;
      }
    }
    if (
      this.panScratchCanvas.width !== this.staticCanvas.width ||
      this.panScratchCanvas.height !== this.staticCanvas.height
    ) {
      this.panScratchCanvas.width = this.staticCanvas.width;
      this.panScratchCanvas.height = this.staticCanvas.height;
    }
    return this.panScratchCtx;
  }

  private drawStaticScene(
    targetCtx: CanvasRenderingContext2D,
    state: RenderSceneState,
    theme: CanvasThemeColors,
    visibleBounds: BBox,
    startMs: number,
  ): { readonly drawn: number; readonly total: number } {
    targetCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    targetCtx.fillStyle = theme.background;
    targetCtx.fillRect(0, 0, this.viewportWidth, this.viewportHeight);

    targetCtx.save();
    targetCtx.scale(state.camera.zoom, state.camera.zoom);
    targetCtx.translate(-state.camera.x, -state.camera.y);

    if (state.showGrid) {
      drawDotGrid(targetCtx, state.camera, visibleBounds, theme.dot);
    }

    const { items, totalCount } = queryVisibleObjects(state, visibleBounds);
    const maxObjects = state.maxDrawnObjectsPerFrame ?? MAX_DRAWN_OBJECTS_PER_FRAME;
    const maxFrameMs = state.maxFrameDrawMs ?? DEFAULT_MAX_FRAME_DRAW_MS;
    let drawnCount = 0;

    for (const obj of items) {
      if (drawnCount >= maxObjects) {
        break;
      }
      if (drawnCount > 0 && (drawnCount & 63) === 0 && performance.now() - startMs >= maxFrameMs) {
        break;
      }
      drawObject(
        targetCtx,
        obj,
        theme,
        this.strokeCache,
        state.editingObjectId === obj.id,
        state.camera.zoom,
      );
      drawnCount += 1;
    }

    targetCtx.restore();
    return { drawn: drawnCount, total: totalCount };
  }

  private drawStaticRegion(
    targetCtx: CanvasRenderingContext2D,
    state: RenderSceneState,
    theme: CanvasThemeColors,
    worldRegion: BBox,
  ): void {
    const padPx = 4;
    const tl = worldToScreen(state.camera, worldRegion.minX, worldRegion.minY);
    const br = worldToScreen(state.camera, worldRegion.maxX, worldRegion.maxY);
    const sx = Math.max(0, Math.floor(tl.x - padPx));
    const sy = Math.max(0, Math.floor(tl.y - padPx));
    const ex = Math.min(this.viewportWidth, Math.ceil(br.x + padPx));
    const ey = Math.min(this.viewportHeight, Math.ceil(br.y + padPx));
    const sw = ex - sx;
    const sh = ey - sy;
    if (sw <= 0 || sh <= 0) {
      return;
    }

    targetCtx.save();
    targetCtx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    targetCtx.beginPath();
    targetCtx.rect(sx, sy, sw, sh);
    targetCtx.clip();

    targetCtx.fillStyle = theme.background;
    targetCtx.fillRect(sx, sy, sw, sh);

    targetCtx.scale(state.camera.zoom, state.camera.zoom);
    targetCtx.translate(-state.camera.x, -state.camera.y);

    const expandedWorld: BBox = {
      minX: worldRegion.minX - padPx / state.camera.zoom,
      minY: worldRegion.minY - padPx / state.camera.zoom,
      maxX: worldRegion.maxX + padPx / state.camera.zoom,
      maxY: worldRegion.maxY + padPx / state.camera.zoom,
    };

    if (state.showGrid) {
      drawDotGrid(targetCtx, state.camera, expandedWorld, theme.dot);
    }

    const { items } = queryVisibleObjects(state, expandedWorld);
    for (const obj of items) {
      drawObject(
        targetCtx,
        obj,
        theme,
        this.strokeCache,
        state.editingObjectId === obj.id,
        state.camera.zoom,
      );
    }

    targetCtx.restore();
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
    const visibleBounds = getVisibleWorldBounds(
      state.camera,
      this.viewportWidth,
      this.viewportHeight,
      32 / state.camera.zoom,
    );

    if (this.ensureStaticLayers() && this.staticCanvas !== null && this.staticCtx !== null) {
      const themeKey = `${theme.background}|${theme.dot}|${theme.inkOnCanvas}`;
      const overrideSig = buildOverrideSignature(state.transformOverrides);
      const invalidBase =
        this.cachedShowGrid !== state.showGrid ||
        this.cachedEditingId !== state.editingObjectId ||
        this.cachedThemeKey !== themeKey ||
        this.cachedOverrideSig !== overrideSig ||
        this.cachedCamera === null ||
        this.cachedCamera.zoom !== state.camera.zoom;

      if (invalidBase) {
        this.staticFullDirty = true;
      } else if (
        !this.staticFullDirty &&
        this.cachedCamera !== null &&
        (this.cachedCamera.x !== state.camera.x || this.cachedCamera.y !== state.camera.y)
      ) {
        const dxCss = (this.cachedCamera.x - state.camera.x) * state.camera.zoom;
        const dyCss = (this.cachedCamera.y - state.camera.y) * state.camera.zoom;
        if (Math.abs(dxCss) >= this.viewportWidth || Math.abs(dyCss) >= this.viewportHeight) {
          this.staticFullDirty = true;
        } else {
          const scratchCtx = this.ensurePanScratch();
          if (scratchCtx !== null && this.panScratchCanvas !== null) {
            const dxPx = Math.round(dxCss * this.dpr);
            const dyPx = Math.round(dyCss * this.dpr);
            scratchCtx.setTransform(1, 0, 0, 1, 0, 0);
            scratchCtx.clearRect(0, 0, this.panScratchCanvas.width, this.panScratchCanvas.height);
            scratchCtx.drawImage(this.staticCanvas, 0, 0);
            this.staticCtx.setTransform(1, 0, 0, 1, 0, 0);
            this.staticCtx.drawImage(this.panScratchCanvas, dxPx, dyPx);

            // Queue newly exposed horizontal/vertical strips
            const padWorld = 8 / state.camera.zoom;
            if (dxPx !== 0) {
              const stripW = Math.abs(dxPx) / this.dpr / state.camera.zoom + padWorld;
              if (dxPx > 0) {
                this.dirtyWorldRegions.push({
                  minX: state.camera.x,
                  minY: state.camera.y,
                  maxX: state.camera.x + stripW,
                  maxY: state.camera.y + this.viewportHeight / state.camera.zoom,
                });
              } else {
                const rightWorld = state.camera.x + this.viewportWidth / state.camera.zoom;
                this.dirtyWorldRegions.push({
                  minX: rightWorld - stripW,
                  minY: state.camera.y,
                  maxX: rightWorld,
                  maxY: state.camera.y + this.viewportHeight / state.camera.zoom,
                });
              }
            }
            if (dyPx !== 0) {
              const stripH = Math.abs(dyPx) / this.dpr / state.camera.zoom + padWorld;
              if (dyPx > 0) {
                this.dirtyWorldRegions.push({
                  minX: state.camera.x,
                  minY: state.camera.y,
                  maxX: state.camera.x + this.viewportWidth / state.camera.zoom,
                  maxY: state.camera.y + stripH,
                });
              } else {
                const bottomWorld = state.camera.y + this.viewportHeight / state.camera.zoom;
                this.dirtyWorldRegions.push({
                  minX: state.camera.x,
                  minY: bottomWorld - stripH,
                  maxX: state.camera.x + this.viewportWidth / state.camera.zoom,
                  maxY: bottomWorld,
                });
              }
            }
          } else {
            this.staticFullDirty = true;
          }
        }
      }

      if (this.staticFullDirty) {
        const res = this.drawStaticScene(this.staticCtx, state, theme, visibleBounds, start);
        this.lastVisibleCount = res.drawn;
        this.lastTotalCount = res.total;
        this.lastStaticCacheHit = false;
        this.staticFullDirty = false;
        this.dirtyWorldRegions.length = 0;
      } else if (this.dirtyWorldRegions.length > 0) {
        for (const region of this.dirtyWorldRegions) {
          this.drawStaticRegion(this.staticCtx, state, theme, region);
        }
        this.dirtyWorldRegions.length = 0;
        this.lastVisibleCount = state.spatialIndex.queryBBoxIds(visibleBounds).length;
        this.lastTotalCount = state.objectsById?.size ?? state.objects?.length ?? 0;
        this.lastStaticCacheHit = false;
      } else {
        this.lastStaticCacheHit = true;
      }

      this.cachedCamera = state.camera;
      this.cachedShowGrid = state.showGrid;
      this.cachedEditingId = state.editingObjectId;
      this.cachedThemeKey = themeKey;
      this.cachedOverrideSig = overrideSig;

      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.drawImage(this.staticCanvas, 0, 0);
      ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    } else {
      const res = this.drawStaticScene(ctx, state, theme, visibleBounds, start);
      this.lastVisibleCount = res.drawn;
      this.lastTotalCount = res.total;
      this.lastStaticCacheHit = false;
    }

    // Dynamic overlays in world space
    ctx.save();
    ctx.setTransform(this.dpr, 0, 0, this.dpr, 0, 0);
    ctx.scale(state.camera.zoom, state.camera.zoom);
    ctx.translate(-state.camera.x, -state.camera.y);

    const selectedObjects = resolveSelectedObjects(state);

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
