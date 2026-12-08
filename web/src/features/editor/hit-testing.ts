import type { BoardObject } from "../../lib/crdt";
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
 */
export function findTopObjectAtPoint(
  objects: readonly BoardObject[],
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
  for (let i = objects.length - 1; i >= 0; i -= 1) {
    const obj = objects[i];
    if (obj !== undefined && candidateIds.has(obj.id)) {
      orderedCandidates.push(obj);
    }
  }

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
