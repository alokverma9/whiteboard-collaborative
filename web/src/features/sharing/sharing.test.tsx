import { QueryClient } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import axe from "axe-core";
import { StrictMode } from "react";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it, vi } from "vitest";
import { AppProviders } from "../../app/app";
import { ApiError, type ApiClient } from "../../lib/api/client";
import type { Board, BoardMember, ShareLinkMetadata } from "../../lib/api/types";
import type { AuthSession } from "../../lib/auth/auth-context";
import { ERROR_CONTENT, SHARE_CONTENT } from "../../lib/content/strings";
import { ShareDialog } from "./share-dialog";
import { ShareRedeemPage } from "./share-redeem-page";

const OWNER_ID = "01930000-0000-7000-8000-000000000001";
const BOB_ID = "01930000-0000-7000-8000-000000000002";
const BOARD_ID = "01930000-0000-7000-8000-000000000010";
const LINK_ID = "01930000-0000-7000-8000-000000000030";

const SIGNED_IN: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: true,
  userId: "clerk_alice",
  displayName: "Alice",
  avatarUrl: null,
  getToken: () => Promise.resolve("jwt-token"),
  signOut: () => Promise.resolve(undefined),
};

const SAMPLE_BOARD: Board = {
  id: BOARD_ID,
  title: "Design Sprint",
  visibility: "private",
  ownerId: OWNER_ID,
  workspaceId: null,
  myRole: "owner",
  objectCount: 2,
  updatedAt: "2026-12-08T10:00:00Z",
  createdAt: "2026-12-08T09:00:00Z",
};

function makeApi(overrides: Partial<ApiClient> = {}): ApiClient {
  return {
    getPlans: () => Promise.reject(new Error("unused")),
    getMe: () => Promise.reject(new Error("unused")),
    listBoards: () => Promise.resolve({ items: [], nextCursor: null }),
    getBoard: () => Promise.resolve(SAMPLE_BOARD),
    createBoard: () => Promise.reject(new Error("unused")),
    renameBoard: () => Promise.reject(new Error("unused")),
    deleteBoard: () => Promise.resolve(undefined),
    listMembers: () =>
      Promise.resolve([
        { userId: OWNER_ID, displayName: "Alice", avatarUrl: null, role: "owner" },
        { userId: BOB_ID, displayName: "Bob", avatarUrl: null, role: "editor" },
      ]),
    updateMemberRole: (_boardId, userId, role) =>
      Promise.resolve({ userId, displayName: "Bob", avatarUrl: null, role }),
    removeMember: () => Promise.resolve(undefined),
    listShareLinks: () => Promise.resolve([]),
    createShareLink: () =>
      Promise.resolve({
        id: LINK_ID,
        token: "secret_token_once",
        url: "http://localhost:5173/s/secret_token_once",
      }),
    revokeShareLink: () => Promise.resolve(undefined),
    redeemShareLink: () => Promise.resolve({ ...SAMPLE_BOARD, myRole: "editor" }),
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

function makeQueryClient() {
  return new QueryClient({
    defaultOptions: {
      queries: { retry: false },
      mutations: { retry: false },
    },
  });
}

describe("ShareDialog", () => {
  it("lists members, updates roles, confirms member removal, creates/revokes links, and passes axe", async () => {
    let members: BoardMember[] = [
      { userId: OWNER_ID, displayName: "Alice", avatarUrl: null, role: "owner" },
      { userId: BOB_ID, displayName: "Bob", avatarUrl: null, role: "editor" },
    ];
    let links: ShareLinkMetadata[] = [];

    const updateMemberRole = vi.fn<ApiClient["updateMemberRole"]>((_b, userId, role) => {
      members = members.map((m) => (m.userId === userId ? { ...m, role } : m));
      return Promise.resolve({ userId, displayName: "Bob", avatarUrl: null, role });
    });
    const removeMember = vi.fn<ApiClient["removeMember"]>((_b, userId) => {
      members = members.filter((m) => m.userId !== userId);
      return Promise.resolve(undefined);
    });
    const createShareLink = vi.fn<ApiClient["createShareLink"]>((_b, input) => {
      links = [
        {
          id: LINK_ID,
          boardId: BOARD_ID,
          role: input.role,
          expiresAt: null,
          maxUses: input.maxUses ?? null,
          uses: 0,
          createdBy: OWNER_ID,
          createdAt: "2026-12-08T10:00:00Z",
          revokedAt: null,
        },
      ];
      return Promise.resolve({
        id: LINK_ID,
        token: "once_tok_abc",
        url: "http://localhost:5173/s/once_tok_abc",
      });
    });
    const revokeShareLink = vi.fn<ApiClient["revokeShareLink"]>(() => {
      links = links.map((l) => ({ ...l, revokedAt: "2026-12-08T10:05:00Z" }));
      return Promise.resolve(undefined);
    });

    const api = makeApi({
      listMembers: () => Promise.resolve(members),
      updateMemberRole,
      removeMember,
      listShareLinks: () => Promise.resolve(links),
      createShareLink,
      revokeShareLink,
    });

    const onOpenChange = vi.fn();
    const { baseElement } = render(
      <AppProviders authSession={SIGNED_IN} apiClient={api} queryClient={makeQueryClient()}>
        <MemoryRouter>
          <ShareDialog
            open
            onOpenChange={onOpenChange}
            board={SAMPLE_BOARD}
            currentUserId={OWNER_ID}
          />
        </MemoryRouter>
      </AppProviders>,
    );

    await waitFor(() => {
      expect(screen.getByText("Bob")).toBeInTheDocument();
    });

    // Change Bob's role editor -> viewer
    const bobRoleSelect = screen.getByLabelText(SHARE_CONTENT.roleLabel("Bob"));
    fireEvent.change(bobRoleSelect, { target: { value: "viewer" } });
    await waitFor(() => {
      expect(updateMemberRole).toHaveBeenCalledWith(BOARD_ID, BOB_ID, "viewer");
    });

    // Create share link with maxUses = 2
    fireEvent.change(screen.getByLabelText(SHARE_CONTENT.linkRoleLabel), {
      target: { value: "editor" },
    });
    fireEvent.change(screen.getByLabelText(SHARE_CONTENT.maxUsesLabel), {
      target: { value: "2" },
    });
    fireEvent.click(screen.getByRole("button", { name: SHARE_CONTENT.createLinkButton }));

    await waitFor(() => {
      expect(screen.getByText(SHARE_CONTENT.onceWarning)).toBeInTheDocument();
    });
    expect(createShareLink).toHaveBeenCalledWith(BOARD_ID, { role: "editor", maxUses: 2 });
    const createdUrlInput = screen.getByLabelText(SHARE_CONTENT.createdLinkLabel);
    expect(createdUrlInput).toHaveValue(`${window.location.origin}/s/once_tok_abc`);

    // Revoke link
    await waitFor(() => {
      expect(
        screen.getByRole("button", { name: SHARE_CONTENT.revokeLinkButton }),
      ).toBeInTheDocument();
    });
    fireEvent.click(screen.getByRole("button", { name: SHARE_CONTENT.revokeLinkButton }));
    await waitFor(() => {
      expect(revokeShareLink).toHaveBeenCalledWith(BOARD_ID, LINK_ID);
    });

    // Remove Bob requires confirmation dialog
    fireEvent.click(screen.getByRole("button", { name: SHARE_CONTENT.removeMemberButton("Bob") }));
    expect(screen.getByText(SHARE_CONTENT.removeConfirmTitle("Bob"))).toBeInTheDocument();
    expect(removeMember).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: SHARE_CONTENT.removeConfirmSubmit }));
    await waitFor(() => {
      expect(removeMember).toHaveBeenCalledWith(BOARD_ID, BOB_ID);
    });

    const axeResults = await axe.run(baseElement);
    expect(axeResults.violations).toEqual([]);
  });

  it("hides share-link management for non-owner viewers", async () => {
    const api = makeApi();
    render(
      <AppProviders authSession={SIGNED_IN} apiClient={api} queryClient={makeQueryClient()}>
        <MemoryRouter>
          <ShareDialog
            open
            onOpenChange={() => undefined}
            board={{ ...SAMPLE_BOARD, myRole: "viewer" }}
            currentUserId={BOB_ID}
          />
        </MemoryRouter>
      </AppProviders>,
    );

    await waitFor(() => {
      expect(screen.getByText("Alice")).toBeInTheDocument();
    });
    expect(screen.queryByText(SHARE_CONTENT.shareLinkHeading)).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: SHARE_CONTENT.createLinkButton }),
    ).not.toBeInTheDocument();
  });
});

describe("ShareRedeemPage", () => {
  it("deduplicates redemption under StrictMode and navigates to /b/:id", async () => {
    const redeemShareLink = vi.fn<ApiClient["redeemShareLink"]>(() =>
      Promise.resolve({ ...SAMPLE_BOARD, myRole: "editor" }),
    );
    const api = makeApi({ redeemShareLink });

    render(
      <StrictMode>
        <AppProviders authSession={SIGNED_IN} apiClient={api} queryClient={makeQueryClient()}>
          <MemoryRouter initialEntries={["/s/valid_tok_123"]}>
            <Routes>
              <Route path="/s/:token" element={<ShareRedeemPage />} />
              <Route path="/b/:id" element={<div>Board Joined View</div>} />
            </Routes>
          </MemoryRouter>
        </AppProviders>
      </StrictMode>,
    );

    await waitFor(() => {
      expect(screen.getByText("Board Joined View")).toBeInTheDocument();
    });
    expect(redeemShareLink).toHaveBeenCalledTimes(1);
    expect(redeemShareLink).toHaveBeenCalledWith("valid_tok_123");
  });

  it("renders uniform invalid link message on 404 and passes axe", async () => {
    const api = makeApi({
      redeemShareLink: () =>
        Promise.reject(
          new ApiError({
            status: 404,
            code: "not_found",
            detail: "Share link is invalid or unavailable.",
          }),
        ),
    });

    const { container } = render(
      <AppProviders authSession={SIGNED_IN} apiClient={api} queryClient={makeQueryClient()}>
        <MemoryRouter initialEntries={["/s/expired_or_revoked"]}>
          <Routes>
            <Route path="/s/:token" element={<ShareRedeemPage />} />
          </Routes>
        </MemoryRouter>
      </AppProviders>,
    );

    await waitFor(() => {
      expect(screen.getByText(ERROR_CONTENT.linkInvalid)).toBeInTheDocument();
    });
    expect(screen.getByRole("link", { name: SHARE_CONTENT.redeem.goToBoards })).toBeInTheDocument();

    const axeResults = await axe.run(container);
    expect(axeResults.violations).toEqual([]);
  });
});
