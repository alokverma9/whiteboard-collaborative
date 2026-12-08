export interface Point {
  readonly x: number;
  readonly y: number;
}

export type StrokeSegment =
  | { readonly kind: "line"; readonly to: Point }
  | { readonly kind: "quad"; readonly cp: Point; readonly to: Point };

export interface SmoothedStroke {
  readonly start: Point | null;
  readonly segments: readonly StrokeSegment[];
}

/** Quantization multiplier: 4 = 0.25 px precision (exact in binary float). */
export const STROKE_QUANT_SCALE = 4;

/** Maximum packed stroke payload size (50,000 points * 4 bytes). */
export const MAX_STROKE_BYTES = 200_000;

const MAX_I16_STEP = 32_767;
const MIN_I16_STEP = -32_768;

/**
 * Pack world-space points as big-endian `int16` delta-quantized pairs relative
 * to `(originX, originY)`. Quantization residuals are carried forward via the
 * running integer cursor so drift never accumulates over long strokes.
 */
export function packStrokePoints(
  points: readonly Point[],
  originX: number,
  originY: number,
): Uint8Array {
  if (points.length === 0) {
    return new Uint8Array(0);
  }

  const deltas: number[] = [];
  let qx = 0;
  let qy = 0;

  for (const pt of points) {
    if (!Number.isFinite(pt.x) || !Number.isFinite(pt.y)) {
      continue;
    }
    const targetQx = Math.round((pt.x - originX) * STROKE_QUANT_SCALE);
    const targetQy = Math.round((pt.y - originY) * STROKE_QUANT_SCALE);
    let remX = targetQx - qx;
    let remY = targetQy - qy;

    // Subdivide any single jump larger than i16 range so encoding never overflows.
    do {
      const stepX = Math.max(MIN_I16_STEP, Math.min(MAX_I16_STEP, remX));
      const stepY = Math.max(MIN_I16_STEP, Math.min(MAX_I16_STEP, remY));
      deltas.push(stepX, stepY);
      qx += stepX;
      qy += stepY;
      remX -= stepX;
      remY -= stepY;

      if (deltas.length * 2 > MAX_STROKE_BYTES) {
        break;
      }
    } while (remX !== 0 || remY !== 0);

    if (deltas.length * 2 >= MAX_STROKE_BYTES) {
      break;
    }
  }

  const byteLength = deltas.length * 2;
  const out = new Uint8Array(byteLength);
  const view = new DataView(out.buffer);
  for (let i = 0; i < deltas.length; i += 1) {
    const val = deltas[i];
    if (val !== undefined) {
      view.setInt16(i * 2, val, false);
    }
  }
  return out;
}

/**
 * Unpack big-endian `int16` delta-quantized stroke bytes back into points.
 * Returns `null` for empty, misaligned, or oversized buffers.
 */
export function unpackStrokePoints(bytes: Uint8Array, originX = 0, originY = 0): Point[] | null {
  if (bytes.byteLength < 4 || bytes.byteLength % 4 !== 0 || bytes.byteLength > MAX_STROKE_BYTES) {
    return null;
  }

  const count = bytes.byteLength / 4;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const points: Point[] = [];
  let qx = 0;
  let qy = 0;

  for (let i = 0; i < count; i += 1) {
    const dx = view.getInt16(i * 4, false);
    const dy = view.getInt16(i * 4 + 2, false);
    qx += dx;
    qy += dy;
    points.push({
      x: originX + qx / STROKE_QUANT_SCALE,
      y: originY + qy / STROKE_QUANT_SCALE,
    });
  }

  return points;
}

/**
 * Compute natural span `(width, height)` of relative points unpacked at `(0, 0)`.
 * Used to scale strokes uniformly when their bounding box is resized without
 * mutating the immutable packed `points` buffer.
 */
export function measureRelativeStrokeSpan(points: readonly Point[]): {
  width: number;
  height: number;
} {
  if (points.length === 0) {
    return { width: 0, height: 0 };
  }
  let maxX = 0;
  let maxY = 0;
  for (const pt of points) {
    if (pt.x > maxX) maxX = pt.x;
    if (pt.y > maxY) maxY = pt.y;
  }
  return { width: maxX, height: maxY };
}

/**
 * Quadratic mid-point stroke smoothing shared identically with Rust export (P16).
 * Produces C1-continuous quadratic segments between edge midpoints.
 */
export function smoothStrokePoints(points: readonly Point[]): SmoothedStroke {
  const first = points[0];
  if (first === undefined) {
    return { start: null, segments: [] };
  }
  if (points.length === 1) {
    return { start: { x: first.x, y: first.y }, segments: [] };
  }

  const second = points[1];
  if (points.length === 2 && second !== undefined) {
    return {
      start: { x: first.x, y: first.y },
      segments: [{ kind: "line", to: { x: second.x, y: second.y } }],
    };
  }

  const segments: StrokeSegment[] = [];
  if (second !== undefined) {
    segments.push({
      kind: "line",
      to: {
        x: (first.x + second.x) / 2,
        y: (first.y + second.y) / 2,
      },
    });
  }

  for (let i = 1; i < points.length - 1; i += 1) {
    const curr = points[i];
    const next = points[i + 1];
    if (curr === undefined || next === undefined) {
      continue;
    }
    segments.push({
      kind: "quad",
      cp: { x: curr.x, y: curr.y },
      to: {
        x: (curr.x + next.x) / 2,
        y: (curr.y + next.y) / 2,
      },
    });
  }

  const last = points[points.length - 1];
  if (last !== undefined) {
    segments.push({
      kind: "line",
      to: { x: last.x, y: last.y },
    });
  }

  return {
    start: { x: first.x, y: first.y },
    segments,
  };
}
