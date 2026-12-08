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

  clear(): void {
    this.cache.clear();
  }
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
