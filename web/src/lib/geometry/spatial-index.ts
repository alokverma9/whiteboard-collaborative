import RBush from "rbush";
import type { BoardObject } from "../crdt/schema";
import { getObjectBBox, type BBox } from "./bounds";
import type { Point } from "./stroke-points";

interface SpatialItem {
  readonly minX: number;
  readonly minY: number;
  readonly maxX: number;
  readonly maxY: number;
  readonly id: string;
}

/**
 * R-tree spatial index over board objects using `rbush` bulk-loading.
 * Rebuilt cleanly on document updates; queried every frame for viewport culling
 * and pointer hit-testing.
 */
export class BoardSpatialIndex {
  private readonly tree = new RBush<SpatialItem>();

  rebuild(objects: readonly BoardObject[]): void {
    this.tree.clear();
    if (objects.length === 0) {
      return;
    }
    const items: SpatialItem[] = objects.map((obj) => {
      const box = getObjectBBox(obj);
      return {
        minX: box.minX,
        minY: box.minY,
        maxX: box.maxX,
        maxY: box.maxY,
        id: obj.id,
      };
    });
    this.tree.load(items);
  }

  queryBBox(bbox: BBox): Set<string> {
    const hits = this.tree.search(bbox);
    const ids = new Set<string>();
    for (const item of hits) {
      ids.add(item.id);
    }
    return ids;
  }

  queryPoint(pt: Point, tolerance: number): Set<string> {
    return this.queryBBox({
      minX: pt.x - tolerance,
      minY: pt.y - tolerance,
      maxX: pt.x + tolerance,
      maxY: pt.y + tolerance,
    });
  }
}
