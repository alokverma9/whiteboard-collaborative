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
import { EDITOR_CONTENT } from "../../lib/content/strings";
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
    expect(ctrlRef.current?.getObjects().map((o) => o.id)).toEqual(["remote-shape"]);

    // Local edit -> batched out, and Ctrl+Z reverts only local edit while preserving remote-shape
    fireEvent.keyDown(window, { key: "r" });
    const canvas = screen.getByLabelText(EDITOR_CONTENT.canvasAriaLabel);
    fireEvent.pointerDown(canvas, { clientX: 200, clientY: 200, button: 0, pointerId: 1 });
    fireEvent.pointerMove(canvas, { clientX: 280, clientY: 260, button: 0, pointerId: 1 });
    fireEvent.pointerUp(canvas, { clientX: 280, clientY: 260, button: 0, pointerId: 1 });

    expect(ctrlRef.current?.getObjects()).toHaveLength(2);
    await waitFor(() => {
      const sentTypes = activeSocket?.sent.map((b) => decodeFrame(b)?.type) ?? [];
      expect(sentTypes).toContain(FrameType.Update);
    });

    fireEvent.keyDown(window, { key: "z", ctrlKey: true });
    expect(ctrlRef.current?.getObjects().map((o) => o.id)).toEqual(["remote-shape"]);
  });
});
