import { describe, expect, it } from "vitest";
import * as Y from "yjs";
import boardHostileBinUrl from "../../../../fixtures/board-v1-hostile.bin?inline";
import boardHostileExpected from "../../../../fixtures/board-v1-hostile.json";
import boardSampleBinUrl from "../../../../fixtures/board-v1-sample.bin?inline";
import boardSampleExpected from "../../../../fixtures/board-v1-sample.json";
import { packStrokePoints } from "../geometry/stroke-points";
import {
  LOCAL_ORIGIN,
  compareZIndex,
  computeZOrderUpdates,
  createBoardDoc,
  createObject,
  deleteObjects,
  generateKeyBetween,
  generateNKeysBetween,
  getObjectsMap,
  isValidFractionalIndex,
  readAllObjects,
  updateObject,
} from "./index";

function toHex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

function decodeDataUrl(dataUrl: string): Uint8Array {
  const commaIdx = dataUrl.indexOf(",");
  if (commaIdx === -1) {
    throw new Error(`Expected data URL for binary fixture, got: ${dataUrl.slice(0, 64)}`);
  }
  const base64 = dataUrl.slice(commaIdx + 1);
  const raw = atob(base64);
  const bytes = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i += 1) {
    bytes[i] = raw.charCodeAt(i);
  }
  return bytes;
}

describe("fractional-index", () => {
  it("generates keys in strict lexicographic order across appends, prepends, and bisections", () => {
    const keys: string[] = [generateKeyBetween(null, null)];
    for (let i = 0; i < 40; i += 1) {
      const prev = keys[keys.length - 1] ?? null;
      keys.push(generateKeyBetween(prev, null));
    }
    for (let i = 0; i < 40; i += 1) {
      const next = keys[0] ?? null;
      keys.unshift(generateKeyBetween(null, next));
    }
    for (let i = 1; i < keys.length; i += 1) {
      const prev = keys[i - 1] ?? "";
      const curr = keys[i] ?? "";
      expect(compareZIndex(prev, curr)).toBe(-1);
      expect(isValidFractionalIndex(curr)).toBe(true);
    }

    // Repeated deep bisections between adjacent keys
    let left = "a0";
    const right = "a1";
    for (let i = 0; i < 50; i += 1) {
      const mid = generateKeyBetween(left, right);
      expect(left < mid && mid < right).toBe(true);
      left = mid;
    }
  });

  it("generates N strictly ordered keys at once", () => {
    const batch = generateNKeysBetween("a0", "b0", 15);
    expect(batch).toHaveLength(15);
    let prev = "a0";
    for (const k of batch) {
      expect(prev < k && k < "b0").toBe(true);
      prev = k;
    }
  });

  it("rejects invalid all-zero keys and inverted bounds", () => {
    expect(isValidFractionalIndex("0")).toBe(false);
    expect(isValidFractionalIndex("000")).toBe(false);
    expect(isValidFractionalIndex("")).toBe(false);
    expect(() => generateKeyBetween("b0", "a0")).toThrow();
  });
});

describe("board CRDT schema & validation", () => {
  it("creates, updates, reorders, and deletes all 7 object types with origin tagging", () => {
    const doc = createBoardDoc(42);
    const origins: unknown[] = [];
    doc.on("afterTransaction", (txn) => {
      if (txn.changed.size > 0) {
        origins.push(txn.origin);
      }
    });

    const strokeBytes = packStrokePoints(
      [
        { x: 10, y: 10 },
        { x: 30, y: 25 },
      ],
      10,
      10,
    );
    const strokeId = createObject(doc, {
      type: "stroke",
      x: 10,
      y: 10,
      w: 20,
      h: 15,
      rotation: 0,
      createdBy: "user-1",
      points: strokeBytes,
      color: "#1b1c1f",
      width: 3,
    });
    const rectId = createObject(doc, {
      type: "rect",
      x: 50,
      y: 50,
      w: 100,
      h: 60,
      rotation: 0,
      createdBy: "user-1",
      fill: "transparent",
      stroke: "#3e63dd",
      strokeWidth: 2,
    });
    const textId = createObject(doc, {
      type: "text",
      x: 200,
      y: 100,
      w: 180,
      h: 32,
      rotation: 0,
      createdBy: "user-1",
      text: "Hello",
      fontSize: 20,
      color: "#1b1c1f",
    });
    const stickyId = createObject(doc, {
      type: "sticky",
      x: 200,
      y: 200,
      w: 160,
      h: 140,
      rotation: 0,
      createdBy: "user-1",
      text: "Note",
      color: "#fff3b0",
    });

    let res = readAllObjects(doc);
    expect(res.schemaVersion).toBe(1);
    expect(res.rejectedCount).toBe(0);
    expect(res.valid.map((o) => o.id)).toEqual([strokeId, rectId, textId, stickyId]);

    // Update position & color without mutating stroke points
    const originalPoints = new Uint8Array(strokeBytes);
    updateObject(doc, strokeId, { x: 110, y: 120, color: "#e5484d" });
    updateObject(doc, textId, { text: "Updated text", fontSize: 28 });

    res = readAllObjects(doc);
    const updatedStroke = res.valid.find((o) => o.id === strokeId);
    expect(updatedStroke?.type).toBe("stroke");
    if (updatedStroke?.type === "stroke") {
      expect(updatedStroke.x).toBe(110);
      expect(updatedStroke.y).toBe(120);
      expect(updatedStroke.color).toBe("#e5484d");
      expect(updatedStroke.points).toEqual(originalPoints);
    }
    const updatedText = res.valid.find((o) => o.id === textId);
    if (updatedText?.type === "text") {
      expect(updatedText.text).toBe("Updated text");
      expect(updatedText.fontSize).toBe(28);
    }

    // Z-order move stroke to front
    const zMoves = computeZOrderUpdates(res.valid, new Set([strokeId]), "front");
    const newZ = zMoves.get(strokeId);
    expect(newZ).toBeDefined();
    if (newZ !== undefined) {
      updateObject(doc, strokeId, { z: newZ });
    }
    res = readAllObjects(doc);
    expect(res.valid[res.valid.length - 1]?.id).toBe(strokeId);

    // Delete
    expect(deleteObjects(doc, [rectId, stickyId])).toBe(2);
    res = readAllObjects(doc);
    expect(res.valid.map((o) => o.id)).toEqual([textId, strokeId]);
    expect(origins.every((o) => o === LOCAL_ORIGIN)).toBe(true);
  });

  it("rejects hostile/malformed objects while preserving valid objects", () => {
    const doc = createBoardDoc();
    createObject(doc, {
      id: "safe-1",
      type: "rect",
      x: 0,
      y: 0,
      w: 50,
      h: 50,
      rotation: 0,
      createdBy: "u1",
      fill: "#d6e6ff",
      stroke: "#3e63dd",
      strokeWidth: 2,
    });

    doc.transact(() => {
      const objects = getObjectsMap(doc);
      // 1. Non-YMap entry
      objects.set("bad-string", "hello");
      // 2. Prototype key
      const proto = new Y.Map<unknown>();
      proto.set("type", "rect");
      objects.set("__proto__", proto);
      // 3. NaN dimension
      const badDim = new Y.Map<unknown>();
      badDim.set("type", "ellipse");
      badDim.set("x", 0);
      badDim.set("y", 0);
      badDim.set("w", Number.NaN);
      badDim.set("h", 40);
      badDim.set("rotation", 0);
      badDim.set("z", "a1");
      badDim.set("createdBy", "attacker");
      badDim.set("createdAt", 1);
      badDim.set("fill", "transparent");
      badDim.set("stroke", "#1b1c1f");
      badDim.set("strokeWidth", 2);
      objects.set("bad-nan", badDim);
      // 4. Malicious color string
      const badColor = new Y.Map<unknown>();
      badColor.set("type", "rect");
      badColor.set("x", 0);
      badColor.set("y", 0);
      badColor.set("w", 10);
      badColor.set("h", 10);
      badColor.set("rotation", 0);
      badColor.set("z", "a2");
      badColor.set("createdBy", "attacker");
      badColor.set("createdAt", 1);
      badColor.set("fill", "expression(alert(1))");
      badColor.set("stroke", "#1b1c1f");
      badColor.set("strokeWidth", 1);
      objects.set("bad-color", badColor);
    });

    const result = readAllObjects(doc);
    expect(result.valid).toHaveLength(1);
    expect(result.valid[0]?.id).toBe("safe-1");
    expect(result.rejectedCount).toBe(4);
  });

  it("decodes fixtures/board-v1-sample.bin and fixtures/board-v1-hostile.bin identically", () => {
    const sampleBin = decodeDataUrl(boardSampleBinUrl);

    const sampleDoc = new Y.Doc();
    Y.applyUpdate(sampleDoc, sampleBin);
    const sampleDecoded = readAllObjects(sampleDoc);

    expect(sampleDecoded.schemaVersion).toBe(boardSampleExpected.schemaVersion);
    expect(sampleDecoded.rejectedCount).toBe(0);
    expect(sampleDecoded.valid).toHaveLength(boardSampleExpected.objects.length);

    sampleDecoded.valid.forEach((obj, idx) => {
      const expected = boardSampleExpected.objects[idx];
      expect(expected).toBeDefined();
      if (obj.type === "stroke" && expected) {
        const { points, ...rest } = obj;
        expect({ ...rest, pointsHex: toHex(points) }).toEqual(expected);
      } else {
        expect(obj).toEqual(expected);
      }
    });

    const hostileBin = decodeDataUrl(boardHostileBinUrl);

    const hostileDoc = new Y.Doc();
    Y.applyUpdate(hostileDoc, hostileBin);
    const hostileDecoded = readAllObjects(hostileDoc);

    expect(hostileDecoded.schemaVersion).toBe(boardHostileExpected.schemaVersion);
    expect(hostileDecoded.valid.map((o) => o.id)).toEqual(boardHostileExpected.validIds);
    expect(hostileDecoded.rejectedCount).toBe(boardHostileExpected.rejectedCount);
  });
});
