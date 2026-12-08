import * as Y from "yjs";
import { compareZIndex, generateKeyBetween, sortByZOrder } from "./fractional-index";
import {
  BoardMetaSchema,
  BoardObjectSchema,
  MAX_TEXT_LENGTH,
  SCHEMA_VERSION,
  SafeObjectIdSchema,
  type BoardObject,
  type BoardObjectPatch,
  type CreateBoardObjectInput,
} from "./schema";

export const LOCAL_ORIGIN = "inkroom:local";
export const REMOTE_ORIGIN = "inkroom:remote";
export const META_MAP_KEY = "meta";
export const OBJECTS_MAP_KEY = "objects";

export interface CreateBoardDocOptions {
  readonly clientId?: number;
  readonly initializeMeta?: boolean;
}

export interface ReadBoardResult {
  readonly schemaVersion: number;
  readonly valid: readonly BoardObject[];
  readonly rejectedCount: number;
}

/**
 * Create a new in-memory board `Y.Doc`. When `initializeMeta` is true (default),
 * initializes `meta.schemaVersion = 1` and `objects`; pass `initializeMeta: false`
 * for freshly-joined synced docs so read-only viewers do not emit initial state writes.
 */
export function createBoardDoc(clientIdOrOptions?: number | CreateBoardDocOptions): Y.Doc {
  const opts: CreateBoardDocOptions =
    typeof clientIdOrOptions === "number"
      ? { clientId: clientIdOrOptions }
      : (clientIdOrOptions ?? {});
  const doc = opts.clientId !== undefined ? new Y.Doc({ guid: undefined }) : new Y.Doc();
  if (opts.clientId !== undefined) {
    doc.clientID = opts.clientId;
  }
  if (opts.initializeMeta ?? true) {
    doc.transact(() => {
      const meta = doc.getMap(META_MAP_KEY);
      if (meta.get("schemaVersion") === undefined) {
        meta.set("schemaVersion", SCHEMA_VERSION);
      }
      doc.getMap(OBJECTS_MAP_KEY);
    }, LOCAL_ORIGIN);
  }
  return doc;
}

export function getMetaMap(doc: Y.Doc): Y.Map<unknown> {
  return doc.getMap(META_MAP_KEY);
}

export function getObjectsMap(doc: Y.Doc): Y.Map<unknown> {
  return doc.getMap(OBJECTS_MAP_KEY);
}

function generateObjectId(): string {
  return crypto.randomUUID();
}

/** Compute the highest `z` key among existing valid objects, or `null` if empty. */
export function getHighestZ(objects: readonly Pick<BoardObject, "z">[]): string | null {
  let highest: string | null = null;
  for (const obj of objects) {
    if (highest === null || compareZIndex(obj.z, highest) > 0) {
      highest = obj.z;
    }
  }
  return highest;
}

/** Compute the lowest `z` key among existing valid objects, or `null` if empty. */
export function getLowestZ(objects: readonly Pick<BoardObject, "z">[]): string | null {
  let lowest: string | null = null;
  for (const obj of objects) {
    if (lowest === null || compareZIndex(obj.z, lowest) < 0) {
      lowest = obj.z;
    }
  }
  return lowest;
}

function resolveNextZ(doc: Y.Doc): string {
  const { valid } = readAllObjects(doc);
  const highest = getHighestZ(valid);
  return generateKeyBetween(highest, null);
}

/**
 * Create a new object in the board `Y.Doc`. Every property is written to its own
 * key on the object's `Y.Map` so concurrent updates to distinct fields converge.
 */
export function createObject(
  doc: Y.Doc,
  input: CreateBoardObjectInput,
  origin: unknown = LOCAL_ORIGIN,
): string {
  const id = input.id ?? generateObjectId();
  const idCheck = SafeObjectIdSchema.safeParse(id);
  if (!idCheck.success) {
    throw new Error(`Invalid object id: ${id}`);
  }

  const zValue = input.z ?? resolveNextZ(doc);
  const createdAt = input.createdAt ?? Date.now();

  doc.transact(() => {
    const meta = getMetaMap(doc);
    if (meta.get("schemaVersion") === undefined) {
      meta.set("schemaVersion", SCHEMA_VERSION);
    }
    const objects = getObjectsMap(doc);
    const objMap = new Y.Map<unknown>();

    objMap.set("type", input.type);
    objMap.set("x", input.x);
    objMap.set("y", input.y);
    objMap.set("w", input.w);
    objMap.set("h", input.h);
    objMap.set("rotation", input.rotation);
    objMap.set("z", zValue);
    objMap.set("createdBy", input.createdBy);
    objMap.set("createdAt", createdAt);

    switch (input.type) {
      case "stroke": {
        // Store an isolated copy so external caller mutation cannot alias Yjs state.
        objMap.set("points", new Uint8Array(input.points));
        objMap.set("color", input.color);
        objMap.set("width", input.width);
        break;
      }
      case "rect":
      case "ellipse": {
        objMap.set("fill", input.fill);
        objMap.set("stroke", input.stroke);
        objMap.set("strokeWidth", input.strokeWidth);
        break;
      }
      case "line":
      case "arrow": {
        objMap.set("fill", input.fill);
        objMap.set("stroke", input.stroke);
        objMap.set("strokeWidth", input.strokeWidth);
        objMap.set("x1", input.x1);
        objMap.set("y1", input.y1);
        objMap.set("x2", input.x2);
        objMap.set("y2", input.y2);
        break;
      }
      case "text": {
        const yText = new Y.Text();
        if (input.text.length > 0) {
          yText.insert(0, input.text.slice(0, MAX_TEXT_LENGTH));
        }
        objMap.set("text", yText);
        objMap.set("fontSize", input.fontSize);
        objMap.set("color", input.color);
        break;
      }
      case "sticky": {
        const yText = new Y.Text();
        if (input.text.length > 0) {
          yText.insert(0, input.text.slice(0, MAX_TEXT_LENGTH));
        }
        objMap.set("text", yText);
        objMap.set("color", input.color);
        break;
      }
    }

    objects.set(id, objMap);
  }, origin);

  return id;
}

/**
 * Update individual keys of an existing object inside one Yjs transaction.
 * Committed strokes never mutate `points`; only other properties change.
 */
export function updateObject(
  doc: Y.Doc,
  id: string,
  patch: BoardObjectPatch,
  origin: unknown = LOCAL_ORIGIN,
): boolean {
  const objects = getObjectsMap(doc);
  const raw: unknown = objects.get(id);
  if (!(raw instanceof Y.Map)) {
    return false;
  }
  const map = raw as Y.Map<unknown>;

  doc.transact(() => {
    if (patch.x !== undefined && Number.isFinite(patch.x)) map.set("x", patch.x);
    if (patch.y !== undefined && Number.isFinite(patch.y)) map.set("y", patch.y);
    if (patch.w !== undefined && Number.isFinite(patch.w) && patch.w >= 0) map.set("w", patch.w);
    if (patch.h !== undefined && Number.isFinite(patch.h) && patch.h >= 0) map.set("h", patch.h);
    if (patch.rotation !== undefined && Number.isFinite(patch.rotation)) {
      map.set("rotation", patch.rotation);
    }
    if (patch.z !== undefined) map.set("z", patch.z);
    if (patch.color !== undefined) map.set("color", patch.color);
    if (patch.width !== undefined && Number.isFinite(patch.width) && patch.width > 0) {
      map.set("width", patch.width);
    }
    if (patch.fill !== undefined) map.set("fill", patch.fill);
    if (patch.stroke !== undefined) map.set("stroke", patch.stroke);
    if (
      patch.strokeWidth !== undefined &&
      Number.isFinite(patch.strokeWidth) &&
      patch.strokeWidth >= 0
    ) {
      map.set("strokeWidth", patch.strokeWidth);
    }
    if (patch.fontSize !== undefined && Number.isFinite(patch.fontSize)) {
      map.set("fontSize", patch.fontSize);
    }
    if (patch.x1 !== undefined && Number.isFinite(patch.x1)) map.set("x1", patch.x1);
    if (patch.y1 !== undefined && Number.isFinite(patch.y1)) map.set("y1", patch.y1);
    if (patch.x2 !== undefined && Number.isFinite(patch.x2)) map.set("x2", patch.x2);
    if (patch.y2 !== undefined && Number.isFinite(patch.y2)) map.set("y2", patch.y2);

    if (patch.text !== undefined) {
      const nextText = patch.text.slice(0, MAX_TEXT_LENGTH);
      const existing: unknown = map.get("text");
      if (existing instanceof Y.Text) {
        const current = existing.toJSON();
        if (current !== nextText) {
          existing.delete(0, current.length);
          if (nextText.length > 0) {
            existing.insert(0, nextText);
          }
        }
      } else {
        const yText = new Y.Text();
        if (nextText.length > 0) {
          yText.insert(0, nextText);
        }
        map.set("text", yText);
      }
    }
  }, origin);

  return true;
}

/** Delete one or more objects by ID in a single Yjs transaction. */
export function deleteObjects(
  doc: Y.Doc,
  ids: readonly string[],
  origin: unknown = LOCAL_ORIGIN,
): number {
  if (ids.length === 0) {
    return 0;
  }
  const objects = getObjectsMap(doc);
  let deleted = 0;

  doc.transact(() => {
    for (const id of ids) {
      if (objects.has(id)) {
        objects.delete(id);
        deleted += 1;
      }
    }
  }, origin);

  return deleted;
}

/**
 * Read and strictly validate a single raw `Y.Map` entry from `objects`.
 * Returns `null` if the entry is malformed or fails zod validation.
 */
export function readObject(id: string, rawValue: unknown): BoardObject | null {
  const idCheck = SafeObjectIdSchema.safeParse(id);
  if (!idCheck.success || !(rawValue instanceof Y.Map)) {
    return null;
  }

  const map = rawValue as Y.Map<unknown>;
  const type = map.get("type");

  const base = {
    id,
    type,
    x: map.get("x"),
    y: map.get("y"),
    w: map.get("w"),
    h: map.get("h"),
    rotation: map.get("rotation"),
    z: map.get("z"),
    createdBy: map.get("createdBy"),
    createdAt: map.get("createdAt"),
  };

  let candidate: unknown;

  switch (type) {
    case "stroke": {
      const rawPoints = map.get("points");
      candidate = {
        ...base,
        points: rawPoints instanceof Uint8Array ? rawPoints : null,
        color: map.get("color"),
        width: map.get("width"),
      };
      break;
    }
    case "rect":
    case "ellipse": {
      candidate = {
        ...base,
        fill: map.get("fill"),
        stroke: map.get("stroke"),
        strokeWidth: map.get("strokeWidth"),
      };
      break;
    }
    case "line":
    case "arrow": {
      candidate = {
        ...base,
        fill: map.get("fill"),
        stroke: map.get("stroke"),
        strokeWidth: map.get("strokeWidth"),
        x1: map.get("x1"),
        y1: map.get("y1"),
        x2: map.get("x2"),
        y2: map.get("y2"),
      };
      break;
    }
    case "text": {
      const rawText = map.get("text");
      if (!(rawText instanceof Y.Text)) {
        return null;
      }
      candidate = {
        ...base,
        text: rawText.toJSON(),
        fontSize: map.get("fontSize"),
        color: map.get("color"),
      };
      break;
    }
    case "sticky": {
      const rawText = map.get("text");
      if (!(rawText instanceof Y.Text)) {
        return null;
      }
      candidate = {
        ...base,
        text: rawText.toJSON(),
        color: map.get("color"),
      };
      break;
    }
    default:
      return null;
  }

  const parsed = BoardObjectSchema.safeParse(candidate);
  return parsed.success ? parsed.data : null;
}

/**
 * Read all objects from the board doc, validate every object with zod, drop any
 * hostile/malformed entries, and return valid objects sorted by `(z, id)`.
 */
export function readAllObjects(doc: Y.Doc): ReadBoardResult {
  const meta = getMetaMap(doc);
  const metaCheck = BoardMetaSchema.safeParse({
    schemaVersion: meta.get("schemaVersion"),
  });
  const schemaVersion = metaCheck.success ? metaCheck.data.schemaVersion : SCHEMA_VERSION;

  const objects = getObjectsMap(doc);
  const valid: BoardObject[] = [];
  let rejectedCount = 0;

  objects.forEach((rawValue, id) => {
    const parsed = readObject(id, rawValue);
    if (parsed !== null) {
      valid.push(parsed);
    } else {
      rejectedCount += 1;
    }
  });

  return {
    schemaVersion,
    valid: sortByZOrder(valid),
    rejectedCount,
  };
}

export type ZOrderDirection = "front" | "back" | "forward" | "backward";

/**
 * Compute updated `z` keys for a set of selected object IDs moved in z-order.
 * Preserves relative order among the moved selection.
 */
export function computeZOrderUpdates(
  orderedObjects: readonly BoardObject[],
  selectedIds: ReadonlySet<string>,
  direction: ZOrderDirection,
): Map<string, string> {
  const updates = new Map<string, string>();
  if (selectedIds.size === 0 || orderedObjects.length < 2) {
    return updates;
  }

  const selected = orderedObjects.filter((obj) => selectedIds.has(obj.id));
  const unselected = orderedObjects.filter((obj) => !selectedIds.has(obj.id));
  if (selected.length === 0 || unselected.length === 0) {
    return updates;
  }

  if (direction === "front") {
    let cursor = getHighestZ(orderedObjects);
    for (const obj of selected) {
      const next = generateKeyBetween(cursor, null);
      updates.set(obj.id, next);
      cursor = next;
    }
    return updates;
  }

  if (direction === "back") {
    let cursor = getLowestZ(orderedObjects);
    for (let i = selected.length - 1; i >= 0; i -= 1) {
      const obj = selected[i];
      if (obj === undefined) continue;
      const next = generateKeyBetween(null, cursor);
      updates.set(obj.id, next);
      cursor = next;
    }
    return updates;
  }

  if (direction === "forward") {
    // Move each selected object past the next unselected object immediately above
    // the highest selected item, keeping selected relative order intact.
    const lastSelected = selected[selected.length - 1];
    if (lastSelected === undefined) return updates;
    const lastIdx = orderedObjects.findIndex((o) => o.id === lastSelected.id);
    let nextUnselectedIdx = -1;
    for (let i = lastIdx + 1; i < orderedObjects.length; i += 1) {
      const candidate = orderedObjects[i];
      if (candidate !== undefined && !selectedIds.has(candidate.id)) {
        nextUnselectedIdx = i;
        break;
      }
    }
    if (nextUnselectedIdx === -1) {
      return updates;
    }
    const lowerObj = orderedObjects[nextUnselectedIdx];
    if (lowerObj === undefined) return updates;
    let upperObj: BoardObject | undefined;
    for (let i = nextUnselectedIdx + 1; i < orderedObjects.length; i += 1) {
      const candidate = orderedObjects[i];
      if (candidate !== undefined && !selectedIds.has(candidate.id)) {
        upperObj = candidate;
        break;
      }
    }
    let lower = lowerObj.z;
    const upper = upperObj?.z ?? null;
    for (const obj of selected) {
      const next = generateKeyBetween(lower, upper);
      updates.set(obj.id, next);
      lower = next;
    }
    return updates;
  }

  // direction === "backward"
  const firstSelected = selected[0];
  if (firstSelected === undefined) return updates;
  const firstIdx = orderedObjects.findIndex((o) => o.id === firstSelected.id);
  let prevUnselectedIdx = -1;
  for (let i = firstIdx - 1; i >= 0; i -= 1) {
    const candidate = orderedObjects[i];
    if (candidate !== undefined && !selectedIds.has(candidate.id)) {
      prevUnselectedIdx = i;
      break;
    }
  }
  if (prevUnselectedIdx === -1) {
    return updates;
  }
  const upperObj = orderedObjects[prevUnselectedIdx];
  if (upperObj === undefined) return updates;
  let lowerObj: BoardObject | undefined;
  for (let i = prevUnselectedIdx - 1; i >= 0; i -= 1) {
    const candidate = orderedObjects[i];
    if (candidate !== undefined && !selectedIds.has(candidate.id)) {
      lowerObj = candidate;
      break;
    }
  }
  const lower = lowerObj?.z ?? null;
  let upper = upperObj.z;
  for (let i = selected.length - 1; i >= 0; i -= 1) {
    const obj = selected[i];
    if (obj === undefined) continue;
    const next = generateKeyBetween(lower, upper);
    updates.set(obj.id, next);
    upper = next;
  }
  return updates;
}
