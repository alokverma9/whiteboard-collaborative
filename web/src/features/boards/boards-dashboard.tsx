import {
  type InfiniteData,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { AlertTriangle, FolderKanban, Plus, Users } from "lucide-react";
import { Tabs as RadixTabs } from "radix-ui";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Link } from "react-router";
import { ErrorBanner } from "../../components/error-banner";
import { Button } from "../../components/ui/button";
import { EmptyState } from "../../components/ui/empty-state";
import { Skeleton } from "../../components/ui/skeleton";
import { useToast } from "../../components/ui/toast-context";
import { useApi } from "../../lib/api/api-context";
import { ApiError } from "../../lib/api/client";
import { describeApiError } from "../../lib/api/error-messages";
import type { Board, BoardScope, ListBoardsResponse } from "../../lib/api/types";
import { DASHBOARD_CONTENT, NAV_CONTENT } from "../../lib/content/strings";
import { BoardCard } from "./board-card";
import { DeleteBoardDialog, NewBoardDialog, RenameBoardDialog } from "./board-dialogs";

const DEFAULT_DELETE_GRACE_MS = 5000;
const TAB_SCOPES: readonly { scope: BoardScope; label: string }[] = [
  { scope: "all", label: DASHBOARD_CONTENT.tabs.all },
  { scope: "owned", label: DASHBOARD_CONTENT.tabs.owned },
  { scope: "shared", label: DASHBOARD_CONTENT.tabs.shared },
];

export interface BoardsDashboardProps {
  deleteGraceMs?: number;
}

export function BoardsDashboard({ deleteGraceMs = DEFAULT_DELETE_GRACE_MS }: BoardsDashboardProps) {
  const api = useApi();
  const queryClient = useQueryClient();
  const { pushToast, dismissToast } = useToast();

  const [scope, setScope] = useState<BoardScope>("all");
  const [createOpen, setCreateOpen] = useState(false);
  const [renameTarget, setRenameTarget] = useState<Board | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<Board | null>(null);
  const [limitHitByServer, setLimitHitByServer] = useState(false);
  const [pendingDeleteIds, setPendingDeleteIds] = useState<readonly string[]>([]);

  const pendingTimersRef = useRef<Map<string, ReturnType<typeof setTimeout>>>(new Map());

  useEffect(() => {
    const timers = pendingTimersRef.current;
    return () => {
      for (const timer of timers.values()) {
        clearTimeout(timer);
      }
      timers.clear();
    };
  }, []);

  const meQuery = useQuery({
    queryKey: ["me"],
    queryFn: ({ signal }) => api.getMe(signal),
  });

  const boardsQuery = useInfiniteQuery({
    queryKey: ["boards", scope],
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      api.listBoards({ scope, limit: 20, cursor: pageParam }, signal),
    getNextPageParam: (lastPage) => lastPage.nextCursor,
  });

  const createMutation = useMutation({
    mutationFn: (title: string) => api.createBoard(title),
    onSuccess: () => {
      setCreateOpen(false);
      setLimitHitByServer(false);
      void queryClient.invalidateQueries({ queryKey: ["boards"] });
      void queryClient.invalidateQueries({ queryKey: ["me"] });
      pushToast({ title: DASHBOARD_CONTENT.toast.created, variant: "success" });
    },
    onError: (err) => {
      if (err instanceof ApiError && err.code === "plan_limit_reached") {
        setCreateOpen(false);
        setLimitHitByServer(true);
        void queryClient.invalidateQueries({ queryKey: ["me"] });
        return;
      }
      pushToast({
        title: describeApiError(err).message,
        variant: "error",
      });
    },
  });

  const renameMutation = useMutation({
    mutationFn: ({ boardId, title }: { boardId: string; title: string }) =>
      api.renameBoard(boardId, title),
    onMutate: async ({ boardId, title }) => {
      await queryClient.cancelQueries({ queryKey: ["boards"] });
      const previous = queryClient.getQueriesData<InfiniteData<ListBoardsResponse>>({
        queryKey: ["boards"],
      });

      queryClient.setQueriesData<InfiniteData<ListBoardsResponse>>(
        { queryKey: ["boards"] },
        (old) => {
          if (old === undefined) {
            return old;
          }
          return {
            ...old,
            pages: old.pages.map((page) => ({
              ...page,
              items: page.items.map((item) => (item.id === boardId ? { ...item, title } : item)),
            })),
          };
        },
      );

      return { previous };
    },
    onSuccess: () => {
      pushToast({ title: DASHBOARD_CONTENT.toast.renamed, variant: "success" });
      void queryClient.invalidateQueries({ queryKey: ["boards"] });
    },
    onError: (err, _vars, context) => {
      if (context?.previous !== undefined) {
        for (const [key, snapshot] of context.previous) {
          queryClient.setQueryData(key, snapshot);
        }
      }
      pushToast({
        title: describeApiError(err).message,
        variant: "error",
      });
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (boardId: string) => api.deleteBoard(boardId),
    onSuccess: (_data, boardId) => {
      setPendingDeleteIds((prev) => prev.filter((id) => id !== boardId));
      setLimitHitByServer(false);
      void queryClient.invalidateQueries({ queryKey: ["boards"] });
      void queryClient.invalidateQueries({ queryKey: ["me"] });
    },
    onError: (err, boardId) => {
      setPendingDeleteIds((prev) => prev.filter((id) => id !== boardId));
      pushToast({
        title: describeApiError(err).message,
        variant: "error",
      });
    },
  });

  const handleConfirmDelete = useCallback(
    (board: Board) => {
      const boardId = board.id;
      setPendingDeleteIds((prev) => (prev.includes(boardId) ? prev : [...prev, boardId]));

      let toastId = "";
      const timer = setTimeout(() => {
        pendingTimersRef.current.delete(boardId);
        deleteMutation.mutate(boardId);
      }, deleteGraceMs);
      pendingTimersRef.current.set(boardId, timer);

      toastId = pushToast({
        title: DASHBOARD_CONTENT.toast.deleted,
        durationMs: deleteGraceMs,
        action: {
          label: DASHBOARD_CONTENT.toast.undo,
          onClick: () => {
            const activeTimer = pendingTimersRef.current.get(boardId);
            if (activeTimer !== undefined) {
              clearTimeout(activeTimer);
              pendingTimersRef.current.delete(boardId);
            }
            setPendingDeleteIds((prev) => prev.filter((id) => id !== boardId));
            dismissToast(toastId);
            pushToast({ title: DASHBOARD_CONTENT.toast.restored, variant: "success" });
          },
        },
      });
    },
    [deleteGraceMs, deleteMutation, dismissToast, pushToast],
  );

  const isBoardLimitReached = useMemo(() => {
    if (limitHitByServer) {
      return true;
    }
    const me = meQuery.data;
    if (me === undefined || me.limits.maxBoards === null) {
      return false;
    }
    return me.boardCount >= me.limits.maxBoards;
  }, [limitHitByServer, meQuery.data]);

  const boards = useMemo(() => {
    const allItems = boardsQuery.data?.pages.flatMap((page) => page.items) ?? [];
    if (pendingDeleteIds.length === 0) {
      return allItems;
    }
    const hidden = new Set(pendingDeleteIds);
    return allItems.filter((board) => !hidden.has(board.id));
  }, [boardsQuery.data, pendingDeleteIds]);

  const handleNewBoardClick = () => {
    if (isBoardLimitReached) {
      setLimitHitByServer(true);
      return;
    }
    setCreateOpen(true);
  };

  return (
    <div className="mx-auto max-w-[1280px] px-4 py-8 sm:px-6 lg:py-10">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h1 className="type-h1 text-ink">{DASHBOARD_CONTENT.title}</h1>
        <Button onClick={handleNewBoardClick}>
          <Plus className="h-4 w-4" strokeWidth={1.75} aria-hidden="true" />
          <span>{NAV_CONTENT.newBoard}</span>
        </Button>
      </div>

      {isBoardLimitReached && (
        <section
          aria-label={DASHBOARD_CONTENT.limits.boardLimit}
          className="mt-6 flex flex-col gap-3 rounded-lg border border-warning/40 bg-surface-1 p-4 sm:flex-row sm:items-center sm:justify-between"
        >
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="mt-0.5 h-4 w-4 shrink-0 text-warning" aria-hidden="true" />
            <p className="type-body text-ink">{DASHBOARD_CONTENT.limits.boardLimit}</p>
          </div>
          <Button variant="secondary" size="sm" asChild>
            <Link to="/pricing">{NAV_CONTENT.seePlans}</Link>
          </Button>
        </section>
      )}

      <RadixTabs.Root
        value={scope}
        onValueChange={(value) => {
          if (value === "all" || value === "owned" || value === "shared") {
            setScope(value);
          }
        }}
        className="mt-6"
      >
        <RadixTabs.List
          aria-label={DASHBOARD_CONTENT.title}
          className="inline-flex rounded-md border border-hairline bg-surface-1 p-1"
        >
          {TAB_SCOPES.map((tab) => (
            <RadixTabs.Trigger
              key={tab.scope}
              value={tab.scope}
              className="rounded-xs px-3 py-1.5 type-body font-medium text-ink-muted transition-colors duration-[var(--duration-fast)] hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent data-[state=active]:bg-surface-2 data-[state=active]:text-ink cursor-pointer"
            >
              {tab.label}
            </RadixTabs.Trigger>
          ))}
        </RadixTabs.List>

        {TAB_SCOPES.map((tab) => (
          <RadixTabs.Content key={tab.scope} value={tab.scope} className="mt-6 outline-none">
            {tab.scope === scope && (
              <>
                {boardsQuery.isLoading && (
                  <div
                    aria-label={DASHBOARD_CONTENT.loadingBoards}
                    aria-busy="true"
                    className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3"
                  >
                    {Array.from({ length: 6 }, (_, index) => (
                      <div
                        key={index}
                        className="overflow-hidden rounded-lg border border-hairline bg-surface-1"
                      >
                        <Skeleton className="aspect-[16/10] w-full rounded-none" />
                        <div className="p-4">
                          <Skeleton className="h-5 w-2/3" />
                          <Skeleton className="mt-2 h-4 w-1/3" />
                        </div>
                      </div>
                    ))}
                  </div>
                )}

                {boardsQuery.isError && (
                  <ErrorBanner
                    error={boardsQuery.error}
                    onRetry={() => {
                      void boardsQuery.refetch();
                    }}
                  />
                )}

                {!boardsQuery.isLoading && !boardsQuery.isError && boards.length === 0 && (
                  <EmptyState
                    icon={
                      scope === "shared" ? (
                        <Users className="h-5 w-5" strokeWidth={1.5} />
                      ) : (
                        <FolderKanban className="h-5 w-5" strokeWidth={1.5} />
                      )
                    }
                    title={DASHBOARD_CONTENT.title}
                    description={
                      scope === "shared"
                        ? DASHBOARD_CONTENT.emptyShared
                        : DASHBOARD_CONTENT.emptyOwned
                    }
                    {...(scope !== "shared"
                      ? {
                          action: (
                            <Button onClick={handleNewBoardClick}>{NAV_CONTENT.newBoard}</Button>
                          ),
                        }
                      : {})}
                  />
                )}

                {!boardsQuery.isLoading && !boardsQuery.isError && boards.length > 0 && (
                  <>
                    <div className="grid grid-cols-1 gap-4 md:grid-cols-2 lg:grid-cols-3">
                      {boards.map((board) => (
                        <BoardCard
                          key={board.id}
                          board={board}
                          onRename={(target) => {
                            setRenameTarget(target);
                          }}
                          onDelete={(target) => {
                            setDeleteTarget(target);
                          }}
                        />
                      ))}
                    </div>

                    {boardsQuery.hasNextPage && (
                      <div className="mt-6 flex justify-center">
                        <Button
                          variant="secondary"
                          disabled={boardsQuery.isFetchingNextPage}
                          onClick={() => {
                            void boardsQuery.fetchNextPage();
                          }}
                        >
                          {DASHBOARD_CONTENT.loadMore}
                        </Button>
                      </div>
                    )}
                  </>
                )}
              </>
            )}
          </RadixTabs.Content>
        ))}
      </RadixTabs.Root>

      <NewBoardDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        isSubmitting={createMutation.isPending}
        onSubmit={(title) => {
          createMutation.mutate(title);
        }}
      />

      {renameTarget !== null && (
        <RenameBoardDialog
          key={renameTarget.id}
          open
          initialTitle={renameTarget.title}
          onOpenChange={(open) => {
            if (!open) {
              setRenameTarget(null);
            }
          }}
          onSubmit={(title) => {
            renameMutation.mutate({ boardId: renameTarget.id, title });
          }}
        />
      )}

      {deleteTarget !== null && (
        <DeleteBoardDialog
          open
          boardTitle={deleteTarget.title}
          onOpenChange={(open) => {
            if (!open) {
              setDeleteTarget(null);
            }
          }}
          onConfirm={() => {
            handleConfirmDelete(deleteTarget);
          }}
        />
      )}
    </div>
  );
}
