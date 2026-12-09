import {
  measureRelativeStrokeSpan,
  smoothStrokePoints,
  unpackStrokePoints,
  type Point,
} from "../geometry/stroke-points";

interface CachedStrokeEntry {
  readonly ref: Uint8Array;
  readonly points: readonly Point[];
  readonly span: { readonly width: number; readonly height: number };
}

const MAX_STROKE_CACHE_ENTRIES = 25_000;

/**
 * Bounded cache mapping `(objectId, Uint8Array reference)` to unpacked relative
 * stroke points so pan/zoom frames at 60 fps avoid repeated DataView decoding.
 */
export class StrokePointCache {
  private readonly cache = new Map<string, CachedStrokeEntry>();

  getRelativePoints(
    id: string,
    bytes: Uint8Array,
  ): {
    readonly points: readonly Point[];
    readonly span: { readonly width: number; readonly height: number };
  } | null {
    const existing = this.cache.get(id);
    if (existing !== undefined && existing.ref === bytes) {
      return existing;
    }

    const decoded = unpackStrokePoints(bytes, 0, 0);
    if (decoded === null) {
      return null;
    }

    const entry: CachedStrokeEntry = {
      ref: bytes,
      points: decoded,
      span: measureRelativeStrokeSpan(decoded),
    };

    if (this.cache.size >= MAX_STROKE_CACHE_ENTRIES) {
      const oldestKey = this.cache.keys().next().value;
      if (oldestKey !== undefined) {
        this.cache.delete(oldestKey);
      }
    }
    this.cache.set(id, entry);
    return entry;
  }

  prune(activeIds: ReadonlySet<string>): void {
    for (const key of this.cache.keys()) {
      if (!activeIds.has(key)) {
        this.cache.delete(key);
      }
    }
  }

  pruneOne(id: string): void {
    this.cache.delete(id);
  }

  clear(): void {
    this.cache.clear();
  }
}

/**
 * Draw a stroke with zoom-aware level-of-detail:
 * - Tiny strokes (< 2 px on screen) collapse to a single dot/rect.
 * - Small/zoomed-out strokes decimate points < 1.5 px apart and use polylines.
 */
export function drawSmoothedStrokeLod(
  ctx: CanvasRenderingContext2D,
  points: readonly Point[],
  width: number,
  color: string,
  zoom: number,
  worldW: number,
  worldH: number,
): void {
  if (points.length === 0) {
    return;
  }
  const maxScreenSpan = Math.max(worldW, worldH) * zoom;
  const first = points[0];
  if (first !== undefined && maxScreenSpan < 2) {
    const size = Math.max(width, 1.5 / zoom);
    ctx.fillStyle = color;
    ctx.fillRect(first.x - size / 2, first.y - size / 2, size, size);
    return;
  }

  if (points.length > 6 && (zoom < 0.5 || maxScreenSpan < 48)) {
    const minDistSq = (1.5 / zoom) * (1.5 / zoom);
    ctx.beginPath();
    if (first !== undefined) {
      ctx.moveTo(first.x, first.y);
      let lastX = first.x;
      let lastY = first.y;
      for (let i = 1; i < points.length - 1; i += 1) {
        const pt = points[i];
        if (pt === undefined) continue;
        const dx = pt.x - lastX;
        const dy = pt.y - lastY;
        if (dx * dx + dy * dy >= minDistSq) {
          ctx.lineTo(pt.x, pt.y);
          lastX = pt.x;
          lastY = pt.y;
        }
      }
      const last = points[points.length - 1];
      if (last !== undefined) {
        ctx.lineTo(last.x, last.y);
      }
    }
    ctx.strokeStyle = color;
    ctx.lineWidth = width;
    ctx.lineCap = "round";
    ctx.lineJoin = "round";
    ctx.stroke();
    return;
  }

  drawSmoothedStroke(ctx, points, width, color);
}

/**
 * Draw a constant-width stroke onto a Canvas2D context using quadratic
 * mid-point smoothing (`docs/ARCHITECTURE.md` §4).
 */
export function drawSmoothedStroke(
  ctx: CanvasRenderingContext2D,
  points: readonly Point[],
  width: number,
  color: string,
): void {
  const smoothed = smoothStrokePoints(points);
  if (smoothed.start === null) {
    return;
  }

  if (smoothed.segments.length === 0) {
    ctx.beginPath();
    ctx.arc(smoothed.start.x, smoothed.start.y, Math.max(0.5, width / 2), 0, Math.PI * 2);
    ctx.fillStyle = color;
    ctx.fill();
    return;
  }

  ctx.beginPath();
  ctx.moveTo(smoothed.start.x, smoothed.start.y);
  for (const seg of smoothed.segments) {
    if (seg.kind === "line") {
      ctx.lineTo(seg.to.x, seg.to.y);
    } else {
      ctx.quadraticCurveTo(seg.cp.x, seg.cp.y, seg.to.x, seg.to.y);
    }
  }

  ctx.strokeStyle = color;
  ctx.lineWidth = width;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  ctx.stroke();
}
