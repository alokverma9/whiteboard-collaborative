import { describe, expect, it, vi } from "vitest";
import type { BoardObject } from "../crdt/schema";
import { BoardSpatialIndex, createDefaultCamera, packStrokePoints } from "../geometry";
import {
  BoardRenderer,
  DEFAULT_INK_HEX,
  MAX_REMOTE_LIVE_STROKES_PER_FRAME,
  resolveCanvasDisplayColor,
  type RenderSceneState,
} from "./index";

function createMockContext(): {
  ctx: CanvasRenderingContext2D;
  drawCalls: { rect: number; stroke: number; text: number };
} {
  const drawCalls = { rect: 0, stroke: 0, text: 0 };
  const noop = () => undefined;

  const ctx = {
    fillStyle: "#000000",
    strokeStyle: "#000000",
    lineWidth: 1,
    lineCap: "butt",
    lineJoin: "miter",
    font: "14px sans-serif",
    textBaseline: "alphabetic",
    setTransform: noop,
    save: noop,
    restore: noop,
    scale: noop,
    translate: noop,
    beginPath: noop,
    moveTo: noop,
    lineTo: noop,
    quadraticCurveTo: noop,
    arc: noop,
    ellipse: noop,
    roundRect: noop,
    clip: noop,
    rect: noop,
    fill: noop,
    fillRect: () => {
      drawCalls.rect += 1;
    },
    strokeRect: () => {
      drawCalls.rect += 1;
    },
    stroke: () => {
      drawCalls.stroke += 1;
    },
    fillText: () => {
      drawCalls.text += 1;
    },
    measureText: (t: string) => ({ width: t.length * 7 }),
  } as unknown as CanvasRenderingContext2D;

  return { ctx, drawCalls };
}

describe("BoardRenderer", () => {
  it("culls 2,000 offscreen objects and renders only visible viewport objects", () => {
    const canvas = document.createElement("canvas");
    const mock = createMockContext();
    vi.spyOn(canvas, "getContext").mockReturnValue(mock.ctx);

    const objects: BoardObject[] = [];
    for (let i = 0; i < 2000; i += 1) {
      const col = i % 50;
      const row = Math.floor(i / 50);
      if (i % 2 === 0) {
        objects.push({
          id: `rect-${String(i)}`,
          type: "rect",
          x: col * 300,
          y: row * 300,
          w: 100,
          h: 60,
          rotation: 0,
          z: `a${String(i).padStart(5, "0")}`,
          createdBy: "u1",
          createdAt: 1,
          fill: "transparent",
          stroke: "#3e63dd",
          strokeWidth: 2,
        });
      } else {
        objects.push({
          id: `stroke-${String(i)}`,
          type: "stroke",
          x: col * 300,
          y: row * 300,
          w: 60,
          h: 30,
          rotation: 0,
          z: `a${String(i).padStart(5, "0")}`,
          createdBy: "u1",
          createdAt: 1,
          points: packStrokePoints(
            [
              { x: col * 300, y: row * 300 },
              { x: col * 300 + 30, y: row * 300 + 15 },
              { x: col * 300 + 60, y: row * 300 + 30 },
            ],
            col * 300,
            row * 300,
          ),
          color: "#1b1c1f",
          width: 3,
        });
      }
    }

    const spatialIndex = new BoardSpatialIndex();
    spatialIndex.rebuild(objects);

    const state: RenderSceneState = {
      objects,
      spatialIndex,
      camera: createDefaultCamera(),
      selectedIds: new Set(["rect-0"]),
      editingObjectId: null,
      marqueeRect: null,
      draft: null,
      showGrid: true,
    };

    const renderer = new BoardRenderer(canvas, () => state);
    renderer.resize(800, 600, 2);

    expect(canvas.width).toBe(1600);
    expect(canvas.height).toBe(1200);

    const elapsedMs = renderer.renderNow();
    expect(elapsedMs).toBeGreaterThanOrEqual(0);
    // Out of 2000 objects, only ~6 rects/strokes are inside 800x600 (+ selection handles)
    expect(mock.drawCalls.rect).toBeLessThan(30);
    expect(mock.drawCalls.stroke).toBeLessThan(15);

    // Verify 60 pan frames over 2,000 objects stay well under the 16.6 ms (60 fps) budget
    let totalMs = 0;
    for (let f = 0; f < 60; f += 1) {
      const frameState: RenderSceneState = {
        ...state,
        camera: { x: f * 15, y: f * 10, zoom: 1 },
      };
      const frameRenderer = new BoardRenderer(canvas, () => frameState);
      frameRenderer.resize(800, 600, 2);
      totalMs += frameRenderer.renderNow();
    }
    expect(totalMs / 60).toBeLessThan(16);
  });

  it("adapts default ink color on dark vs light board canvas", () => {
    const dark = {
      isDark: true,
      background: "#121316",
      dot: "rgba(247, 248, 248, 0.08)",
      inkOnCanvas: "#f7f8f8",
      stickyInk: "#1b1c1f",
      accent: "#5e6ad2",
      accentTint: "rgba(94, 106, 210, 0.14)",
      handleFill: "#ffffff",
      fontSans: "Inter",
    };
    const light = { ...dark, isDark: false, background: "#fbfbfc", inkOnCanvas: "#1b1c1f" };

    expect(resolveCanvasDisplayColor(DEFAULT_INK_HEX, dark)).toBe("#f7f8f8");
    expect(resolveCanvasDisplayColor(DEFAULT_INK_HEX, light)).toBe(DEFAULT_INK_HEX);
    expect(resolveCanvasDisplayColor("#e5484d", dark)).toBe("#e5484d");
    expect(resolveCanvasDisplayColor("transparent", dark)).toBe("transparent");
  });

  it("caps per-frame drawn objects and remote live strokes", () => {
    const canvas = document.createElement("canvas");
    const mock = createMockContext();
    vi.spyOn(canvas, "getContext").mockReturnValue(mock.ctx);

    const objects: BoardObject[] = [];
    for (let i = 0; i < 100; i += 1) {
      objects.push({
        id: `rect-${String(i)}`,
        type: "rect",
        x: i * 2,
        y: 10,
        w: 20,
        h: 20,
        rotation: 0,
        z: `a${String(i).padStart(4, "0")}`,
        createdBy: "u1",
        createdAt: 1,
        fill: "transparent",
        stroke: "#3e63dd",
        strokeWidth: 2,
      });
    }

    const spatialIndex = new BoardSpatialIndex();
    spatialIndex.rebuild(objects);

    const remoteLiveStrokes = Array.from(
      { length: MAX_REMOTE_LIVE_STROKES_PER_FRAME + 20 },
      () => ({
        points: [
          { x: 10, y: 10 },
          { x: 20, y: 20 },
        ],
        color: "#e5484d",
        width: 3,
      }),
    );

    const state: RenderSceneState = {
      objects,
      spatialIndex,
      camera: createDefaultCamera(),
      selectedIds: new Set(),
      editingObjectId: null,
      marqueeRect: null,
      draft: null,
      remoteLiveStrokes,
      maxDrawnObjectsPerFrame: 15,
      showGrid: false,
    };

    const renderer = new BoardRenderer(canvas, () => state);
    renderer.resize(800, 600, 1);
    renderer.renderNow();

    // 15 rects drawn (plus 1 fillRect background clear)
    expect(mock.drawCalls.rect).toBe(16);
    expect(mock.drawCalls.stroke).toBe(MAX_REMOTE_LIVE_STROKES_PER_FRAME);
  });

  it("skips tiny text and simplifies tiny strokes at low zoom (LOD)", () => {
    const canvas = document.createElement("canvas");
    const mock = createMockContext();
    vi.spyOn(canvas, "getContext").mockReturnValue(mock.ctx);

    const objects: BoardObject[] = [
      {
        id: "tiny-text",
        type: "text",
        x: 10,
        y: 10,
        w: 100,
        h: 30,
        rotation: 0,
        z: "a0",
        createdBy: "u1",
        createdAt: 1,
        text: "Should be skipped at 0.1x zoom",
        fontSize: 16,
        color: "#1b1c1f",
      },
      {
        id: "tiny-stroke",
        type: "stroke",
        x: 50,
        y: 50,
        w: 5,
        h: 5,
        rotation: 0,
        z: "a1",
        createdBy: "u1",
        createdAt: 1,
        points: packStrokePoints(
          [
            { x: 50, y: 50 },
            { x: 52, y: 52 },
            { x: 55, y: 55 },
          ],
          50,
          50,
        ),
        color: "#1b1c1f",
        width: 2,
      },
    ];

    const spatialIndex = new BoardSpatialIndex();
    spatialIndex.rebuild(objects);

    const state: RenderSceneState = {
      objects,
      spatialIndex,
      camera: { x: 0, y: 0, zoom: 0.1 },
      selectedIds: new Set(),
      editingObjectId: null,
      marqueeRect: null,
      draft: null,
      showGrid: false,
    };

    const renderer = new BoardRenderer(canvas, () => state);
    renderer.resize(800, 600, 1);
    renderer.renderNow();

    // Text skipped (16 * 0.1 = 1.6px < 4px); tiny stroke collapsed to 1 fillRect dot
    expect(mock.drawCalls.text).toBe(0);
    expect(mock.drawCalls.stroke).toBe(0);
    expect(mock.drawCalls.rect).toBe(2); // 1 background clear + 1 dot rect
  });
});
