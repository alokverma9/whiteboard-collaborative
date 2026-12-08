export interface ProvisionedUser {
  readonly id: string;
  readonly displayName: string;
}

export interface CreatedBoard {
  readonly id: string;
  readonly title: string;
}

export interface CreatedShareLink {
  readonly id: string;
  readonly token: string;
  readonly url: string;
}

export interface WsTicket {
  readonly ticket: string;
  readonly expiresAt: string;
  readonly wsUrl: string;
}

export interface RealtimeTestHarness {
  readonly httpBaseUrl: string;
  readonly httpHost: string;
  readonly mintToken: (sub: string, name: string) => string;
  readonly provisionUser: (jwt: string) => Promise<ProvisionedUser>;
  readonly createBoard: (jwt: string, title: string) => Promise<CreatedBoard>;
  readonly deleteBoard: (jwt: string, boardId: string) => Promise<void>;
  readonly addBoardMember: (
    ownerJwt: string,
    boardId: string,
    userId: string,
    role: "editor" | "viewer",
  ) => Promise<void>;
  readonly createShareLink: (
    ownerJwt: string,
    boardId: string,
    input: {
      readonly role: "editor" | "viewer";
      readonly expiresInSeconds?: number;
      readonly maxUses?: number;
    },
  ) => Promise<CreatedShareLink>;
  readonly createWsTicket: (jwt: string, boardId: string) => Promise<WsTicket>;
  readonly getMetricsText: () => Promise<string>;
  readonly setUserPlan: (
    userId: string,
    plan: "free" | "pro" | "team" | "enterprise",
  ) => void;
  readonly killServer: () => Promise<void>;
  readonly restartServer: () => Promise<void>;
  readonly stop: () => Promise<void>;
}

export function startRealtimeTestHarness(options?: {
  readonly allowedOrigin?: string;
  readonly databaseUrl?: string;
}): Promise<RealtimeTestHarness>;
