import { describe, expect, it, vi } from "vitest";
import * as Y from "yjs";
import { createBoardDoc, createObject } from "./doc";
import { buildLocalBoardSnapshot } from "./local-export";
import {
  OFFLINE_CACHE_META_KEY,
  boardDbName,
  openBoardOfflinePersistence,
  updateOfflineBoardCache,
} from "./offline-persistence";

function createMemoryStorage(): Storage {
  const store = new Map<string, string>();
  return {
    get length() {
      return store.size;
    },
    clear() {
      store.clear();
    },
    getItem(key: string) {
      return store.get(key) ?? null;
    },
    key(index: number) {
      return Array.from(store.keys())[index] ?? null;
    },
    removeItem(key: string) {
      store.delete(key);
    },
    setItem(key: string, value: string) {
      store.set(key, value);
    },
  };
}

describe("offline-persistence", () => {
  it("returns a disabled no-op handle when indexedDB is unavailable", async () => {
    const doc = createBoardDoc();
    const handle = openBoardOfflinePersistence({
      boardId: "board-1",
      doc,
      indexedDb: null,
      storage: null,
    });
    expect(handle.enabled).toBe(false);
    await expect(handle.whenSynced).resolves.toBeUndefined();
    await expect(handle.dispose()).resolves.toBeUndefined();
  });

  it("evicts least-recently-used boards when exceeding maxCachedBoards", () => {
    const storage = createMemoryStorage();
    const deleted: string[] = [];
    const fakeIndexedDb = {
      deleteDatabase: (name: string) => {
        deleted.push(name);
        return {} as IDBOpenDBRequest;
      },
    } as unknown as IDBFactory;

    updateOfflineBoardCache({
      boardId: "b1",
      approxBytes: 100,
      now: 10,
      maxCachedBoards: 2,
      maxCacheBytes: 10_000,
      storage,
      indexedDb: fakeIndexedDb,
    });
    updateOfflineBoardCache({
      boardId: "b2",
      approxBytes: 100,
      now: 20,
      maxCachedBoards: 2,
      maxCacheBytes: 10_000,
      storage,
      indexedDb: fakeIndexedDb,
    });
    const entries = updateOfflineBoardCache({
      boardId: "b3",
      approxBytes: 100,
      now: 30,
      maxCachedBoards: 2,
      maxCacheBytes: 10_000,
      storage,
      indexedDb: fakeIndexedDb,
    });

    expect(deleted).toEqual([boardDbName("b1")]);
    expect(entries.map((e) => e.boardId)).toEqual(["b2", "b3"]);
    expect(JSON.parse(storage.getItem(OFFLINE_CACHE_META_KEY) ?? "[]")).toHaveLength(2);
  });

  it("evicts oldest boards when exceeding maxCacheBytes without evicting active board", () => {
    const storage = createMemoryStorage();
    const deleted: string[] = [];
    const fakeIndexedDb = {
      deleteDatabase: (name: string) => {
        deleted.push(name);
        return {} as IDBOpenDBRequest;
      },
    } as unknown as IDBFactory;

    updateOfflineBoardCache({
      boardId: "old-1",
      approxBytes: 600,
      now: 10,
      maxCachedBoards: 10,
      maxCacheBytes: 1_000,
      storage,
      indexedDb: fakeIndexedDb,
    });
    updateOfflineBoardCache({
      boardId: "old-2",
      approxBytes: 300,
      now: 20,
      maxCachedBoards: 10,
      maxCacheBytes: 1_000,
      storage,
      indexedDb: fakeIndexedDb,
    });
    const entries = updateOfflineBoardCache({
      boardId: "active",
      approxBytes: 600,
      now: 30,
      maxCachedBoards: 10,
      maxCacheBytes: 1_000,
      storage,
      indexedDb: fakeIndexedDb,
    });

    expect(deleted).toEqual([boardDbName("old-1")]);
    expect(entries.map((e) => e.boardId)).toEqual(["old-2", "active"]);
  });

  it("waits for persistence sync, records size, and destroys on dispose", async () => {
    const storage = createMemoryStorage();
    const doc = createBoardDoc();
    createObject(doc, {
      id: "rect-1",
      type: "rect",
      x: 10,
      y: 20,
      w: 100,
      h: 80,
      rotation: 0,
      stroke: "#111111",
      fill: "transparent",
      strokeWidth: 2,
      z: "a0",
      createdBy: "user-1",
    });

    let resolveSync!: () => void;
    const destroy = vi.fn(async () => {});
    const handle = openBoardOfflinePersistence({
      boardId: "board-sync",
      doc,
      storage,
      indexedDb: null,
      createPersistence: () => ({
        whenSynced: new Promise<void>((resolve) => {
          resolveSync = resolve;
        }),
        destroy,
      }),
    });

    expect(handle.enabled).toBe(true);
    expect(storage.getItem(OFFLINE_CACHE_META_KEY)).toBeNull();

    resolveSync();
    await handle.whenSynced;

    const storedAfterSync = JSON.parse(storage.getItem(OFFLINE_CACHE_META_KEY) ?? "[]") as {
      boardId: string;
      approxBytes: number;
    }[];
    expect(storedAfterSync).toHaveLength(1);
    expect(storedAfterSync[0]?.boardId).toBe("board-sync");
    expect(storedAfterSync[0]?.approxBytes).toBe(Y.encodeStateAsUpdate(doc).byteLength);

    await handle.dispose();
    expect(destroy).toHaveBeenCalledTimes(1);
  });

  it("builds a lossless local board snapshot for revoked-offline export", () => {
    const snapshot = buildLocalBoardSnapshot({
      boardId: "board-123",
      title: "Architecture sketch",
      exportedAt: "2026-12-08T00:00:00.000Z",
      objects: [],
    });

    expect(snapshot).toEqual({
      schemaVersion: 1,
      boardId: "board-123",
      title: "Architecture sketch",
      exportedAt: "2026-12-08T00:00:00.000Z",
      objects: [],
    });
  });
});
