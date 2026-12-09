import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ToastProvider } from "../../components/ui/toast";
import { ApiContext } from "../../lib/api/api-context";
import type { ApiClient } from "../../lib/api/client";
import type { BoardVersion } from "../../lib/api/types";
import { VersionHistoryPanel } from "./version-history-panel";

function makeApi(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getPlans: () => Promise.resolve({ plans: [] }),
    getMe: () => Promise.reject(new Error("unused")),
    listBoards: () => Promise.reject(new Error("unused")),
    getBoard: () => Promise.reject(new Error("unused")),
    createBoard: () => Promise.reject(new Error("unused")),
    renameBoard: () => Promise.reject(new Error("unused")),
    deleteBoard: () => Promise.reject(new Error("unused")),
    listMembers: () => Promise.reject(new Error("unused")),
    updateMemberRole: () => Promise.reject(new Error("unused")),
    removeMember: () => Promise.reject(new Error("unused")),
    listShareLinks: () => Promise.reject(new Error("unused")),
    createShareLink: () => Promise.reject(new Error("unused")),
    revokeShareLink: () => Promise.reject(new Error("unused")),
    redeemShareLink: () => Promise.reject(new Error("unused")),
    createWsTicket: () => Promise.reject(new Error("unused")),
    listVersions: () => Promise.resolve([]),
    createVersion: () => Promise.reject(new Error("unused")),
    getVersionSnapshot: () => Promise.reject(new Error("unused")),
    restoreVersion: () => Promise.reject(new Error("unused")),
    exportBoard: () => Promise.reject(new Error("unused")),
    listWorkspaces: () => Promise.reject(new Error("unused")),
    createWorkspace: () => Promise.reject(new Error("unused")),
    getWorkspace: () => Promise.reject(new Error("unused")),
    putWorkspaceMember: () => Promise.reject(new Error("unused")),
    deleteWorkspaceMember: () => Promise.reject(new Error("unused")),
    listAuditLog: () => Promise.reject(new Error("unused")),
    createCheckoutSession: () => Promise.reject(new Error("unused")),
    createPortalSession: () => Promise.reject(new Error("unused")),
    ...overrides,
  };
}

function renderPanel(
  props: Partial<React.ComponentProps<typeof VersionHistoryPanel>> = {},
  api: ApiClient = makeApi(),
) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return render(
    <MemoryRouter>
      <QueryClientProvider client={queryClient}>
        <ApiContext.Provider value={api}>
          <ToastProvider>
            <VersionHistoryPanel
              open={true}
              boardId="11111111-1111-4111-8111-111111111111"
              myRole="owner"
              hasVersionHistory={true}
              previewingVersionId={null}
              onPreview={vi.fn()}
              onExitPreview={vi.fn()}
              onClose={vi.fn()}
              {...props}
            />
          </ToastProvider>
        </ApiContext.Provider>
      </QueryClientProvider>
    </MemoryRouter>,
  );
}

describe("VersionHistoryPanel", () => {
  afterEach(() => {
    cleanup();
  });

  it("shows plan gate upgrade prompt when version history is disabled", () => {
    renderPanel({ hasVersionHistory: false });
    expect(screen.getByTestId("version-history-plan-gate")).toBeVisible();
    expect(screen.getByRole("link", { name: "See plans" })).toHaveAttribute("href", "/pricing");
  });

  it("creates a named version, previews, and confirms restore", async () => {
    const user = userEvent.setup();
    const initial: BoardVersion[] = [
      {
        id: "22222222-2222-4222-8222-222222222222",
        kind: "auto",
        label: null,
        createdAt: "2026-12-08T10:00:00Z",
        createdBy: null,
        objectCount: 3,
      },
    ];
    const created: BoardVersion = {
      id: "33333333-3333-4333-8333-333333333333",
      kind: "manual",
      label: "Release v1",
      createdAt: "2026-12-08T10:05:00Z",
      createdBy: "44444444-4444-4444-8444-444444444444",
      objectCount: 5,
    };

    const listVersions = vi.fn().mockResolvedValueOnce(initial).mockResolvedValueOnce([created, ...initial]);
    const createVersion = vi.fn().mockResolvedValue(created);
    const restoreVersion = vi.fn().mockResolvedValue({
      restoredVersionId: created.id,
      preRestoreVersionId: "55555555-5555-4555-8555-555555555555",
    });
    const onPreview = vi.fn();

    renderPanel(
      { onPreview },
      makeApi({ listVersions, createVersion, restoreVersion }),
    );

    expect(await screen.findByText(/Auto checkpoint · .* · 3 objects/)).toBeVisible();

    await user.type(screen.getByTestId("version-name-input"), "Release v1");
    await user.click(screen.getByTestId("save-version-button"));

    await waitFor(() => {
      expect(createVersion).toHaveBeenCalledWith(
        "11111111-1111-4111-8111-111111111111",
        "Release v1",
      );
    });
    expect(await screen.findByText(/Release v1 · .* · 5 objects/)).toBeVisible();

    await user.click(screen.getByTestId(`preview-version-${created.id}`));
    expect(onPreview).toHaveBeenCalledWith(created);

    await user.click(screen.getByTestId(`restore-version-${created.id}`));
    expect(screen.getByText('Restore "Release v1"?')).toBeVisible();
    await user.click(screen.getByTestId("restore-confirm-button"));

    await waitFor(() => {
      expect(restoreVersion).toHaveBeenCalledWith(
        "11111111-1111-4111-8111-111111111111",
        created.id,
      );
    });
  });

  it("hides save form for viewers and restore button for editors", async () => {
    const versionId = "22222222-2222-4222-8222-222222222222";
    const versions: BoardVersion[] = [
      {
        id: versionId,
        kind: "manual",
        label: "Checkpoint",
        createdAt: "2026-12-08T10:00:00Z",
        createdBy: null,
        objectCount: 2,
      },
    ];

    renderPanel(
      { myRole: "editor" },
      makeApi({ listVersions: () => Promise.resolve(versions) }),
    );
    expect(await screen.findByTestId("version-name-input")).toBeVisible();
    expect(screen.queryByTestId(`restore-version-${versionId}`)).toBeNull();

    cleanup();

    renderPanel(
      { myRole: "viewer" },
      makeApi({ listVersions: () => Promise.resolve(versions) }),
    );
    expect(await screen.findByText(/Checkpoint · .* · 2 objects/)).toBeVisible();
    expect(screen.queryByTestId("version-name-input")).toBeNull();
    expect(screen.queryByTestId(`restore-version-${versionId}`)).toBeNull();
  });
});
