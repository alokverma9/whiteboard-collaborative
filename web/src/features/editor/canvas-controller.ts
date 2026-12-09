import * as Y from "yjs";
import {
  HexColorSchema,
  LOCAL_ORIGIN,
  MAX_COORDINATE,
  computeZOrderUpdates,
  createBoardDoc,
  createObject,
  deleteObjects,
  generateNKeysBetween,
  getHighestZ,
  getObjectsMap,
  readAllObjects,
  readObject,
  sortByZOrder,
  updateObject,
  type BoardObject,
  type BoardObjectPatch,
  type CreateBoardObjectInput,
  type ZOrderDirection,
} from "../../lib/crdt";
import {
  BoardSpatialIndex,
  STROKE_QUANT_SCALE,
  ZOOM_STEP,
  applyResizeToRect,
  boxesIntersect,
  clampZoom,
  getObjectBBox,
  getSelectionRect,
  hitTestResizeHandle,
  normalizeRect,
  packStrokePoints,
  panByScreenDelta,
  rectToBBox,
  screenToWorld,
  zoomAtPoint,
  type Point,
  type Rect,
  type ResizeHandleId,
} from "../../lib/geometry";
import {
  BoardRenderer,
  MAX_REMOTE_LIVE_STROKES_PER_FRAME,
  measureTextBox,
  resolveCanvasThemeColors,
  type EphemeralDraft,
  type RemoteLiveStrokeDraft,
  type RemoteSelectionOverlay,
  type RenderFrameStats,
  type RenderSceneState,
} from "../../lib/render";
import {
  LIVE_STROKE_FLAG_END,
  LIVE_STROKE_FLAG_START,
  MAX_LIVE_STROKE_POINTS,
  type LiveStrokeFrame,
  type PresenceBatch,
  type StrokeDelta,
} from "../../lib/ws";
import {
  CROWDED_PEER_THRESHOLD,
  PresenceManager,
  hashObjectId,
  hashSelectionIds,
  toolToWireCode,
  type LocalPresenceInput,
  type PresenceApplyResult,
  type RemotePeerInfo,
} from "../presence";
import { useEditorStore } from "./editor-store";
import { findTopObjectAtPoint } from "./hit-testing";

const DUPLICATE_OFFSET = 24;
const DEFAULT_TEXT_WIDTH = 220;
const DEFAULT_TEXT_HEIGHT = 36;
const MIN_TEXT_FONT_SIZE = 8;
const MAX_TEXT_FONT_SIZE = 128;
const DEFAULT_STICKY_WIDTH = 180;
const DEFAULT_STICKY_HEIGHT = 160;
const MIN_DRAG_PX = 4;
const LIVE_STROKE_BATCH_MS = 20;
const MAX_REMOTE_LIVE_STROKE_POINTS = 10_000;
const LIVE_STROKE_END_GRACE_MS = 400;
const LIVE_STROKE_STALE_MS = 10_000;
const MAX_I16_STEP = 32_767;
const MIN_I16_STEP = -32_768;

interface TransformOverride extends Rect {
  readonly fontSize?: number;
}

interface PenLiveStreamState {
  readonly strokeId: number;
  readonly originX: number;
  readonly originY: number;
  readonly width: number;
  readonly color: string;
  qx: number;
  qy: number;
  sentStart: boolean;
  pending: StrokeDelta[];
  flushTimer: ReturnType<typeof setTimeout> | null;
}

interface RemoteLiveStrokeEntry {
  readonly strokeId: number;
  readonly originX: number;
  readonly originY: number;
  readonly width: number;
  readonly color: string;
  readonly points: Point[];
  qx: number;
  qy: number;
  endedAt: number | null;
  updatedAt: number;
}

function generateLiveStrokeId(): number {
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    const buf = new Uint32Array(1);
    crypto.getRandomValues(buf);
    return (buf[0] ?? 1) || 1;
  }
  return Math.max(1, Math.floor(Math.random() * 0xffff_fffe) + 1);
}

type ActiveGesture =
  | {
      readonly kind: "pan";
      readonly pointerId: number;
      lastScreen: Point;
    }
  | {
      readonly kind: "pen";
      readonly pointerId: number;
      readonly points: Point[];
      readonly liveStream: PenLiveStreamState | null;
    }
  | {
      readonly kind: "shape";
      readonly pointerId: number;
      readonly tool: "rect" | "ellipse" | "line" | "arrow";
      readonly startWorld: Point;
      currentWorld: Point;
      shiftKey: boolean;
    }
  | {
      readonly kind: "move";
      readonly pointerId: number;
      readonly startWorld: Point;
      readonly initialBoxes: Map<string, Rect>;
      moved: boolean;
    }
  | {
      readonly kind: "resize";
      readonly pointerId: number;
      readonly handle: ResizeHandleId;
      readonly startWorld: Point;
      readonly initialSelectionRect: Rect;
      readonly initialBoxes: Map<string, Rect>;
      readonly initialFontSizes: Map<string, number>;
      resized: boolean;
    }
  | {
      readonly kind: "marquee";
      readonly pointerId: number;
      readonly startWorld: Point;
      readonly additive: boolean;
      currentWorld: Point;
    };

function constrainShapePoint(start: Point, current: Point, shiftKey: boolean): Point {
  if (!shiftKey) {
    return current;
  }
  const dx = current.x - start.x;
  const dy = current.y - start.y;
  const size = Math.max(Math.abs(dx), Math.abs(dy));
  return {
    x: start.x + Math.sign(dx || 1) * size,
    y: start.y + Math.sign(dy || 1) * size,
  };
}

function snapLineAngle(start: Point, current: Point, shiftKey: boolean): Point {
  if (!shiftKey) {
    return current;
  }
  const dx = current.x - start.x;
  const dy = current.y - start.y;
  const len = Math.hypot(dx, dy);
  if (len === 0) {
    return current;
  }
  const angle = Math.atan2(dy, dx);
  const snapped = Math.round(angle / (Math.PI / 4)) * (Math.PI / 4);
  return {
    x: start.x + Math.cos(snapped) * len,
    y: start.y + Math.sin(snapped) * len,
  };
}

function buildCloneInput(obj: BoardObject, z: string, createdBy: string): CreateBoardObjectInput {
  const base = {
    x: obj.x + DUPLICATE_OFFSET,
    y: obj.y + DUPLICATE_OFFSET,
    w: obj.w,
    h: obj.h,
    rotation: obj.rotation,
    z,
    createdBy,
  };

  switch (obj.type) {
    case "stroke":
      return {
        ...base,
        type: "stroke",
        points: obj.points,
        color: obj.color,
        width: obj.width,
      };
    case "rect":
      return {
        ...base,
        type: "rect",
        fill: obj.fill,
        stroke: obj.stroke,
        strokeWidth: obj.strokeWidth,
      };
    case "ellipse":
      return {
        ...base,
        type: "ellipse",
        fill: obj.fill,
        stroke: obj.stroke,
        strokeWidth: obj.strokeWidth,
      };
    case "line":
      return {
        ...base,
        type: "line",
        fill: obj.fill,
        stroke: obj.stroke,
        strokeWidth: obj.strokeWidth,
        x1: obj.x1,
        y1: obj.y1,
        x2: obj.x2,
        y2: obj.y2,
      };
    case "arrow":
      return {
        ...base,
        type: "arrow",
        fill: obj.fill,
        stroke: obj.stroke,
        strokeWidth: obj.strokeWidth,
        x1: obj.x1,
        y1: obj.y1,
        x2: obj.x2,
        y2: obj.y2,
      };
    case "text":
      return {
        ...base,
        type: "text",
        text: obj.text,
        fontSize: obj.fontSize,
        color: obj.color,
      };
    case "sticky":
      return {
        ...base,
        type: "sticky",
        text: obj.text,
        color: obj.color,
      };
  }
}

/**
 * Coordinates the local `Y.Doc`, `Y.UndoManager`, `BoardSpatialIndex`,
 * `BoardRenderer`, and canvas pointer/wheel/touch interactions.
 */
export class BoardController {
  readonly doc: Y.Doc;
  readonly undoManager: Y.UndoManager;
  readonly spatialIndex = new BoardSpatialIndex();

  private readonly canvas: HTMLCanvasElement;
  private readonly renderer: BoardRenderer;
  private readonly authorId: string;
  private readonly onObjectsChanged?: () => void;

  private objectsById = new Map<string, BoardObject>();
  private sortedObjectsCache: readonly BoardObject[] | null = null;
  private previewObjects: readonly BoardObject[] | null = null;
  private previewSpatialIndex: BoardSpatialIndex | null = null;
  private objectHashMap = new Map<number, BoardObject>();
  private knownObjectIds = new Set<string>();
  private readonly transformOverrides = new Map<string, TransformOverride>();
  private readonly remoteLiveStrokes = new Map<number, RemoteLiveStrokeEntry>();
  private readonly presenceManager = new PresenceManager();
  private readonly activePointers = new Map<number, Point>();
  private gesture: ActiveGesture | null = null;
  private draft: EphemeralDraft | null = null;
  private marqueeRect: Rect | null = null;
  private viewportWidth = 0;
  private viewportHeight = 0;
  private lastRejectedCount = 0;
  private lastPointerScreen: Point | null = null;
  private lastCursorWorld: Point | null = null;
  private liveStrokeEmitter: ((frame: LiveStrokeFrame) => void) | null = null;
  private localPresenceEmitter: ((input: LocalPresenceInput) => void) | null = null;
  private liveCleanupTimer: ReturnType<typeof setTimeout> | null = null;
  private presenceFadeTimer: ReturnType<typeof setTimeout> | null = null;
  private disposed = false;

  private readonly handleObjectsDeepChange = (
    events: Y.YEvent<Y.AbstractType<unknown>>[],
  ): void => {
    this.applyObjectsObserverEvents(events);
  };

  private readonly handleUndoChange = (): void => {
    useEditorStore
      .getState()
      .setHistoryFlags(this.undoManager.canUndo(), this.undoManager.canRedo());
  };

  constructor(
    canvas: HTMLCanvasElement,
    options: { authorId: string; onObjectsChanged?: () => void },
  ) {
    this.canvas = canvas;
    this.authorId = options.authorId;
    if (options.onObjectsChanged !== undefined) {
      this.onObjectsChanged = options.onObjectsChanged;
    }

    this.doc = createBoardDoc({ initializeMeta: false });
    this.undoManager = new Y.UndoManager(getObjectsMap(this.doc), {
      trackedOrigins: new Set([LOCAL_ORIGIN]),
      captureTimeout: 400,
    });

    this.renderer = new BoardRenderer(canvas, () => this.getRenderSceneState());
    getObjectsMap(this.doc).observeDeep(this.handleObjectsDeepChange);
    this.undoManager.on("stack-item-added", this.handleUndoChange);
    this.undoManager.on("stack-item-popped", this.handleUndoChange);
    this.undoManager.on("stack-cleared", this.handleUndoChange);
    this.syncObjectsFromDoc();
    this.renderer.start();
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    if (
      this.gesture?.kind === "pen" &&
      this.gesture.liveStream?.flushTimer !== null &&
      this.gesture.liveStream !== null
    ) {
      clearTimeout(this.gesture.liveStream.flushTimer);
      this.gesture.liveStream.flushTimer = null;
    }
    if (this.liveCleanupTimer !== null) {
      clearTimeout(this.liveCleanupTimer);
      this.liveCleanupTimer = null;
    }
    if (this.presenceFadeTimer !== null) {
      clearTimeout(this.presenceFadeTimer);
      this.presenceFadeTimer = null;
    }
    this.remoteLiveStrokes.clear();
    this.presenceManager.clear();
    getObjectsMap(this.doc).unobserveDeep(this.handleObjectsDeepChange);
    this.undoManager.off("stack-item-added", this.handleUndoChange);
    this.undoManager.off("stack-item-popped", this.handleUndoChange);
    this.undoManager.off("stack-cleared", this.handleUndoChange);
    this.undoManager.destroy();
    this.renderer.stop();
    this.doc.destroy();
  }

  setLiveStrokeEmitter(emitter: ((frame: LiveStrokeFrame) => void) | null): void {
    this.liveStrokeEmitter = emitter;
  }

  setLocalPresenceEmitter(emitter: ((input: LocalPresenceInput) => void) | null): void {
    this.localPresenceEmitter = emitter;
  }

  emitCurrentPresence(): void {
    if (this.disposed || this.localPresenceEmitter === null || this.lastCursorWorld === null) {
      return;
    }
    const state = useEditorStore.getState();
    this.localPresenceEmitter({
      x: this.lastCursorWorld.x,
      y: this.lastCursorWorld.y,
      tool: toolToWireCode(state.tool),
      selectionHash: hashSelectionIds(state.selectedIds),
    });
  }

  applyPresenceBatch(batch: PresenceBatch): PresenceApplyResult {
    const result = this.presenceManager.applyBatch(batch, Date.now());
    if (result.visualsChanged) {
      this.renderer.markDirty();
    }
    return result;
  }

  clearPresence(): boolean {
    if (this.presenceFadeTimer !== null) {
      clearTimeout(this.presenceFadeTimer);
      this.presenceFadeTimer = null;
    }
    const changed = this.presenceManager.clear();
    if (changed) {
      this.renderer.markDirty();
    }
    return changed;
  }

  getRemoteCollaborators(): readonly RemotePeerInfo[] {
    return this.presenceManager.getCollaborators();
  }

  getRemoteCursorCount(): number {
    return this.presenceManager.getPeerCount();
  }

  getRemoteLiveStrokes(): readonly RemoteLiveStrokeDraft[] {
    const out: RemoteLiveStrokeDraft[] = [];
    this.remoteLiveStrokes.forEach((entry) => {
      if (entry.points.length > 0) {
        out.push({
          points: entry.points,
          color: entry.color,
          width: entry.width,
        });
      }
    });
    return out;
  }

  applyRemoteLiveStroke(frame: LiveStrokeFrame): void {
    if (this.disposed) return;
    if (frame.points.length > MAX_LIVE_STROKE_POINTS) return;
    const now = Date.now();
    this.pruneExpiredLiveStrokes(now);

    if ((frame.flags & LIVE_STROKE_FLAG_START) !== 0) {
      const style = frame.style;
      if (style === null) return;
      if (
        !Number.isFinite(style.originX) ||
        !Number.isFinite(style.originY) ||
        Math.abs(style.originX) > MAX_COORDINATE ||
        Math.abs(style.originY) > MAX_COORDINATE ||
        !Number.isFinite(style.width) ||
        style.width <= 0 ||
        style.width > 256 ||
        !HexColorSchema.safeParse(style.color).success
      ) {
        return;
      }
      if (
        !this.remoteLiveStrokes.has(frame.strokeId) &&
        this.remoteLiveStrokes.size >= MAX_REMOTE_LIVE_STROKES_PER_FRAME
      ) {
        const oldestKey = this.remoteLiveStrokes.keys().next().value;
        if (oldestKey !== undefined) {
          this.remoteLiveStrokes.delete(oldestKey);
        }
      }
      this.remoteLiveStrokes.set(frame.strokeId, {
        strokeId: frame.strokeId,
        originX: style.originX,
        originY: style.originY,
        width: style.width,
        color: style.color,
        points: [],
        qx: 0,
        qy: 0,
        endedAt: null,
        updatedAt: now,
      });
    }

    const entry = this.remoteLiveStrokes.get(frame.strokeId);
    if (entry === undefined) {
      return;
    }

    for (const delta of frame.points) {
      if (entry.points.length >= MAX_REMOTE_LIVE_STROKE_POINTS) {
        break;
      }
      entry.qx += delta.dx;
      entry.qy += delta.dy;
      entry.points.push({
        x: entry.originX + entry.qx / STROKE_QUANT_SCALE,
        y: entry.originY + entry.qy / STROKE_QUANT_SCALE,
      });
    }
    entry.updatedAt = now;

    if ((frame.flags & LIVE_STROKE_FLAG_END) !== 0) {
      entry.endedAt = now;
      this.scheduleLiveStrokeCleanup();
    }

    this.renderer.markDirty();
  }

  resize(widthCss: number, heightCss: number, dpr: number): void {
    this.viewportWidth = widthCss;
    this.viewportHeight = heightCss;
    this.renderer.resize(widthCss, heightCss, dpr);
  }

  refreshTheme(): void {
    this.renderer.refreshTheme();
  }

  markDirty(): void {
    this.renderer.markDirty();
  }

  /**
   * Render a read-only snapshot from a scratch client doc without mutating the live `Y.Doc`.
   * Pass `null` to return to the live board state.
   */
  setPreviewObjects(objects: readonly BoardObject[] | null): void {
    this.previewObjects = objects;
    if (objects !== null) {
      const idx = new BoardSpatialIndex();
      idx.rebuild(objects);
      this.previewSpatialIndex = idx;
    } else {
      this.previewSpatialIndex = null;
    }
    this.renderer.invalidateAll();
  }

  getRenderStats(): RenderFrameStats {
    return this.renderer.getLastRenderStats();
  }

  private getSortedObjects(): readonly BoardObject[] {
    if (this.sortedObjectsCache === null) {
      this.sortedObjectsCache = sortByZOrder(Array.from(this.objectsById.values()));
    }
    return this.sortedObjectsCache;
  }

  getObjects(): readonly BoardObject[] {
    return this.getSortedObjects();
  }

  getObjectById(id: string): BoardObject | null {
    return this.objectsById.get(id) ?? null;
  }

  getLastRejectedCount(): number {
    return this.lastRejectedCount;
  }

  undo(): boolean {
    if (useEditorStore.getState().readOnly || !this.undoManager.canUndo()) {
      return false;
    }
    this.undoManager.undo();
    this.clearOrphanSelection();
    return true;
  }

  redo(): boolean {
    if (useEditorStore.getState().readOnly || !this.undoManager.canRedo()) {
      return false;
    }
    this.undoManager.redo();
    this.clearOrphanSelection();
    return true;
  }

  deleteSelection(): number {
    const state = useEditorStore.getState();
    if (state.readOnly || state.selectedIds.size === 0) {
      return 0;
    }
    this.undoManager.stopCapturing();
    const ids = Array.from(state.selectedIds);
    const removed = deleteObjects(this.doc, ids, LOCAL_ORIGIN);
    if (removed > 0) {
      state.clearSelection();
      state.setEditingObjectId(null);
    }
    return removed;
  }

  duplicateSelection(): string[] {
    if (useEditorStore.getState().readOnly) {
      return [];
    }
    this.finishActiveTextEditing();
    const state = useEditorStore.getState();
    if (state.selectedIds.size === 0) {
      return [];
    }
    const selected: BoardObject[] = [];
    for (const id of state.selectedIds) {
      const obj = this.objectsById.get(id);
      if (obj !== undefined) {
        selected.push(obj);
      }
    }
    if (selected.length === 0) {
      return [];
    }

    const highest = getHighestZ(this.getSortedObjects());
    const zKeys = generateNKeysBetween(highest, null, selected.length);
    const createdIds: string[] = [];

    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      selected.forEach((obj, idx) => {
        const z = zKeys[idx];
        if (z === undefined) return;
        const newId = createObject(this.doc, buildCloneInput(obj, z, this.authorId), LOCAL_ORIGIN);
        createdIds.push(newId);
      });
    }, LOCAL_ORIGIN);

    state.setSelection(new Set(createdIds));
    return createdIds;
  }

  reorderSelection(direction: ZOrderDirection): void {
    const state = useEditorStore.getState();
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    const updates = computeZOrderUpdates(this.getSortedObjects(), state.selectedIds, direction);
    if (updates.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      updates.forEach((z, id) => {
        updateObject(this.doc, id, { z }, LOCAL_ORIGIN);
      });
    }, LOCAL_ORIGIN);
  }

  applyColorToSelection(color: string): void {
    const state = useEditorStore.getState();
    state.setStrokeColor(color);
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj === undefined) continue;
        if (obj.type === "stroke" || obj.type === "text") {
          updateObject(this.doc, obj.id, { color }, LOCAL_ORIGIN);
        } else if (obj.type !== "sticky") {
          updateObject(this.doc, obj.id, { stroke: color }, LOCAL_ORIGIN);
        }
      }
    }, LOCAL_ORIGIN);
  }

  applyFillToSelection(fill: string): void {
    const state = useEditorStore.getState();
    state.setFillColor(fill);
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj === undefined) continue;
        if (obj.type === "rect" || obj.type === "ellipse") {
          updateObject(this.doc, obj.id, { fill }, LOCAL_ORIGIN);
        }
      }
    }, LOCAL_ORIGIN);
  }

  applyStickyColorToSelection(color: string): void {
    const state = useEditorStore.getState();
    state.setStickyColor(color);
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj === undefined) continue;
        if (obj.type === "sticky") {
          updateObject(this.doc, obj.id, { color }, LOCAL_ORIGIN);
        }
      }
    }, LOCAL_ORIGIN);
  }

  applyStrokeWidthToSelection(width: number): void {
    const state = useEditorStore.getState();
    state.setStrokeWidth(width);
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj === undefined) continue;
        if (obj.type === "stroke") {
          updateObject(this.doc, obj.id, { width }, LOCAL_ORIGIN);
        } else if (
          obj.type === "rect" ||
          obj.type === "ellipse" ||
          obj.type === "line" ||
          obj.type === "arrow"
        ) {
          updateObject(this.doc, obj.id, { strokeWidth: width }, LOCAL_ORIGIN);
        }
      }
    }, LOCAL_ORIGIN);
  }

  applyFontSizeToSelection(fontSize: number): void {
    const state = useEditorStore.getState();
    state.setFontSize(fontSize);
    if (state.readOnly || state.selectedIds.size === 0) {
      return;
    }
    this.undoManager.stopCapturing();
    const fontSans = this.getTextFontSans();
    this.doc.transact(() => {
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj === undefined) continue;
        if (obj.type === "text") {
          const box = measureTextBox(obj.text, fontSize, fontSans);
          updateObject(this.doc, obj.id, { fontSize, w: box.w, h: box.h }, LOCAL_ORIGIN);
        }
      }
    }, LOCAL_ORIGIN);
  }

  updateTextContent(id: string, text: string): void {
    if (useEditorStore.getState().readOnly) return;
    updateObject(this.doc, id, { text }, LOCAL_ORIGIN);
  }

  finishTextEditing(id: string, finalText: string): void {
    const state = useEditorStore.getState();
    if (state.editingObjectId !== id) {
      return;
    }
    state.setEditingObjectId(null);
    if (state.readOnly) return;

    const existing = this.getObjectById(id);
    if (existing === null) return;

    const trimmed = finalText.trim();
    if (existing.type === "text" && trimmed.length === 0) {
      deleteObjects(this.doc, [id], LOCAL_ORIGIN);
      state.clearSelection();
      this.undoManager.stopCapturing();
      return;
    }

    if (existing.type === "text") {
      const box = measureTextBox(finalText, existing.fontSize, this.getTextFontSans());
      updateObject(this.doc, id, { text: finalText, w: box.w, h: box.h }, LOCAL_ORIGIN);
      this.undoManager.stopCapturing();
      return;
    }

    updateObject(this.doc, id, { text: finalText }, LOCAL_ORIGIN);
    this.undoManager.stopCapturing();
  }

  finishActiveTextEditing(): void {
    const editingId = useEditorStore.getState().editingObjectId;
    if (editingId === null) return;
    const existing = this.getObjectById(editingId);
    const currentText =
      existing !== null && (existing.type === "text" || existing.type === "sticky")
        ? existing.text
        : "";
    this.finishTextEditing(editingId, currentText);
  }

  handleMouseDown(e: MouseEvent): void {
    if (this.disposed) return;
    // Prevent browser mousedown focus transfer to <canvas tabIndex={0}> from
    // blurring a TextOverlay <textarea> opened during pointerdown.
    if (e.button === 0 && useEditorStore.getState().editingObjectId !== null) {
      e.preventDefault();
    }
  }

  handlePointerDown(e: PointerEvent): void {
    if (this.disposed) return;
    const screen = this.getLocalScreenPoint(e);
    this.activePointers.set(e.pointerId, screen);
    this.recordLocalPointerScreen(screen);

    try {
      this.canvas.setPointerCapture(e.pointerId);
    } catch {
      // Synthetic PointerEvents in tests may not support pointer capture.
    }

    // Two-finger touch pan/pinch gesture
    if (e.pointerType === "touch" && this.activePointers.size === 2) {
      this.gesture = null;
      this.draft = null;
      this.marqueeRect = null;
      this.renderer.markDirty();
      return;
    }

    if (e.button === 1) {
      e.preventDefault();
      this.gesture = { kind: "pan", pointerId: e.pointerId, lastScreen: screen };
      return;
    }

    if (e.button !== 0) {
      return;
    }

    if (useEditorStore.getState().editingObjectId !== null) {
      this.finishActiveTextEditing();
    }
    const state = useEditorStore.getState();

    if (state.spacePanActive || state.tool === "hand") {
      this.gesture = { kind: "pan", pointerId: e.pointerId, lastScreen: screen };
      return;
    }

    if (state.readOnly) {
      if (state.tool === "select") {
        this.gesture = { kind: "pan", pointerId: e.pointerId, lastScreen: screen };
      }
      return;
    }

    const worldPt = screenToWorld(state.camera, screen.x, screen.y);

    switch (state.tool) {
      case "pen": {
        const points = [worldPt];
        const liveStream: PenLiveStreamState | null =
          this.liveStrokeEmitter !== null
            ? {
                strokeId: generateLiveStrokeId(),
                originX: worldPt.x,
                originY: worldPt.y,
                width: state.strokeWidth,
                color: state.strokeColor,
                qx: 0,
                qy: 0,
                sentStart: false,
                pending: [{ dx: 0, dy: 0 }],
                flushTimer: null,
              }
            : null;
        this.gesture = { kind: "pen", pointerId: e.pointerId, points, liveStream };
        if (liveStream !== null) {
          this.flushPenLiveStream(liveStream, false);
        }
        this.draft = {
          kind: "stroke",
          points,
          color: state.strokeColor,
          width: state.strokeWidth,
        };
        this.renderer.markDirty();
        return;
      }
      case "rect":
      case "ellipse":
      case "line":
      case "arrow": {
        this.gesture = {
          kind: "shape",
          pointerId: e.pointerId,
          tool: state.tool,
          startWorld: worldPt,
          currentWorld: worldPt,
          shiftKey: e.shiftKey,
        };
        this.updateShapeDraft();
        this.renderer.markDirty();
        return;
      }
      case "text": {
        this.undoManager.stopCapturing();
        const id = createObject(
          this.doc,
          {
            type: "text",
            x: worldPt.x,
            y: worldPt.y,
            w: DEFAULT_TEXT_WIDTH,
            h: DEFAULT_TEXT_HEIGHT,
            rotation: 0,
            createdBy: this.authorId,
            text: "",
            fontSize: state.fontSize,
            color: state.strokeColor,
          },
          LOCAL_ORIGIN,
        );
        state.setTool("select");
        state.setSelection(new Set([id]));
        state.setEditingObjectId(id);
        this.undoManager.stopCapturing();
        return;
      }
      case "sticky": {
        this.undoManager.stopCapturing();
        const id = createObject(
          this.doc,
          {
            type: "sticky",
            x: worldPt.x - DEFAULT_STICKY_WIDTH / 2,
            y: worldPt.y - DEFAULT_STICKY_HEIGHT / 2,
            w: DEFAULT_STICKY_WIDTH,
            h: DEFAULT_STICKY_HEIGHT,
            rotation: 0,
            createdBy: this.authorId,
            text: "",
            color: state.stickyColor,
          },
          LOCAL_ORIGIN,
        );
        state.setTool("select");
        state.setSelection(new Set([id]));
        state.setEditingObjectId(id);
        this.undoManager.stopCapturing();
        return;
      }
      case "select": {
        this.beginSelectPointerDown(e, worldPt);
        return;
      }
    }
  }

  handlePointerMove(e: PointerEvent): void {
    if (this.disposed) return;
    const screen = this.getLocalScreenPoint(e);

    if (e.pointerType === "touch" && this.activePointers.size === 2) {
      this.handleTwoFingerTouchMove(e.pointerId, screen);
      return;
    }
    this.activePointers.set(e.pointerId, screen);
    this.recordLocalPointerScreen(screen);
    if (this.presenceManager.getPeerCount() > CROWDED_PEER_THRESHOLD) {
      this.renderer.markDirty();
    }

    const gesture = this.gesture;
    if (gesture === null || gesture.pointerId !== e.pointerId) {
      return;
    }

    const state = useEditorStore.getState();

    switch (gesture.kind) {
      case "pan": {
        const dx = screen.x - gesture.lastScreen.x;
        const dy = screen.y - gesture.lastScreen.y;
        gesture.lastScreen = screen;
        state.setCamera(panByScreenDelta(state.camera, dx, dy));
        this.renderer.markDirty();
        return;
      }
      case "pen": {
        const coalesced = typeof e.getCoalescedEvents === "function" ? e.getCoalescedEvents() : [e];
        const batch = coalesced.length > 0 ? coalesced : [e];
        for (const ev of batch) {
          const evScreen = this.getLocalScreenPoint(ev);
          const wp = screenToWorld(state.camera, evScreen.x, evScreen.y);
          const last = gesture.points[gesture.points.length - 1];
          if (last === undefined || Math.hypot(wp.x - last.x, wp.y - last.y) >= 0.5) {
            gesture.points.push(wp);
            if (gesture.liveStream !== null) {
              this.enqueuePenLivePoint(gesture.liveStream, wp);
            }
          }
        }
        this.draft = {
          kind: "stroke",
          points: gesture.points,
          color: state.strokeColor,
          width: state.strokeWidth,
        };
        this.renderer.markDirty();
        return;
      }
      case "shape": {
        gesture.currentWorld = screenToWorld(state.camera, screen.x, screen.y);
        gesture.shiftKey = e.shiftKey;
        this.updateShapeDraft();
        this.renderer.markDirty();
        return;
      }
      case "move": {
        const worldPt = screenToWorld(state.camera, screen.x, screen.y);
        const dx = worldPt.x - gesture.startWorld.x;
        const dy = worldPt.y - gesture.startWorld.y;
        if (Math.hypot(dx, dy) * state.camera.zoom >= 1) {
          gesture.moved = true;
        }
        gesture.initialBoxes.forEach((box, id) => {
          this.transformOverrides.set(id, {
            x: box.x + dx,
            y: box.y + dy,
            w: box.w,
            h: box.h,
          });
        });
        this.renderer.markDirty();
        return;
      }
      case "resize": {
        const worldPt = screenToWorld(state.camera, screen.x, screen.y);
        const dx = worldPt.x - gesture.startWorld.x;
        const dy = worldPt.y - gesture.startWorld.y;
        gesture.resized = true;
        const initSel = gesture.initialSelectionRect;
        const nextSel = applyResizeToRect(initSel, gesture.handle, dx, dy);
        const scaleX = initSel.w > 0 ? nextSel.w / initSel.w : 1;
        const scaleY = initSel.h > 0 ? nextSel.h / initSel.h : 1;
        const fontScale =
          gesture.handle === "e" || gesture.handle === "w"
            ? 1
            : gesture.handle === "n" || gesture.handle === "s"
              ? scaleY
              : Math.sqrt(scaleX * scaleY);

        if (gesture.initialBoxes.size === 1) {
          const singleEntry = gesture.initialBoxes.entries().next().value;
          if (singleEntry !== undefined) {
            const [singleId, initBox] = singleEntry;
            const initFontSize = gesture.initialFontSizes.get(singleId);
            if (initFontSize !== undefined) {
              if (gesture.handle === "e" || gesture.handle === "w") {
                const obj = this.getObjectById(singleId);
                const text = obj?.type === "text" ? obj.text : "";
                const wrapped = measureTextBox(
                  text,
                  initFontSize,
                  this.getTextFontSans(),
                  nextSel.w,
                );
                this.transformOverrides.set(singleId, {
                  x: nextSel.x,
                  y: initBox.y,
                  w: nextSel.w,
                  h: wrapped.h,
                  fontSize: initFontSize,
                });
              } else {
                const scaledFontSize = Math.round(
                  Math.max(
                    MIN_TEXT_FONT_SIZE,
                    Math.min(MAX_TEXT_FONT_SIZE, initFontSize * fontScale),
                  ),
                );
                const actualScale = initFontSize > 0 ? scaledFontSize / initFontSize : 1;
                const nextW = Math.max(4, initBox.w * actualScale);
                const nextH = Math.max(4, initBox.h * actualScale);
                const nextX = gesture.handle.includes("w")
                  ? initBox.x + initBox.w - nextW
                  : gesture.handle.includes("e")
                    ? initBox.x
                    : initBox.x + (initBox.w - nextW) / 2;
                const nextY = gesture.handle.includes("n")
                  ? initBox.y + initBox.h - nextH
                  : gesture.handle.includes("s")
                    ? initBox.y
                    : initBox.y;
                this.transformOverrides.set(singleId, {
                  x: nextX,
                  y: nextY,
                  w: nextW,
                  h: nextH,
                  fontSize: scaledFontSize,
                });
              }
              this.renderer.markDirty();
              return;
            }
          }
        }

        gesture.initialBoxes.forEach((box, id) => {
          const initFontSize = gesture.initialFontSizes.get(id);
          const scaledFontSize =
            initFontSize !== undefined
              ? Math.round(
                  Math.max(
                    MIN_TEXT_FONT_SIZE,
                    Math.min(MAX_TEXT_FONT_SIZE, initFontSize * fontScale),
                  ),
                )
              : undefined;
          this.transformOverrides.set(id, {
            x: nextSel.x + (box.x - initSel.x) * scaleX,
            y: nextSel.y + (box.y - initSel.y) * scaleY,
            w: Math.max(4, box.w * scaleX),
            h: Math.max(4, box.h * scaleY),
            ...(scaledFontSize !== undefined ? { fontSize: scaledFontSize } : {}),
          });
        });
        this.renderer.markDirty();
        return;
      }
      case "marquee": {
        gesture.currentWorld = screenToWorld(state.camera, screen.x, screen.y);
        this.marqueeRect = normalizeRect(gesture.startWorld, gesture.currentWorld);
        this.renderer.markDirty();
        return;
      }
    }
  }

  /** Cancel any in-flight drawing/moving/resizing gesture without committing changes. */
  cancelMutatingGesture(): void {
    if (this.gesture === null || this.gesture.kind === "pan") {
      return;
    }
    if (this.gesture.kind === "pen" && this.gesture.liveStream !== null) {
      if (this.gesture.liveStream.flushTimer !== null) {
        clearTimeout(this.gesture.liveStream.flushTimer);
        this.gesture.liveStream.flushTimer = null;
      }
    }
    this.gesture = null;
    this.draft = null;
    this.marqueeRect = null;
    this.transformOverrides.clear();
    this.renderer.markDirty();
  }

  handlePointerUp(e: PointerEvent): void {
    if (this.disposed) return;
    this.activePointers.delete(e.pointerId);

    const gesture = this.gesture;
    if (gesture === null || gesture.pointerId !== e.pointerId) {
      return;
    }
    this.gesture = null;

    const state = useEditorStore.getState();

    switch (gesture.kind) {
      case "pan":
        return;
      case "pen": {
        this.draft = null;
        if (state.readOnly) {
          if (
            gesture.liveStream?.flushTimer !== null &&
            gesture.liveStream?.flushTimer !== undefined
          ) {
            clearTimeout(gesture.liveStream.flushTimer);
          }
          this.renderer.markDirty();
          return;
        }
        if (gesture.liveStream !== null) {
          this.flushPenLiveStream(gesture.liveStream, true);
        }
        this.commitPenStroke(gesture.points, state.strokeColor, state.strokeWidth);
        this.renderer.markDirty();
        return;
      }
      case "shape": {
        this.draft = null;
        if (!state.readOnly) {
          this.commitShapeGesture(gesture);
        }
        this.renderer.markDirty();
        return;
      }
      case "move": {
        if (!state.readOnly && gesture.moved && this.transformOverrides.size > 0) {
          this.commitTransformOverrides();
        }
        this.transformOverrides.clear();
        this.renderer.markDirty();
        return;
      }
      case "resize": {
        if (!state.readOnly && gesture.resized && this.transformOverrides.size > 0) {
          this.commitTransformOverrides();
        }
        this.transformOverrides.clear();
        this.renderer.markDirty();
        return;
      }
      case "marquee": {
        const rect = this.marqueeRect;
        this.marqueeRect = null;
        if (rect !== null && (rect.w > 2 || rect.h > 2)) {
          const box = rectToBBox(rect);
          const hitIds = this.spatialIndex.queryBBox(box);
          const nextSelected = gesture.additive ? new Set(state.selectedIds) : new Set<string>();
          for (const id of hitIds) {
            const obj = this.objectsById.get(id);
            if (obj !== undefined && boxesIntersect(getObjectBBox(obj), box)) {
              nextSelected.add(obj.id);
            }
          }
          state.setSelection(nextSelected);
        }
        this.renderer.markDirty();
        return;
      }
    }
  }

  handleDoubleClick(e: MouseEvent): void {
    const state = useEditorStore.getState();
    if (state.readOnly || state.tool !== "select") {
      return;
    }
    const screen = this.getLocalScreenPoint(e);
    const worldPt = screenToWorld(state.camera, screen.x, screen.y);
    const hit = findTopObjectAtPoint(
      this.objectsById,
      this.spatialIndex,
      this.renderer.getStrokeCache(),
      worldPt,
      6 / state.camera.zoom,
    );
    if (hit !== null && (hit.type === "text" || hit.type === "sticky")) {
      this.undoManager.stopCapturing();
      state.setSelection(new Set([hit.id]));
      state.setEditingObjectId(hit.id);
    }
  }

  handleWheel(e: WheelEvent): void {
    e.preventDefault();
    const state = useEditorStore.getState();
    const screen = this.getLocalScreenPoint(e);

    if (e.ctrlKey || e.metaKey) {
      const factor = Math.exp(-e.deltaY * 0.004);
      const nextZoom = clampZoom(state.camera.zoom * factor);
      state.setCamera(zoomAtPoint(state.camera, screen.x, screen.y, nextZoom));
    } else {
      state.setCamera(panByScreenDelta(state.camera, -e.deltaX, -e.deltaY));
    }
    this.renderer.markDirty();
  }

  handleZoomShortcut(action: "in" | "out" | "reset"): void {
    const state = useEditorStore.getState();
    const cx = this.viewportWidth / 2;
    const cy = this.viewportHeight / 2;
    if (action === "in") {
      state.zoomBy(ZOOM_STEP, cx, cy);
    } else if (action === "out") {
      state.zoomBy(1 / ZOOM_STEP, cx, cy);
    } else {
      state.resetZoom(this.viewportWidth, this.viewportHeight);
    }
    this.renderer.markDirty();
  }

  private beginSelectPointerDown(e: PointerEvent, worldPt: Point): void {
    const state = useEditorStore.getState();
    const toleranceWorld = 6 / state.camera.zoom;

    // 1. Check resize handles on existing selection first
    if (state.selectedIds.size > 0) {
      const selectedObjects: BoardObject[] = [];
      for (const id of state.selectedIds) {
        const obj = this.objectsById.get(id);
        if (obj !== undefined) {
          selectedObjects.push(obj);
        }
      }
      const selRect = getSelectionRect(selectedObjects);
      if (selRect !== null) {
        const handle = hitTestResizeHandle(selRect, worldPt, 8 / state.camera.zoom);
        if (handle !== null) {
          const initialBoxes = new Map<string, Rect>();
          const initialFontSizes = new Map<string, number>();
          for (const obj of selectedObjects) {
            initialBoxes.set(obj.id, { x: obj.x, y: obj.y, w: obj.w, h: obj.h });
            if (obj.type === "text") {
              initialFontSizes.set(obj.id, obj.fontSize);
            }
          }
          this.gesture = {
            kind: "resize",
            pointerId: e.pointerId,
            handle,
            startWorld: worldPt,
            initialSelectionRect: selRect,
            initialBoxes,
            initialFontSizes,
            resized: false,
          };
          return;
        }
      }
    }

    // 2. Hit test objects front-to-back
    const hit = findTopObjectAtPoint(
      this.objectsById,
      this.spatialIndex,
      this.renderer.getStrokeCache(),
      worldPt,
      toleranceWorld,
    );

    if (hit !== null) {
      if (e.shiftKey) {
        state.toggleSelection(hit.id);
        this.renderer.markDirty();
        return;
      }
      if (!state.selectedIds.has(hit.id)) {
        state.setSelection(new Set([hit.id]));
      }
      const nextSelected = useEditorStore.getState().selectedIds;
      const initialBoxes = new Map<string, Rect>();
      for (const id of nextSelected) {
        const obj = this.objectsById.get(id);
        if (obj !== undefined) {
          initialBoxes.set(obj.id, { x: obj.x, y: obj.y, w: obj.w, h: obj.h });
        }
      }
      this.gesture = {
        kind: "move",
        pointerId: e.pointerId,
        startWorld: worldPt,
        initialBoxes,
        moved: false,
      };
      this.renderer.markDirty();
      return;
    }

    // 3. Empty canvas -> marquee select
    if (!e.shiftKey) {
      state.clearSelection();
    }
    this.gesture = {
      kind: "marquee",
      pointerId: e.pointerId,
      startWorld: worldPt,
      additive: e.shiftKey,
      currentWorld: worldPt,
    };
    this.marqueeRect = { x: worldPt.x, y: worldPt.y, w: 0, h: 0 };
    this.renderer.markDirty();
  }

  private handleTwoFingerTouchMove(pointerId: number, screen: Point): void {
    const entries = Array.from(this.activePointers.entries());
    const other = entries.find(([id]) => id !== pointerId);
    const prevSelf = this.activePointers.get(pointerId);
    this.activePointers.set(pointerId, screen);
    if (other === undefined || prevSelf === undefined) {
      return;
    }

    const otherPt = other[1];
    const prevMid = { x: (prevSelf.x + otherPt.x) / 2, y: (prevSelf.y + otherPt.y) / 2 };
    const nextMid = { x: (screen.x + otherPt.x) / 2, y: (screen.y + otherPt.y) / 2 };
    const prevDist = Math.hypot(prevSelf.x - otherPt.x, prevSelf.y - otherPt.y);
    const nextDist = Math.hypot(screen.x - otherPt.x, screen.y - otherPt.y);

    const state = useEditorStore.getState();
    let cam = panByScreenDelta(state.camera, nextMid.x - prevMid.x, nextMid.y - prevMid.y);
    if (prevDist > 1 && nextDist > 1) {
      cam = zoomAtPoint(cam, nextMid.x, nextMid.y, clampZoom(cam.zoom * (nextDist / prevDist)));
    }
    state.setCamera(cam);
    this.renderer.markDirty();
  }

  private updateShapeDraft(): void {
    const g = this.gesture;
    if (g === null || g.kind !== "shape") return;
    const state = useEditorStore.getState();

    if (g.tool === "rect" || g.tool === "ellipse") {
      const endPt = constrainShapePoint(g.startWorld, g.currentWorld, g.shiftKey);
      this.draft = {
        kind: g.tool,
        rect: normalizeRect(g.startWorld, endPt),
        fill: state.fillColor,
        stroke: state.strokeColor,
        strokeWidth: state.strokeWidth,
      };
    } else {
      const endPt = snapLineAngle(g.startWorld, g.currentWorld, g.shiftKey);
      this.draft = {
        kind: g.tool,
        from: g.startWorld,
        to: endPt,
        stroke: state.strokeColor,
        strokeWidth: state.strokeWidth,
      };
    }
  }

  private commitPenStroke(points: readonly Point[], color: string, width: number): void {
    const first = points[0];
    if (first === undefined) return;
    this.undoManager.stopCapturing();

    let minX = first.x;
    let minY = first.y;
    let maxX = first.x;
    let maxY = first.y;
    for (const pt of points) {
      if (pt.x < minX) minX = pt.x;
      if (pt.y < minY) minY = pt.y;
      if (pt.x > maxX) maxX = pt.x;
      if (pt.y > maxY) maxY = pt.y;
    }

    const packed = packStrokePoints(points, minX, minY);
    if (packed.byteLength < 4) return;

    createObject(
      this.doc,
      {
        type: "stroke",
        x: minX,
        y: minY,
        w: maxX - minX,
        h: maxY - minY,
        rotation: 0,
        createdBy: this.authorId,
        points: packed,
        color,
        width,
      },
      LOCAL_ORIGIN,
    );
  }

  private commitShapeGesture(g: Extract<ActiveGesture, { kind: "shape" }>): void {
    const state = useEditorStore.getState();
    this.undoManager.stopCapturing();

    if (g.tool === "rect" || g.tool === "ellipse") {
      const endPt = constrainShapePoint(g.startWorld, g.currentWorld, g.shiftKey);
      const rect = normalizeRect(g.startWorld, endPt);
      if (rect.w * state.camera.zoom < MIN_DRAG_PX && rect.h * state.camera.zoom < MIN_DRAG_PX) {
        return;
      }
      createObject(
        this.doc,
        {
          type: g.tool,
          x: rect.x,
          y: rect.y,
          w: rect.w,
          h: rect.h,
          rotation: 0,
          createdBy: this.authorId,
          fill: state.fillColor,
          stroke: state.strokeColor,
          strokeWidth: state.strokeWidth,
        },
        LOCAL_ORIGIN,
      );
      return;
    }

    const endPt = snapLineAngle(g.startWorld, g.currentWorld, g.shiftKey);
    const distScreen =
      Math.hypot(endPt.x - g.startWorld.x, endPt.y - g.startWorld.y) * state.camera.zoom;
    if (distScreen < MIN_DRAG_PX) {
      return;
    }
    const rect = normalizeRect(g.startWorld, endPt);
    const x1 = rect.w === 0 ? 0 : g.startWorld.x <= endPt.x ? 0 : 1;
    const y1 = rect.h === 0 ? 0 : g.startWorld.y <= endPt.y ? 0 : 1;
    const x2 = rect.w === 0 ? 0 : 1 - x1;
    const y2 = rect.h === 0 ? 0 : 1 - y1;

    createObject(
      this.doc,
      {
        type: g.tool,
        x: rect.x,
        y: rect.y,
        w: rect.w,
        h: rect.h,
        rotation: 0,
        createdBy: this.authorId,
        fill: "transparent",
        stroke: state.strokeColor,
        strokeWidth: state.strokeWidth,
        x1,
        y1,
        x2,
        y2,
      },
      LOCAL_ORIGIN,
    );
  }

  private commitTransformOverrides(): void {
    this.undoManager.stopCapturing();
    this.doc.transact(() => {
      this.transformOverrides.forEach((rect, id) => {
        const patch: BoardObjectPatch = {
          x: rect.x,
          y: rect.y,
          w: rect.w,
          h: rect.h,
          ...(rect.fontSize !== undefined ? { fontSize: rect.fontSize } : {}),
        };
        updateObject(this.doc, id, patch, LOCAL_ORIGIN);
      });
    }, LOCAL_ORIGIN);
  }

  private applyObjectsObserverEvents(events: Y.YEvent<Y.AbstractType<unknown>>[]): void {
    const objectsMap = getObjectsMap(this.doc);
    const changedIds = new Set<string>();
    for (const ev of events) {
      if (ev.path.length === 0 && ev instanceof Y.YMapEvent) {
        for (const key of ev.keysChanged) {
          if (typeof key === "string") {
            changedIds.add(key);
          }
        }
      } else {
        const first = ev.path[0];
        if (typeof first === "string") {
          changedIds.add(first);
        }
      }
    }

    if (changedIds.size === 0) {
      return;
    }

    if (changedIds.size > 500 && changedIds.size > this.objectsById.size * 0.4) {
      this.syncObjectsFromDoc();
      return;
    }

    let anyChanged = false;
    for (const id of changedIds) {
      const raw = objectsMap.get(id);
      const parsed = raw !== undefined ? readObject(id, raw) : null;
      const previous = this.objectsById.get(id);

      if (parsed === null) {
        if (previous !== undefined) {
          this.objectsById.delete(id);
          this.objectHashMap.delete(hashObjectId(id));
          this.knownObjectIds.delete(id);
          this.transformOverrides.delete(id);
          this.renderer.pruneObject(id);
          const removedBox = this.spatialIndex.remove(id);
          if (removedBox !== null) {
            this.renderer.invalidateWorldRegion(removedBox);
          }
          anyChanged = true;
        } else if (raw !== undefined) {
          this.lastRejectedCount += 1;
        }
      } else {
        const wasKnown = this.knownObjectIds.has(id);
        this.objectsById.set(id, parsed);
        this.objectHashMap.set(hashObjectId(id), parsed);
        this.knownObjectIds.add(id);
        const dirtyBox = this.spatialIndex.upsert(parsed);
        this.renderer.invalidateWorldRegion(dirtyBox);
        if (parsed.type === "stroke" && !wasKnown && this.remoteLiveStrokes.size > 0) {
          this.clearMatchingRemoteLiveStrokes(parsed);
        }
        anyChanged = true;
      }
    }

    if (!anyChanged) {
      return;
    }

    this.sortedObjectsCache = null;
    this.pruneExpiredLiveStrokes(Date.now());

    const state = useEditorStore.getState();
    state.setObjectCount(this.objectsById.size);
    state.setHistoryFlags(this.undoManager.canUndo(), this.undoManager.canRedo());
    if (state.editingObjectId !== null && !this.objectsById.has(state.editingObjectId)) {
      state.setEditingObjectId(null);
    }
    this.clearOrphanSelection();

    this.renderer.markDirty();
    this.onObjectsChanged?.();
  }

  private syncObjectsFromDoc(): void {
    const { valid, rejectedCount } = readAllObjects(this.doc);
    this.lastRejectedCount = rejectedCount;
    this.sortedObjectsCache = valid;
    const nextById = new Map<string, BoardObject>();
    const nextHashMap = new Map<number, BoardObject>();
    const activeIds = new Set<string>();
    for (const obj of valid) {
      nextById.set(obj.id, obj);
      nextHashMap.set(hashObjectId(obj.id), obj);
      activeIds.add(obj.id);
    }
    this.objectsById = nextById;
    this.objectHashMap = nextHashMap;
    this.spatialIndex.rebuild(valid);
    this.renderer.pruneCache(activeIds);

    // Replace matching remote live ephemeral strokes as soon as the committed stroke lands.
    if (this.remoteLiveStrokes.size > 0) {
      for (const obj of valid) {
        if (obj.type !== "stroke" || this.knownObjectIds.has(obj.id)) {
          continue;
        }
        this.clearMatchingRemoteLiveStrokes(obj);
      }
    }
    this.knownObjectIds = activeIds;
    this.pruneExpiredLiveStrokes(Date.now());

    this.transformOverrides.forEach((_, id) => {
      if (!activeIds.has(id)) {
        this.transformOverrides.delete(id);
      }
    });

    const state = useEditorStore.getState();
    state.setObjectCount(valid.length);
    state.setHistoryFlags(this.undoManager.canUndo(), this.undoManager.canRedo());
    if (state.editingObjectId !== null && !activeIds.has(state.editingObjectId)) {
      state.setEditingObjectId(null);
    }
    this.clearOrphanSelection();

    this.renderer.invalidateAll();
    this.onObjectsChanged?.();
  }

  private enqueuePenLivePoint(stream: PenLiveStreamState, wp: Point): void {
    if (!Number.isFinite(wp.x) || !Number.isFinite(wp.y)) return;
    const targetQx = Math.round((wp.x - stream.originX) * STROKE_QUANT_SCALE);
    const targetQy = Math.round((wp.y - stream.originY) * STROKE_QUANT_SCALE);
    let remX = targetQx - stream.qx;
    let remY = targetQy - stream.qy;

    while (remX !== 0 || remY !== 0) {
      const stepX = Math.max(MIN_I16_STEP, Math.min(MAX_I16_STEP, remX));
      const stepY = Math.max(MIN_I16_STEP, Math.min(MAX_I16_STEP, remY));
      stream.pending.push({ dx: stepX, dy: stepY });
      stream.qx += stepX;
      stream.qy += stepY;
      remX -= stepX;
      remY -= stepY;
    }

    if (stream.pending.length >= MAX_LIVE_STROKE_POINTS) {
      this.flushPenLiveStream(stream, false);
      return;
    }

    if (stream.flushTimer === null) {
      stream.flushTimer = setTimeout(() => {
        stream.flushTimer = null;
        this.flushPenLiveStream(stream, false);
      }, LIVE_STROKE_BATCH_MS);
    }
  }

  private flushPenLiveStream(stream: PenLiveStreamState, isEnd: boolean): void {
    if (stream.flushTimer !== null) {
      clearTimeout(stream.flushTimer);
      stream.flushTimer = null;
    }
    const emitter = this.liveStrokeEmitter;
    if (emitter === null) {
      stream.pending = [];
      return;
    }

    if (stream.pending.length === 0) {
      if (isEnd && stream.sentStart) {
        emitter({
          strokeId: stream.strokeId,
          flags: LIVE_STROKE_FLAG_END,
          points: [],
          style: null,
        });
      }
      return;
    }

    while (stream.pending.length > 0) {
      const chunk = stream.pending.splice(0, MAX_LIVE_STROKE_POINTS);
      const isLastChunk = stream.pending.length === 0;
      let flags = 0;
      let style: LiveStrokeFrame["style"] = null;
      if (!stream.sentStart) {
        flags |= LIVE_STROKE_FLAG_START;
        style = {
          originX: stream.originX,
          originY: stream.originY,
          width: stream.width,
          color: stream.color,
        };
        stream.sentStart = true;
      }
      if (isEnd && isLastChunk) {
        flags |= LIVE_STROKE_FLAG_END;
      }
      emitter({
        strokeId: stream.strokeId,
        flags,
        points: chunk,
        style,
      });
    }
  }

  private clearMatchingRemoteLiveStrokes(obj: Extract<BoardObject, { type: "stroke" }>): void {
    const pad = 2;
    this.remoteLiveStrokes.forEach((entry, key) => {
      if (
        entry.color === obj.color &&
        Math.abs(entry.width - obj.width) < 0.01 &&
        entry.originX >= obj.x - pad &&
        entry.originX <= obj.x + obj.w + pad &&
        entry.originY >= obj.y - pad &&
        entry.originY <= obj.y + obj.h + pad
      ) {
        this.remoteLiveStrokes.delete(key);
      }
    });
  }

  private pruneExpiredLiveStrokes(now: number): void {
    this.remoteLiveStrokes.forEach((entry, key) => {
      if (
        (entry.endedAt !== null && now - entry.endedAt >= LIVE_STROKE_END_GRACE_MS) ||
        now - entry.updatedAt >= LIVE_STROKE_STALE_MS
      ) {
        this.remoteLiveStrokes.delete(key);
      }
    });
  }

  private scheduleLiveStrokeCleanup(): void {
    if (this.liveCleanupTimer !== null) return;
    this.liveCleanupTimer = setTimeout(() => {
      this.liveCleanupTimer = null;
      const before = this.remoteLiveStrokes.size;
      this.pruneExpiredLiveStrokes(Date.now());
      if (this.remoteLiveStrokes.size !== before) {
        this.renderer.markDirty();
      }
      if (this.remoteLiveStrokes.size > 0) {
        this.scheduleLiveStrokeCleanup();
      }
    }, LIVE_STROKE_END_GRACE_MS);
  }

  private clearOrphanSelection(): void {
    const state = useEditorStore.getState();
    if (state.selectedIds.size === 0) return;
    const kept = new Set<string>();
    state.selectedIds.forEach((id) => {
      if (this.objectsById.has(id)) kept.add(id);
    });
    if (kept.size !== state.selectedIds.size) {
      state.setSelection(kept);
    }
  }

  private getRenderSceneState(): RenderSceneState {
    const state = useEditorStore.getState();
    if (this.previewObjects !== null && this.previewSpatialIndex !== null) {
      return {
        objects: this.previewObjects,
        spatialIndex: this.previewSpatialIndex,
        camera: state.camera,
        selectedIds: new Set<string>(),
        editingObjectId: null,
        marqueeRect: null,
        draft: null,
        keepAnimating: false,
        showGrid: state.showGrid,
      };
    }

    const remoteLiveStrokes =
      this.remoteLiveStrokes.size > 0 ? this.getRemoteLiveStrokes() : undefined;

    const reducedMotion =
      typeof window !== "undefined" &&
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const presenceSnapshot = this.presenceManager.stepAndCollectRenderState(
      Date.now(),
      reducedMotion,
      state.camera,
      this.lastPointerScreen,
    );
    this.schedulePresenceFade(presenceSnapshot.nextFadeDelayMs);

    const remoteSelections: RemoteSelectionOverlay[] = [];
    for (const sel of presenceSnapshot.selections) {
      const obj = this.objectHashMap.get(sel.objectHash);
      if (obj !== undefined) {
        const override = this.transformOverrides.get(obj.id);
        const resolved = override !== undefined ? ({ ...obj, ...override } as BoardObject) : obj;
        remoteSelections.push({
          object: resolved,
          name: sel.name,
          color: sel.color,
          labelTextColor: sel.labelTextColor,
        });
      }
    }

    return {
      objectsById: this.objectsById,
      ...(this.transformOverrides.size > 0 ? { transformOverrides: this.transformOverrides } : {}),
      spatialIndex: this.spatialIndex,
      camera: state.camera,
      selectedIds: state.selectedIds,
      editingObjectId: state.editingObjectId,
      marqueeRect: this.marqueeRect,
      draft: this.draft,
      ...(remoteLiveStrokes !== undefined ? { remoteLiveStrokes } : {}),
      ...(presenceSnapshot.cursors.length > 0 ? { remoteCursors: presenceSnapshot.cursors } : {}),
      ...(remoteSelections.length > 0 ? { remoteSelections } : {}),
      keepAnimating: presenceSnapshot.needsMoreFrames,
      showGrid: state.showGrid,
    };
  }

  private recordLocalPointerScreen(screen: Point): void {
    this.lastPointerScreen = screen;
    const state = useEditorStore.getState();
    const worldPt = screenToWorld(state.camera, screen.x, screen.y);
    this.lastCursorWorld = worldPt;
    if (this.localPresenceEmitter !== null) {
      this.localPresenceEmitter({
        x: worldPt.x,
        y: worldPt.y,
        tool: toolToWireCode(state.tool),
        selectionHash: hashSelectionIds(state.selectedIds),
      });
    }
  }

  private schedulePresenceFade(delayMs: number | null): void {
    if (this.presenceFadeTimer !== null) {
      clearTimeout(this.presenceFadeTimer);
      this.presenceFadeTimer = null;
    }
    if (delayMs === null || this.disposed) {
      return;
    }
    this.presenceFadeTimer = setTimeout(
      () => {
        this.presenceFadeTimer = null;
        if (!this.disposed) {
          this.renderer.markDirty();
        }
      },
      Math.max(16, delayMs),
    );
  }

  private getTextFontSans(): string {
    return resolveCanvasThemeColors(this.canvas).fontSans;
  }

  private getLocalScreenPoint(e: { clientX: number; clientY: number }): Point {
    const rect = this.canvas.getBoundingClientRect();
    return {
      x: e.clientX - rect.left,
      y: e.clientY - rect.top,
    };
  }
}
