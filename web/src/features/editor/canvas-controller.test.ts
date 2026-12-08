import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as Y from "yjs";
import {
  LOCAL_ORIGIN,
  REMOTE_ORIGIN,
  createObject,
  deleteObjects,
  getMetaMap,
  getObjectsMap,
  updateObject,
} from "../../lib/crdt";
import { LIVE_STROKE_FLAG_END, LIVE_STROKE_FLAG_START, type LiveStrokeFrame } from "../../lib/ws";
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
  afterEach(() => {
    vi.useRealTimers();
  });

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

  it("streams LIVE_STROKE frames while drawing and replaces remote ephemeral stroke on commit", () => {
    vi.useFakeTimers();
    const senderCanvas = createCanvas();
    const receiverCanvas = createCanvas();
    const sender = new BoardController(senderCanvas, { authorId: "u1" });
    const receiver = new BoardController(receiverCanvas, { authorId: "u2" });
    sender.resize(1000, 800, 1);
    receiver.resize(1000, 800, 1);

    const emitted: LiveStrokeFrame[] = [];
    sender.setLiveStrokeEmitter((frame) => {
      emitted.push(frame);
      receiver.applyRemoteLiveStroke(frame);
    });

    useEditorStore.getState().setTool("pen");
    sender.handlePointerDown(pointerEvent("down", 100, 100));
    expect(emitted.length).toBeGreaterThanOrEqual(1);
    expect((emitted[0]?.flags ?? 0) & LIVE_STROKE_FLAG_START).toBe(LIVE_STROKE_FLAG_START);
    expect(receiver.getRemoteLiveStrokes()).toHaveLength(1);

    sender.handlePointerMove(pointerEvent("move", 120, 115));
    vi.advanceTimersByTime(25);
    sender.handlePointerMove(pointerEvent("move", 150, 140));
    sender.handlePointerUp(pointerEvent("up", 150, 140));

    const lastFrame = emitted[emitted.length - 1];
    expect((lastFrame?.flags ?? 0) & LIVE_STROKE_FLAG_END).toBe(LIVE_STROKE_FLAG_END);
    expect(receiver.getRemoteLiveStrokes()[0]?.points.length).toBeGreaterThanOrEqual(3);

    // Sync committed doc update from sender -> receiver: matching ephemeral stroke is replaced
    const update = Y.encodeStateAsUpdate(sender.doc);
    Y.applyUpdate(receiver.doc, update, REMOTE_ORIGIN);
    expect(receiver.getObjects()).toHaveLength(1);
    expect(receiver.getRemoteLiveStrokes()).toHaveLength(0);

    sender.dispose();
    receiver.dispose();
  });

  it("drops hostile remote objects and invalid live strokes without crashing", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    // Valid remote object + hostile entries
    createObject(
      ctrl.doc,
      {
        id: "valid-remote",
        type: "rect",
        x: 10,
        y: 10,
        w: 50,
        h: 50,
        rotation: 0,
        createdBy: "peer",
        fill: "transparent",
        stroke: "#1b1c1f",
        strokeWidth: 2,
      },
      REMOTE_ORIGIN,
    );

    ctrl.doc.transact(() => {
      const objects = getObjectsMap(ctrl.doc);
      const badColor = new Y.Map<unknown>();
      badColor.set("type", "rect");
      badColor.set("x", 0);
      badColor.set("y", 0);
      badColor.set("w", 20);
      badColor.set("h", 20);
      badColor.set("rotation", 0);
      badColor.set("z", "a1");
      badColor.set("createdBy", "attacker");
      badColor.set("createdAt", 1);
      badColor.set("fill", "javascript:alert(1)");
      badColor.set("stroke", "#1b1c1f");
      badColor.set("strokeWidth", 2);
      objects.set("hostile-1", badColor);
    }, REMOTE_ORIGIN);

    expect(ctrl.getObjects().map((o) => o.id)).toEqual(["valid-remote"]);
    expect(ctrl.getLastRejectedCount()).toBe(1);

    // Invalid live stroke color / NaN coordinates dropped safely
    ctrl.applyRemoteLiveStroke({
      strokeId: 99,
      flags: LIVE_STROKE_FLAG_START,
      points: [{ dx: 0, dy: 0 }],
      style: { originX: 0, originY: 0, width: 3, color: "url(evil)" },
    });
    ctrl.applyRemoteLiveStroke({
      strokeId: 100,
      flags: LIVE_STROKE_FLAG_START,
      points: [{ dx: 0, dy: 0 }],
      style: { originX: Number.POSITIVE_INFINITY, originY: 0, width: 3, color: "#1b1c1f" },
    });
    expect(ctrl.getRemoteLiveStrokes()).toHaveLength(0);

    ctrl.dispose();
  });

  it("prevents mousedown focus steal when placing text and cleans up empty text on canvas click", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    // Place text -> enters edit mode; compatibility mousedown must be prevented.
    useEditorStore.getState().setTool("text");
    ctrl.handlePointerDown(pointerEvent("down", 200, 150));

    const objectsAfterPlace = ctrl.getObjects();
    expect(objectsAfterPlace).toHaveLength(1);
    const textObj = objectsAfterPlace[0];
    expect(textObj?.type).toBe("text");
    if (!textObj) return;
    expect(useEditorStore.getState().editingObjectId).toBe(textObj.id);
    expect(useEditorStore.getState().tool).toBe("select");

    const preventPlaceMouseDown = vi.fn();
    ctrl.handleMouseDown({
      button: 0,
      preventDefault: preventPlaceMouseDown,
    } as unknown as MouseEvent);
    expect(preventPlaceMouseDown).toHaveBeenCalledTimes(1);

    // Clicking canvas while text is whitespace-only finishes editing, deletes it, and allows focus transfer.
    ctrl.updateTextContent(textObj.id, "   ");
    ctrl.handlePointerDown(pointerEvent("down", 500, 500));
    expect(useEditorStore.getState().editingObjectId).toBeNull();
    expect(ctrl.getObjects()).toHaveLength(0);

    const preventDismissMouseDown = vi.fn();
    ctrl.handleMouseDown({
      button: 0,
      preventDefault: preventDismissMouseDown,
    } as unknown as MouseEvent);
    expect(preventDismissMouseDown).not.toHaveBeenCalled();

    // Place text again, type content, finish, and verify duplicate commits active edits first.
    useEditorStore.getState().setTool("text");
    ctrl.handlePointerDown(pointerEvent("down", 220, 180));
    const second = ctrl.getObjects()[0];
    expect(second).toBeDefined();
    if (!second) return;
    ctrl.updateTextContent(second.id, "Saved note");
    const dupIds = ctrl.duplicateSelection();
    expect(dupIds).toHaveLength(1);
    expect(useEditorStore.getState().editingObjectId).toBeNull();
    const dup = ctrl.getObjectById(dupIds[0] ?? "");
    expect(dup?.type).toBe("text");
    if (dup?.type === "text") {
      expect(dup.text).toBe("Saved note");
    }

    // Duplicate finishTextEditing call for an already-finished object is a safe no-op.
    ctrl.finishTextEditing(second.id, "");
    expect(ctrl.getObjectById(second.id)).not.toBeNull();

    ctrl.dispose();
  });

  it("scales text fontSize proportionally when resizing via corner or vertical handles and preserves it on horizontal edge resize", () => {
    const canvas = createCanvas();
    const ctrl = new BoardController(canvas, { authorId: "u1" });
    ctrl.resize(1000, 800, 1);

    useEditorStore.getState().setTool("text");
    ctrl.handlePointerDown(pointerEvent("down", 100, 100));
    const textObj = ctrl.getObjects()[0];
    expect(textObj?.type).toBe("text");
    if (!textObj || textObj.type !== "text") return;
    ctrl.finishTextEditing(textObj.id, "Scale me");
    const fitted = ctrl.getObjectById(textObj.id);
    expect(fitted?.type).toBe("text");
    if (!fitted || fitted.type !== "text") return;
    expect(fitted.fontSize).toBe(20);
    expect(fitted.w).toBeLessThan(220);

    // Enlarge from SE corner by 2x in both axes -> fontSize doubles to 40 and box stays fitted
    const seX1 = fitted.x + fitted.w;
    const seY1 = fitted.y + fitted.h;
    ctrl.handlePointerDown(pointerEvent("down", seX1, seY1));
    ctrl.handlePointerMove(pointerEvent("move", fitted.x + fitted.w * 2, fitted.y + fitted.h * 2));
    ctrl.handlePointerUp(pointerEvent("up", fitted.x + fitted.w * 2, fitted.y + fitted.h * 2));
    const enlarged = ctrl.getObjectById(textObj.id);
    expect(enlarged?.type).toBe("text");
    if (enlarged?.type === "text") {
      expect(enlarged.w).toBe(fitted.w * 2);
      expect(enlarged.h).toBe(fitted.h * 2);
      expect(enlarged.fontSize).toBe(40);
    }

    // Shrink from SE corner back to 0.5x -> fontSize halves back to 20
    const seX2 = fitted.x + fitted.w * 2;
    const seY2 = fitted.y + fitted.h * 2;
    ctrl.handlePointerDown(pointerEvent("down", seX2, seY2));
    ctrl.handlePointerMove(pointerEvent("move", seX1, seY1));
    ctrl.handlePointerUp(pointerEvent("up", seX1, seY1));
    const shrunk = ctrl.getObjectById(textObj.id);
    if (shrunk?.type === "text") {
      expect(shrunk.fontSize).toBe(20);
      expect(shrunk.w).toBe(fitted.w);
      expect(shrunk.h).toBe(fitted.h);
    }

    // Horizontal edge handle (E) adjusts wrap width without changing fontSize
    ctrl.handlePointerDown(pointerEvent("down", fitted.x + fitted.w, fitted.y + fitted.h / 2));
    ctrl.handlePointerMove(
      pointerEvent("move", fitted.x + fitted.w + 100, fitted.y + fitted.h / 2),
    );
    ctrl.handlePointerUp(pointerEvent("up", fitted.x + fitted.w + 100, fitted.y + fitted.h / 2));
    const widened = ctrl.getObjectById(textObj.id);
    if (widened?.type === "text") {
      expect(widened.w).toBe(fitted.w + 100);
      expect(widened.fontSize).toBe(20);
    }

    ctrl.dispose();
  });

  it("tracks UndoManager stacks per local origin, groups stroke/drag/text, clears redo on new edit, and handles remote delete safely", () => {
    vi.useFakeTimers();
    try {
      const canvas = createCanvas();
      const ctrl = new BoardController(canvas, { authorId: "u1" });
      ctrl.resize(1000, 800, 1);

      expect(useEditorStore.getState().canUndo).toBe(false);
      expect(useEditorStore.getState().canRedo).toBe(false);

      // Remote edits and meta map edits must never enter the local undo stack
      createObject(
        ctrl.doc,
        {
          id: "remote-1",
          type: "rect",
          x: 10,
          y: 10,
          w: 40,
          h: 40,
          rotation: 0,
          createdBy: "peer",
          fill: "transparent",
          stroke: "#1b1c1f",
          strokeWidth: 2,
        },
        REMOTE_ORIGIN,
      );
      ctrl.doc.transact(() => {
        getMetaMap(ctrl.doc).set("schemaVersion", 1);
      }, LOCAL_ORIGIN);
      expect(ctrl.undoManager.canUndo()).toBe(false);
      expect(useEditorStore.getState().canUndo).toBe(false);

      // Pen stroke commit = single undo step
      useEditorStore.getState().setTool("pen");
      ctrl.handlePointerDown(pointerEvent("down", 100, 100));
      ctrl.handlePointerMove(pointerEvent("move", 120, 110));
      ctrl.handlePointerMove(pointerEvent("move", 150, 130));
      ctrl.handlePointerUp(pointerEvent("up", 150, 130));
      expect(ctrl.getObjects()).toHaveLength(2);
      expect(useEditorStore.getState().canUndo).toBe(true);

      // Drag move on local rect = single undo step regardless of move count
      useEditorStore.getState().setTool("rect");
      ctrl.handlePointerDown(pointerEvent("down", 200, 200));
      ctrl.handlePointerMove(pointerEvent("move", 280, 260));
      ctrl.handlePointerUp(pointerEvent("up", 280, 260));
      const localRect = ctrl.getObjects().find((o) => o.type === "rect" && o.id !== "remote-1");
      expect(localRect).toBeDefined();
      if (!localRect) return;

      useEditorStore.getState().setTool("select");
      ctrl.handlePointerDown(pointerEvent("down", 240, 200));
      ctrl.handlePointerMove(pointerEvent("move", 260, 215));
      ctrl.handlePointerMove(pointerEvent("move", 290, 240));
      ctrl.handlePointerUp(pointerEvent("up", 290, 240));
      expect(ctrl.getObjectById(localRect.id)?.x).toBe(250);

      // Undo reverts the entire drag in one step; redo restores it; new edit clears redo stack
      expect(ctrl.undo()).toBe(true);
      expect(ctrl.getObjectById(localRect.id)?.x).toBe(200);
      expect(useEditorStore.getState().canRedo).toBe(true);

      ctrl.applyColorToSelection("#e5484d");
      expect(useEditorStore.getState().canRedo).toBe(false);
      expect(ctrl.redo()).toBe(false);

      // Remote deletes localRect -> local undo of color change & creation are no-ops without errors
      deleteObjects(ctrl.doc, [localRect.id], REMOTE_ORIGIN);
      expect(ctrl.getObjectById(localRect.id)).toBeNull();
      expect(() => ctrl.undo()).not.toThrow();
      expect(ctrl.getObjectById(localRect.id)).toBeNull();
      expect(() => ctrl.undo()).not.toThrow();
      expect(ctrl.getObjectById(localRect.id)).toBeNull();

      // Rapid text edits within captureTimeout group into one undo step; finishTextEditing closes group
      useEditorStore.getState().setTool("sticky");
      ctrl.handlePointerDown(pointerEvent("down", 400, 300));
      const sticky = ctrl.getObjects().find((o) => o.type === "sticky");
      expect(sticky).toBeDefined();
      if (!sticky) return;
      vi.advanceTimersByTime(500);
      ctrl.updateTextContent(sticky.id, "H");
      vi.advanceTimersByTime(50);
      ctrl.updateTextContent(sticky.id, "He");
      vi.advanceTimersByTime(50);
      ctrl.updateTextContent(sticky.id, "Hello");
      ctrl.finishTextEditing(sticky.id, "Hello");

      expect(ctrl.undo()).toBe(true);
      const afterTextUndo = ctrl.getObjectById(sticky.id);
      expect(afterTextUndo?.type).toBe("sticky");
      if (afterTextUndo?.type === "sticky") {
        expect(afterTextUndo.text).toBe("");
      }

      // Remote-1 was never touched by any local undo
      expect(ctrl.getObjectById("remote-1")).not.toBeNull();

      // Local update + remote delete on a surviving object also never resurrects it
      updateObject(ctrl.doc, "remote-1", { x: 75 }, LOCAL_ORIGIN);
      deleteObjects(ctrl.doc, ["remote-1"], REMOTE_ORIGIN);
      expect(() => ctrl.undo()).not.toThrow();
      expect(ctrl.getObjectById("remote-1")).toBeNull();

      ctrl.dispose();
    } finally {
      vi.useRealTimers();
    }
  });
});
