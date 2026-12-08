import { beforeEach, describe, expect, it, vi } from "vitest";
import { BoardController } from "./canvas-controller";
import { useEditorStore } from "./editor-store";

function createCanvas(): HTMLCanvasElement {
  const canvas = document.createElement("canvas");
  vi.spyOn(canvas, "getBoundingClientRect").mockReturnValue({
    left: 0,
    top: 0,
    right: 1000,
    bottom: 800,
    width: 1000,
    height: 800,
    x: 0,
    y: 0,
    toJSON: () => ({}),
  });
  vi.spyOn(canvas, "getContext").mockReturnValue(null);
  return canvas;
}

function pointerEvent(
  type: "down" | "move" | "up",
  x: number,
  y: number,
  options: {
    button?: number;
    shiftKey?: boolean;
    pointerId?: number;
    coalesced?: PointerEvent[];
  } = {},
): PointerEvent {
  return {
    type: `pointer${type}`,
    clientX: x,
    clientY: y,
    button: options.button ?? 0,
    shiftKey: options.shiftKey ?? false,
    pointerId: options.pointerId ?? 1,
    pointerType: "mouse",
    preventDefault: () => undefined,
    ...(options.coalesced !== undefined
      ? { getCoalescedEvents: () => options.coalesced ?? [] }
      : {}),
  } as unknown as PointerEvent;
}

describe("BoardController tools & selection", () => {
  beforeEach(() => {
    useEditorStore.getState().resetForBoard(false);
  });

  it("draws a pen stroke using coalesced events and commits on pointerup", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    useEditorStore.getState().setTool("pen");
    ctrl.handlePointerDown(pointerEvent("down", 100, 100));

    const coalescedMove = pointerEvent("move", 140, 130, {
      coalesced: [
        pointerEvent("move", 115, 110),
        pointerEvent("move", 130, 120),
        pointerEvent("move", 140, 130),
      ],
    });

    ctrl.handlePointerMove(coalescedMove);
    expect(ctrl.getObjects()).toHaveLength(0); // ephemeral until pointerup

    ctrl.handlePointerUp(pointerEvent("up", 140, 130));
    expect(ctrl.getObjects()).toHaveLength(1);
    expect(ctrl.getObjects()[0]?.type).toBe("stroke");
    ctrl.dispose();
  });

  it("draws rect, selects, moves, resizes, duplicates, reorders z, undoes, and deletes", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    // Draw rect 1
    useEditorStore.getState().setTool("rect");
    ctrl.handlePointerDown(pointerEvent("down", 100, 100));
    ctrl.handlePointerMove(pointerEvent("move", 220, 180));
    ctrl.handlePointerUp(pointerEvent("up", 220, 180));
    expect(ctrl.getObjects()).toHaveLength(1);
    const rect1 = ctrl.getObjects()[0];
    expect(rect1).toBeDefined();
    if (!rect1) return;

    // Select rect 1 by clicking its top edge and move it by (+50, +30)
    useEditorStore.getState().setTool("select");
    ctrl.handlePointerDown(pointerEvent("down", 150, 100));
    expect(useEditorStore.getState().selectedIds.has(rect1.id)).toBe(true);
    ctrl.handlePointerMove(pointerEvent("move", 200, 130));
    ctrl.handlePointerUp(pointerEvent("up", 200, 130));

    const moved = ctrl.getObjectById(rect1.id);
    expect(moved?.x).toBe(150);
    expect(moved?.y).toBe(130);

    // Resize from SE handle (150+120=270, 130+80=210) by (+30, +20)
    ctrl.handlePointerDown(pointerEvent("down", 270, 210));
    ctrl.handlePointerMove(pointerEvent("move", 300, 230));
    ctrl.handlePointerUp(pointerEvent("up", 300, 230));
    const resized = ctrl.getObjectById(rect1.id);
    expect(resized?.w).toBe(150);
    expect(resized?.h).toBe(100);

    // Recolor & resize width
    ctrl.applyColorToSelection("#e5484d");
    ctrl.applyStrokeWidthToSelection(6);
    const recolored = ctrl.getObjectById(rect1.id);
    if (recolored?.type === "rect") {
      expect(recolored.stroke).toBe("#e5484d");
      expect(recolored.strokeWidth).toBe(6);
    }

    // Duplicate
    const dupIds = ctrl.duplicateSelection();
    expect(dupIds).toHaveLength(1);
    expect(ctrl.getObjects()).toHaveLength(2);
    const dupId = dupIds[0] ?? "";
    expect(ctrl.getObjectById(dupId)?.x).toBe(174);

    // Send duplicate to back
    ctrl.reorderSelection("back");
    expect(ctrl.getObjects()[0]?.id).toBe(dupId);

    // Delete duplicate
    expect(ctrl.deleteSelection()).toBe(1);
    expect(ctrl.getObjects()).toHaveLength(1);

    // Undo restores duplicate
    expect(ctrl.undo()).toBe(true);
    expect(ctrl.getObjects()).toHaveLength(2);

    ctrl.dispose();
  });

  it("supports marquee selection and blocks edits in read-only mode", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    // Draw ellipse and arrow
    useEditorStore.getState().setTool("ellipse");
    ctrl.handlePointerDown(pointerEvent("down", 50, 50));
    ctrl.handlePointerMove(pointerEvent("move", 110, 110));
    ctrl.handlePointerUp(pointerEvent("up", 110, 110));

    useEditorStore.getState().setTool("arrow");
    ctrl.handlePointerDown(pointerEvent("down", 150, 50));
    ctrl.handlePointerMove(pointerEvent("move", 210, 110));
    ctrl.handlePointerUp(pointerEvent("up", 210, 110));
    expect(ctrl.getObjects()).toHaveLength(2);

    // Marquee select both
    useEditorStore.getState().setTool("select");
    ctrl.handlePointerDown(pointerEvent("down", 20, 20));
    ctrl.handlePointerMove(pointerEvent("move", 250, 150));
    ctrl.handlePointerUp(pointerEvent("up", 250, 150));
    expect(useEditorStore.getState().selectedIds.size).toBe(2);

    // Switch to readOnly: deletion and drawing are blocked
    useEditorStore.getState().setReadOnly(true);
    expect(ctrl.deleteSelection()).toBe(0);
    expect(ctrl.getObjects()).toHaveLength(2);

    ctrl.handlePointerDown(pointerEvent("down", 300, 300));
    ctrl.handlePointerMove(pointerEvent("move", 360, 360));
    ctrl.handlePointerUp(pointerEvent("up", 360, 360));
    expect(ctrl.getObjects()).toHaveLength(2);
    ctrl.dispose();
  });
});
