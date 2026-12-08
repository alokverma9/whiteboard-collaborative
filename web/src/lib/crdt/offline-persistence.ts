import { IndexeddbPersistence } from "y-indexeddb";
import * as Y from "yjs";
import { z } from "zod";

export const BOARD_DB_PREFIX = "inkroom-board-";
export const OFFLINE_CACHE_META_KEY = "inkroom:offline-boards:v1";
export const DEFAULT_MAX_CACHED_BOARDS = 20;
export const DEFAULT_MAX_CACHE_BYTES = 50 * 1024 * 1024;

const OfflineBoardCacheEntrySchema = z.object({
  boardId: z.string().min(1),
  lastAccessedAt: z.number().nonnegative(),
  approxBytes: z.number().nonnegative(),
});

const OfflineBoardCacheListSchema = z.array(OfflineBoardCacheEntrySchema);

export type OfflineBoardCacheEntry = z.infer<typeof OfflineBoardCacheEntrySchema>;

export interface IndexeddbPersistenceLike {
  readonly whenSynced: Promise<unknown>;
  destroy: () => Promise<void>;
}

export interface BoardOfflinePersistenceOptions {
  readonly boardId: string;
  readonly doc: Y.Doc;
  readonly maxCachedBoards?: number;
  readonly maxCacheBytes?: number;
  readonly now?: () => number;
  readonly storage?: Storage | null;
  readonly indexedDb?: IDBFactory | null;
  readonly createPersistence?: (dbName: string, doc: Y.Doc) => IndexeddbPersistenceLike;
}

export interface BoardOfflinePersistenceHandle {
  readonly enabled: boolean;
  readonly whenSynced: Promise<void>;
  recordSize: () => void;
  dispose: () => Promise<void>;
}

export function boardDbName(boardId: string): string {
  return `${BOARD_DB_PREFIX}${boardId}`;
}

function defaultStorage(): Storage | null {
  try {
    return typeof window !== "undefined" && "localStorage" in window ? window.localStorage : null;
  } catch {
    return null;
  }
}

function defaultIndexedDb(): IDBFactory | null {
  try {
    return typeof indexedDB !== "undefined" ? indexedDB : null;
  } catch {
    return null;
  }
}

function readCacheEntries(storage: Storage | null): OfflineBoardCacheEntry[] {
  if (storage === null) return [];
  try {
    const raw = storage.getItem(OFFLINE_CACHE_META_KEY);
    if (raw === null || raw.trim() === "") return [];
    const parsed = OfflineBoardCacheListSchema.safeParse(JSON.parse(raw));
    return parsed.success ? [...parsed.data] : [];
  } catch {
    return [];
  }
}

function writeCacheEntries(
  storage: Storage | null,
  entries: readonly OfflineBoardCacheEntry[],
): void {
  if (storage === null) return;
  try {
    storage.setItem(OFFLINE_CACHE_META_KEY, JSON.stringify(entries));
  } catch {
    // Ignore storage quota or private-browsing write errors.
  }
}

function safeDeleteDatabase(indexedDb: IDBFactory | null, dbName: string): void {
  if (indexedDb === null) return;
  try {
    indexedDb.deleteDatabase(dbName);
  } catch {
    // Ignore deletion errors on unsupported or locked environments.
  }
}

export function updateOfflineBoardCache(params: {
  readonly boardId: string;
  readonly approxBytes: number;
  readonly now: number;
  readonly maxCachedBoards: number;
  readonly maxCacheBytes: number;
  readonly storage: Storage | null;
  readonly indexedDb: IDBFactory | null;
}): readonly OfflineBoardCacheEntry[] {
  const existing = readCacheEntries(params.storage).filter(
    (entry) => entry.boardId !== params.boardId,
  );
  const nextEntries: OfflineBoardCacheEntry[] = [
    ...existing,
    {
      boardId: params.boardId,
      lastAccessedAt: params.now,
      approxBytes: Math.max(0, params.approxBytes),
    },
  ];

  // Sort oldest-first so LRU eviction removes the least-recently-used boards.
  nextEntries.sort((a, b) => a.lastAccessedAt - b.lastAccessedAt);

  let totalBytes = nextEntries.reduce((sum, entry) => sum + entry.approxBytes, 0);
  while (
    nextEntries.length > Math.max(1, params.maxCachedBoards) ||
    totalBytes > Math.max(0, params.maxCacheBytes)
  ) {
    const evictIdx = nextEntries.findIndex((entry) => entry.boardId !== params.boardId);
    if (evictIdx === -1) {
      break;
    }
    const [evicted] = nextEntries.splice(evictIdx, 1);
    if (evicted !== undefined) {
      totalBytes -= evicted.approxBytes;
      safeDeleteDatabase(params.indexedDb, boardDbName(evicted.boardId));
    }
  }

  writeCacheEntries(params.storage, nextEntries);
  return nextEntries;
}

export function openBoardOfflinePersistence(
  options: BoardOfflinePersistenceOptions,
): BoardOfflinePersistenceHandle {
  const maxCachedBoards = options.maxCachedBoards ?? DEFAULT_MAX_CACHED_BOARDS;
  const maxCacheBytes = options.maxCacheBytes ?? DEFAULT_MAX_CACHE_BYTES;
  const now = options.now ?? (() => Date.now());
  const storage = options.storage === undefined ? defaultStorage() : options.storage;
  const indexedDb = options.indexedDb === undefined ? defaultIndexedDb() : options.indexedDb;

  if (indexedDb === null && options.createPersistence === undefined) {
    return {
      enabled: false,
      whenSynced: Promise.resolve(),
      recordSize: () => {},
      dispose: async () => {},
    };
  }

  const createPersistence =
    options.createPersistence ??
    ((dbName: string, doc: Y.Doc) => new IndexeddbPersistence(dbName, doc));

  let persistence: IndexeddbPersistenceLike;
  try {
    persistence = createPersistence(boardDbName(options.boardId), options.doc);
  } catch {
    return {
      enabled: false,
      whenSynced: Promise.resolve(),
      recordSize: () => {},
      dispose: async () => {},
    };
  }

  let disposed = false;

  const recordSize = () => {
    if (disposed) return;
    const approxBytes = Y.encodeStateAsUpdate(options.doc).byteLength;
    updateOfflineBoardCache({
      boardId: options.boardId,
      approxBytes,
      now: now(),
      maxCachedBoards,
      maxCacheBytes,
      storage,
      indexedDb,
    });
  };

  const whenSynced = persistence.whenSynced
    .then(() => {
      recordSize();
    })
    .catch(() => {
      // Fall back to empty local state + network sync if IndexedDB is blocked/corrupt.
    });

  return {
    enabled: true,
    whenSynced,
    recordSize,
    dispose: async () => {
      if (disposed) return;
      const approxBytes = Y.encodeStateAsUpdate(options.doc).byteLength;
      updateOfflineBoardCache({
        boardId: options.boardId,
        approxBytes,
        now: now(),
        maxCachedBoards,
        maxCacheBytes,
        storage,
        indexedDb,
      });
      disposed = true;
      try {
        await persistence.destroy();
      } catch {
        // Ignore teardown errors on closed IndexedDB instances.
      }
    },
  };
}
