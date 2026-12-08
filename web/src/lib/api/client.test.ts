import { describe, expect, it, vi } from "vitest";
import { ApiError, createApiClient } from "./client";

describe("createApiClient", () => {
  it("injects fresh Bearer tokens on authenticated calls and omits auth on public calls", async () => {
    const getToken = vi
      .fn<() => Promise<string | null>>()
      .mockResolvedValueOnce("token-1")
      .mockResolvedValueOnce("token-2");

    const fetchImpl = vi.fn<typeof fetch>().mockImplementation((input, init) => {
      const url =
        typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if (url.endsWith("/api/v1/plans")) {
        expect(new Headers(init?.headers).has("Authorization")).toBe(false);
        return Promise.resolve(
          new Response(
            JSON.stringify({
              plans: [
                {
                  tier: "free",
                  maxBoards: 3,
                  maxCollaboratorsPerBoard: 3,
                  maxObjectsPerBoard: 2000,
                  maxDocBytes: 2097152,
                  exportFormats: ["png", "svg"],
                  versionHistoryDays: null,
                  workspacesEnabled: false,
                  configurable: false,
                },
              ],
            }),
            { status: 200, headers: { "Content-Type": "application/json" } },
          ),
        );
      }

      return Promise.resolve(
        new Response(
          JSON.stringify({
            items: [],
            nextCursor: null,
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );
    });

    const client = createApiClient({
      baseUrl: "http://localhost:8080/",
      getToken,
      fetchImpl,
    });

    const plans = await client.getPlans();
    expect(plans.plans).toHaveLength(1);
    expect(getToken).not.toHaveBeenCalled();

    await client.listBoards({ scope: "all" });
    await client.listBoards({ scope: "owned", limit: 10, cursor: "abc" });

    expect(getToken).toHaveBeenCalledTimes(2);
    const secondCallInit = fetchImpl.mock.calls[1]?.[1];
    const thirdCallInit = fetchImpl.mock.calls[2]?.[1];
    expect(new Headers(secondCallInit?.headers).get("Authorization")).toBe("Bearer token-1");
    expect(new Headers(thirdCallInit?.headers).get("Authorization")).toBe("Bearer token-2");
    expect(fetchImpl.mock.calls[2]?.[0]).toBe(
      "http://localhost:8080/api/v1/boards?scope=owned&limit=10&cursor=abc",
    );
  });

  it("throws ApiError unauthenticated when getToken returns null for protected route", async () => {
    const fetchImpl = vi.fn<typeof fetch>();
    const client = createApiClient({
      baseUrl: "http://localhost:8080",
      getToken: () => Promise.resolve(null),
      fetchImpl,
    });

    await expect(client.createBoard("Test")).rejects.toMatchObject({
      name: "ApiError",
      status: 401,
      code: "unauthenticated",
    });
    expect(fetchImpl).not.toHaveBeenCalled();
  });

  it("parses RFC 9457 problem+json errors including Retry-After and requestId", async () => {
    const fetchImpl = vi.fn<typeof fetch>().mockResolvedValue(
      new Response(
        JSON.stringify({
          type: "https://inkroom.dev/errors/rate_limited",
          title: "Rate Limited",
          status: 429,
          code: "rate_limited",
          detail: "Too many requests.",
          requestId: "req-123",
        }),
        {
          status: 429,
          headers: {
            "Content-Type": "application/problem+json",
            "Retry-After": "12",
          },
        },
      ),
    );

    const client = createApiClient({
      baseUrl: "http://localhost:8080",
      getToken: () => Promise.resolve("jwt-token"),
      fetchImpl,
    });

    let caught: unknown;
    try {
      await client.createBoard("Test");
    } catch (err) {
      caught = err;
    }

    expect(caught).toBeInstanceOf(ApiError);
    expect(caught).toMatchObject({
      status: 429,
      code: "rate_limited",
      detail: "Too many requests.",
      requestId: "req-123",
      retryAfterSeconds: 12,
      isNetworkError: false,
    });
  });

  it("wraps fetch network failures as ApiError network_error", async () => {
    const fetchImpl = vi.fn<typeof fetch>().mockRejectedValue(new TypeError("Failed to fetch"));
    const client = createApiClient({
      baseUrl: "http://localhost:8080",
      getToken: () => Promise.resolve("jwt-token"),
      fetchImpl,
    });

    await expect(client.getPlans()).rejects.toMatchObject({
      name: "ApiError",
      status: 0,
      code: "network_error",
      isNetworkError: true,
    });
  });

  it("fetches board metadata and resolves relative wsUrl from createWsTicket", async () => {
    const fetchImpl = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            id: "01930000-0000-7000-8000-000000000010",
            title: "Sprint Board",
            visibility: "private",
            ownerId: "01930000-0000-7000-8000-000000000001",
            workspaceId: null,
            myRole: "editor",
            objectCount: 4,
            updatedAt: "2026-12-08T10:00:00Z",
            createdAt: "2026-12-08T09:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            ticket: "abc123",
            expiresAt: "2026-12-08T10:00:30Z",
            wsUrl: "/ws/boards/01930000-0000-7000-8000-000000000010?ticket=abc123",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );

    const client = createApiClient({
      baseUrl: "https://api.inkroom.example/",
      getToken: () => Promise.resolve("jwt-token"),
      fetchImpl,
    });

    const board = await client.getBoard("01930000-0000-7000-8000-000000000010");
    expect(board.myRole).toBe("editor");

    const ticket = await client.createWsTicket("01930000-0000-7000-8000-000000000010");
    expect(ticket.wsUrl).toBe(
      "wss://api.inkroom.example/ws/boards/01930000-0000-7000-8000-000000000010?ticket=abc123",
    );
  });

  it("handles members and share-link endpoints with zod validation", async () => {
    const boardId = "01930000-0000-7000-8000-000000000010";
    const userId = "01930000-0000-7000-8000-000000000002";
    const linkId = "01930000-0000-7000-8000-000000000030";

    const fetchImpl = vi
      .fn<typeof fetch>()
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify([{ userId, displayName: "Bob", avatarUrl: null, role: "editor" }]),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({ userId, displayName: "Bob", avatarUrl: null, role: "viewer" }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            id: linkId,
            token: "tok123",
            url: "https://app.inkroom.example/s/tok123",
          }),
          { status: 201, headers: { "Content-Type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify([
            {
              id: linkId,
              boardId,
              role: "viewer",
              expiresAt: null,
              maxUses: 2,
              uses: 0,
              createdBy: "01930000-0000-7000-8000-000000000001",
              createdAt: "2026-12-08T10:00:00Z",
              revokedAt: null,
            },
          ]),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      )
      .mockResolvedValueOnce(new Response(null, { status: 204 }))
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            id: boardId,
            title: "Shared Board",
            visibility: "private",
            ownerId: "01930000-0000-7000-8000-000000000001",
            workspaceId: null,
            myRole: "viewer",
            objectCount: 0,
            updatedAt: "2026-12-08T10:00:00Z",
            createdAt: "2026-12-08T09:00:00Z",
          }),
          { status: 200, headers: { "Content-Type": "application/json" } },
        ),
      );

    const client = createApiClient({
      baseUrl: "https://api.inkroom.example",
      getToken: () => Promise.resolve("jwt-token"),
      fetchImpl,
    });

    const members = await client.listMembers(boardId);
    expect(members[0]?.role).toBe("editor");

    const updated = await client.updateMemberRole(boardId, userId, "viewer");
    expect(updated.role).toBe("viewer");

    await client.removeMember(boardId, userId);

    const createdLink = await client.createShareLink(boardId, { role: "viewer", maxUses: 2 });
    expect(createdLink.token).toBe("tok123");

    const links = await client.listShareLinks(boardId);
    expect(links[0]?.maxUses).toBe(2);

    await client.revokeShareLink(boardId, linkId);

    const redeemed = await client.redeemShareLink("tok123");
    expect(redeemed.myRole).toBe("viewer");
  });
});
