import * as Y from "yjs";
import { ApiError } from "../api/client";
import type { WsTicketResponse } from "../api/types";
import { REMOTE_ORIGIN } from "../crdt";
import {
  DEFAULT_MAX_FRAME_BYTES,
  FrameType,
  decodeFrame,
  encodeLiveStroke,
  encodePresenceLocal,
  encodeSyncStep1,
  encodeSyncStep2,
  encodeUpdate,
  type ControlMessage,
  type LiveStrokeFrame,
  type PresenceBatch,
  type PresenceLocal,
} from "./protocol";

export type ConnectionStatus =
  "connecting" | "syncing" | "connected" | "reconnecting" | "offline" | "disconnected";

export type FatalWsErrorReason = "unauthorized" | "forbidden" | "not_found";

export interface WebSocketLike {
  readonly readyState: number;
  binaryType: string;
  onopen: ((ev: Event) => void) | null;
  onmessage: ((ev: MessageEvent) => void) | null;
  onerror: ((ev: Event) => void) | null;
  onclose: ((ev: CloseEvent) => void) | null;
  send: (data: string | Blob | BufferSource) => void;
  close: (code?: number, reason?: string) => void;
}

export interface BoardWsProviderOptions {
  readonly boardId: string;
  readonly doc: Y.Doc;
  readonly fetchTicket: (boardId: string, signal?: AbortSignal) => Promise<WsTicketResponse>;
  readonly readOnly?: boolean;
  readonly batchMs?: number;
  readonly maxPendingUpdates?: number;
  readonly maxFrameBytes?: number;
  readonly baseReconnectMs?: number;
  readonly maxReconnectMs?: number;
  readonly random?: () => number;
  readonly createWebSocket?: (url: string) => WebSocketLike;
  readonly isOnline?: () => boolean;
  readonly onStatusChange?: (status: ConnectionStatus) => void;
  readonly onControl?: (message: ControlMessage) => void;
  readonly onLiveStroke?: (frame: LiveStrokeFrame) => void;
  readonly onPresenceBatch?: (batch: PresenceBatch) => void;
  readonly onFatalError?: (reason: FatalWsErrorReason) => void;
  readonly onFrameDropped?: (reason: string) => void;
}

const WS_OPEN = 1;
const MIN_BATCH_MS = 16;
const MAX_BATCH_MS = 50;
const DEFAULT_BATCH_MS = 25;
const DEFAULT_MAX_PENDING_UPDATES = 512;
const DEFAULT_MAX_PENDING_REMOTE_UPDATES = 512;
const DEFAULT_BASE_RECONNECT_MS = 500;
const DEFAULT_MAX_RECONNECT_MS = 30_000;
const EMPTY_YJS_UPDATE_V1 = new Uint8Array([0, 0]);

export function computeReconnectDelayMs(
  attempt: number,
  baseMs = DEFAULT_BASE_RECONNECT_MS,
  maxMs = DEFAULT_MAX_RECONNECT_MS,
  randomFn: () => number = Math.random,
): number {
  const safeAttempt = Math.max(0, Math.min(attempt, 20));
  const ceiling = Math.min(maxMs, baseMs * 2 ** safeAttempt);
  const r = Math.max(0, Math.min(1, randomFn()));
  return Math.round(ceiling * (0.5 + 0.5 * r));
}

function clampBatchMs(raw: number | undefined): number {
  const val = raw ?? DEFAULT_BATCH_MS;
  return Math.max(MIN_BATCH_MS, Math.min(MAX_BATCH_MS, val));
}

function toUint8Array(data: unknown): Uint8Array | null {
  if (data instanceof ArrayBuffer) {
    return new Uint8Array(data);
  }
  if (ArrayBuffer.isView(data)) {
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  return null;
}

export class BoardWsProvider {
  private readonly boardId: string;
  private readonly doc: Y.Doc;
  private readonly fetchTicket: BoardWsProviderOptions["fetchTicket"];
  private readonly batchMs: number;
  private readonly maxPendingUpdates: number;
  private readonly maxFrameBytes: number;
  private readonly baseReconnectMs: number;
  private readonly maxReconnectMs: number;
  private readonly random: () => number;
  private readonly createWebSocket: (url: string) => WebSocketLike;
  private readonly isOnline: () => boolean;

  private readonly onStatusChange?: BoardWsProviderOptions["onStatusChange"];
  private readonly onControl?: BoardWsProviderOptions["onControl"];
  private readonly onLiveStroke?: BoardWsProviderOptions["onLiveStroke"];
  private readonly onPresenceBatch?: BoardWsProviderOptions["onPresenceBatch"];
  private readonly onFatalError?: BoardWsProviderOptions["onFatalError"];
  private readonly onFrameDropped?: BoardWsProviderOptions["onFrameDropped"];

  private readOnly: boolean;
  private status: ConnectionStatus = "disconnected";
  private ws: WebSocketLike | null = null;
  private ticketAbort: AbortController | null = null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private batchTimer: ReturnType<typeof setTimeout> | null = null;
  private pendingUpdates: Uint8Array[] = [];
  private remoteBatchTimer: ReturnType<typeof setTimeout> | null = null;
  private remoteBatchRafId: number | null = null;
  private pendingRemoteUpdates: Uint8Array[] = [];
  private reconnectAttempt = 0;
  private sentStep2 = false;
  private receivedStep2 = false;
  private disposed = false;
  private intentionalDisconnect = false;

  private readonly handleDocUpdate = (update: Uint8Array, origin: unknown): void => {
    if (this.disposed || this.readOnly || origin === REMOTE_ORIGIN) {
      return;
    }
    if (this.ws === null || this.ws.readyState !== WS_OPEN) {
      // Offline/reconnecting edits remain in Y.Doc and are synced via SYNC_STEP2 upon reconnect.
      return;
    }
    this.pendingUpdates.push(update);
    if (this.pendingUpdates.length >= this.maxPendingUpdates) {
      this.flushPendingUpdates();
      return;
    }
    if (this.batchTimer === null) {
      this.batchTimer = setTimeout(() => {
        this.batchTimer = null;
        this.flushPendingUpdates();
      }, this.batchMs);
    }
  };

  private readonly handleBrowserOnline = (): void => {
    if (this.disposed || this.intentionalDisconnect) {
      return;
    }
    if (this.status === "offline" || this.status === "reconnecting") {
      this.clearReconnectTimer();
      this.reconnectAttempt = 0;
      void this.openConnection();
    }
  };

  private readonly handleBrowserOffline = (): void => {
    if (this.disposed || this.intentionalDisconnect) {
      return;
    }
    this.clearReconnectTimer();
    this.abortTicketFetch();
    this.closeActiveSocket(1001, "offline");
    this.setStatus("offline");
  };

  constructor(options: BoardWsProviderOptions) {
    this.boardId = options.boardId;
    this.doc = options.doc;
    this.fetchTicket = options.fetchTicket;
    this.readOnly = options.readOnly ?? false;
    this.batchMs = clampBatchMs(options.batchMs);
    this.maxPendingUpdates = Math.max(1, options.maxPendingUpdates ?? DEFAULT_MAX_PENDING_UPDATES);
    this.maxFrameBytes = options.maxFrameBytes ?? DEFAULT_MAX_FRAME_BYTES;
    this.baseReconnectMs = options.baseReconnectMs ?? DEFAULT_BASE_RECONNECT_MS;
    this.maxReconnectMs = options.maxReconnectMs ?? DEFAULT_MAX_RECONNECT_MS;
    this.random = options.random ?? Math.random;
    this.createWebSocket = options.createWebSocket ?? ((url) => new WebSocket(url));
    this.isOnline =
      options.isOnline ?? (() => (typeof navigator === "undefined" ? true : navigator.onLine));

    this.onStatusChange = options.onStatusChange;
    this.onControl = options.onControl;
    this.onLiveStroke = options.onLiveStroke;
    this.onPresenceBatch = options.onPresenceBatch;
    this.onFatalError = options.onFatalError;
    this.onFrameDropped = options.onFrameDropped;

    this.doc.on("update", this.handleDocUpdate);
    if (typeof window !== "undefined") {
      window.addEventListener("online", this.handleBrowserOnline);
      window.addEventListener("offline", this.handleBrowserOffline);
    }
  }

  getStatus(): ConnectionStatus {
    return this.status;
  }

  setReadOnly(readOnly: boolean): void {
    this.readOnly = readOnly;
    if (readOnly) {
      this.clearBatchTimer();
      this.pendingUpdates = [];
    }
  }

  connect(): void {
    if (this.disposed) return;
    this.intentionalDisconnect = false;
    this.clearReconnectTimer();
    if (!this.isOnline()) {
      this.setStatus("offline");
      return;
    }
    void this.openConnection();
  }

  disconnect(): void {
    this.intentionalDisconnect = true;
    this.clearReconnectTimer();
    this.clearBatchTimer();
    this.clearRemoteBatchTimer();
    this.pendingUpdates = [];
    this.pendingRemoteUpdates = [];
    this.abortTicketFetch();
    this.closeActiveSocket(1000, "client disconnect");
    this.setStatus("disconnected");
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.disconnect();
    this.doc.off("update", this.handleDocUpdate);
    if (typeof window !== "undefined") {
      window.removeEventListener("online", this.handleBrowserOnline);
      window.removeEventListener("offline", this.handleBrowserOffline);
    }
  }

  /** Send an ephemeral `LIVE_STROKE` packet over the open connection. */
  sendLiveStroke(frame: LiveStrokeFrame): boolean {
    if (
      this.disposed ||
      this.readOnly ||
      this.status !== "connected" ||
      this.ws === null ||
      this.ws.readyState !== WS_OPEN
    ) {
      return false;
    }
    const encoded = encodeLiveStroke(frame, this.maxFrameBytes);
    if (encoded === null) {
      this.onFrameDropped?.("live_stroke_invalid_or_oversized");
      return false;
    }
    try {
      this.ws.send(encoded);
      return true;
    } catch {
      return false;
    }
  }

  /** Send an ephemeral `PRESENCE_LOCAL` packet (allowed for both editors and viewers). */
  sendPresenceLocal(msg: PresenceLocal): boolean {
    if (
      this.disposed ||
      this.status !== "connected" ||
      this.ws === null ||
      this.ws.readyState !== WS_OPEN
    ) {
      return false;
    }
    const encoded = encodePresenceLocal(msg, this.maxFrameBytes);
    if (encoded === null) {
      this.onFrameDropped?.("presence_local_invalid_or_oversized");
      return false;
    }
    try {
      this.ws.send(encoded);
      return true;
    } catch {
      return false;
    }
  }

  /** Force an immediate flush of queued local `Y.Doc` updates (used on shutdown/tests). */
  flushNow(): void {
    this.clearBatchTimer();
    this.flushPendingUpdates();
  }

  private setStatus(next: ConnectionStatus): void {
    if (this.status === next) return;
    this.status = next;
    this.onStatusChange?.(next);
  }

  private async openConnection(): Promise<void> {
    if (this.disposed || this.intentionalDisconnect) {
      return;
    }
    if (!this.isOnline()) {
      this.setStatus("offline");
      return;
    }

    this.abortTicketFetch();
    this.closeActiveSocket(1000, "replacing connection");

    const controller = new AbortController();
    this.ticketAbort = controller;
    this.setStatus(this.reconnectAttempt > 0 ? "reconnecting" : "connecting");

    let ticket: WsTicketResponse;
    try {
      ticket = await this.fetchTicket(this.boardId, controller.signal);
    } catch (err) {
      if (controller.signal.aborted) {
        return;
      }
      if (err instanceof ApiError) {
        if (err.status === 401) {
          this.setStatus("disconnected");
          this.onFatalError?.("unauthorized");
          return;
        }
        if (err.status === 403) {
          this.setStatus("disconnected");
          this.onFatalError?.("forbidden");
          return;
        }
        if (err.status === 404) {
          this.setStatus("disconnected");
          this.onFatalError?.("not_found");
          return;
        }
        const retryAfterMs =
          err.retryAfterSeconds !== undefined ? err.retryAfterSeconds * 1000 : undefined;
        this.scheduleReconnect(retryAfterMs);
        return;
      }
      this.scheduleReconnect();
      return;
    } finally {
      if (this.ticketAbort === controller) {
        this.ticketAbort = null;
      }
    }

    if (controller.signal.aborted) {
      return;
    }

    let socket: WebSocketLike;
    try {
      socket = this.createWebSocket(ticket.wsUrl);
    } catch {
      this.scheduleReconnect();
      return;
    }

    socket.binaryType = "arraybuffer";
    this.ws = socket;
    this.sentStep2 = false;
    this.receivedStep2 = false;

    socket.onopen = () => {
      if (this.disposed || this.ws !== socket) return;
      this.setStatus("syncing");
      const sv = Y.encodeStateVector(this.doc);
      const frame = encodeSyncStep1(sv, this.maxFrameBytes);
      if (frame !== null) {
        try {
          socket.send(frame);
        } catch {
          socket.close(1006, "send failed");
        }
      }
    };

    socket.onmessage = (event) => {
      if (this.disposed || this.ws !== socket) return;
      const bytes = toUint8Array(event.data);
      if (bytes === null) return;
      this.handleInboundBytes(socket, bytes);
    };

    socket.onerror = () => {
      // Browser WebSockets always fire `onclose` after `onerror`; reconnect logic lives there.
    };

    socket.onclose = (event) => {
      if (this.ws !== socket) return;
      this.ws = null;
      this.clearBatchTimer();
      this.pendingUpdates = [];
      this.sentStep2 = false;
      this.receivedStep2 = false;

      if (this.disposed || this.intentionalDisconnect) {
        this.setStatus("disconnected");
        return;
      }

      if (event.code === 4401) {
        this.setStatus("disconnected");
        this.onFatalError?.("unauthorized");
        return;
      }
      if (event.code === 4403) {
        this.setStatus("disconnected");
        this.onFatalError?.("forbidden");
        return;
      }
      if (event.code === 4404) {
        this.setStatus("disconnected");
        this.onFatalError?.("not_found");
        return;
      }
      if (event.code === 4413) {
        this.onControl?.({
          code: "limit_reached",
          detail: "Board update exceeded the maximum allowed size.",
        });
      }

      if (!this.isOnline()) {
        this.setStatus("offline");
        return;
      }

      this.scheduleReconnect();
    };
  }

  private handleInboundBytes(socket: WebSocketLike, raw: Uint8Array): void {
    const frame = decodeFrame(raw, this.maxFrameBytes);
    if (frame === null) {
      this.onFrameDropped?.("malformed_or_oversized_inbound");
      return;
    }

    switch (frame.type) {
      case FrameType.SyncStep1: {
        const diff = this.readOnly
          ? EMPTY_YJS_UPDATE_V1
          : Y.encodeStateAsUpdate(this.doc, frame.payload);
        const reply = encodeSyncStep2(diff, this.maxFrameBytes);
        if (reply !== null) {
          try {
            socket.send(reply);
          } catch {
            return;
          }
        }
        this.sentStep2 = true;
        this.maybeCompleteSync();
        return;
      }
      case FrameType.SyncStep2: {
        this.applyRemoteUpdateImmediate(frame.payload);
        this.receivedStep2 = true;
        this.maybeCompleteSync();
        return;
      }
      case FrameType.Update: {
        this.applyRemoteUpdate(frame.payload);
        return;
      }
      case FrameType.LiveStroke: {
        this.onLiveStroke?.(frame.liveStroke);
        return;
      }
      case FrameType.PresenceBatch: {
        this.onPresenceBatch?.(frame.batch);
        return;
      }
      case FrameType.Control: {
        this.onControl?.(frame.control);
        return;
      }
    }
  }

  private maybeCompleteSync(): void {
    if (this.sentStep2 && this.receivedStep2) {
      this.reconnectAttempt = 0;
      this.setStatus("connected");
      if (this.pendingUpdates.length > 0) {
        this.flushPendingUpdates();
      }
    }
  }

  private applyRemoteUpdateImmediate(payload: Uint8Array): void {
    this.flushRemoteUpdates();
    try {
      Y.applyUpdate(this.doc, payload, REMOTE_ORIGIN);
    } catch {
      this.onFrameDropped?.("invalid_yjs_update");
    }
  }

  private applyRemoteUpdate(payload: Uint8Array): void {
    this.pendingRemoteUpdates.push(payload);
    if (this.pendingRemoteUpdates.length >= DEFAULT_MAX_PENDING_REMOTE_UPDATES) {
      this.flushRemoteUpdates();
      return;
    }
    if (this.remoteBatchRafId === null && this.remoteBatchTimer === null) {
      if (typeof requestAnimationFrame === "function") {
        this.remoteBatchRafId = requestAnimationFrame(() => {
          this.remoteBatchRafId = null;
          this.flushRemoteUpdates();
        });
      } else {
        this.remoteBatchTimer = setTimeout(() => {
          this.remoteBatchTimer = null;
          this.flushRemoteUpdates();
        }, 16);
      }
    }
  }

  private flushRemoteUpdates(): void {
    this.clearRemoteBatchTimer();
    if (this.disposed || this.pendingRemoteUpdates.length === 0) {
      return;
    }
    const batch = this.pendingRemoteUpdates;
    this.pendingRemoteUpdates = [];

    if (batch.length === 1) {
      const single = batch[0];
      if (single === undefined) return;
      try {
        Y.applyUpdate(this.doc, single, REMOTE_ORIGIN);
      } catch {
        this.onFrameDropped?.("invalid_yjs_update");
      }
      return;
    }

    this.doc.transact(() => {
      for (const update of batch) {
        try {
          Y.applyUpdate(this.doc, update, REMOTE_ORIGIN);
        } catch {
          this.onFrameDropped?.("invalid_yjs_update");
        }
      }
    }, REMOTE_ORIGIN);
  }

  private clearRemoteBatchTimer(): void {
    if (this.remoteBatchRafId !== null && typeof cancelAnimationFrame === "function") {
      cancelAnimationFrame(this.remoteBatchRafId);
      this.remoteBatchRafId = null;
    }
    if (this.remoteBatchTimer !== null) {
      clearTimeout(this.remoteBatchTimer);
      this.remoteBatchTimer = null;
    }
  }

  private flushPendingUpdates(): void {
    if (
      this.disposed ||
      this.readOnly ||
      this.pendingUpdates.length === 0 ||
      this.ws === null ||
      this.ws.readyState !== WS_OPEN ||
      !this.sentStep2
    ) {
      return;
    }

    const batch = this.pendingUpdates;
    this.pendingUpdates = [];

    let merged: Uint8Array;
    if (batch.length === 1) {
      const single = batch[0];
      if (single === undefined) return;
      merged = single;
    } else {
      merged = Y.mergeUpdates(batch);
    }

    const encoded = encodeUpdate(merged, this.maxFrameBytes);
    if (encoded === null) {
      this.onFrameDropped?.("outbound_update_too_large");
      return;
    }

    try {
      this.ws.send(encoded);
    } catch {
      // Socket close handler triggers reconnect and full state-vector resync.
    }
  }

  private scheduleReconnect(minDelayMs?: number): void {
    if (this.disposed || this.intentionalDisconnect) {
      return;
    }
    this.clearReconnectTimer();
    const backoff = computeReconnectDelayMs(
      this.reconnectAttempt,
      this.baseReconnectMs,
      this.maxReconnectMs,
      this.random,
    );
    const delayMs = minDelayMs !== undefined ? Math.max(backoff, minDelayMs) : backoff;
    this.reconnectAttempt += 1;
    this.setStatus("reconnecting");
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      void this.openConnection();
    }, delayMs);
  }

  private abortTicketFetch(): void {
    if (this.ticketAbort !== null) {
      this.ticketAbort.abort();
      this.ticketAbort = null;
    }
  }

  private closeActiveSocket(code: number, reason: string): void {
    const active = this.ws;
    if (active === null) return;
    this.ws = null;
    active.onopen = null;
    active.onmessage = null;
    active.onerror = null;
    active.onclose = null;
    try {
      active.close(code, reason);
    } catch {
      // Ignore close errors on already-closed sockets.
    }
  }

  private clearReconnectTimer(): void {
    if (this.reconnectTimer !== null) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }

  private clearBatchTimer(): void {
    if (this.batchTimer !== null) {
      clearTimeout(this.batchTimer);
      this.batchTimer = null;
    }
  }
}
