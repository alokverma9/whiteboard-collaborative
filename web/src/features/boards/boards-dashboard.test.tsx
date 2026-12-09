import { QueryClient } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { MemoryRouter } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { AppProviders } from "../../app/app";
import { ApiError, type ApiClient } from "../../lib/api/client";
import type { Board, MeResponse } from "../../lib/api/types";
import type { AuthSession } from "../../lib/auth/auth-context";
import { DASHBOARD_CONTENT, ERROR_CONTENT, NAV_CONTENT } from "../../lib/content/strings";
import { BoardsDashboard } from "./boards-dashboard";

const SIGNED_IN_SESSION: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: true,
  userId: "01930000-0000-7000-8000-000000000001",
  displayName: "Ada Lovelace",
  avatarUrl: null,
  getToken: () => Promise.resolve("jwt-token"),
  signOut: () => Promise.resolve(undefined),
};

const SAMPLE_BOARD_OWNED: Board = {
  id: "01930000-0000-7000-8000-000000000010",
  title: "Architecture sketch",
  visibility: "private",
  ownerId: "01930000-0000-7000-8000-000000000001",
  workspaceId: null,
  myRole: "owner",
  objectCount: 4,
  updatedAt: new Date(Date.now() - 120_000).toISOString(),
  createdAt: new Date(Date.now() - 3_600_000).toISOString(),
};

const SAMPLE_BOARD_SHARED: Board = {
  id: "01930000-0000-7000-8000-000000000011",
  title: "Design review",
  visibility: "private",
  ownerId: "01930000-0000-7000-8000-000000000002",
  workspaceId: null,
  myRole: "viewer",
  objectCount: 12,
  updatedAt: new Date(Date.now() - 3_600_000).toISOString(),
  createdAt: new Date(Date.now() - 7_200_000).toISOString(),
};

const SAMPLE_ME: MeResponse = {
  id: "01930000-0000-7000-8000-000000000001",
  displayName: "Ada Lovelace",
  avatarUrl: null,
  plan: "free",
  boardCount: 1,
  limits: {
    tier: "free",
    maxBoards: 3,
    maxCollaboratorsPerBoard: 3,
    maxObjectsPerBoard: 2000,
    maxDocBytes: 2 * 1024 * 1024,
    exportFormats: ["png", "svg"],
    versionHistoryDays: null,
    workspacesEnabled: false,
    configurable: false,
  },
};

function renderDashboard(apiOverrides: Partial<ApiClient>, deleteGraceMs = 5000) {
  const api: ApiClient = {
    getPlans: () => Promise.resolve({ plans: [] }),
    getMe: () => Promise.resolve(SAMPLE_ME),
    listBoards: () =>
      Promise.resolve({ items: [SAMPLE_BOARD_OWNED, SAMPLE_BOARD_SHARED], nextCursor: null }),
    getBoard: (id) =>
      Promise.resolve({
        ...SAMPLE_BOARD_OWNED,
        id,
      }),
    createBoard: (title) =>
      Promise.resolve({
        ...SAMPLE_BOARD_OWNED,
        id: "01930000-0000-7000-8000-000000000099",
        title,
      }),
    renameBoard: (id, title) =>
      Promise.resolve({
        ...SAMPLE_BOARD_OWNED,
        id,
        title,
      }),
    deleteBoard: () => Promise.resolve(undefined),
    listMembers: () => Promise.resolve([]),
    updateMemberRole: () => Promise.reject(new Error("unused")),
    removeMember: () => Promise.resolve(undefined),
    listShareLinks: () => Promise.resolve([]),
    createShareLink: () => Promise.reject(new Error("unused")),
    revokeShareLink: () => Promise.resolve(undefined),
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
    ...apiOverrides,
  };

  const queryClient = new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });

  const view = render(
    <AppProviders authSession={SIGNED_IN_SESSION} apiClient={api} queryClient={queryClient}>
      <MemoryRouter>
        <BoardsDashboard deleteGraceMs={deleteGraceMs} />
      </MemoryRouter>
    </AppProviders>,
  );

  return { ...view, api };
}

describe("BoardsDashboard", () => {
  it("renders loading skeleton, board list, tabs, and empty states", async () => {
    const user = userEvent.setup();
    const listBoards = vi.fn<ApiClient["listBoards"]>().mockImplementation(({ scope }) => {
      if (scope === "shared") {
        return Promise.resolve({ items: [], nextCursor: null });
      }
      return Promise.resolve({
        items: [SAMPLE_BOARD_OWNED, SAMPLE_BOARD_SHARED],
        nextCursor: null,
      });
    });

    const { container } = renderDashboard({ listBoards });

    expect(screen.getByLabelText(DASHBOARD_CONTENT.loadingBoards)).toHaveAttribute(
      "aria-busy",
      "true",
    );

    expect(await screen.findByRole("link", { name: "Architecture sketch" })).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Design review" })).toBeInTheDocument();
    expect(screen.getByText("Owner")).toBeInTheDocument();
    expect(screen.getByText("Viewer")).toBeInTheDocument();

    // Viewer board should not expose rename/delete controls
    expect(
      screen.queryByRole("button", {
        name: `${DASHBOARD_CONTENT.card.deleteAction} Design review`,
      }),
    ).not.toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: DASHBOARD_CONTENT.tabs.shared }));
    expect(await screen.findByText(DASHBOARD_CONTENT.emptyShared)).toBeInTheDocument();

    const results = await axe.run(container, {
      rules: { "color-contrast": { enabled: false }, region: { enabled: false } },
    });
    expect(results.violations).toEqual([]);
  });

  it("renders error banner and retries on failure", async () => {
    const user = userEvent.setup();
    const listBoards = vi
      .fn<ApiClient["listBoards"]>()
      .mockRejectedValueOnce(
        new ApiError({
          status: 500,
          code: "internal",
          detail: "DB error",
          requestId: "req-dash-1",
        }),
      )
      .mockResolvedValueOnce({ items: [], nextCursor: null });

    renderDashboard({ listBoards });

    expect(await screen.findByRole("alert")).toHaveTextContent(ERROR_CONTENT.generic);
    await user.click(screen.getByRole("button", { name: NAV_CONTENT.retry }));
    expect(await screen.findByText(DASHBOARD_CONTENT.emptyOwned)).toBeInTheDocument();
  });

  it("validates and creates a board, and surfaces limit-reached panel on 402", async () => {
    const user = userEvent.setup();
    const createBoard = vi
      .fn<ApiClient["createBoard"]>()
      .mockResolvedValueOnce({
        ...SAMPLE_BOARD_OWNED,
        id: "01930000-0000-7000-8000-000000000020",
        title: "Sprint map",
      })
      .mockRejectedValueOnce(
        new ApiError({
          status: 402,
          code: "plan_limit_reached",
          detail: "Board limit reached.",
          requestId: "req-limit",
        }),
      );

    renderDashboard({ createBoard });
    await screen.findByRole("link", { name: "Architecture sketch" });

    await user.click(screen.getByRole("button", { name: NAV_CONTENT.newBoard }));
    const input = screen.getByLabelText(DASHBOARD_CONTENT.newBoardDialog.label);
    await user.clear(input);
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.newBoardDialog.submit }));
    expect(screen.getByRole("alert")).toHaveTextContent(
      DASHBOARD_CONTENT.newBoardDialog.validationEmpty,
    );

    await user.type(input, "Sprint map");
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.newBoardDialog.submit }));
    await waitFor(() => {
      expect(createBoard).toHaveBeenCalledWith("Sprint map");
    });

    await user.click(screen.getByRole("button", { name: NAV_CONTENT.newBoard }));
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.newBoardDialog.submit }));
    expect(await screen.findByText(DASHBOARD_CONTENT.limits.boardLimit)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: NAV_CONTENT.seePlans })).toHaveAttribute(
      "href",
      "/pricing",
    );
  });

  it("optimistically renames a board and rolls back when mutation fails", async () => {
    const user = userEvent.setup();
    const renameBoard = vi.fn<ApiClient["renameBoard"]>().mockRejectedValueOnce(
      new ApiError({
        status: 500,
        code: "internal",
        detail: "Failed",
      }),
    );

    renderDashboard({ renameBoard });
    await screen.findByRole("link", { name: "Architecture sketch" });

    await user.click(
      screen.getByRole("button", {
        name: `${DASHBOARD_CONTENT.card.renameAction} Architecture sketch`,
      }),
    );
    const input = screen.getByLabelText(DASHBOARD_CONTENT.renameDialog.label);
    await user.clear(input);
    await user.type(input, "Renamed board");
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.renameDialog.submit }));

    expect(await screen.findByText(ERROR_CONTENT.generic)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Architecture sketch" })).toBeInTheDocument();
  });

  it("deletes a board with Undo toast, restoring on Undo and committing after grace window", async () => {
    const user = userEvent.setup();
    let isDeleted = false;
    const deleteBoard = vi.fn<ApiClient["deleteBoard"]>().mockImplementation(() => {
      isDeleted = true;
      return Promise.resolve(undefined);
    });
    const listBoards = vi.fn<ApiClient["listBoards"]>().mockImplementation(() =>
      Promise.resolve({
        items: isDeleted ? [SAMPLE_BOARD_SHARED] : [SAMPLE_BOARD_OWNED, SAMPLE_BOARD_SHARED],
        nextCursor: null,
      }),
    );

    renderDashboard({ deleteBoard, listBoards }, 300);
    await screen.findByRole("link", { name: "Architecture sketch" });

    // First delete -> click Undo before grace expires
    await user.click(
      screen.getByRole("button", {
        name: `${DASHBOARD_CONTENT.card.deleteAction} Architecture sketch`,
      }),
    );
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.deleteDialog.submit }));

    await waitFor(() => {
      expect(screen.queryByRole("link", { name: "Architecture sketch" })).not.toBeInTheDocument();
    });

    await user.click(await screen.findByRole("button", { name: DASHBOARD_CONTENT.toast.undo }));
    expect(await screen.findByRole("link", { name: "Architecture sketch" })).toBeInTheDocument();
    expect(deleteBoard).not.toHaveBeenCalled();

    // Second delete -> let grace expire
    await user.click(
      screen.getByRole("button", {
        name: `${DASHBOARD_CONTENT.card.deleteAction} Architecture sketch`,
      }),
    );
    await user.click(screen.getByRole("button", { name: DASHBOARD_CONTENT.deleteDialog.submit }));

    await waitFor(
      () => {
        expect(deleteBoard).toHaveBeenCalledWith(SAMPLE_BOARD_OWNED.id);
      },
      { timeout: 2000 },
    );
  });
});
