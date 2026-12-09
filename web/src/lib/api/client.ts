import type { z } from "zod";
import {
  AuditLogListResponseSchema,
  BillingUrlResponseSchema,
  BoardMemberListSchema,
  BoardMemberSchema,
  BoardSchema,
  BoardVersionListSchema,
  BoardVersionSchema,
  CreateShareLinkResponseSchema,
  ListBoardsResponseSchema,
  MeResponseSchema,
  PlansResponseSchema,
  ProblemDetailsSchema,
  RestoreVersionResponseSchema,
  ShareLinkMetadataListSchema,
  WorkspaceDetailSchema,
  WorkspaceListSchema,
  WorkspaceSchema,
  WsTicketResponseSchema,
  type AuditLogListResponse,
  type BillingUrlResponse,
  type Board,
  type BoardMember,
  type BoardScope,
  type BoardVersion,
  type CheckoutSessionInput,
  type CollaboratorRole,
  type CreateShareLinkInput,
  type CreateShareLinkResponse,
  type ExportBoardInput,
  type ListBoardsResponse,
  type MeResponse,
  type PlansResponse,
  type RestoreVersionResponse,
  type ShareLinkMetadata,
  type Workspace,
  type WorkspaceDetail,
  type WorkspaceRole,
  type WsTicketResponse,
} from "./types";

export interface ApiErrorInit {
  status: number;
  code: string;
  detail: string;
  requestId?: string;
  retryAfterSeconds?: number;
  isNetworkError?: boolean;
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly detail: string;
  readonly requestId: string | undefined;
  readonly retryAfterSeconds: number | undefined;
  readonly isNetworkError: boolean;

  constructor(init: ApiErrorInit) {
    super(init.detail);
    this.name = "ApiError";
    this.status = init.status;
    this.code = init.code;
    this.detail = init.detail;
    this.requestId = init.requestId;
    this.retryAfterSeconds = init.retryAfterSeconds;
    this.isNetworkError = init.isNetworkError ?? false;
  }
}

export type GetTokenFn = () => Promise<string | null>;

export interface ApiClientConfig {
  baseUrl: string;
  getToken: GetTokenFn;
  fetchImpl?: typeof fetch;
}

export interface RequestOptions {
  auth?: boolean;
  method?: "GET" | "POST" | "PATCH" | "PUT" | "DELETE";
  body?: unknown;
  signal?: AbortSignal;
}

function parseRetryAfter(headerValue: string | null): number | undefined {
  if (headerValue === null) {
    return undefined;
  }
  const parsed = Number.parseInt(headerValue, 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
}

async function parseErrorResponse(response: Response): Promise<ApiError> {
  const retryAfterSeconds = parseRetryAfter(response.headers.get("Retry-After"));
  const fallbackRequestId = response.headers.get("X-Request-Id") ?? undefined;

  let rawBody: unknown = null;
  try {
    const text = await response.text();
    if (text.length > 0) {
      rawBody = JSON.parse(text) as unknown;
    }
  } catch {
    rawBody = null;
  }

  const parsedProblem = ProblemDetailsSchema.safeParse(rawBody);
  if (parsedProblem.success) {
    return new ApiError({
      status: parsedProblem.data.status,
      code: parsedProblem.data.code,
      detail: parsedProblem.data.detail,
      requestId: parsedProblem.data.requestId,
      ...(retryAfterSeconds !== undefined ? { retryAfterSeconds } : {}),
    });
  }

  return new ApiError({
    status: response.status,
    code: response.status === 401 ? "unauthenticated" : "internal",
    detail: response.statusText || "Request failed.",
    ...(fallbackRequestId !== undefined ? { requestId: fallbackRequestId } : {}),
    ...(retryAfterSeconds !== undefined ? { retryAfterSeconds } : {}),
  });
}

export interface ApiClient {
  getPlans: (signal?: AbortSignal) => Promise<PlansResponse>;
  getMe: (signal?: AbortSignal) => Promise<MeResponse>;
  listBoards: (
    params: { scope: BoardScope; limit?: number; cursor?: string | null },
    signal?: AbortSignal,
  ) => Promise<ListBoardsResponse>;
  getBoard: (boardId: string, signal?: AbortSignal) => Promise<Board>;
  createBoard: (title: string, workspaceId?: string) => Promise<Board>;
  renameBoard: (boardId: string, title: string) => Promise<Board>;
  deleteBoard: (boardId: string) => Promise<void>;
  listMembers: (boardId: string, signal?: AbortSignal) => Promise<BoardMember[]>;
  updateMemberRole: (
    boardId: string,
    userId: string,
    role: CollaboratorRole,
  ) => Promise<BoardMember>;
  removeMember: (boardId: string, userId: string) => Promise<void>;
  listShareLinks: (boardId: string, signal?: AbortSignal) => Promise<ShareLinkMetadata[]>;
  createShareLink: (
    boardId: string,
    input: CreateShareLinkInput,
  ) => Promise<CreateShareLinkResponse>;
  revokeShareLink: (boardId: string, linkId: string) => Promise<void>;
  redeemShareLink: (token: string, signal?: AbortSignal) => Promise<Board>;
  createWsTicket: (boardId: string, signal?: AbortSignal) => Promise<WsTicketResponse>;
  listVersions: (boardId: string, signal?: AbortSignal) => Promise<BoardVersion[]>;
  createVersion: (boardId: string, label: string) => Promise<BoardVersion>;
  getVersionSnapshot: (
    boardId: string,
    versionId: string,
    signal?: AbortSignal,
  ) => Promise<Uint8Array>;
  restoreVersion: (boardId: string, versionId: string) => Promise<RestoreVersionResponse>;
  exportBoard: (boardId: string, input: ExportBoardInput, signal?: AbortSignal) => Promise<Blob>;
  listWorkspaces: (signal?: AbortSignal) => Promise<Workspace[]>;
  createWorkspace: (name: string, slug: string) => Promise<Workspace>;
  getWorkspace: (workspaceId: string, signal?: AbortSignal) => Promise<WorkspaceDetail>;
  putWorkspaceMember: (workspaceId: string, userId: string, role: WorkspaceRole) => Promise<void>;
  deleteWorkspaceMember: (workspaceId: string, userId: string) => Promise<void>;
  listAuditLog: (
    workspaceId: string,
    cursor?: string | null,
    signal?: AbortSignal,
  ) => Promise<AuditLogListResponse>;
  createCheckoutSession: (input: CheckoutSessionInput) => Promise<BillingUrlResponse>;
  createPortalSession: (subject?: { type: "user" | "workspace"; id: string }) => Promise<BillingUrlResponse>;
}

export function normalizeBaseUrl(rawUrl: string | undefined): string {
  const trimmed = (rawUrl ?? "http://localhost:8080").trim();
  return trimmed.replace(/\/+$/, "");
}

export function resolveWebSocketUrl(apiBaseUrl: string, wsUrl: string): string {
  if (wsUrl.startsWith("ws://") || wsUrl.startsWith("wss://")) {
    return wsUrl;
  }
  const base = new URL(apiBaseUrl);
  base.protocol = base.protocol === "https:" ? "wss:" : "ws:";
  return new URL(wsUrl, base).toString();
}

export function createApiClient({
  baseUrl,
  getToken,
  fetchImpl = fetch,
}: ApiClientConfig): ApiClient {
  const normalizedBase = normalizeBaseUrl(baseUrl);

  async function requestRaw(path: string, options: RequestOptions = {}): Promise<Response> {
    const { auth = true, method = "GET", body, signal } = options;
    const headers = new Headers();
    headers.set("Accept", "application/json");

    if (auth) {
      const token = await getToken();
      if (token === null || token.length === 0) {
        throw new ApiError({
          status: 401,
          code: "unauthenticated",
          detail: "Authentication token unavailable.",
        });
      }
      headers.set("Authorization", `Bearer ${token}`);
    }

    let serializedBody: string | undefined;
    if (body !== undefined) {
      headers.set("Content-Type", "application/json");
      serializedBody = JSON.stringify(body);
    }

    let response: Response;
    try {
      response = await fetchImpl(`${normalizedBase}${path}`, {
        method,
        headers,
        ...(serializedBody !== undefined ? { body: serializedBody } : {}),
        ...(signal !== undefined ? { signal } : {}),
      });
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") {
        throw error;
      }
      throw new ApiError({
        status: 0,
        code: "network_error",
        detail: "Unable to reach server.",
        isNetworkError: true,
      });
    }

    if (!response.ok) {
      throw await parseErrorResponse(response);
    }

    return response;
  }

  async function requestJson<T>(
    path: string,
    schema: z.ZodType<T>,
    options: RequestOptions = {},
  ): Promise<T> {
    const response = await requestRaw(path, options);
    let json: unknown;
    try {
      json = (await response.json()) as unknown;
    } catch {
      throw new ApiError({
        status: response.status,
        code: "invalid_response",
        detail: "Server returned malformed JSON.",
      });
    }

    const parsed = schema.safeParse(json);
    if (!parsed.success) {
      throw new ApiError({
        status: response.status,
        code: "invalid_response",
        detail: "Server response failed schema validation.",
      });
    }
    return parsed.data;
  }

  return {
    getPlans: (signal) =>
      requestJson("/api/v1/plans", PlansResponseSchema, {
        auth: false,
        ...(signal !== undefined ? { signal } : {}),
      }),
    getMe: (signal) =>
      requestJson("/api/v1/me", MeResponseSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      }),
    listBoards: ({ scope, limit = 20, cursor }, signal) => {
      const search = new URLSearchParams({
        scope,
        limit: String(limit),
      });
      if (cursor !== undefined && cursor !== null && cursor.length > 0) {
        search.set("cursor", cursor);
      }
      return requestJson(`/api/v1/boards?${search.toString()}`, ListBoardsResponseSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      });
    },
    getBoard: (boardId, signal) =>
      requestJson(`/api/v1/boards/${encodeURIComponent(boardId)}`, BoardSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      }),
    createBoard: (title, workspaceId) =>
      requestJson("/api/v1/boards", BoardSchema, {
        auth: true,
        method: "POST",
        body: workspaceId !== undefined ? { title, workspaceId } : { title },
      }),
    renameBoard: (boardId, title) =>
      requestJson(`/api/v1/boards/${encodeURIComponent(boardId)}`, BoardSchema, {
        auth: true,
        method: "PATCH",
        body: { title },
      }),
    deleteBoard: async (boardId) => {
      await requestRaw(`/api/v1/boards/${encodeURIComponent(boardId)}`, {
        auth: true,
        method: "DELETE",
      });
    },
    listMembers: (boardId, signal) =>
      requestJson(`/api/v1/boards/${encodeURIComponent(boardId)}/members`, BoardMemberListSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      }),
    updateMemberRole: (boardId, userId, role) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/members/${encodeURIComponent(userId)}`,
        BoardMemberSchema,
        {
          auth: true,
          method: "PUT",
          body: { role },
        },
      ),
    removeMember: async (boardId, userId) => {
      await requestRaw(
        `/api/v1/boards/${encodeURIComponent(boardId)}/members/${encodeURIComponent(userId)}`,
        {
          auth: true,
          method: "DELETE",
        },
      );
    },
    listShareLinks: (boardId, signal) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/share-links`,
        ShareLinkMetadataListSchema,
        {
          auth: true,
          ...(signal !== undefined ? { signal } : {}),
        },
      ),
    createShareLink: (boardId, input) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/share-links`,
        CreateShareLinkResponseSchema,
        {
          auth: true,
          method: "POST",
          body: input,
        },
      ),
    revokeShareLink: async (boardId, linkId) => {
      await requestRaw(
        `/api/v1/boards/${encodeURIComponent(boardId)}/share-links/${encodeURIComponent(linkId)}`,
        {
          auth: true,
          method: "DELETE",
        },
      );
    },
    redeemShareLink: (token, signal) =>
      requestJson("/api/v1/share-links/redeem", BoardSchema, {
        auth: true,
        method: "POST",
        body: { token },
        ...(signal !== undefined ? { signal } : {}),
      }),
    createWsTicket: async (boardId, signal) => {
      const ticket = await requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/ws-ticket`,
        WsTicketResponseSchema,
        {
          auth: true,
          method: "POST",
          ...(signal !== undefined ? { signal } : {}),
        },
      );
      return {
        ...ticket,
        wsUrl: resolveWebSocketUrl(normalizedBase, ticket.wsUrl),
      };
    },
    listVersions: (boardId, signal) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/versions`,
        BoardVersionListSchema,
        {
          auth: true,
          ...(signal !== undefined ? { signal } : {}),
        },
      ),
    createVersion: (boardId, label) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/versions`,
        BoardVersionSchema,
        {
          auth: true,
          method: "POST",
          body: { label },
        },
      ),
    getVersionSnapshot: async (boardId, versionId, signal) => {
      const response = await requestRaw(
        `/api/v1/boards/${encodeURIComponent(boardId)}/versions/${encodeURIComponent(versionId)}/snapshot`,
        {
          auth: true,
          ...(signal !== undefined ? { signal } : {}),
        },
      );
      const buffer = await response.arrayBuffer();
      return new Uint8Array(buffer);
    },
    restoreVersion: (boardId, versionId) =>
      requestJson(
        `/api/v1/boards/${encodeURIComponent(boardId)}/versions/${encodeURIComponent(versionId)}/restore`,
        RestoreVersionResponseSchema,
        {
          auth: true,
          method: "POST",
        },
      ),
    exportBoard: async (boardId, input, signal) => {
      const res = await requestRaw(`/api/v1/boards/${encodeURIComponent(boardId)}/exports`, {
        auth: true,
        method: "POST",
        body: input,
        ...(signal !== undefined ? { signal } : {}),
      });
      return res.blob();
    },
    listWorkspaces: (signal) =>
      requestJson("/api/v1/workspaces", WorkspaceListSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      }),
    createWorkspace: (name, slug) =>
      requestJson("/api/v1/workspaces", WorkspaceSchema, {
        auth: true,
        method: "POST",
        body: { name, slug },
      }),
    getWorkspace: (workspaceId, signal) =>
      requestJson(`/api/v1/workspaces/${encodeURIComponent(workspaceId)}`, WorkspaceDetailSchema, {
        auth: true,
        ...(signal !== undefined ? { signal } : {}),
      }),
    putWorkspaceMember: async (workspaceId, userId, role) => {
      await requestRaw(
        `/api/v1/workspaces/${encodeURIComponent(workspaceId)}/members/${encodeURIComponent(userId)}`,
        {
          auth: true,
          method: "PUT",
          body: { role },
        },
      );
    },
    deleteWorkspaceMember: async (workspaceId, userId) => {
      await requestRaw(
        `/api/v1/workspaces/${encodeURIComponent(workspaceId)}/members/${encodeURIComponent(userId)}`,
        {
          auth: true,
          method: "DELETE",
        },
      );
    },
    listAuditLog: (workspaceId, cursor, signal) => {
      const search = cursor !== undefined && cursor !== null ? `?cursor=${encodeURIComponent(cursor)}` : "";
      return requestJson(
        `/api/v1/workspaces/${encodeURIComponent(workspaceId)}/audit-log${search}`,
        AuditLogListResponseSchema,
        {
          auth: true,
          ...(signal !== undefined ? { signal } : {}),
        },
      );
    },
    createCheckoutSession: (input) =>
      requestJson("/api/v1/billing/checkout-session", BillingUrlResponseSchema, {
        auth: true,
        method: "POST",
        body: input,
      }),
    createPortalSession: (subject) =>
      requestJson("/api/v1/billing/portal-session", BillingUrlResponseSchema, {
        auth: true,
        method: "POST",
        body: subject !== undefined ? { subject } : {},
      }),
  };
}
