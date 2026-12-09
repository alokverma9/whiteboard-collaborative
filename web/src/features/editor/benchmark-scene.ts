import * as Y from "yjs";
import { LOCAL_ORIGIN, createObject, generateNKeysBetween } from "../../lib/crdt";
import { packStrokePoints } from "../../lib/geometry";

const COLORS = ["#1b1c1f", "#3e63dd", "#30a46c", "#e5484d", "#f5a623"] as const;
const FILLS = ["transparent", "#eef2ff", "#ecfdf3", "#fff1f2", "#fefce8"] as const;
const STICKY_COLORS = ["#fef08a", "#bae6fd", "#bbf7d0", "#fecdd3"] as const;

function createRng(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/**
 * Populate a `Y.Doc` with `count` (default 20,000) mixed whiteboard objects
 * in a single transaction for dev/benchmark performance testing.
 */
export function populateBenchmarkScene(
  doc: Y.Doc,
  count = 20_000,
  authorId = "bench-user",
  origin: unknown = LOCAL_ORIGIN,
): number {
  if (count <= 0) {
    return 0;
  }

  const rand = createRng(20261209);
  const cols = Math.max(1, Math.ceil(Math.sqrt(count * 1.5)));
  const zKeys = generateNKeysBetween(null, null, count);

  doc.transact(() => {
    for (let i = 0; i < count; i += 1) {
      const col = i % cols;
      const row = Math.floor(i / cols);
      const x = col * 220 + Math.round(rand() * 30);
      const y = row * 180 + Math.round(rand() * 30);
      const z = zKeys[i] ?? `z${String(i).padStart(6, "0")}`;
      const id = `bench-${String(i).padStart(6, "0")}`;
      const color = COLORS[i % COLORS.length] ?? "#1b1c1f";
      const fill = FILLS[i % FILLS.length] ?? "transparent";
      const kind = i % 7;

      if (kind === 0 || kind === 1) {
        const pts = [
          { x, y },
          { x: x + 25, y: y + 18 },
          { x: x + 55, y: y + 8 },
          { x: x + 85, y: y + 32 },
          { x: x + 115, y: y + 14 },
        ];
        createObject(
          doc,
          {
            id,
            type: "stroke",
            x,
            y,
            w: 115,
            h: 32,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            points: packStrokePoints(pts, x, y),
            color,
            width: 3,
          },
          origin,
        );
      } else if (kind === 2) {
        createObject(
          doc,
          {
            id,
            type: "rect",
            x,
            y,
            w: 120,
            h: 80,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            fill,
            stroke: color,
            strokeWidth: 2,
          },
          origin,
        );
      } else if (kind === 3) {
        createObject(
          doc,
          {
            id,
            type: "ellipse",
            x,
            y,
            w: 100,
            h: 80,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            fill,
            stroke: color,
            strokeWidth: 2,
          },
          origin,
        );
      } else if (kind === 4) {
        createObject(
          doc,
          {
            id,
            type: i % 14 === 4 ? "arrow" : "line",
            x,
            y,
            w: 110,
            h: 60,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            fill: "transparent",
            stroke: color,
            strokeWidth: 2,
            x1: 0,
            y1: 0,
            x2: 1,
            y2: 1,
          },
          origin,
        );
      } else if (kind === 5) {
        createObject(
          doc,
          {
            id,
            type: "text",
            x,
            y,
            w: 140,
            h: 28,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            text: `Note #${String(i)}`,
            fontSize: 16,
            color,
          },
          origin,
        );
      } else {
        createObject(
          doc,
          {
            id,
            type: "sticky",
            x,
            y,
            w: 140,
            h: 110,
            rotation: 0,
            z,
            createdBy: authorId,
            createdAt: 1,
            text: `Sticky #${String(i)}`,
            color: STICKY_COLORS[i % STICKY_COLORS.length] ?? "#fef08a",
          },
          origin,
        );
      }
    }
  }, origin);

  return count;
}
