import type { BoardObject } from "../crdt/schema";
import type { Point } from "./stroke-points";

export interface Rect {
  readonly x: number;
  readonly y: number;
  readonly w: number;
  readonly h: number;
}

export interface BBox {
  readonly minX: number;
  readonly minY: number;
  readonly maxX: number;
  readonly maxY: number;
}

export type ResizeHandleId = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";

export interface ResizeHandle {
  readonly id: ResizeHandleId;
  readonly x: number;
  readonly y: number;
}

export function normalizeRect(a: Point, b: Point): Rect {
  const x = Math.min(a.x, b.x);
  const y = Math.min(a.y, b.y);
  const w = Math.abs(b.x - a.x);
  const h = Math.abs(b.y - a.y);
  return { x, y, w, h };
}

export function rectToBBox(rect: Rect): BBox {
  return {
    minX: rect.x,
    minY: rect.y,
    maxX: rect.x + rect.w,
    maxY: rect.y + rect.h,
  };
}

export function boxesIntersect(a: BBox, b: BBox): boolean {
  return a.minX <= b.maxX && a.maxX >= b.minX && a.minY <= b.maxY && a.maxY >= b.minY;
}

export function pointInBBox(pt: Point, box: BBox, tolerance = 0): boolean {
  return (
    pt.x >= box.minX - tolerance &&
    pt.x <= box.maxX + tolerance &&
    pt.y >= box.minY - tolerance &&
    pt.y <= box.maxY + tolerance
  );
}

/** Return the world-space bounding box of an object, padded for its stroke thickness. */
export function getObjectBBox(obj: BoardObject): BBox {
  let pad = 2;
  if (obj.type === "stroke") {
    pad = obj.width / 2 + 2;
  } else if (
    obj.type === "rect" ||
    obj.type === "ellipse" ||
    obj.type === "line" ||
    obj.type === "arrow"
  ) {
    pad = obj.strokeWidth / 2 + (obj.type === "arrow" ? 10 : 2);
  }
  return {
    minX: obj.x - pad,
    minY: obj.y - pad,
    maxX: obj.x + obj.w + pad,
    maxY: obj.y + obj.h + pad,
  };
}

export function getSelectionRect(objects: readonly BoardObject[]): Rect | null {
  const first = objects[0];
  if (first === undefined) {
    return null;
  }
  let minX = first.x;
  let minY = first.y;
  let maxX = first.x + first.w;
  let maxY = first.y + first.h;

  for (let i = 1; i < objects.length; i += 1) {
    const obj = objects[i];
    if (obj === undefined) continue;
    if (obj.x < minX) minX = obj.x;
    if (obj.y < minY) minY = obj.y;
    if (obj.x + obj.w > maxX) maxX = obj.x + obj.w;
    if (obj.y + obj.h > maxY) maxY = obj.y + obj.h;
  }

  return {
    x: minX,
    y: minY,
    w: maxX - minX,
    h: maxY - minY,
  };
}

export function distanceToSegment(pt: Point, a: Point, b: Point): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const lenSq = dx * dx + dy * dy;
  if (lenSq === 0) {
    return Math.hypot(pt.x - a.x, pt.y - a.y);
  }
  const t = Math.max(0, Math.min(1, ((pt.x - a.x) * dx + (pt.y - a.y) * dy) / lenSq));
  const projX = a.x + t * dx;
  const projY = a.y + t * dy;
  return Math.hypot(pt.x - projX, pt.y - projY);
}

/**
 * Resolve absolute stroke points for a `stroke` object, scaling uniformly if the
 * object's `(w, h)` differs from its packed points' natural span.
 */
export function resolveStrokeWorldPoints(
  obj: Extract<BoardObject, { type: "stroke" }>,
  relativePoints: readonly Point[],
  naturalSpan: { readonly width: number; readonly height: number },
): Point[] {
  const scaleX = naturalSpan.width > 0 ? obj.w / naturalSpan.width : 1;
  const scaleY = naturalSpan.height > 0 ? obj.h / naturalSpan.height : 1;
  return relativePoints.map((pt) => ({
    x: obj.x + pt.x * scaleX,
    y: obj.y + pt.y * scaleY,
  }));
}

function hitTestHollowRectBorder(obj: BoardObject, pt: Point, tol: number): boolean {
  const { x, y, w, h } = obj;
  const inOuter = pt.x >= x - tol && pt.x <= x + w + tol && pt.y >= y - tol && pt.y <= y + h + tol;
  if (!inOuter) return false;
  if (w <= tol * 2 || h <= tol * 2) return true;
  const inInner = pt.x > x + tol && pt.x < x + w - tol && pt.y > y + tol && pt.y < y + h - tol;
  return !inInner;
}

function hitTestEllipse(obj: BoardObject, pt: Point, tol: number, borderOnly: boolean): boolean {
  const rx = obj.w / 2;
  const ry = obj.h / 2;
  if (rx <= 0 || ry <= 0) {
    return pointInBBox(pt, rectToBBox(obj), tol);
  }
  const cx = obj.x + rx;
  const cy = obj.y + ry;
  const nxOuter = (pt.x - cx) / (rx + tol);
  const nyOuter = (pt.y - cy) / (ry + tol);
  if (nxOuter * nxOuter + nyOuter * nyOuter > 1) {
    return false;
  }
  if (!borderOnly) {
    return true;
  }
  const innerRx = rx - tol;
  const innerRy = ry - tol;
  if (innerRx <= 0 || innerRy <= 0) {
    return true;
  }
  const nxInner = (pt.x - cx) / innerRx;
  const nyInner = (pt.y - cy) / innerRy;
  return nxInner * nxInner + nyInner * nyInner >= 1;
}

export interface HitTestOptions {
  readonly tolerance: number;
  readonly strokePoints?: readonly Point[];
  readonly allowHollowInterior?: boolean;
}

export function hitTestObject(obj: BoardObject, pt: Point, options: HitTestOptions): boolean {
  const { tolerance, strokePoints, allowHollowInterior = false } = options;

  switch (obj.type) {
    case "stroke": {
      const hitDist = Math.max(tolerance, obj.width / 2 + 4);
      if (strokePoints === undefined || strokePoints.length === 0) {
        return pointInBBox(pt, rectToBBox(obj), hitDist);
      }
      if (strokePoints.length === 1) {
        const p0 = strokePoints[0];
        return p0 !== undefined && Math.hypot(pt.x - p0.x, pt.y - p0.y) <= hitDist;
      }
      for (let i = 1; i < strokePoints.length; i += 1) {
        const a = strokePoints[i - 1];
        const b = strokePoints[i];
        if (a !== undefined && b !== undefined && distanceToSegment(pt, a, b) <= hitDist) {
          return true;
        }
      }
      return false;
    }
    case "rect": {
      const edgeTol = Math.max(tolerance, obj.strokeWidth / 2 + 3);
      if (obj.fill !== "transparent" || allowHollowInterior) {
        return pointInBBox(pt, rectToBBox(obj), edgeTol);
      }
      return hitTestHollowRectBorder(obj, pt, edgeTol);
    }
    case "ellipse": {
      const edgeTol = Math.max(tolerance, obj.strokeWidth / 2 + 3);
      return hitTestEllipse(obj, pt, edgeTol, obj.fill === "transparent" && !allowHollowInterior);
    }
    case "line":
    case "arrow": {
      const p1 = { x: obj.x + obj.x1 * obj.w, y: obj.y + obj.y1 * obj.h };
      const p2 = { x: obj.x + obj.x2 * obj.w, y: obj.y + obj.y2 * obj.h };
      const hitDist = Math.max(tolerance, obj.strokeWidth / 2 + 5);
      return distanceToSegment(pt, p1, p2) <= hitDist;
    }
    case "text":
    case "sticky": {
      return pointInBBox(pt, rectToBBox(obj), tolerance);
    }
  }
}

export function getResizeHandles(rect: Rect): ResizeHandle[] {
  const midX = rect.x + rect.w / 2;
  const midY = rect.y + rect.h / 2;
  const right = rect.x + rect.w;
  const bottom = rect.y + rect.h;
  return [
    { id: "nw", x: rect.x, y: rect.y },
    { id: "n", x: midX, y: rect.y },
    { id: "ne", x: right, y: rect.y },
    { id: "e", x: right, y: midY },
    { id: "se", x: right, y: bottom },
    { id: "s", x: midX, y: bottom },
    { id: "sw", x: rect.x, y: bottom },
    { id: "w", x: rect.x, y: midY },
  ];
}

export function hitTestResizeHandle(
  rect: Rect,
  worldPt: Point,
  hitRadiusWorld: number,
): ResizeHandleId | null {
  const handles = getResizeHandles(rect);
  for (const h of handles) {
    if (
      Math.abs(worldPt.x - h.x) <= hitRadiusWorld &&
      Math.abs(worldPt.y - h.y) <= hitRadiusWorld
    ) {
      return h.id;
    }
  }
  return null;
}

const MIN_RESIZE_DIM = 4;

/**
 * Compute resized bounding rectangle when dragging `handle` by world delta `(dx, dy)`
 * from `initialRect`, clamping dimensions above `MIN_RESIZE_DIM`.
 */
export function applyResizeToRect(
  initialRect: Rect,
  handle: ResizeHandleId,
  dx: number,
  dy: number,
): Rect {
  let left = initialRect.x;
  let top = initialRect.y;
  let right = initialRect.x + initialRect.w;
  let bottom = initialRect.y + initialRect.h;

  if (handle.includes("w")) {
    left = Math.min(right - MIN_RESIZE_DIM, initialRect.x + dx);
  }
  if (handle.includes("e")) {
    right = Math.max(left + MIN_RESIZE_DIM, initialRect.x + initialRect.w + dx);
  }
  if (handle.includes("n")) {
    top = Math.min(bottom - MIN_RESIZE_DIM, initialRect.y + dy);
  }
  if (handle.includes("s")) {
    bottom = Math.max(top + MIN_RESIZE_DIM, initialRect.y + initialRect.h + dy);
  }

  return {
    x: left,
    y: top,
    w: Math.max(0, right - left),
    h: Math.max(0, bottom - top),
  };
}
