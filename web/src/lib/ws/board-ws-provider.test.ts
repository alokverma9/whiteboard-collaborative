import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as Y from "yjs";
import { ApiError } from "../api/client";
import type { WsTicketResponse } from "../api/types";
import { LOCAL_ORIGIN, REMOTE_ORIGIN, createBoardDoc, createObject, readAllObjects } from "../crdt";
import {
  BoardWsProvider,
  computeReconnectDelayMs,
  type ConnectionStatus,
  type WebSocketLike,
} from "./board-ws-provider";
import {
  FrameType,
  LIVE_STROKE_FLAG_START,
  decodeFrame,
  encodeLiveStroke,
  encodeSyncStep1,
  encodeSyncStep2,
  encodeUpdate,
} from "./protocol";

function requireDefined<T>(val: T | null | undefined, label = "value"): T {
  if (val === null || val === undefined) {
    throw new Error(`Expected ${label} to be defined`);
  }
  return val;
}

class FakeWebSocket implements WebSocketLike {
  readyState = 0;
  binaryType = "blob";
  onopen: ((ev: Event) => void) | null = null;
  onmessage: ((ev: MessageEvent) => void) | null = null;
  onerror: ((ev: Event) => void) | null = null;
  onclose: ((ev: CloseEvent) => void) | null = null;

  readonly sent: Uint8Array[] = [];
  readonly url: string;
  closedWith: { code?: number; reason?: string } | null = null;

  constructor(url: string) {
    this.url = url;
  }

  send(data: string | Blob | BufferSource): void {
    if (data instanceof Uint8Array) {
      this.sent.push(new Uint8Array(data));
    } else if (ArrayBuffer.isView(data)) {
      this.sent.push(new Uint8Array(data.buffer, data.byteOffset, data.byteLength));
    } else if (data instanceof ArrayBuffer) {
      this.sent.push(new Uint8Array(data));
    }
  }

  close(code?: number, reason?: string): void {
    this.readyState = 3;
    this.closedWith = {
      ...(code !== undefined ? { code } : {}),
      ...(reason !== undefined ? { reason } : {}),
    };
  }

  simulateOpen(): void {
    this.readyState = 1;
    this.onopen?.(new Event("open"));
  }

  simulateMessage(bytes: Uint8Array): void {
    const ab = bytes.slice().buffer;
    this.onmessage?.({ data: ab } as MessageEvent);
  }

  simulateClose(code: number, reason = ""): void {
    this.readyState = 3;
    this.onclose?.({ code, reason } as CloseEvent);
  }
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

describe("BoardWsProvider", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("performs ticket fetch, y-sync handshake, batched update send, and remote origin tagging", async () => {
    const doc = createBoardDoc({ clientId: 101, initializeMeta: false });
    const serverDoc = createBoardDoc({ clientId: 202, initializeMeta: false });
    createObject(serverDoc, {
      id: "remote-1",
      type: "rect",
      x: 10,
      y: 20,
      w: 100,
      h: 80,
      rotation: 0,
      createdBy: "peer-1",
      fill: "transparent",
      stroke: "#1b1c1f",
      strokeWidth: 2,
    });

    const sockets: FakeWebSocket[] = [];
    const statuses: ConnectionStatus[] = [];
    const observedOrigins: unknown[] = [];
    doc.on("afterTransaction", (txn) => {
      if (txn.changed.size > 0) {
        observedOrigins.push(txn.origin);
      }
    });

    const fetchTicket = vi.fn((boardId: string): Promise<WsTicketResponse> => {
      const idx = fetchTicket.mock.calls.length;
      return Promise.resolve({
        ticket: `t-${String(idx)}`,
        expiresAt: "2026-12-08T12:00:00Z",
        wsUrl: `ws://127.0.0.1:8080/ws/boards/${boardId}?ticket=t-${String(idx)}`,
      });
    });

    const provider = new BoardWsProvider({
      boardId: "01930000-0000-7000-8000-000000000010",
      doc,
      fetchTicket,
      batchMs: 25,
      createWebSocket: (url) => {
        const ws = new FakeWebSocket(url);
        sockets.push(ws);
        return ws;
      },
      onStatusChange: (s) => statuses.push(s),
    });

    provider.connect();
    await flushMicrotasks();

    expect(fetchTicket).toHaveBeenCalledTimes(1);
    const ws = requireDefined(sockets[0], "ws");

    ws.simulateOpen();
    expect(statuses).toContain("syncing");
    expect(ws.sent).toHaveLength(1);
    const sentStep1 = decodeFrame(requireDefined(ws.sent[0], "sent[0]"));
    expect(sentStep1?.type).toBe(FrameType.SyncStep1);

    const serverSv = Y.encodeStateVector(serverDoc);
    const serverDiff = Y.encodeStateAsUpdate(serverDoc, Y.encodeStateVector(doc));
    ws.simulateMessage(requireDefined(encodeSyncStep1(serverSv), "syncStep1"));
    ws.simulateMessage(requireDefined(encodeSyncStep2(serverDiff), "syncStep2"));

    expect(provider.getStatus()).toBe("connected");
    expect(decodeFrame(requireDefined(ws.sent[1], "sent[1]"))?.type).toBe(FrameType.SyncStep2);
    expect(readAllObjects(doc).valid.map((o) => o.id)).toEqual(["remote-1"]);
    expect(observedOrigins).toContain(REMOTE_ORIGIN);

    createObject(
      doc,
      {
        id: "local-1",
        type: "rect",
        x: 50,
        y: 60,
        w: 40,
        h: 40,
        rotation: 0,
        createdBy: "me",
        fill: "#d6e6ff",
        stroke: "#3e63dd",
        strokeWidth: 2,
      },
      LOCAL_ORIGIN,
    );
    createObject(
      doc,
      {
        id: "local-2",
        type: "rect",
        x: 90,
        y: 90,
        w: 40,
        h: 40,
        rotation: 0,
        createdBy: "me",
        fill: "#d6e6ff",
        stroke: "#3e63dd",
        strokeWidth: 2,
      },
      LOCAL_ORIGIN,
    );

    expect(ws.sent).toHaveLength(2);
    vi.advanceTimersByTime(25);
    expect(ws.sent).toHaveLength(3);
    const batchedUpdate = decodeFrame(requireDefined(ws.sent[2], "sent[2]"));
    expect(batchedUpdate?.type).toBe(FrameType.Update);

    if (batchedUpdate?.type === FrameType.Update) {
      Y.applyUpdate(serverDoc, batchedUpdate.payload);
    }
    expect(
      readAllObjects(serverDoc)
        .valid.map((o) => o.id)
        .sort(),
    ).toEqual(["local-1", "local-2", "remote-1"]);

    const peerDelta = (() => {
      const tmp = createBoardDoc({ clientId: 303, initializeMeta: false });
      Y.applyUpdate(tmp, Y.encodeStateAsUpdate(serverDoc));
      createObject(tmp, {
        id: "peer-2",
        type: "ellipse",
        x: 0,
        y: 0,
        w: 20,
        h: 20,
        rotation: 0,
        createdBy: "peer",
        fill: "transparent",
        stroke: "#1b1c1f",
        strokeWidth: 2,
      });
      return Y.encodeStateAsUpdate(tmp, Y.encodeStateVector(serverDoc));
    })();
    ws.simulateMessage(requireDefined(encodeUpdate(peerDelta), "peerUpdate"));
    vi.advanceTimersByTime(50);
    expect(ws.sent).toHaveLength(3);

    provider.dispose();
  });

  it("reconnects with exponential backoff + jitter and fetches a fresh ticket per attempt", async () => {
    const doc = createBoardDoc({ initializeMeta: false });
    const sockets: FakeWebSocket[] = [];
    let counter = 0;

    const fetchTicket = vi.fn((boardId: string): Promise<WsTicketResponse> => {
      counter += 1;
      return Promise.resolve({
        ticket: `ticket-${String(counter)}`,
        expiresAt: "2026-12-08T12:00:00Z",
        wsUrl: `ws://127.0.0.1:8080/ws/boards/${boardId}?ticket=ticket-${String(counter)}`,
      });
    });

    const provider = new BoardWsProvider({
      boardId: "01930000-0000-7000-8000-000000000010",
      doc,
      fetchTicket,
      baseReconnectMs: 500,
      maxReconnectMs: 4000,
      random: () => 1,
      createWebSocket: (url) => {
        const ws = new FakeWebSocket(url);
        sockets.push(ws);
        return ws;
      },
    });

    provider.connect();
    await flushMicrotasks();
    expect(sockets[0]?.url).toContain("ticket=ticket-1");

    sockets[0]?.simulateClose(1012, "restarting");
    expect(provider.getStatus()).toBe("reconnecting");

    vi.advanceTimersByTime(499);
    expect(fetchTicket).toHaveBeenCalledTimes(1);
    vi.advanceTimersByTime(1);
    await flushMicrotasks();
    expect(fetchTicket).toHaveBeenCalledTimes(2);
    expect(sockets[1]?.url).toContain("ticket=ticket-2");

    sockets[1]?.simulateClose(1006, "dropped");
    vi.advanceTimersByTime(999);
    expect(fetchTicket).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(1);
    await flushMicrotasks();
    expect(fetchTicket).toHaveBeenCalledTimes(3);
    expect(sockets[2]?.url).toContain("ticket=ticket-3");

    provider.dispose();
  });

  it("stops reconnecting on fatal 4403/4404 close codes and handles CONTROL / LIVE_STROKE", async () => {
    const doc = createBoardDoc({ initializeMeta: false });
    const sockets: FakeWebSocket[] = [];
    const onFatalError = vi.fn();
    const onControl = vi.fn();
    const onLiveStroke = vi.fn();

    const provider = new BoardWsProvider({
      boardId: "01930000-0000-7000-8000-000000000010",
      doc,
      fetchTicket: () =>
        Promise.resolve({
          ticket: "t-1",
          expiresAt: "2026-12-08T12:00:00Z",
          wsUrl: "ws://127.0.0.1:8080/ws/boards/01930000-0000-7000-8000-000000000010?ticket=t-1",
        }),
      createWebSocket: (url) => {
        const ws = new FakeWebSocket(url);
        sockets.push(ws);
        return ws;
      },
      onFatalError,
      onControl,
      onLiveStroke,
    });

    provider.connect();
    await flushMicrotasks();
    const ws = requireDefined(sockets[0], "ws");
    ws.simulateOpen();
    ws.simulateMessage(requireDefined(encodeSyncStep1(new Uint8Array([0])), "s1"));
    ws.simulateMessage(requireDefined(encodeSyncStep2(new Uint8Array([0, 0])), "s2"));

    const ctrlPayload = new TextEncoder().encode(
      JSON.stringify({ code: "read_only", detail: "Viewers cannot edit" }),
    );
    const ctrlRaw = new Uint8Array(1 + ctrlPayload.byteLength);
    ctrlRaw[0] = FrameType.Control;
    ctrlRaw.set(ctrlPayload, 1);
    ws.simulateMessage(ctrlRaw);
    expect(onControl).toHaveBeenCalledWith({ code: "read_only", detail: "Viewers cannot edit" });

    const liveBytes = requireDefined(
      encodeLiveStroke({
        strokeId: 42,
        flags: LIVE_STROKE_FLAG_START,
        points: [{ dx: 0, dy: 0 }],
        style: { originX: 10, originY: 20, width: 3, color: "#1b1c1f" },
      }),
      "liveBytes",
    );
    ws.simulateMessage(liveBytes);
    expect(onLiveStroke).toHaveBeenCalledTimes(1);

    ws.simulateClose(4403, "forbidden");
    expect(provider.getStatus()).toBe("disconnected");
    expect(onFatalError).toHaveBeenCalledWith("forbidden");

    vi.advanceTimersByTime(60_000);
    expect(sockets).toHaveLength(1);

    provider.dispose();
  });

  it("stops reconnecting when ticket fetch returns 403 and transitions offline when navigator is offline", async () => {
    const doc = createBoardDoc({ initializeMeta: false });
    const onFatalError = vi.fn();
    let online = false;

    const offlineProvider = new BoardWsProvider({
      boardId: "01930000-0000-7000-8000-000000000010",
      doc,
      fetchTicket: () =>
        Promise.reject(new ApiError({ status: 403, code: "forbidden", detail: "Denied" })),
      isOnline: () => online,
      onFatalError,
    });

    offlineProvider.connect();
    expect(offlineProvider.getStatus()).toBe("offline");

    online = true;
    window.dispatchEvent(new Event("online"));
    await flushMicrotasks();
    expect(onFatalError).toHaveBeenCalledWith("forbidden");
    expect(offlineProvider.getStatus()).toBe("disconnected");
    offlineProvider.dispose();
  });

  it("computes bounded exponential backoff with jitter", () => {
    expect(computeReconnectDelayMs(0, 500, 30_000, () => 0)).toBe(250);
    expect(computeReconnectDelayMs(0, 500, 30_000, () => 1)).toBe(500);
    expect(computeReconnectDelayMs(3, 500, 30_000, () => 1)).toBe(4000);
    expect(computeReconnectDelayMs(10, 500, 30_000, () => 1)).toBe(30_000);
  });

  it("batches multiple remote updates arriving in the same frame into a single doc transaction", async () => {
    const doc = createBoardDoc({ clientId: 101, initializeMeta: false });
    const peerDoc = createBoardDoc({ clientId: 303, initializeMeta: false });
    const sockets: FakeWebSocket[] = [];

    const provider = new BoardWsProvider({
      boardId: "01930000-0000-7000-8000-000000000010",
      doc,
      fetchTicket: () =>
        Promise.resolve({
          ticket: "t-batch",
          expiresAt: "2026-12-08T12:00:00Z",
          wsUrl:
            "ws://127.0.0.1:8080/ws/boards/01930000-0000-7000-8000-000000000010?ticket=t-batch",
        }),
      createWebSocket: (url) => {
        const ws = new FakeWebSocket(url);
        sockets.push(ws);
        return ws;
      },
    });

    provider.connect();
    await flushMicrotasks();
    const ws = requireDefined(sockets[0], "ws");
    ws.simulateOpen();
    ws.simulateMessage(requireDefined(encodeSyncStep1(Y.encodeStateVector(peerDoc)), "step1"));
    ws.simulateMessage(requireDefined(encodeSyncStep2(new Uint8Array([0, 0])), "step2"));

    let observerCalls = 0;
    doc.getMap("objects").observeDeep(() => {
      observerCalls += 1;
    });

    for (let i = 0; i < 20; i += 1) {
      const prevSv = Y.encodeStateVector(peerDoc);
      createObject(peerDoc, {
        id: `batch-obj-${String(i)}`,
        type: "rect",
        x: i * 10,
        y: 0,
        w: 20,
        h: 20,
        rotation: 0,
        createdBy: "peer",
        fill: "transparent",
        stroke: "#1b1c1f",
        strokeWidth: 2,
      });
      const delta = Y.encodeStateAsUpdate(peerDoc, prevSv);
      ws.simulateMessage(requireDefined(encodeUpdate(delta), `update-${String(i)}`));
    }

    // Before the frame flushes, updates are buffered; after advancing one frame, all 20 apply in 1 transaction.
    expect(observerCalls).toBe(0);
    vi.advanceTimersByTime(20);
    expect(observerCalls).toBe(1);
    expect(readAllObjects(doc).valid).toHaveLength(20);
    provider.dispose();
  });
});
