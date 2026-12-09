import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import axe from "axe-core";
import { MemoryRouter, Route, Routes } from "react-router";
import { describe, expect, it, vi } from "vitest";
import * as Y from "yjs";
import { ToastProvider } from "../../components/ui/toast";
import { TooltipProvider } from "../../components/ui/tooltip";
import { ApiProvider } from "../../lib/api/api-provider";
import type { ApiClient } from "../../lib/api/client";
import type { AuthSession } from "../../lib/auth/auth-context";
import { AuthProvider } from "../../lib/auth/clerk-auth-provider";
import { EDITOR_CONTENT, ERROR_CONTENT } from "../../lib/content/strings";
import { createBoardDoc, createObject } from "../../lib/crdt";
import { ThemeProvider } from "../../lib/theme/theme-provider";
import {
  FrameType,
  decodeFrame,
  encodeSyncStep1,
  encodeSyncStep2,
  encodeUpdate,
  type WebSocketLike,
} from "../../lib/ws";
import { BoardEditorPage } from "./board-editor-page";
import type { BoardController } from "./canvas-controller";
import { ConnectionStatusChip } from "./connection-status-chip";

const SIGNED_IN: AuthSession = {
  isConfigured: false,
  isLoaded: true,
  isSignedIn: true,
  userId: "user-1",
  displayName: "Ada Lovelace",
  avatarUrl: null,
  getToken: () => Promise.resolve("jwt-token"),
  signOut: () => Promise.resolve(undefined),
};

function renderEditor(props?: {
  readOnly?: boolean;
  onControllerReady?: (c: BoardController) => void;
}) {
  return render(
    <ThemeProvider>
      <TooltipProvider>
        <AuthProvider sessionOverride={SIGNED_IN}>
          <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000010"]}>
            <Routes>
              <Route path="/b/:id" element={<BoardEditorPage {...props} />} />
            </Routes>
          </MemoryRouter>
        </AuthProvider>
      </TooltipProvider>
    </ThemeProvider>,
  );
}

describe("BoardEditorPage chrome & shortcuts", () => {
  it("renders canvas, floating toolbar, empty hint, handles keyboard shortcuts, and passes axe", async () => {
    const { container } = renderEditor();

    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    expect(canvas).toBeInTheDocument();
    expect(screen.getByText(EDITOR_CONTENT.emptyHint)).toBeInTheDocument();

    // Press P to switch to Pen tool -> inspector appears
    fireEvent.keyDown(window, { key: "p" });
    const penBtn = screen.getByRole("button", { name: EDITOR_CONTENT.tools.pen });
    expect(penBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByLabelText(EDITOR_CONTENT.inspectorAriaLabel)).toBeInTheDocument();

    // Live region announces tool selection
    expect(screen.getByRole("status")).toHaveTextContent("Pen (P) tool selected.");

    // Press ? to open shortcuts dialog
    fireEvent.keyDown(window, { key: "?" });
    expect(
      screen.getByRole("dialog", { name: EDITOR_CONTENT.shortcutsDialog.title }),
    ).toBeInTheDocument();

    const axeResults = await axe.run(container);
    expect(axeResults.violations).toEqual([]);
  });

  it("replaces drawing toolbar with view-only banner when readOnly prop is true", () => {
    renderEditor({ readOnly: true });

    expect(screen.getByText(EDITOR_CONTENT.viewOnlyBanner)).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.tools.pen }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.undoLabel }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.redoLabel }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.tools.hand })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.tools.select })).toBeInTheDocument();
  });

  it("opens inline text overlay when placing a sticky note", () => {
    const ctrlRef: { current: BoardController | null } = { current: null };
    renderEditor({
      onControllerReady: (c) => {
        ctrlRef.current = c;
      },
    });

    fireEvent.keyDown(window, { key: "n" });
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerDown(canvas, { clientX: 300, clientY: 250, button: 0, pointerId: 1 });

    const input = screen.getByLabelText(EDITOR_CONTENT.textInputLabel);
    expect(input).toBeInTheDocument();
    fireEvent.change(input, { target: { value: "Hello board" } });
    fireEvent.keyDown(input, { key: "Escape" });

    expect(ctrlRef.current?.getObjects()).toHaveLength(1);
    const created = ctrlRef.current?.getObjects()[0];
    expect(created?.type).toBe("sticky");
    if (created?.type === "sticky") {
      expect(created.text).toBe("Hello board");
    }
  });

  it("places text without losing focus on mousedown and preserves edit mode across style changes", () => {
    const ctrlRef: { current: BoardController | null } = { current: null };
    renderEditor({
      onControllerReady: (c) => {
        ctrlRef.current = c;
      },
    });

    fireEvent.keyDown(window, { key: "t" });
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerDown(canvas, { clientX: 280, clientY: 220, button: 0, pointerId: 1 });

    // Real browsers dispatch mousedown right after pointerdown; it must be prevented while editing.
    const mouseDownEvt = new MouseEvent("mousedown", {
      bubbles: true,
      cancelable: true,
      button: 0,
    });
    const notPrevented = canvas.dispatchEvent(mouseDownEvt);
    expect(notPrevented).toBe(false);

    const input = screen.getByLabelText(EDITOR_CONTENT.textInputLabel);
    expect(input).toBeInTheDocument();

    // Changing font size in StyleInspector while empty must not blur/delete the text box.
    const sizeBtn = screen.getByRole("button", { name: "28" });
    const inspectorMouseDown = new MouseEvent("mousedown", {
      bubbles: true,
      cancelable: true,
      button: 0,
    });
    expect(sizeBtn.dispatchEvent(inspectorMouseDown)).toBe(false);
    fireEvent.click(sizeBtn);
    expect(screen.getByLabelText(EDITOR_CONTENT.textInputLabel)).toBeInTheDocument();

    fireEvent.change(input, { target: { value: "Hello Inkroom" } });
    fireEvent.pointerDown(canvas, { clientX: 600, clientY: 500, button: 0, pointerId: 1 });

    expect(screen.queryByLabelText(EDITOR_CONTENT.textInputLabel)).not.toBeInTheDocument();
    expect(ctrlRef.current?.getObjects()).toHaveLength(1);
    const created = ctrlRef.current?.getObjects()[0];
    expect(created?.type).toBe("text");
    if (created?.type === "text") {
      expect(created.text).toBe("Hello Inkroom");
      expect(created.fontSize).toBe(28);
    }
  });

  it("renders ConnectionStatusChip for all statuses and connects BoardEditorPage with batched sync + undo isolation", async () => {
    const { container, rerender } = render(<ConnectionStatusChip status="syncing" />);
    expect(screen.getByText(EDITOR_CONTENT.statusChip.syncing)).toBeInTheDocument();
    rerender(<ConnectionStatusChip status="connected" />);
    expect(screen.getByText(EDITOR_CONTENT.statusChip.connected)).toBeInTheDocument();
    rerender(<ConnectionStatusChip status="reconnecting" />);
    expect(screen.getByText(EDITOR_CONTENT.statusChip.reconnecting)).toBeInTheDocument();
    rerender(<ConnectionStatusChip status="offline" />);
    expect(screen.getByText(EDITOR_CONTENT.statusChip.offline)).toBeInTheDocument();
    expect((await axe.run(container)).violations).toEqual([]);

    let activeSocket: {
      readyState: number;
      binaryType: string;
      onopen: ((ev: Event) => void) | null;
      onmessage: ((ev: MessageEvent) => void) | null;
      onerror: ((ev: Event) => void) | null;
      onclose: ((ev: CloseEvent) => void) | null;
      sent: Uint8Array[];
      send: (data: string | Blob | BufferSource) => void;
      close: () => void;
    } | null = null;

    const apiClient: ApiClient = {
      getPlans: () => Promise.resolve({ plans: [] }),
      getMe: () => Promise.reject(new Error("unused")),
      listBoards: () => Promise.resolve({ items: [], nextCursor: null }),
      getBoard: (id) =>
        Promise.resolve({
          id,
          title: "Live Board",
          visibility: "private",
          ownerId: "01930000-0000-7000-8000-000000000001",
          workspaceId: null,
          myRole: "editor",
          objectCount: 0,
          updatedAt: "2026-12-08T00:00:00Z",
          createdAt: "2026-12-08T00:00:00Z",
        }),
      createBoard: () => Promise.reject(new Error("unused")),
      renameBoard: () => Promise.reject(new Error("unused")),
      deleteBoard: () => Promise.resolve(undefined),
      listMembers: () => Promise.resolve([]),
      updateMemberRole: () => Promise.reject(new Error("unused")),
      removeMember: () => Promise.resolve(undefined),
      listShareLinks: () => Promise.resolve([]),
      createShareLink: () => Promise.reject(new Error("unused")),
      revokeShareLink: () => Promise.resolve(undefined),
      redeemShareLink: () => Promise.reject(new Error("unused")),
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
      createWsTicket: vi.fn((boardId: string) =>
        Promise.resolve({
          ticket: "live-ticket",
          expiresAt: "2026-12-08T01:00:00Z",
          wsUrl: `ws://127.0.0.1:8080/ws/boards/${boardId}?ticket=live-ticket`,
        }),
      ),
    };

    const ctrlRef: { current: BoardController | null } = { current: null };

    render(
      <ThemeProvider>
        <TooltipProvider>
          <ToastProvider>
            <AuthProvider sessionOverride={SIGNED_IN}>
              <ApiProvider client={apiClient}>
                <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000010"]}>
                  <Routes>
                    <Route
                      path="/b/:id"
                      element={
                        <BoardEditorPage
                          onControllerReady={(c) => {
                            ctrlRef.current = c;
                          }}
                          createWebSocket={() => {
                            const sock: WebSocketLike & { sent: Uint8Array[]; readyState: number } =
                              {
                                readyState: 0,
                                binaryType: "blob",
                                onopen: null,
                                onmessage: null,
                                onerror: null,
                                onclose: null,
                                sent: [],
                                send(data) {
                                  if (data instanceof Uint8Array) {
                                    sock.sent.push(new Uint8Array(data));
                                  }
                                },
                                close() {
                                  sock.readyState = 3;
                                },
                              };
                            activeSocket = sock;
                            return sock;
                          }}
                        />
                      }
                    />
                  </Routes>
                </MemoryRouter>
              </ApiProvider>
            </AuthProvider>
          </ToastProvider>
        </TooltipProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(activeSocket).not.toBeNull();
    });

    act(() => {
      if (activeSocket === null) return;
      activeSocket.readyState = 1;
      activeSocket.onopen?.(new Event("open"));
      const s1 = encodeSyncStep1(new Uint8Array([0]));
      const s2 = encodeSyncStep2(new Uint8Array([0, 0]));
      if (s1) activeSocket.onmessage?.({ data: s1.slice().buffer } as MessageEvent);
      if (s2) activeSocket.onmessage?.({ data: s2.slice().buffer } as MessageEvent);
    });

    await waitFor(() => {
      expect(screen.getByText(EDITOR_CONTENT.statusChip.connected)).toBeInTheDocument();
    });

    // Apply remote object via WS UPDATE -> must appear and NOT be undone by local Ctrl+Z
    const remoteDoc = createBoardDoc({ clientId: 999, initializeMeta: false });
    createObject(remoteDoc, {
      id: "remote-shape",
      type: "rect",
      x: 40,
      y: 40,
      w: 80,
      h: 60,
      rotation: 0,
      createdBy: "peer-user",
      fill: "transparent",
      stroke: "#3e63dd",
      strokeWidth: 2,
    });
    const remoteUpdateFrame = encodeUpdate(Y.encodeStateAsUpdate(remoteDoc));
    act(() => {
      if (remoteUpdateFrame && activeSocket) {
        activeSocket.onmessage?.({ data: remoteUpdateFrame.slice().buffer } as MessageEvent);
      }
    });
    await waitFor(() => {
      expect(ctrlRef.current?.getObjects().map((o) => o.id)).toEqual(["remote-shape"]);
    });

    expect(screen.getByRole("button", { name: EDITOR_CONTENT.undoLabel })).toBeDisabled();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.redoLabel })).toBeDisabled();

    // Local edit -> batched out, and Ctrl+Z reverts only local edit while preserving remote-shape
    fireEvent.keyDown(window, { key: "r" });
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerDown(canvas, { clientX: 200, clientY: 200, button: 0, pointerId: 1 });
    fireEvent.pointerMove(canvas, { clientX: 280, clientY: 260, button: 0, pointerId: 1 });
    fireEvent.pointerUp(canvas, { clientX: 280, clientY: 260, button: 0, pointerId: 1 });

    expect(ctrlRef.current?.getObjects()).toHaveLength(2);
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.undoLabel })).toBeEnabled();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.redoLabel })).toBeDisabled();
    await waitFor(() => {
      const sentTypes = activeSocket?.sent.map((b) => decodeFrame(b)?.type) ?? [];
      expect(sentTypes).toContain(FrameType.Update);
    });

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    await waitFor(() => {
      expect(ctrlRef.current?.getObjects().map((o) => o.id)).toEqual(["remote-shape"]);
    });
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.undoLabel })).toBeDisabled();
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.redoLabel })).toBeEnabled();

    fireEvent.click(screen.getByRole("button", { name: EDITOR_CONTENT.redoLabel }));
    expect(ctrlRef.current?.getObjects()).toHaveLength(2);
    expect(screen.getByRole("button", { name: EDITOR_CONTENT.redoLabel })).toBeDisabled();
  });

  it("renders presence AvatarStack, announces joins/leaves in live region, and sends throttled PRESENCE_LOCAL", async () => {
    function buildPresenceBatchFrame(opts: {
      joins?: readonly { connId: number; name: string; color: string }[];
      leaves?: readonly number[];
    }): Uint8Array {
      const joins = opts.joins ?? [];
      const leaves = opts.leaves ?? [];
      const enc = new TextEncoder();
      const parts: number[] = [FrameType.PresenceBatch, 0, joins.length];
      for (const j of joins) {
        parts.push(
          (j.connId >>> 24) & 0xff,
          (j.connId >>> 16) & 0xff,
          (j.connId >>> 8) & 0xff,
          j.connId & 0xff,
        );
        for (let i = 0; i < 16; i += 1) parts.push(i === 15 ? j.connId & 0xff : 0x11);
        const nb = enc.encode(j.name);
        parts.push(nb.length, ...nb);
        const cb = enc.encode(j.color);
        parts.push(cb.length, ...cb);
      }
      parts.push(leaves.length);
      for (const id of leaves) {
        parts.push((id >>> 24) & 0xff, (id >>> 16) & 0xff, (id >>> 8) & 0xff, id & 0xff);
      }
      return new Uint8Array(parts);
    }

    let activeSocket: {
      readyState: number;
      binaryType: string;
      onopen: ((ev: Event) => void) | null;
      onmessage: ((ev: MessageEvent) => void) | null;
      onerror: ((ev: Event) => void) | null;
      onclose: ((ev: CloseEvent) => void) | null;
      sent: Uint8Array[];
      send: (data: string | Blob | BufferSource) => void;
      close: () => void;
    } | null = null;

    const apiClient: ApiClient = {
      getPlans: () => Promise.resolve({ plans: [] }),
      getMe: () =>
        Promise.resolve({
          id: "01930000-0000-7000-8000-0000000000aa",
          displayName: "Ada Lovelace",
          avatarUrl: null,
          plan: "free",
          boardCount: 1,
          limits: {
            tier: "free",
            maxBoards: 3,
            maxCollaboratorsPerBoard: 3,
            maxObjectsPerBoard: 2000,
            maxDocBytes: 1_000_000,
            exportFormats: ["png", "svg"],
            versionHistoryDays: null,
            workspacesEnabled: false,
            configurable: false,
          },
        }),
      listBoards: () => Promise.resolve({ items: [], nextCursor: null }),
      getBoard: (id) =>
        Promise.resolve({
          id,
          title: "Presence Board",
          visibility: "private",
          ownerId: "01930000-0000-7000-8000-0000000000aa",
          workspaceId: null,
          myRole: "editor",
          objectCount: 0,
          updatedAt: "2026-12-08T00:00:00Z",
          createdAt: "2026-12-08T00:00:00Z",
        }),
      createBoard: () => Promise.reject(new Error("unused")),
      renameBoard: () => Promise.reject(new Error("unused")),
      deleteBoard: () => Promise.resolve(undefined),
      listMembers: () => Promise.resolve([]),
      updateMemberRole: () => Promise.reject(new Error("unused")),
      removeMember: () => Promise.resolve(undefined),
      listShareLinks: () => Promise.resolve([]),
      createShareLink: () => Promise.reject(new Error("unused")),
      revokeShareLink: () => Promise.resolve(undefined),
      redeemShareLink: () => Promise.reject(new Error("unused")),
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
      createWsTicket: () =>
        Promise.resolve({
          ticket: "presence-ticket",
          expiresAt: "2026-12-08T01:00:00Z",
          wsUrl:
            "ws://127.0.0.1:8080/ws/boards/01930000-0000-7000-8000-000000000010?ticket=presence-ticket",
        }),
    };

    render(
      <ThemeProvider>
        <TooltipProvider>
          <ToastProvider>
            <AuthProvider sessionOverride={SIGNED_IN}>
              <ApiProvider client={apiClient}>
                <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000010"]}>
                  <Routes>
                    <Route
                      path="/b/:id"
                      element={
                        <BoardEditorPage
                          createWebSocket={() => {
                            const sock: WebSocketLike & { sent: Uint8Array[]; readyState: number } =
                              {
                                readyState: 0,
                                binaryType: "blob",
                                onopen: null,
                                onmessage: null,
                                onerror: null,
                                onclose: null,
                                sent: [],
                                send(data) {
                                  if (data instanceof Uint8Array) {
                                    sock.sent.push(new Uint8Array(data));
                                  }
                                },
                                close() {
                                  sock.readyState = 3;
                                },
                              };
                            activeSocket = sock;
                            return sock;
                          }}
                        />
                      }
                    />
                  </Routes>
                </MemoryRouter>
              </ApiProvider>
            </AuthProvider>
          </ToastProvider>
        </TooltipProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(activeSocket).not.toBeNull();
    });

    act(() => {
      if (activeSocket === null) return;
      activeSocket.readyState = 1;
      activeSocket.onopen?.(new Event("open"));
      const s1 = encodeSyncStep1(new Uint8Array([0]));
      const s2 = encodeSyncStep2(new Uint8Array([0, 0]));
      if (s1) activeSocket.onmessage?.({ data: s1.slice().buffer } as MessageEvent);
      if (s2) activeSocket.onmessage?.({ data: s2.slice().buffer } as MessageEvent);
    });

    await waitFor(() => {
      expect(screen.getByTestId("presence-avatar-stack")).toBeInTheDocument();
    });
    expect(screen.getByLabelText("1 collaborators")).toBeInTheDocument();

    // Remote peer joins -> avatar stack grows to 2 and live region announces join
    act(() => {
      const joinBatch = buildPresenceBatchFrame({
        joins: [{ connId: 7, name: "Bob", color: "#3e63dd" }],
      });
      activeSocket?.onmessage?.({ data: joinBatch.slice().buffer } as MessageEvent);
    });
    expect(screen.getByLabelText("2 collaborators")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Bob joined.");

    // Pointer move emits 0x10 PRESENCE_LOCAL
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerMove(canvas, { clientX: 180, clientY: 220, pointerId: 1 });
    await waitFor(() => {
      const presenceFrames =
        activeSocket?.sent.filter((b) => b.byteLength > 1 && b[0] === FrameType.PresenceLocal) ??
        [];
      expect(presenceFrames.length).toBeGreaterThanOrEqual(1);
    });

    // Remote peer leaves -> avatar stack returns to 1 and live region announces leave
    act(() => {
      const leaveBatch = buildPresenceBatchFrame({ leaves: [7] });
      activeSocket?.onmessage?.({ data: leaveBatch.slice().buffer } as MessageEvent);
    });
    expect(screen.getByLabelText("1 collaborators")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Bob left.");
  });

  it("downgrades toolbar live on CONTROL role_changed and handles 4403 revocation", async () => {
    let activeSocket: (WebSocketLike & { sent: Uint8Array[]; readyState: number }) | null = null;
    let currentRole: "editor" | "viewer" = "editor";

    const apiClient: ApiClient = {
      getPlans: () => Promise.reject(new Error("unused")),
      getMe: () =>
        Promise.resolve({
          id: "01930000-0000-7000-8000-000000000001",
          displayName: "Ada Lovelace",
          avatarUrl: null,
          plan: "free",
          boardCount: 1,
          limits: {
            tier: "free",
            maxBoards: 3,
            maxCollaboratorsPerBoard: 3,
            maxObjectsPerBoard: 1000,
            maxDocBytes: 2_097_152,
            exportFormats: ["png", "svg"],
            versionHistoryDays: null,
            workspacesEnabled: false,
            configurable: false,
          },
        }),
      listBoards: () => Promise.resolve({ items: [], nextCursor: null }),
      getBoard: (id) =>
        Promise.resolve({
          id,
          title: "Live ACL Board",
          visibility: "private",
          ownerId: "01930000-0000-7000-8000-0000000000aa",
          workspaceId: null,
          myRole: currentRole,
          objectCount: 0,
          updatedAt: "2026-12-08T00:00:00Z",
          createdAt: "2026-12-08T00:00:00Z",
        }),
      createBoard: () => Promise.reject(new Error("unused")),
      renameBoard: () => Promise.reject(new Error("unused")),
      deleteBoard: () => Promise.resolve(undefined),
      listMembers: () => Promise.resolve([]),
      updateMemberRole: () => Promise.reject(new Error("unused")),
      removeMember: () => Promise.resolve(undefined),
      listShareLinks: () => Promise.resolve([]),
      createShareLink: () => Promise.reject(new Error("unused")),
      revokeShareLink: () => Promise.resolve(undefined),
      redeemShareLink: () => Promise.reject(new Error("unused")),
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
      createWsTicket: () =>
        Promise.resolve({
          ticket: "acl-ticket",
          expiresAt: "2026-12-08T01:00:00Z",
          wsUrl:
            "ws://127.0.0.1:8080/ws/boards/01930000-0000-7000-8000-000000000010?ticket=acl-ticket",
        }),
    };

    render(
      <ThemeProvider>
        <TooltipProvider>
          <ToastProvider>
            <AuthProvider sessionOverride={SIGNED_IN}>
              <ApiProvider client={apiClient}>
                <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000010"]}>
                  <Routes>
                    <Route
                      path="/b/:id"
                      element={
                        <BoardEditorPage
                          createWebSocket={() => {
                            const sock: WebSocketLike & { sent: Uint8Array[]; readyState: number } =
                              {
                                readyState: 0,
                                binaryType: "arraybuffer",
                                onopen: null,
                                onmessage: null,
                                onerror: null,
                                onclose: null,
                                sent: [],
                                send(data) {
                                  if (data instanceof Uint8Array) {
                                    sock.sent.push(new Uint8Array(data));
                                  }
                                },
                                close() {
                                  sock.readyState = 3;
                                },
                              };
                            activeSocket = sock;
                            return sock;
                          }}
                        />
                      }
                    />
                  </Routes>
                </MemoryRouter>
              </ApiProvider>
            </AuthProvider>
          </ToastProvider>
        </TooltipProvider>
      </ThemeProvider>,
    );

    await waitFor(() => {
      expect(activeSocket).not.toBeNull();
    });

    act(() => {
      if (activeSocket === null) return;
      activeSocket.readyState = 1;
      activeSocket.onopen?.(new Event("open"));
      const s1 = encodeSyncStep1(new Uint8Array([0]));
      const s2 = encodeSyncStep2(new Uint8Array([0, 0]));
      if (s1) activeSocket.onmessage?.({ data: s1.slice().buffer } as MessageEvent);
      if (s2) activeSocket.onmessage?.({ data: s2.slice().buffer } as MessageEvent);
    });

    await waitFor(() => {
      expect(screen.getByRole("button", { name: EDITOR_CONTENT.tools.pen })).toBeInTheDocument();
    });

    // Server downgrades user to viewer and emits CONTROL role_changed
    currentRole = "viewer";
    act(() => {
      const payload = new TextEncoder().encode(
        JSON.stringify({
          code: "role_changed",
          detail: "Your board role changed to viewer.",
        }),
      );
      const ctrl = new Uint8Array(1 + payload.byteLength);
      ctrl[0] = FrameType.Control;
      ctrl.set(payload, 1);
      activeSocket?.onmessage?.({ data: ctrl.buffer } as MessageEvent);
    });

    await waitFor(() => {
      const viewOnlyBar = screen.getByRole("region", { name: EDITOR_CONTENT.toolbarAriaLabel });
      expect(viewOnlyBar).toHaveTextContent(EDITOR_CONTENT.viewOnlyBanner);
    });
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.tools.pen }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.undoLabel }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: EDITOR_CONTENT.redoLabel }),
    ).not.toBeInTheDocument();

    // Server revokes user with 4403
    act(() => {
      activeSocket?.onclose?.(new CloseEvent("close", { code: 4403, reason: "forbidden" }));
    });

    await waitFor(() => {
      expect(screen.getAllByText(ERROR_CONTENT.removedFromBoard).length).toBeGreaterThanOrEqual(1);
    });
    expect(screen.getByTestId("access-revoked-banner")).toBeInTheDocument();
    expect(screen.getByTestId("download-local-copy-button")).toBeInTheDocument();
    expect(screen.getByTestId("connection-status-chip")).toHaveAttribute(
      "data-status",
      "disconnected",
    );
  });

  it("shows offline banner, back-online toast on reconnect, and doc limit warning when plan cap exceeded", async () => {
    const sockets: {
      readyState: number;
      binaryType: string;
      onopen: ((ev: Event) => void) | null;
      onmessage: ((ev: MessageEvent) => void) | null;
      onerror: ((ev: Event) => void) | null;
      onclose: ((ev: CloseEvent) => void) | null;
      sent: Uint8Array[];
      send: (data: string | Blob | BufferSource) => void;
      close: () => void;
    }[] = [];

    const apiClient: ApiClient = {
      getPlans: () => Promise.resolve({ plans: [] }),
      getMe: () =>
        Promise.resolve({
          id: "01930000-0000-7000-8000-0000000000aa",
          displayName: "Ada Lovelace",
          avatarUrl: null,
          plan: "free",
          boardCount: 1,
          limits: {
            tier: "free",
            maxBoards: 3,
            maxCollaboratorsPerBoard: 3,
            maxObjectsPerBoard: 1,
            maxDocBytes: 1_000_000,
            exportFormats: ["png", "svg"],
            versionHistoryDays: null,
            workspacesEnabled: false,
            configurable: false,
          },
        }),
      listBoards: () => Promise.resolve({ items: [], nextCursor: null }),
      getBoard: (id) =>
        Promise.resolve({
          id,
          title: "Offline Board",
          visibility: "private",
          ownerId: "01930000-0000-7000-8000-0000000000aa",
          workspaceId: null,
          myRole: "owner",
          objectCount: 0,
          updatedAt: "2026-01-01T00:00:00.000Z",
          createdAt: "2026-01-01T00:00:00.000Z",
        }),
      createBoard: () => Promise.reject(new Error("unused")),
      renameBoard: () => Promise.reject(new Error("unused")),
      deleteBoard: () => Promise.resolve(undefined),
      listMembers: () => Promise.resolve([]),
      updateMemberRole: () => Promise.reject(new Error("unused")),
      removeMember: () => Promise.resolve(undefined),
      listShareLinks: () => Promise.resolve([]),
      createShareLink: () => Promise.reject(new Error("unused")),
      revokeShareLink: () => Promise.resolve(undefined),
      redeemShareLink: () => Promise.reject(new Error("unused")),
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
      createWsTicket: () =>
        Promise.resolve({
          ticket: "t-offline",
          expiresAt: "2026-01-01T00:01:00.000Z",
          wsUrl: "ws://localhost:8080/ws/boards/01930000-0000-7000-8000-000000000001?ticket=t",
        }),
    };

    const ctrlRef: { current: BoardController | null } = { current: null };
    const createObjectUrlSpy = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:local-copy");
    const revokeObjectUrlSpy = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => {});

    try {
      render(
        <ThemeProvider>
          <TooltipProvider>
            <ToastProvider>
              <AuthProvider sessionOverride={SIGNED_IN}>
                <ApiProvider client={apiClient}>
                  <MemoryRouter initialEntries={["/b/01930000-0000-7000-8000-000000000001"]}>
                    <Routes>
                      <Route
                        path="/b/:id"
                        element={
                          <BoardEditorPage
                            onControllerReady={(ctrl) => {
                              ctrlRef.current = ctrl;
                            }}
                            createWebSocket={() => {
                              const sock = {
                                readyState: 0,
                                binaryType: "arraybuffer",
                                onopen: null as ((ev: Event) => void) | null,
                                onmessage: null as ((ev: MessageEvent) => void) | null,
                                onerror: null as ((ev: Event) => void) | null,
                                onclose: null as ((ev: CloseEvent) => void) | null,
                                sent: [] as Uint8Array[],
                                send(data: string | Blob | BufferSource) {
                                  if (data instanceof Uint8Array) {
                                    sock.sent.push(new Uint8Array(data));
                                  }
                                },
                                close() {
                                  sock.readyState = 3;
                                },
                              };
                              sockets.push(sock);
                              return sock;
                            }}
                          />
                        }
                      />
                    </Routes>
                  </MemoryRouter>
                </ApiProvider>
              </AuthProvider>
            </ToastProvider>
          </TooltipProvider>
        </ThemeProvider>,
      );

      await waitFor(() => {
        expect(sockets.length).toBeGreaterThanOrEqual(1);
      });

      const completeSync = (sock: (typeof sockets)[number]) => {
        sock.readyState = 1;
        sock.onopen?.(new Event("open"));
        const s1 = encodeSyncStep1(new Uint8Array([0]));
        const s2 = encodeSyncStep2(new Uint8Array([0, 0]));
        if (s1) sock.onmessage?.({ data: s1.slice().buffer } as MessageEvent);
        if (s2) sock.onmessage?.({ data: s2.slice().buffer } as MessageEvent);
      };

      act(() => {
        const firstSocket = sockets[0];
        if (firstSocket !== undefined) {
          completeSync(firstSocket);
        }
      });

      await waitFor(() => {
        expect(screen.getByText(EDITOR_CONTENT.statusChip.connected)).toBeInTheDocument();
      });

      // Simulate browser going offline -> persistent offline banner appears
      act(() => {
        window.dispatchEvent(new Event("offline"));
      });
      await waitFor(() => {
        expect(screen.getByTestId("offline-banner")).toHaveTextContent(
          EDITOR_CONTENT.offlineBanner,
        );
      });

      // Draw 2 rectangles while offline (exceeds maxObjectsPerBoard: 1)
      fireEvent.keyDown(window, { key: "r" });
      const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
      for (let i = 0; i < 2; i += 1) {
        const offset = i * 100;
        fireEvent.pointerDown(canvas, {
          clientX: 100 + offset,
          clientY: 100,
          button: 0,
          pointerId: 1,
        });
        fireEvent.pointerMove(canvas, {
          clientX: 160 + offset,
          clientY: 160,
          button: 0,
          pointerId: 1,
        });
        fireEvent.pointerUp(canvas, {
          clientX: 160 + offset,
          clientY: 160,
          button: 0,
          pointerId: 1,
        });
      }
      expect(ctrlRef.current?.getObjects()).toHaveLength(2);

      await waitFor(
        () => {
          expect(screen.getByTestId("doc-limit-banner")).toHaveTextContent(
            EDITOR_CONTENT.docLimitWarning,
          );
        },
        { timeout: 2500 },
      );

      // Simulate browser coming back online -> reconnects and shows back-online toast
      act(() => {
        window.dispatchEvent(new Event("online"));
      });
      await waitFor(() => {
        expect(sockets.length).toBeGreaterThanOrEqual(2);
      });
      act(() => {
        const latestSocket = sockets[sockets.length - 1];
        if (latestSocket !== undefined) {
          completeSync(latestSocket);
        }
      });

      await waitFor(() => {
        expect(screen.queryByTestId("offline-banner")).not.toBeInTheDocument();
        expect(screen.getAllByText(EDITOR_CONTENT.backOnlineToast).length).toBeGreaterThanOrEqual(
          1,
        );
      });

      // Simulate server rejecting with 4403 -> revoked banner + local copy download works
      act(() => {
        const latestSocket = sockets[sockets.length - 1];
        latestSocket?.onclose?.(new CloseEvent("close", { code: 4403, reason: "forbidden" }));
      });
      await waitFor(() => {
        expect(screen.getByTestId("access-revoked-banner")).toBeInTheDocument();
      });
      fireEvent.click(screen.getByTestId("download-local-copy-button"));
      expect(createObjectUrlSpy).toHaveBeenCalledTimes(1);
      expect(revokeObjectUrlSpy).toHaveBeenCalledTimes(1);
    } finally {
      createObjectUrlSpy.mockRestore();
      revokeObjectUrlSpy.mockRestore();
    }
  });
});
