import { compareZIndex, type BoardObject } from "../../lib/crdt";
import {
  BoardSpatialIndex,
  hitTestObject,
  resolveStrokeWorldPoints,
  type Point,
} from "../../lib/geometry";
import type { StrokePointCache } from "../../lib/render";

/**
 * Find the topmost object in z-order at `worldPt`, preferring exact edge/filled
 * hits on pass 1 and falling back to hollow shape interiors on pass 2.
 * Uses `spatialIndex` + `objectsById` so hit-testing is O(log N + K log K)
 * instead of scanning all board objects.
 */
export function findTopObjectAtPoint(
  objectsById: ReadonlyMap<string, BoardObject>,
  spatialIndex: BoardSpatialIndex,
  strokeCache: StrokePointCache,
  worldPt: Point,
  toleranceWorld: number,
): BoardObject | null {
  const candidateIds = spatialIndex.queryPoint(worldPt, toleranceWorld + 16);
  if (candidateIds.size === 0) {
    return null;
  }

  const orderedCandidates: BoardObject[] = [];
  for (const id of candidateIds) {
    const obj = objectsById.get(id);
    if (obj !== undefined) {
      orderedCandidates.push(obj);
    }
  }
  orderedCandidates.sort((a, b) => compareZIndex(b.z, a.z));

  for (const allowHollowInterior of [false, true]) {
    for (const obj of orderedCandidates) {
      let strokePoints: readonly Point[] | undefined;
      if (obj.type === "stroke") {
        const cached = strokeCache.getRelativePoints(obj.id, obj.points);
        if (cached !== null) {
          strokePoints = resolveStrokeWorldPoints(obj, cached.points, cached.span);
        }
      }
      if (
        hitTestObject(obj, worldPt, {
          tolerance: toleranceWorld,
          allowHollowInterior,
          ...(strokePoints !== undefined ? { strokePoints } : {}),
        })
      ) {
        return obj;
      }
    }
  }

  return null;
}
