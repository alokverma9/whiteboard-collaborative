import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Users } from "lucide-react";
import { useState } from "react";
import { ErrorBanner } from "../../components/error-banner";
import { Badge } from "../../components/ui/badge";
import { Button } from "../../components/ui/button";
import { EmptyState } from "../../components/ui/empty-state";
import { Input } from "../../components/ui/input";
import { Skeleton } from "../../components/ui/skeleton";
import { useToast } from "../../components/ui/toast-context";
import { useApi } from "../../lib/api/api-context";
import type { WorkspaceRole } from "../../lib/api/types";
import { BILLING_CONTENT, WORKSPACE_CONTENT } from "../../lib/content/strings";

export function WorkspacesPage() {
  const api = useApi();
  const queryClient = useQueryClient();
  const { pushToast } = useToast();

  const [name, setName] = useState("");
  const [slug, setSlug] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [memberUserId, setMemberUserId] = useState("");
  const [memberRole, setMemberRole] = useState<WorkspaceRole>("member");
  const [auditCursor, setAuditCursor] = useState<string | null>(null);

  const workspacesQuery = useQuery({
    queryKey: ["workspaces"],
    queryFn: ({ signal }) => api.listWorkspaces(signal),
  });

  const activeWorkspaceId =
    selectedId ??
    (workspacesQuery.data !== undefined && workspacesQuery.data.length > 0
      ? (workspacesQuery.data[0]?.id ?? null)
      : null);

  const detailQuery = useQuery({
    queryKey: ["workspace", activeWorkspaceId],
    queryFn: ({ signal }) => {
      if (activeWorkspaceId === null) {
        return Promise.reject(new Error("Workspace not selected"));
      }
      return api.getWorkspace(activeWorkspaceId, signal);
    },
    enabled: activeWorkspaceId !== null,
  });

  const isAdmin = detailQuery.data?.myRole === "admin";

  const auditQuery = useQuery({
    queryKey: ["workspace-audit", activeWorkspaceId, auditCursor],
    queryFn: ({ signal }) => {
      if (activeWorkspaceId === null) {
        return Promise.reject(new Error("Workspace not selected"));
      }
      return api.listAuditLog(activeWorkspaceId, auditCursor, signal);
    },
    enabled: activeWorkspaceId !== null && isAdmin,
  });

  const createMutation = useMutation({
    mutationFn: () => api.createWorkspace(name.trim(), slug.trim()),
    onSuccess: (ws) => {
      setName("");
      setSlug("");
      setSelectedId(ws.id);
      void queryClient.invalidateQueries({ queryKey: ["workspaces"] });
      pushToast({ title: WORKSPACE_CONTENT.createdToast(ws.name), variant: "success" });
    },
  });

  const upsertMemberMutation = useMutation({
    mutationFn: () => {
      if (activeWorkspaceId === null) {
        return Promise.reject(new Error("Workspace not selected"));
      }
      return api.putWorkspaceMember(activeWorkspaceId, memberUserId.trim(), memberRole);
    },
    onSuccess: () => {
      setMemberUserId("");
      void queryClient.invalidateQueries({ queryKey: ["workspace", activeWorkspaceId] });
      void queryClient.invalidateQueries({ queryKey: ["workspace-audit", activeWorkspaceId] });
      pushToast({ title: WORKSPACE_CONTENT.memberSavedToast, variant: "success" });
    },
  });

  const removeMemberMutation = useMutation({
    mutationFn: (userId: string) => {
      if (activeWorkspaceId === null) {
        return Promise.reject(new Error("Workspace not selected"));
      }
      return api.deleteWorkspaceMember(activeWorkspaceId, userId);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: ["workspace", activeWorkspaceId] });
      void queryClient.invalidateQueries({ queryKey: ["workspace-audit", activeWorkspaceId] });
      pushToast({ title: WORKSPACE_CONTENT.memberRemovedToast, variant: "success" });
    },
  });

  const checkoutMutation = useMutation({
    mutationFn: (workspaceId: string) =>
      api.createCheckoutSession({
        plan: "team",
        subject: { type: "workspace", id: workspaceId },
      }),
    onSuccess: (res) => {
      window.location.assign(res.url);
    },
    onError: () => {
      pushToast({ title: BILLING_CONTENT.checkoutError, variant: "error" });
    },
  });

  const portalMutation = useMutation({
    mutationFn: (workspaceId: string) =>
      api.createPortalSession({ type: "workspace", id: workspaceId }),
    onSuccess: (res) => {
      window.location.assign(res.url);
    },
    onError: () => {
      pushToast({ title: BILLING_CONTENT.portalError, variant: "error" });
    },
  });

  return (
    <div className="mx-auto max-w-[1280px] px-4 py-8 sm:px-6">
      <header className="max-w-2xl">
        <h1 className="type-h1 text-ink">{WORKSPACE_CONTENT.pageTitle}</h1>
        <p className="mt-2 type-body text-ink-muted">{WORKSPACE_CONTENT.pageSubtitle}</p>
      </header>

      <div className="mt-8 grid grid-cols-1 gap-6 lg:grid-cols-3">
        <section className="space-y-6">
          <form
            className="space-y-4 rounded-lg border border-hairline bg-surface-1 p-5"
            onSubmit={(e) => {
              e.preventDefault();
              if (name.trim() && slug.trim()) {
                createMutation.mutate();
              }
            }}
          >
            <h2 className="type-h3 text-ink">{WORKSPACE_CONTENT.createHeading}</h2>
            <Input
              label={WORKSPACE_CONTENT.nameLabel}
              placeholder={WORKSPACE_CONTENT.namePlaceholder}
              value={name}
              onChange={(e) => {
                setName(e.target.value);
              }}
              required
            />
            <Input
              label={WORKSPACE_CONTENT.slugLabel}
              placeholder={WORKSPACE_CONTENT.slugPlaceholder}
              value={slug}
              onChange={(e) => {
                setSlug(e.target.value);
              }}
              required
            />
            {createMutation.isError && <ErrorBanner error={createMutation.error} />}
            <Button type="submit" disabled={createMutation.isPending} className="w-full">
              {createMutation.isPending
                ? WORKSPACE_CONTENT.creatingButton
                : WORKSPACE_CONTENT.createButton}
            </Button>
          </form>

          {workspacesQuery.isLoading && <Skeleton className="h-32 w-full" />}
          {workspacesQuery.isError && (
            <ErrorBanner
              error={workspacesQuery.error}
              onRetry={() => {
                void workspacesQuery.refetch();
              }}
            />
          )}
          {workspacesQuery.data !== undefined && workspacesQuery.data.length === 0 && (
            <EmptyState
              icon={<Users className="h-5 w-5" aria-hidden="true" />}
              title={WORKSPACE_CONTENT.emptyTitle}
              description={WORKSPACE_CONTENT.emptyBody}
            />
          )}
          {workspacesQuery.data !== undefined && workspacesQuery.data.length > 0 && (
            <ul className="space-y-2">
              {workspacesQuery.data.map((ws) => {
                const isSelected = ws.id === activeWorkspaceId;
                return (
                  <li key={ws.id}>
                    <button
                      type="button"
                      onClick={() => {
                        setSelectedId(ws.id);
                        setAuditCursor(null);
                      }}
                      className={`w-full rounded-lg border p-4 text-left transition-colors ${
                        isSelected
                          ? "border-accent bg-surface-2"
                          : "border-hairline bg-surface-1 hover:bg-surface-2"
                      }`}
                    >
                      <div className="flex items-center justify-between gap-2">
                        <span className="type-body font-medium text-ink">{ws.name}</span>
                        <Badge>{ws.plan}</Badge>
                      </div>
                      <p className="mt-1 type-caption text-ink-muted">/{ws.slug}</p>
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </section>

        <section className="space-y-6 lg:col-span-2">
          {detailQuery.data !== undefined && (
            <>
              <div className="rounded-lg border border-hairline bg-surface-1 p-6">
                <div className="flex flex-wrap items-center justify-between gap-4">
                  <div>
                    <h2 className="type-h2 text-ink">{detailQuery.data.name}</h2>
                    <p className="mt-1 type-caption text-ink-muted">
                      /{detailQuery.data.slug} · {detailQuery.data.plan}
                    </p>
                  </div>
                  {isAdmin && (
                    <div className="flex items-center gap-2">
                      {detailQuery.data.plan === "free" ? (
                        <Button
                          onClick={() => {
                            checkoutMutation.mutate(detailQuery.data.id);
                          }}
                          disabled={checkoutMutation.isPending}
                        >
                          {checkoutMutation.isPending
                            ? BILLING_CONTENT.openingCheckout
                            : WORKSPACE_CONTENT.upgradeTeamButton}
                        </Button>
                      ) : (
                        <Button
                          variant="secondary"
                          onClick={() => {
                            portalMutation.mutate(detailQuery.data.id);
                          }}
                          disabled={portalMutation.isPending}
                        >
                          {portalMutation.isPending
                            ? BILLING_CONTENT.openingPortal
                            : WORKSPACE_CONTENT.manageBillingButton}
                        </Button>
                      )}
                    </div>
                  )}
                </div>

                <h3 className="mt-6 type-h3 text-ink">{WORKSPACE_CONTENT.membersHeading}</h3>
                <ul className="mt-3 divide-y divide-hairline">
                  {detailQuery.data.members.map((member) => (
                    <li
                      key={member.userId}
                      className="flex items-center justify-between gap-3 py-3"
                    >
                      <div>
                        <p className="type-body text-ink">{member.displayName}</p>
                        <p className="type-caption text-ink-subtle">{member.userId}</p>
                      </div>
                      <div className="flex items-center gap-2">
                        <Badge>{member.role}</Badge>
                        {isAdmin && member.userId !== detailQuery.data.ownerId && (
                          <Button
                            variant="ghost"
                            size="sm"
                            onClick={() => {
                              removeMemberMutation.mutate(member.userId);
                            }}
                            disabled={removeMemberMutation.isPending}
                          >
                            {WORKSPACE_CONTENT.removeMemberButton}
                          </Button>
                        )}
                      </div>
                    </li>
                  ))}
                </ul>

                {isAdmin && (
                  <form
                    className="mt-6 space-y-3 border-t border-hairline pt-5"
                    onSubmit={(e) => {
                      e.preventDefault();
                      if (memberUserId.trim()) {
                        upsertMemberMutation.mutate();
                      }
                    }}
                  >
                    <h4 className="type-body font-medium text-ink">
                      {WORKSPACE_CONTENT.addMemberHeading}
                    </h4>
                    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
                      <div className="sm:col-span-2">
                        <Input
                          label={WORKSPACE_CONTENT.userIdLabel}
                          placeholder={WORKSPACE_CONTENT.userIdPlaceholder}
                          value={memberUserId}
                          onChange={(e) => {
                            setMemberUserId(e.target.value);
                          }}
                          required
                        />
                      </div>
                      <label className="flex flex-col gap-1.5 type-caption text-ink-muted">
                        <span>{WORKSPACE_CONTENT.roleLabel}</span>
                        <select
                          value={memberRole}
                          onChange={(e) => {
                            setMemberRole(e.target.value as WorkspaceRole);
                          }}
                          className="h-9 rounded-md border border-hairline bg-surface-2 px-3 type-body text-ink"
                        >
                          <option value="member">{WORKSPACE_CONTENT.roles.member}</option>
                          <option value="admin">{WORKSPACE_CONTENT.roles.admin}</option>
                        </select>
                      </label>
                    </div>
                    {upsertMemberMutation.isError && (
                      <ErrorBanner error={upsertMemberMutation.error} />
                    )}
                    <Button type="submit" disabled={upsertMemberMutation.isPending}>
                      {WORKSPACE_CONTENT.addMemberButton}
                    </Button>
                  </form>
                )}
              </div>

              {isAdmin && (
                <div className="rounded-lg border border-hairline bg-surface-1 p-6">
                  <h3 className="type-h3 text-ink">{WORKSPACE_CONTENT.auditHeading}</h3>
                  {auditQuery.isLoading && <Skeleton className="mt-3 h-24 w-full" />}
                  {auditQuery.isError && <ErrorBanner error={auditQuery.error} />}
                  {auditQuery.data !== undefined && auditQuery.data.items.length === 0 && (
                    <p className="mt-3 type-body text-ink-muted">{WORKSPACE_CONTENT.auditEmpty}</p>
                  )}
                  {auditQuery.data !== undefined && auditQuery.data.items.length > 0 && (
                    <>
                      <ul className="mt-3 divide-y divide-hairline">
                        {auditQuery.data.items.map((entry) => (
                          <li
                            key={entry.id}
                            className="flex items-center justify-between gap-4 py-2.5"
                          >
                            <div>
                              <p className="type-body text-ink">{entry.action}</p>
                              <p className="type-caption text-ink-muted">
                                {entry.actorDisplayName ?? WORKSPACE_CONTENT.auditActorFallback}
                              </p>
                            </div>
                            <time className="type-caption text-ink-subtle">{entry.createdAt}</time>
                          </li>
                        ))}
                      </ul>
                      {auditQuery.data.nextCursor !== null && (
                        <Button
                          variant="secondary"
                          size="sm"
                          className="mt-4"
                          onClick={() => {
                            setAuditCursor(auditQuery.data.nextCursor);
                          }}
                        >
                          {WORKSPACE_CONTENT.auditLoadMore}
                        </Button>
                      )}
                    </>
                  )}
                </div>
              )}
            </>
          )}
        </section>
      </div>
    </div>
  );
}
