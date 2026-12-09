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

function unionBBox(a: BBox, b: BBox): BBox {
  return {
    minX: Math.min(a.minX, b.minX),
    minY: Math.min(a.minY, b.minY),
    maxX: Math.max(a.maxX, b.maxX),
    maxY: Math.max(a.maxY, b.maxY),
  };
}

/**
 * R-tree spatial index over board objects using `rbush`.
 * Supports O(log N) incremental upsert/remove from Yjs observers as well as
 * O(N log N) bulk-loading on initial sync/restore; queried every frame for
 * viewport culling and pointer hit-testing.
 */
export class BoardSpatialIndex {
  private readonly tree = new RBush<SpatialItem>();
  private readonly itemsById = new Map<string, SpatialItem>();

  size(): number {
    return this.itemsById.size;
  }

  rebuild(objects: readonly BoardObject[]): void {
    this.tree.clear();
    this.itemsById.clear();
    if (objects.length === 0) {
      return;
    }
    const items: SpatialItem[] = objects.map((obj) => {
      const box = getObjectBBox(obj);
      const item: SpatialItem = {
        minX: box.minX,
        minY: box.minY,
        maxX: box.maxX,
        maxY: box.maxY,
        id: obj.id,
      };
      this.itemsById.set(obj.id, item);
      return item;
    });
    this.tree.load(items);
  }

  /**
   * Insert or update a single object in the R-tree.
   * Returns the union of its previous and new bounding boxes for region invalidation.
   */
  upsert(obj: BoardObject): BBox {
    const nextBox = getObjectBBox(obj);
    const existing = this.itemsById.get(obj.id);
    let dirtyBox = nextBox;
    if (existing !== undefined) {
      this.tree.remove(existing);
      dirtyBox = unionBBox(existing, nextBox);
    }
    const item: SpatialItem = {
      minX: nextBox.minX,
      minY: nextBox.minY,
      maxX: nextBox.maxX,
      maxY: nextBox.maxY,
      id: obj.id,
    };
    this.itemsById.set(obj.id, item);
    this.tree.insert(item);
    return dirtyBox;
  }

  /**
   * Remove an object from the R-tree by ID.
   * Returns its previous bounding box for region invalidation, or `null` if absent.
   */
  remove(id: string): BBox | null {
    const existing = this.itemsById.get(id);
    if (existing === undefined) {
      return null;
    }
    this.tree.remove(existing);
    this.itemsById.delete(id);
    return {
      minX: existing.minX,
      minY: existing.minY,
      maxX: existing.maxX,
      maxY: existing.maxY,
    };
  }

  queryBBox(bbox: BBox): Set<string> {
    const hits = this.tree.search(bbox);
    const ids = new Set<string>();
    for (const item of hits) {
      ids.add(item.id);
    }
    return ids;
  }

  queryBBoxIds(bbox: BBox): string[] {
    const hits = this.tree.search(bbox);
    const ids: string[] = [];
    for (const item of hits) {
      ids.push(item.id);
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
