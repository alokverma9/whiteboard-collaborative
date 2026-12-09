import { describe, expect, it } from "vitest";
import type { BoardObject } from "../crdt/schema";
import {
  BoardSpatialIndex,
  MAX_ZOOM,
  MIN_ZOOM,
  applyResizeToRect,
  clampZoom,
  createDefaultCamera,
  getObjectBBox,
  getSelectionRect,
  getVisibleWorldBounds,
  hitTestObject,
  hitTestResizeHandle,
  panByScreenDelta,
  resetZoomAtCenter,
  screenToWorld,
  worldToScreen,
  zoomAtPoint,
} from "./index";
import { packStrokePoints } from "./stroke-points";

describe("camera math", () => {
  it("converts between screen and world coordinates accurately", () => {
    const cam = { x: 120, y: -40, zoom: 2 };
    const world = screenToWorld(cam, 300, 100);
    expect(world).toEqual({ x: 270, y: 10 });
    expect(worldToScreen(cam, world.x, world.y)).toEqual({ x: 300, y: 100 });
  });

  it("keeps the anchor world point stationary when zooming at a screen point", () => {
    const cam = createDefaultCamera();
    const screenPt = { x: 420, y: 260 };
    const beforeWorld = screenToWorld(cam, screenPt.x, screenPt.y);

    const zoomedIn = zoomAtPoint(cam, screenPt.x, screenPt.y, 2.5);
    const afterWorld = screenToWorld(zoomedIn, screenPt.x, screenPt.y);

    expect(afterWorld.x).toBeCloseTo(beforeWorld.x, 8);
    expect(afterWorld.y).toBeCloseTo(beforeWorld.y, 8);

    const reset = resetZoomAtCenter(zoomedIn, 1000, 800);
    expect(reset.zoom).toBe(1);
  });

  it("clamps zoom bounds and pans proportionally to zoom", () => {
    expect(clampZoom(0.001)).toBe(MIN_ZOOM);
    expect(clampZoom(999)).toBe(MAX_ZOOM);
    expect(clampZoom(Number.NaN)).toBe(1);

    const panned = panByScreenDelta({ x: 0, y: 0, zoom: 2 }, 100, -50);
    expect(panned).toEqual({ x: -50, y: 25, zoom: 2 });

    const bounds = getVisibleWorldBounds({ x: 10, y: 20, zoom: 2 }, 800, 600, 10);
    expect(bounds).toEqual({ minX: 0, minY: 10, maxX: 420, maxY: 330 });
  });
});

describe("bounds, hit testing, and spatial index", () => {
  const sampleRect: BoardObject = {
    id: "r1",
    type: "rect",
    x: 100,
    y: 100,
    w: 200,
    h: 120,
    rotation: 0,
    z: "a0",
    createdBy: "u1",
    createdAt: 1,
    fill: "transparent",
    stroke: "#1b1c1f",
    strokeWidth: 2,
  };

  const sampleArrow: BoardObject = {
    id: "a1",
    type: "arrow",
    x: 50,
    y: 50,
    w: 100,
    h: 100,
    rotation: 0,
    z: "a1",
    createdBy: "u1",
    createdAt: 1,
    fill: "transparent",
    stroke: "#30a46c",
    strokeWidth: 2,
    x1: 0,
    y1: 1,
    x2: 1,
    y2: 0,
  };

  const sampleStroke: BoardObject = {
    id: "s1",
    type: "stroke",
    x: 300,
    y: 300,
    w: 80,
    h: 40,
    rotation: 0,
    z: "a2",
    createdBy: "u1",
    createdAt: 1,
    points: packStrokePoints(
      [
        { x: 300, y: 300 },
        { x: 340, y: 320 },
        { x: 380, y: 340 },
      ],
      300,
      300,
    ),
    color: "#e5484d",
    width: 4,
  };

  it("distinguishes hollow rect borders from interior and supports fallback interior hit", () => {
    // Border hit passes
    expect(hitTestObject(sampleRect, { x: 100, y: 150 }, { tolerance: 6 })).toBe(true);
    // Center of hollow rect fails strict border pass, passes fallback interior pass
    expect(hitTestObject(sampleRect, { x: 200, y: 160 }, { tolerance: 6 })).toBe(false);
    expect(
      hitTestObject(sampleRect, { x: 200, y: 160 }, { tolerance: 6, allowHollowInterior: true }),
    ).toBe(true);
  });

  it("hit-tests diagonal arrow segments and strokes accurately", () => {
    // Arrow goes from (50, 150) to (150, 50), midpoint is (100, 100)
    expect(hitTestObject(sampleArrow, { x: 100, y: 100 }, { tolerance: 6 })).toBe(true);
    expect(hitTestObject(sampleArrow, { x: 60, y: 60 }, { tolerance: 6 })).toBe(false);

    const pts = [
      { x: 300, y: 300 },
      { x: 340, y: 320 },
      { x: 380, y: 340 },
    ];
    expect(
      hitTestObject(sampleStroke, { x: 340, y: 321 }, { tolerance: 5, strokePoints: pts }),
    ).toBe(true);
    expect(
      hitTestObject(sampleStroke, { x: 305, y: 338 }, { tolerance: 5, strokePoints: pts }),
    ).toBe(false);
  });

  it("computes selection bounds, handle hits, and resizes cleanly", () => {
    const sel = getSelectionRect([sampleRect, sampleArrow]);
    expect(sel).toEqual({ x: 50, y: 50, w: 250, h: 170 });
    if (sel !== null) {
      expect(hitTestResizeHandle(sel, { x: 300, y: 220 }, 8)).toBe("se");
      expect(hitTestResizeHandle(sel, { x: 175, y: 50 }, 8)).toBe("n");
      expect(hitTestResizeHandle(sel, { x: 175, y: 135 }, 8)).toBeNull();

      const resized = applyResizeToRect(sel, "se", 40, -20);
      expect(resized).toEqual({ x: 50, y: 50, w: 290, h: 150 });
    }
  });

  it("queries viewport objects efficiently with BoardSpatialIndex across 2,000 objects", () => {
    const objects: BoardObject[] = [];
    for (let i = 0; i < 2000; i += 1) {
      const col = i % 50;
      const row = Math.floor(i / 50);
      objects.push({
        id: `obj-${String(i)}`,
        type: "rect",
        x: col * 200,
        y: row * 200,
        w: 80,
        h: 60,
        rotation: 0,
        z: `a${String(i).padStart(5, "0")}`,
        createdBy: "u1",
        createdAt: 1,
        fill: "#d6e6ff",
        stroke: "#3e63dd",
        strokeWidth: 2,
      });
    }

    const index = new BoardSpatialIndex();
    index.rebuild(objects);

    const visible = index.queryBBox({ minX: 0, minY: 0, maxX: 500, maxY: 500 });
    expect(visible.size).toBe(9);
    expect(getObjectBBox(objects[0] as BoardObject).minX).toBe(-3);
  });

  it("supports incremental O(log N) upsert and remove without rebuilding", () => {
    const index = new BoardSpatialIndex();
    const objA: BoardObject = {
      id: "a",
      type: "rect",
      x: 10,
      y: 10,
      w: 50,
      h: 40,
      rotation: 0,
      z: "a0",
      createdBy: "u1",
      createdAt: 1,
      fill: "transparent",
      stroke: "#1b1c1f",
      strokeWidth: 2,
    };
    const objB: BoardObject = {
      ...objA,
      id: "b",
      x: 500,
      y: 500,
    };

    index.upsert(objA);
    index.upsert(objB);
    expect(index.size()).toBe(2);
    expect(index.queryBBox({ minX: 0, minY: 0, maxX: 100, maxY: 100 }).has("a")).toBe(true);
    expect(index.queryBBox({ minX: 0, minY: 0, maxX: 100, maxY: 100 }).has("b")).toBe(false);

    // Move objA far away; dirtyBox should cover both old and new locations
    const movedA: BoardObject = { ...objA, x: 900, y: 900 };
    const dirty = index.upsert(movedA);
    expect(dirty.minX).toBeLessThanOrEqual(7);
    expect(dirty.maxX).toBeGreaterThanOrEqual(953);
    expect(index.queryBBox({ minX: 0, minY: 0, maxX: 100, maxY: 100 }).size).toBe(0);
    expect(index.queryBBox({ minX: 880, minY: 880, maxX: 980, maxY: 980 }).has("a")).toBe(true);

    const removed = index.remove("a");
    expect(removed).not.toBeNull();
    expect(index.size()).toBe(1);
    expect(index.remove("missing")).toBeNull();
  });
});
