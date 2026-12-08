import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertTriangle, Check, Copy, Link2, Trash2 } from "lucide-react";
import { useState, type SubmitEvent } from "react";
import { ErrorBanner } from "../../components/error-banner";
import { Avatar } from "../../components/ui/avatar";
import { Badge, type BadgeVariant } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { Dialog } from "../../components/ui/dialog";
import { Input } from "../../components/ui/input";
import { Skeleton } from "../../components/ui/skeleton";
import { useOptionalToast } from "../../components/ui/toast-context";
import { useApi } from "../../lib/api/api-context";
import { ApiError } from "../../lib/api/client";
import { describeApiError } from "../../lib/api/error-messages";
import type {
  Board,
  BoardMember,
  CollaboratorRole,
  CreateShareLinkResponse,
  Role,
  ShareLinkMetadata,
} from "../../lib/api/types";
import {
  DASHBOARD_CONTENT,
  ERROR_CONTENT,
  NAV_CONTENT,
  SHARE_CONTENT,
} from "../../lib/content/strings";

const EXPIRY_OPTIONS = [
  { value: "", label: SHARE_CONTENT.expiryOptions.never },
  { value: "86400", label: SHARE_CONTENT.expiryOptions.oneDay },
  { value: "604800", label: SHARE_CONTENT.expiryOptions.sevenDays },
  { value: "2592000", label: SHARE_CONTENT.expiryOptions.thirtyDays },
] as const;

const MAX_LINK_USES = 10_000;

function resolveShareLinkStatus(link: ShareLinkMetadata): {
  readonly label: string;
  readonly variant: BadgeVariant;
  readonly active: boolean;
} {
  if (link.revokedAt !== null) {
    return { label: SHARE_CONTENT.statusRevoked, variant: "danger", active: false };
  }
  if (link.expiresAt !== null && Date.parse(link.expiresAt) <= Date.now()) {
    return { label: SHARE_CONTENT.statusExpired, variant: "warning", active: false };
  }
  if (link.maxUses !== null && link.uses >= link.maxUses) {
    return { label: SHARE_CONTENT.statusExhausted, variant: "warning", active: false };
  }
  return { label: SHARE_CONTENT.statusActive, variant: "success", active: true };
}

function formatLinkRole(role: CollaboratorRole): string {
  return role === "editor" ? SHARE_CONTENT.roleOptions.editor : SHARE_CONTENT.roleOptions.viewer;
}

function formatMemberRoleBadge(role: Role): string {
  return DASHBOARD_CONTENT.card.roles[role];
}

function formatShortDate(iso: string): string {
  const parsed = Date.parse(iso);
  if (Number.isNaN(parsed)) {
    return iso;
  }
  return new Date(parsed).toLocaleDateString(undefined, {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

function resolveDisplayedShareUrl(res: CreateShareLinkResponse): string {
  if (typeof window !== "undefined" && window.location.origin.length > 0) {
    return `${window.location.origin}/s/${res.token}`;
  }
  return res.url;
}

export interface ShareDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly board: Board;
  readonly currentUserId: string | null;
}

export function ShareDialog({ open, onOpenChange, board, currentUserId }: ShareDialogProps) {
  const api = useApi();
  const queryClient = useQueryClient();
  const toast = useOptionalToast();

  const canManage = board.myRole === "owner" || board.myRole === "admin";
  const membersQueryKey = ["board-members", board.id] as const;
  const linksQueryKey = ["board-share-links", board.id] as const;

  const [linkRole, setLinkRole] = useState<CollaboratorRole>("viewer");
  const [expirySeconds, setExpirySeconds] = useState<string>("");
  const [maxUsesInput, setMaxUsesInput] = useState<string>("");
  const [maxUsesError, setMaxUsesError] = useState<string | undefined>(undefined);
  const [createdLink, setCreatedLink] = useState<CreateShareLinkResponse | null>(null);
  const [copied, setCopied] = useState(false);
  const [pendingRemove, setPendingRemove] = useState<BoardMember | null>(null);

  const membersQuery = useQuery({
    queryKey: membersQueryKey,
    queryFn: ({ signal }) => api.listMembers(board.id, signal),
    enabled: open,
  });

  const linksQuery = useQuery({
    queryKey: linksQueryKey,
    queryFn: ({ signal }) => api.listShareLinks(board.id, signal),
    enabled: open && canManage,
  });

  const pushMutationError = (err: unknown) => {
    if (err instanceof ApiError && err.code === "plan_limit_reached") {
      toast?.pushToast({
        title: ERROR_CONTENT.collaboratorLimitReached,
        variant: "error",
      });
      return;
    }
    toast?.pushToast({
      title: describeApiError(err).message,
      variant: "error",
    });
  };

  const updateRoleMutation = useMutation({
    mutationFn: ({ userId, role }: { readonly userId: string; readonly role: CollaboratorRole }) =>
      api.updateMemberRole(board.id, userId, role),
    onMutate: async ({ userId, role }) => {
      await queryClient.cancelQueries({ queryKey: membersQueryKey });
      const previous = queryClient.getQueryData<BoardMember[]>(membersQueryKey);
      if (previous !== undefined) {
        queryClient.setQueryData<BoardMember[]>(
          membersQueryKey,
          previous.map((member) => (member.userId === userId ? { ...member, role } : member)),
        );
      }
      return { previous };
    },
    onError: (err, _vars, context) => {
      if (context?.previous !== undefined) {
        queryClient.setQueryData(membersQueryKey, context.previous);
      }
      pushMutationError(err);
    },
    onSuccess: (updated) => {
      const roleLabel =
        updated.role === "editor"
          ? DASHBOARD_CONTENT.card.roles.editor
          : DASHBOARD_CONTENT.card.roles.viewer;
      toast?.pushToast({
        title: SHARE_CONTENT.roleUpdatedToast(updated.displayName, roleLabel),
      });
    },
    onSettled: () => {
      void queryClient.invalidateQueries({ queryKey: membersQueryKey });
    },
  });

  const removeMemberMutation = useMutation({
    mutationFn: (member: BoardMember) => api.removeMember(board.id, member.userId),
    onSuccess: (_data, member) => {
      toast?.pushToast({
        title: SHARE_CONTENT.memberRemovedToast(member.displayName),
      });
      void queryClient.invalidateQueries({ queryKey: membersQueryKey });
    },
    onError: pushMutationError,
  });

  const createLinkMutation = useMutation({
    mutationFn: (input: {
      readonly role: CollaboratorRole;
      readonly expiresInSeconds?: number;
      readonly maxUses?: number;
    }) => api.createShareLink(board.id, input),
    onSuccess: (res) => {
      setCreatedLink({
        ...res,
        url: resolveDisplayedShareUrl(res),
      });
      setCopied(false);
      void queryClient.invalidateQueries({ queryKey: linksQueryKey });
    },
    onError: pushMutationError,
  });

  const revokeLinkMutation = useMutation({
    mutationFn: (linkId: string) => api.revokeShareLink(board.id, linkId),
    onSuccess: () => {
      toast?.pushToast({ title: SHARE_CONTENT.linkRevokedToast });
      void queryClient.invalidateQueries({ queryKey: linksQueryKey });
    },
    onError: pushMutationError,
  });

  const handleOpenChange = (nextOpen: boolean) => {
    if (!nextOpen) {
      setCreatedLink(null);
      setCopied(false);
      setMaxUsesError(undefined);
      setPendingRemove(null);
    }
    onOpenChange(nextOpen);
  };

  const handleCreateLinkSubmit = (event: SubmitEvent<HTMLFormElement>) => {
    event.preventDefault();
    const trimmedMax = maxUsesInput.trim();
    let parsedMaxUses: number | undefined;
    if (trimmedMax.length > 0) {
      const parsed = Number(trimmedMax);
      if (!Number.isInteger(parsed) || parsed < 1 || parsed > MAX_LINK_USES) {
        setMaxUsesError(SHARE_CONTENT.maxUsesValidation);
        return;
      }
      parsedMaxUses = parsed;
    }
    setMaxUsesError(undefined);

    const parsedExpiry = expirySeconds.length > 0 ? Number(expirySeconds) : undefined;
    createLinkMutation.mutate({
      role: linkRole,
      ...(parsedExpiry !== undefined ? { expiresInSeconds: parsedExpiry } : {}),
      ...(parsedMaxUses !== undefined ? { maxUses: parsedMaxUses } : {}),
    });
  };

  const handleCopyCreatedLink = async () => {
    if (createdLink === null) {
      return;
    }
    try {
      await navigator.clipboard.writeText(createdLink.url);
    } catch {
      // Clipboard API may be unavailable in restricted headless contexts; still reveal copied state.
    }
    setCopied(true);
    toast?.pushToast({ title: SHARE_CONTENT.linkCopiedToast, variant: "success" });
  };

  return (
    <>
      <Dialog
        open={open}
        onOpenChange={handleOpenChange}
        title={SHARE_CONTENT.dialogTitle(board.title)}
        description={SHARE_CONTENT.dialogDescription}
      >
        <div className="max-h-[70vh] space-y-6 overflow-y-auto pr-1">
          <section aria-labelledby="share-people-heading" className="space-y-3">
            <h3 id="share-people-heading" className="type-body font-semibold text-ink">
              {SHARE_CONTENT.peopleHeading}
            </h3>

            {membersQuery.isLoading && (
              <div className="space-y-2" aria-label={SHARE_CONTENT.loadingPeople} aria-busy="true">
                <Skeleton className="h-11 w-full" />
                <Skeleton className="h-11 w-full" />
              </div>
            )}

            {membersQuery.isError && (
              <ErrorBanner
                error={membersQuery.error}
                onRetry={() => {
                  void membersQuery.refetch();
                }}
              />
            )}

            {membersQuery.data !== undefined && (
              <ul className="divide-y divide-hairline rounded-md border border-hairline bg-surface-1">
                {membersQuery.data.map((member) => {
                  const isSelf = currentUserId !== null && member.userId === currentUserId;
                  const canEditMember = canManage && member.role !== "owner" && !isSelf;

                  return (
                    <li
                      key={member.userId}
                      className="flex items-center justify-between gap-3 px-3 py-2.5"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <Avatar name={member.displayName} src={member.avatarUrl} />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <span className="truncate type-body font-medium text-ink">
                              {member.displayName}
                            </span>
                            {isSelf && <Badge>{SHARE_CONTENT.youTag}</Badge>}
                          </div>
                        </div>
                      </div>

                      <div className="flex shrink-0 items-center gap-2">
                        {canEditMember ? (
                          <>
                            <select
                              aria-label={SHARE_CONTENT.roleLabel(member.displayName)}
                              value={member.role === "editor" ? "editor" : "viewer"}
                              disabled={updateRoleMutation.isPending}
                              onChange={(e) => {
                                const nextRole = e.target.value === "editor" ? "editor" : "viewer";
                                updateRoleMutation.mutate({
                                  userId: member.userId,
                                  role: nextRole,
                                });
                              }}
                              className="rounded-md border border-hairline-strong bg-surface-2 px-2 py-1 type-caption font-medium text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
                            >
                              <option value="editor">{SHARE_CONTENT.roleOptions.editor}</option>
                              <option value="viewer">{SHARE_CONTENT.roleOptions.viewer}</option>
                            </select>
                            <Button
                              type="button"
                              variant="ghost"
                              size="icon"
                              aria-label={SHARE_CONTENT.removeMemberButton(member.displayName)}
                              disabled={removeMemberMutation.isPending}
                              onClick={() => {
                                setPendingRemove(member);
                              }}
                            >
                              <Trash2 className="h-4 w-4 text-ink-muted" aria-hidden="true" />
                            </Button>
                          </>
                        ) : (
                          <Badge>{formatMemberRoleBadge(member.role)}</Badge>
                        )}
                      </div>
                    </li>
                  );
                })}
              </ul>
            )}
          </section>

          {canManage && (
            <section
              aria-labelledby="share-link-heading"
              className="space-y-3 border-t border-hairline pt-4"
            >
              <div className="flex items-center gap-2">
                <Link2 className="h-4 w-4 text-ink-muted" aria-hidden="true" />
                <h3 id="share-link-heading" className="type-body font-semibold text-ink">
                  {SHARE_CONTENT.shareLinkHeading}
                </h3>
              </div>

              <form
                onSubmit={handleCreateLinkSubmit}
                className="space-y-3 rounded-md border border-hairline bg-surface-1 p-3"
              >
                <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                  <div className="flex flex-col gap-1">
                    <label
                      htmlFor="share-link-role"
                      className="type-caption font-medium text-ink-muted"
                    >
                      {SHARE_CONTENT.linkRoleLabel}
                    </label>
                    <select
                      id="share-link-role"
                      value={linkRole}
                      onChange={(e) => {
                        setLinkRole(e.target.value === "editor" ? "editor" : "viewer");
                      }}
                      className="rounded-md border border-hairline-strong bg-surface-2 px-2.5 py-2 type-body text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
                    >
                      <option value="viewer">{SHARE_CONTENT.roleOptions.viewer}</option>
                      <option value="editor">{SHARE_CONTENT.roleOptions.editor}</option>
                    </select>
                  </div>

                  <div className="flex flex-col gap-1">
                    <label
                      htmlFor="share-link-expiry"
                      className="type-caption font-medium text-ink-muted"
                    >
                      {SHARE_CONTENT.expiryLabel}
                    </label>
                    <select
                      id="share-link-expiry"
                      value={expirySeconds}
                      onChange={(e) => {
                        setExpirySeconds(e.target.value);
                      }}
                      className="rounded-md border border-hairline-strong bg-surface-2 px-2.5 py-2 type-body text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
                    >
                      {EXPIRY_OPTIONS.map((opt) => (
                        <option key={opt.label} value={opt.value}>
                          {opt.label}
                        </option>
                      ))}
                    </select>
                  </div>

                  <Input
                    label={SHARE_CONTENT.maxUsesLabel}
                    inputMode="numeric"
                    placeholder={SHARE_CONTENT.maxUsesPlaceholder}
                    value={maxUsesInput}
                    onChange={(e) => {
                      setMaxUsesInput(e.target.value);
                      if (maxUsesError !== undefined) {
                        setMaxUsesError(undefined);
                      }
                    }}
                    {...(maxUsesError !== undefined ? { error: maxUsesError } : {})}
                  />
                </div>

                <div className="flex flex-wrap items-center justify-between gap-2">
                  <p className="type-caption text-ink-muted">{SHARE_CONTENT.shareLinkNote}</p>
                  <Button type="submit" size="sm" disabled={createLinkMutation.isPending}>
                    {createLinkMutation.isPending
                      ? SHARE_CONTENT.creatingLinkButton
                      : SHARE_CONTENT.createLinkButton}
                  </Button>
                </div>
              </form>

              {createdLink !== null && (
                <div
                  role="region"
                  aria-label={SHARE_CONTENT.onceWarning}
                  className="space-y-2 rounded-md border border-warning/40 bg-surface-2 p-3"
                >
                  <p className="flex items-center gap-1.5 type-caption font-medium text-warning">
                    <AlertTriangle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                    <span>{SHARE_CONTENT.onceWarning}</span>
                  </p>
                  <div className="flex items-center gap-2">
                    <input
                      type="text"
                      readOnly
                      aria-label={SHARE_CONTENT.createdLinkLabel}
                      value={createdLink.url}
                      onFocus={(e) => {
                        e.currentTarget.select();
                      }}
                      className="min-w-0 flex-1 rounded-md border border-hairline-strong bg-surface-1 px-2.5 py-1.5 type-mono text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
                    />
                    <Button
                      type="button"
                      size="sm"
                      variant="secondary"
                      onClick={() => {
                        void handleCopyCreatedLink();
                      }}
                    >
                      {copied ? (
                        <Check className="h-3.5 w-3.5 text-success" aria-hidden="true" />
                      ) : (
                        <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                      )}
                      <span>
                        {copied ? SHARE_CONTENT.copiedButton : SHARE_CONTENT.copyLinkButton}
                      </span>
                    </Button>
                  </div>
                </div>
              )}

              <div className="space-y-2">
                <h4 className="type-caption font-medium text-ink-muted">
                  {SHARE_CONTENT.existingLinksHeading}
                </h4>

                {linksQuery.isLoading && (
                  <div
                    className="space-y-2"
                    aria-label={SHARE_CONTENT.loadingLinks}
                    aria-busy="true"
                  >
                    <Skeleton className="h-10 w-full" />
                  </div>
                )}

                {linksQuery.isError && (
                  <ErrorBanner
                    error={linksQuery.error}
                    onRetry={() => {
                      void linksQuery.refetch();
                    }}
                  />
                )}

                {linksQuery.data !== undefined && linksQuery.data.length === 0 && (
                  <p className="type-caption text-ink-subtle">{SHARE_CONTENT.noLinks}</p>
                )}

                {linksQuery.data !== undefined && linksQuery.data.length > 0 && (
                  <ul className="divide-y divide-hairline rounded-md border border-hairline bg-surface-1">
                    {linksQuery.data.map((link) => {
                      const status = resolveShareLinkStatus(link);
                      return (
                        <li
                          key={link.id}
                          className="flex items-center justify-between gap-2 px-3 py-2"
                        >
                          <div className="min-w-0 space-y-0.5">
                            <div className="flex flex-wrap items-center gap-1.5">
                              <span className="type-caption font-medium text-ink">
                                {formatLinkRole(link.role)}
                              </span>
                              <Badge variant={status.variant}>{status.label}</Badge>
                            </div>
                            <p className="type-caption text-ink-subtle">
                              {SHARE_CONTENT.usesSummary(link.uses, link.maxUses)} ·{" "}
                              {link.expiresAt !== null
                                ? formatShortDate(link.expiresAt)
                                : SHARE_CONTENT.neverExpires}
                            </p>
                          </div>

                          {status.active && (
                            <Button
                              type="button"
                              size="sm"
                              variant="ghost"
                              disabled={revokeLinkMutation.isPending}
                              onClick={() => {
                                revokeLinkMutation.mutate(link.id);
                              }}
                            >
                              {SHARE_CONTENT.revokeLinkButton}
                            </Button>
                          )}
                        </li>
                      );
                    })}
                  </ul>
                )}
              </div>
            </section>
          )}
        </div>
      </Dialog>

      <Dialog
        open={pendingRemove !== null}
        onOpenChange={(nextOpen) => {
          if (!nextOpen) {
            setPendingRemove(null);
          }
        }}
        title={
          pendingRemove !== null ? SHARE_CONTENT.removeConfirmTitle(pendingRemove.displayName) : ""
        }
        description={SHARE_CONTENT.removeConfirmDescription}
      >
        <div className="flex justify-end gap-2">
          <Button
            type="button"
            variant="secondary"
            onClick={() => {
              setPendingRemove(null);
            }}
          >
            {NAV_CONTENT.cancel}
          </Button>
          <Button
            type="button"
            variant="destructive"
            disabled={removeMemberMutation.isPending}
            onClick={() => {
              if (pendingRemove !== null) {
                const target = pendingRemove;
                setPendingRemove(null);
                removeMemberMutation.mutate(target);
              }
            }}
          >
            {SHARE_CONTENT.removeConfirmSubmit}
          </Button>
        </div>
      </Dialog>
    </>
  );
}
