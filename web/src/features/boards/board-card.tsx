import { Pencil, Trash2 } from "lucide-react";
import { Link } from "react-router";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Tooltip } from "../../components/ui/tooltip";
import type { Board } from "../../lib/api/types";
import { DASHBOARD_CONTENT } from "../../lib/content/strings";
import { formatRelativeTime } from "./format-relative-time";

export interface BoardCardProps {
  board: Board;
  onRename: (board: Board) => void;
  onDelete: (board: Board) => void;
}

export function BoardCard({ board, onRename, onDelete }: BoardCardProps) {
  const canManage = board.myRole === "owner" || board.myRole === "admin";
  const roleLabel = DASHBOARD_CONTENT.card.roles[board.myRole];
  const editedText = `${DASHBOARD_CONTENT.card.editedPrefix} ${formatRelativeTime(board.updatedAt)}`;

  return (
    <article className="group flex flex-col overflow-hidden rounded-lg border border-hairline bg-surface-1 transition-colors duration-[var(--duration-fast)] hover:bg-surface-2">
      <Link
        to={`/b/${board.id}`}
        aria-label={`${DASHBOARD_CONTENT.card.openBoard}: ${board.title}`}
        className="block aspect-[16/10] w-full border-b border-hairline bg-board-canvas p-4 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-accent"
      >
        <div
          aria-hidden="true"
          className="h-full w-full rounded-md border border-dashed border-hairline opacity-60"
        />
      </Link>

      <div className="flex flex-1 flex-col justify-between gap-3 p-4">
        <div className="flex items-start justify-between gap-2">
          <div className="min-w-0">
            <h2 className="truncate type-h3 text-ink">
              <Link
                to={`/b/${board.id}`}
                className="rounded-xs hover:text-accent focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
              >
                {board.title}
              </Link>
            </h2>
            <p className="mt-1 type-caption text-ink-muted">{editedText}</p>
          </div>
          <Badge variant={board.myRole === "owner" ? "accent" : "default"}>{roleLabel}</Badge>
        </div>

        {canManage && (
          <div className="flex items-center justify-end gap-1 border-t border-hairline pt-2.5">
            <Tooltip content={DASHBOARD_CONTENT.card.renameAction}>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`${DASHBOARD_CONTENT.card.renameAction} ${board.title}`}
                onClick={() => {
                  onRename(board);
                }}
              >
                <Pencil className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </Button>
            </Tooltip>
            <Tooltip content={DASHBOARD_CONTENT.card.deleteAction}>
              <Button
                variant="ghost"
                size="icon"
                aria-label={`${DASHBOARD_CONTENT.card.deleteAction} ${board.title}`}
                onClick={() => {
                  onDelete(board);
                }}
              >
                <Trash2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </Button>
            </Tooltip>
          </div>
        )}
      </div>
    </article>
  );
}
