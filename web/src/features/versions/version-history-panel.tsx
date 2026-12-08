import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Eye, History, RotateCcw, X } from "lucide-react";
import { useState, type SubmitEvent } from "react";
import { Link } from "react-router";
import { ErrorBanner } from "../../components/error-banner";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Skeleton } from "../../components/ui/skeleton";
import { useOptionalToast } from "../../components/ui/toast-context";
import { useApi } from "../../lib/api/api-context";
import { ApiError } from "../../lib/api/client";
import type { BoardVersion, Role } from "../../lib/api/types";
import { VERSION_HISTORY_CONTENT } from "../../lib/content/strings";
import { resolveVersionDisplayLabel } from "./version-label";

const MAX_VERSION_LABEL_CHARS = 120;

export interface VersionHistoryPanelProps {
  readonly open: boolean;
  readonly boardId: string;
  readonly myRole: Role;
  readonly hasVersionHistory: boolean;
  readonly previewingVersionId: string | null;
  readonly onPreview: (version: BoardVersion) => void;
  readonly onExitPreview: () => void;
  readonly onClose: () => void;
}

function formatVersionTime(iso: string): string {
  const parsed = new Date(iso);
  if (Number.isNaN(parsed.getTime())) {
    return iso;
  }
  return parsed.toLocaleString(undefined, {
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
}

export function VersionHistoryPanel({
  open,
  boardId,
  myRole,
  hasVersionHistory,
  previewingVersionId,
  onPreview,
  onExitPreview,
  onClose,
}: VersionHistoryPanelProps) {
  const api = useApi();
  const queryClient = useQueryClient();
  const toast = useOptionalToast();

  const [labelInput, setLabelInput] = useState("");
  const [labelError, setLabelError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<unknown>(null);
  const [confirmTarget, setConfirmTarget] = useState<BoardVersion | null>(null);

  const versionsQuery = useQuery({
    queryKey: ["boards", boardId, "versions"],
    queryFn: ({ signal }) => api.listVersions(boardId, signal),
    enabled: open && hasVersionHistory,
  });

  const createMutation = useMutation({
    mutationFn: (label: string) => api.createVersion(boardId, label),
    onSuccess: (created) => {
      setLabelInput("");
      setLabelError(null);
      setActionError(null);
      toast?.pushToast({
        title: VERSION_HISTORY_CONTENT.versionSavedToast(resolveVersionDisplayLabel(created)),
        variant: "success",
      });
      void queryClient.invalidateQueries({ queryKey: ["boards", boardId, "versions"] });
    },
    onError: (err) => {
      setActionError(err);
    },
  });

  const restoreMutation = useMutation({
    mutationFn: (versionId: string) => api.restoreVersion(boardId, versionId),
    onSuccess: (_res, versionId) => {
      const target =
        confirmTarget?.id === versionId
          ? confirmTarget
          : versionsQuery.data?.find((v) => v.id === versionId);
      const displayLabel =
        target !== undefined
          ? resolveVersionDisplayLabel(target)
          : VERSION_HISTORY_CONTENT.autoCheckpointLabel;
      setConfirmTarget(null);
      setActionError(null);
      onExitPreview();
      toast?.pushToast({
        title: VERSION_HISTORY_CONTENT.restoredToast(displayLabel),
        variant: "success",
      });
      void queryClient.invalidateQueries({ queryKey: ["boards", boardId, "versions"] });
    },
    onError: (err) => {
      setActionError(err);
      setConfirmTarget(null);
    },
  });

  if (!open) {
    return null;
  }

  const canSaveVersion = myRole !== "viewer";
  const canRestore = myRole === "owner";

  const handleSaveSubmit = (e: SubmitEvent<HTMLFormElement>) => {
    e.preventDefault();
    const trimmed = labelInput.trim();
    if (trimmed.length === 0 || Array.from(trimmed).length > MAX_VERSION_LABEL_CHARS) {
      setLabelError(VERSION_HISTORY_CONTENT.versionNameValidation);
      return;
    }
    setLabelError(null);
    setActionError(null);
    createMutation.mutate(trimmed);
  };

  const isPlanGatedError =
    versionsQuery.error instanceof ApiError && versionsQuery.error.code === "plan_limit_reached";

  return (
    <>
      <aside
        aria-label={VERSION_HISTORY_CONTENT.panelTitle}
        data-testid="version-history-panel"
        className="pointer-events-auto absolute top-14 right-3 z-20 flex max-h-[calc(100vh-5rem)] w-80 flex-col rounded-xl border border-hairline bg-surface-1 shadow-[var(--menu-shadow)]"
      >
        <div className="flex items-center justify-between border-b border-hairline px-3.5 py-2.5">
          <div className="flex items-center gap-2">
            <History className="h-4 w-4 text-ink-muted" aria-hidden="true" />
            <h2 className="type-title text-ink">{VERSION_HISTORY_CONTENT.panelTitle}</h2>
          </div>
          <button
            type="button"
            aria-label={VERSION_HISTORY_CONTENT.closePanel}
            onClick={onClose}
            className="inline-flex h-7 w-7 cursor-pointer items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <div className="flex flex-1 flex-col gap-3 overflow-y-auto p-3.5">
          {!hasVersionHistory || isPlanGatedError ? (
            <div
              data-testid="version-history-plan-gate"
              className="flex flex-col gap-3 rounded-lg border border-hairline bg-surface-2 p-3"
            >
              <p className="type-body font-medium text-ink">
                {VERSION_HISTORY_CONTENT.planGatedTitle}
              </p>
              <p className="type-caption text-ink-muted">
                {VERSION_HISTORY_CONTENT.planGatedBody}
              </p>
              <Link
                to="/pricing"
                className="inline-flex h-8 items-center justify-center rounded-md bg-accent px-3 type-caption font-medium text-white transition-colors hover:opacity-90 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
              >
                {VERSION_HISTORY_CONTENT.seePlansButton}
              </Link>
            </div>
          ) : (
            <>
              {canSaveVersion && (
                <form onSubmit={handleSaveSubmit} className="flex flex-col gap-2">
                  <div className="flex items-center gap-2">
                    <Input
                      value={labelInput}
                      onChange={(e) => {
                        setLabelInput(e.target.value);
                        if (labelError !== null) {
                          setLabelError(null);
                        }
                      }}
                      placeholder={VERSION_HISTORY_CONTENT.versionNamePlaceholder}
                      aria-label={VERSION_HISTORY_CONTENT.versionNameLabel}
                      disabled={createMutation.isPending}
                      data-testid="version-name-input"
                    />
                    <Button
                      type="submit"
                      variant="primary"
                      size="sm"
                      disabled={createMutation.isPending}
                      data-testid="save-version-button"
                    >
                      {createMutation.isPending
                        ? VERSION_HISTORY_CONTENT.savingVersionButton
                        : VERSION_HISTORY_CONTENT.saveVersionButton}
                    </Button>
                  </div>
                  {labelError !== null && (
                    <p className="type-caption text-danger" role="alert">
                      {labelError}
                    </p>
                  )}
                </form>
              )}

              {actionError !== null && <ErrorBanner error={actionError} />}

              {versionsQuery.isLoading ? (
                <div
                  className="flex flex-col gap-2"
                  aria-label={VERSION_HISTORY_CONTENT.loadingVersions}
                >
                  <Skeleton className="h-14 w-full rounded-lg" />
                  <Skeleton className="h-14 w-full rounded-lg" />
                  <Skeleton className="h-14 w-full rounded-lg" />
                </div>
              ) : versionsQuery.isError ? (
                <ErrorBanner
                  error={versionsQuery.error}
                  onRetry={() => {
                    void versionsQuery.refetch();
                  }}
                />
              ) : (versionsQuery.data?.length ?? 0) === 0 ? (
                <p className="py-4 text-center type-caption text-ink-muted">
                  {VERSION_HISTORY_CONTENT.emptyVersions}
                </p>
              ) : (
                <ul className="flex flex-col gap-2" data-testid="version-list">
                  {versionsQuery.data?.map((version) => {
                    const displayLabel = resolveVersionDisplayLabel(version);
                    const isPreviewing = previewingVersionId === version.id;
                    return (
                      <li
                        key={version.id}
                        data-testid={`version-row-${version.id}`}
                        className={`flex flex-col gap-2 rounded-lg border p-2.5 transition-colors ${
                          isPreviewing
                            ? "border-accent bg-accent-tint/40"
                            : "border-hairline bg-surface-2/60"
                        }`}
                      >
                        <div className="type-caption font-medium text-ink">
                          {VERSION_HISTORY_CONTENT.rowMeta(
                            displayLabel,
                            formatVersionTime(version.createdAt),
                            version.objectCount,
                          )}
                        </div>
                        <div className="flex items-center gap-1.5">
                          <Button
                            type="button"
                            variant={isPreviewing ? "primary" : "secondary"}
                            size="sm"
                            onClick={() => {
                              if (isPreviewing) {
                                onExitPreview();
                              } else {
                                onPreview(version);
                              }
                            }}
                            data-testid={`preview-version-${version.id}`}
                          >
                            <Eye className="h-3.5 w-3.5" aria-hidden="true" />
                            <span>
                              {isPreviewing
                                ? VERSION_HISTORY_CONTENT.exitPreviewButton
                                : VERSION_HISTORY_CONTENT.previewButton}
                            </span>
                          </Button>
                          {canRestore && (
                            <Button
                              type="button"
                              variant="secondary"
                              size="sm"
                              onClick={() => {
                                setConfirmTarget(version);
                              }}
                              disabled={restoreMutation.isPending}
                              data-testid={`restore-version-${version.id}`}
                            >
                              <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                              <span>{VERSION_HISTORY_CONTENT.restoreButton}</span>
                            </Button>
                          )}
                        </div>
                      </li>
                    );
                  })}
                </ul>
              )}
            </>
          )}
        </div>
      </aside>

      <Dialog
        open={confirmTarget !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen && !restoreMutation.isPending) {
            setConfirmTarget(null);
          }
        }}
        title={
          confirmTarget !== null
            ? VERSION_HISTORY_CONTENT.restoreConfirmTitle(
                resolveVersionDisplayLabel(confirmTarget),
              )
            : ""
        }
      >
        <div className="flex flex-col gap-4">
          <p className="type-body text-ink-muted">{VERSION_HISTORY_CONTENT.restoreConfirmBody}</p>
          <div className="flex justify-end gap-2">
            <Button
              type="button"
              variant="secondary"
              size="sm"
              disabled={restoreMutation.isPending}
              onClick={() => {
                setConfirmTarget(null);
              }}
              data-testid="restore-cancel-button"
            >
              {VERSION_HISTORY_CONTENT.restoreConfirmCancel}
            </Button>
            <Button
              type="button"
              variant="primary"
              size="sm"
              disabled={restoreMutation.isPending}
              onClick={() => {
                if (confirmTarget !== null) {
                  restoreMutation.mutate(confirmTarget.id);
                }
              }}
              data-testid="restore-confirm-button"
            >
              {restoreMutation.isPending
                ? VERSION_HISTORY_CONTENT.restoringSubmit
                : VERSION_HISTORY_CONTENT.restoreConfirmSubmit}
            </Button>
          </div>
        </div>
      </Dialog>
    </>
  );
}
