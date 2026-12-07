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
});
