import type { BoardObject } from "./schema";

export interface LocalBoardSnapshot {
  readonly schemaVersion: 1;
  readonly boardId: string;
  readonly title: string;
  readonly exportedAt: string;
  readonly objects: readonly BoardObject[];
}

export function buildLocalBoardSnapshot(params: {
  readonly boardId: string;
  readonly title: string;
  readonly objects: readonly BoardObject[];
  readonly exportedAt?: string;
}): LocalBoardSnapshot {
  return {
    schemaVersion: 1,
    boardId: params.boardId,
    title: params.title,
    exportedAt: params.exportedAt ?? new Date().toISOString(),
    objects: params.objects,
  };
}

export function downloadLocalBoardSnapshot(snapshot: LocalBoardSnapshot): void {
  const json = JSON.stringify(snapshot, null, 2);
  const blob = new Blob([json], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement("a");
  anchor.href = url;
  anchor.download = `inkroom-board-${snapshot.boardId}.json`;
  anchor.style.display = "none";
  document.body.appendChild(anchor);
  try {
    anchor.click();
  } finally {
    document.body.removeChild(anchor);
    URL.revokeObjectURL(url);
  }
}
