import { describe, expect, it } from "vitest";
import strokeVectorsData from "../../../../fixtures/stroke-vectors.json";
import {
  MAX_STROKE_BYTES,
  STROKE_QUANT_SCALE,
  measureRelativeStrokeSpan,
  packStrokePoints,
  smoothStrokePoints,
  unpackStrokePoints,
  type Point,
  type SmoothedStroke,
} from "./stroke-points";

interface StrokeVectorFile {
  readonly quantScale: number;
  readonly vectors: readonly {
    readonly name: string;
    readonly origin: Point;
    readonly inputPoints: readonly Point[];
    readonly packedHex: string;
    readonly unpackedPoints: readonly Point[];
    readonly smoothed: SmoothedStroke;
  }[];
}

function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

describe("stroke-points packing & smoothing", () => {
  it("matches shared conformance vectors in fixtures/stroke-vectors.json", () => {
    const data = strokeVectorsData as unknown as StrokeVectorFile;
    expect(data.quantScale).toBe(STROKE_QUANT_SCALE);

    for (const vec of data.vectors) {
      const packed = packStrokePoints(vec.inputPoints, vec.origin.x, vec.origin.y);
      expect(toHex(packed), vec.name).toBe(vec.packedHex);

      const unpacked = unpackStrokePoints(packed, vec.origin.x, vec.origin.y);
      expect(unpacked, vec.name).toEqual(vec.unpackedPoints);

      const smoothed = smoothStrokePoints(unpacked ?? []);
      expect(smoothed, vec.name).toEqual(vec.smoothed);
    }
  });

  it("carries quantization residuals without drift across 1,000 fractional points", () => {
    const pts: Point[] = [];
    for (let i = 0; i < 1000; i += 1) {
      pts.push({ x: 100 + i * 0.37, y: 200 + i * 0.63 });
    }
    const packed = packStrokePoints(pts, 100, 200);
    const unpacked = unpackStrokePoints(packed, 100, 200);
    expect(unpacked).not.toBeNull();
    expect(unpacked?.length).toBe(1000);

    const lastIn = pts[pts.length - 1];
    const lastOut = unpacked?.[unpacked.length - 1];
    expect(lastIn).toBeDefined();
    expect(lastOut).toBeDefined();
    if (lastIn && lastOut) {
      expect(Math.abs(lastOut.x - lastIn.x)).toBeLessThanOrEqual(0.25);
      expect(Math.abs(lastOut.y - lastIn.y)).toBeLessThanOrEqual(0.25);
    }
  });

  it("subdivides huge jumps exceeding int16 range without overflow", () => {
    const pts: Point[] = [
      { x: 0, y: 0 },
      { x: 25_000, y: -25_000 },
    ];
    const packed = packStrokePoints(pts, 0, 0);
    const unpacked = unpackStrokePoints(packed, 0, 0);
    expect(unpacked).not.toBeNull();
    const last = unpacked?.[unpacked.length - 1];
    expect(last).toEqual({ x: 25_000, y: -25_000 });
  });

  it("rejects empty, misaligned, or oversized byte buffers on unpack", () => {
    expect(unpackStrokePoints(new Uint8Array(0))).toBeNull();
    expect(unpackStrokePoints(new Uint8Array([1, 2, 3]))).toBeNull();
    expect(unpackStrokePoints(new Uint8Array(MAX_STROKE_BYTES + 4))).toBeNull();
  });

  it("measures natural relative stroke span", () => {
    expect(measureRelativeStrokeSpan([])).toEqual({ width: 0, height: 0 });
    expect(
      measureRelativeStrokeSpan([
        { x: 0, y: 5 },
        { x: 40, y: 12 },
        { x: 20, y: 30 },
      ]),
    ).toEqual({ width: 40, height: 30 });
  });
});
