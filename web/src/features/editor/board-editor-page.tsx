import { Eye, Grid3x3, HelpCircle, Minus, Plus } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { useParams } from "react-router";
import { z } from "zod";
import { NotFoundPage } from "../../app/not-found-page";
import { ErrorBanner } from "../../components/error-banner";
import { useOptionalToast } from "../../components/ui/toast-context";
import { Tooltip } from "../../components/ui/tooltip";
import { useOptionalApi } from "../../lib/api/api-context";
import { ApiError } from "../../lib/api/client";
import { useAuthSession } from "../../lib/auth/auth-context";
import { EDITOR_CONTENT, ERROR_CONTENT } from "../../lib/content/strings";
import type { BoardObject, StickyObject, TextObject, ZOrderDirection } from "../../lib/crdt";
import { BoardWsProvider, type ConnectionStatus, type WebSocketLike } from "../../lib/ws";
import { BoardController } from "./canvas-controller";
import { ConnectionStatusChip } from "./connection-status-chip";
import { useEditorStore, type ToolId } from "./editor-store";
import { EditorToolbar } from "./editor-toolbar";
import { ShortcutsDialog } from "./shortcuts-dialog";
import { StyleInspector } from "./style-inspector";
import { TextOverlay } from "./text-overlay";

const BoardIdParamSchema = z.uuid();

function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) {
    return false;
  }
  const tag = target.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT" || target.isContentEditable;
}

const TOOL_KEY_MAP: Readonly<Record<string, { readonly id: ToolId; readonly label: string }>> = {
  v: { id: "select", label: EDITOR_CONTENT.tools.select },
  p: { id: "pen", label: EDITOR_CONTENT.tools.pen },
  r: { id: "rect", label: EDITOR_CONTENT.tools.rect },
  o: { id: "ellipse", label: EDITOR_CONTENT.tools.ellipse },
  l: { id: "line", label: EDITOR_CONTENT.tools.line },
  a: { id: "arrow", label: EDITOR_CONTENT.tools.arrow },
  t: { id: "text", label: EDITOR_CONTENT.tools.text },
  n: { id: "sticky", label: EDITOR_CONTENT.tools.sticky },
  h: { id: "hand", label: EDITOR_CONTENT.tools.hand },
};

export interface BoardEditorPageProps {
  readonly readOnly?: boolean;
  readonly onControllerReady?: (controller: BoardController) => void;
  readonly createWebSocket?: (url: string) => WebSocketLike;
}

export function BoardEditorPage({
  readOnly,
  onControllerReady,
  createWebSocket,
}: BoardEditorPageProps = {}) {
  const { id } = useParams();
  const parsedId = BoardIdParamSchema.safeParse(id);
  const { userId } = useAuthSession();
  const apiClient = useOptionalApi();
  const toast = useOptionalToast();

  const containerRef = useRef<HTMLDivElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const controllerRef = useRef<BoardController | null>(null);
  const providerRef = useRef<BoardWsProvider | null>(null);
  const toastRef = useRef(toast);

  useEffect(() => {
    toastRef.current = toast;
  }, [toast]);

  const [selectedObjects, setSelectedObjects] = useState<readonly BoardObject[]>([]);
  const [editingObject, setEditingObject] = useState<TextObject | StickyObject | null>(null);
  const [localReadOnlyPreview, setLocalReadOnlyPreview] = useState(false);
  const [serverReadOnly, setServerReadOnly] = useState(false);
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus | null>(null);
  const [fatalBoardError, setFatalBoardError] = useState<unknown>(null);

  const effectiveReadOnly = readOnly ?? (serverReadOnly || localReadOnlyPreview);

  const tool = useEditorStore((s) => s.tool);
  const camera = useEditorStore((s) => s.camera);
  const showGrid = useEditorStore((s) => s.showGrid);
  const spacePanActive = useEditorStore((s) => s.spacePanActive);
  const objectCount = useEditorStore((s) => s.objectCount);
  const shortcutsOpen = useEditorStore((s) => s.shortcutsOpen);
  const liveAnnouncement = useEditorStore((s) => s.liveAnnouncement);

  // Sync prop/role-driven read-only state into Zustand store and WS provider
  useEffect(() => {
    useEditorStore.getState().setReadOnly(effectiveReadOnly);
    providerRef.current?.setReadOnly(effectiveReadOnly);
    controllerRef.current?.markDirty();
  }, [effectiveReadOnly]);

  // Mount Canvas2D controller and attach ResizeObserver + theme watchers
  useEffect(() => {
    if (!parsedId.success) {
      return;
    }
    const boardId = parsedId.data;
    const canvas = canvasRef.current;
    const container = containerRef.current;
    if (canvas === null || container === null) {
      return;
    }

    setServerReadOnly(false);
    setFatalBoardError(null);
    useEditorStore.getState().resetForBoard(readOnly ?? false);
    let controller: BoardController | null = null;
    const syncUiOverlays = () => {
      if (controller === null) return;
      const { selectedIds, editingObjectId } = useEditorStore.getState();
      setSelectedObjects(
        selectedIds.size === 0 ? [] : controller.getObjects().filter((o) => selectedIds.has(o.id)),
      );
      if (editingObjectId === null) {
        setEditingObject(null);
      } else {
        const obj = controller.getObjectById(editingObjectId);
        setEditingObject(
          obj !== null && (obj.type === "text" || obj.type === "sticky") ? obj : null,
        );
      }
    };

    controller = new BoardController(canvas, {
      authorId: userId ?? "local-user",
      onObjectsChanged: syncUiOverlays,
    });
    controllerRef.current = controller;
    onControllerReady?.(controller);

    const unsubscribeStore = useEditorStore.subscribe((state, prev) => {
      if (
        state.selectedIds !== prev.selectedIds ||
        state.editingObjectId !== prev.editingObjectId
      ) {
        syncUiOverlays();
      }
    });

    const syncSize = () => {
      const rect = container.getBoundingClientRect();
      controller.resize(
        Math.max(1, rect.width || window.innerWidth),
        Math.max(1, rect.height || window.innerHeight - 56),
        window.devicePixelRatio || 1,
      );
    };
    syncSize();

    const resizeObserver =
      typeof ResizeObserver !== "undefined" ? new ResizeObserver(syncSize) : null;
    resizeObserver?.observe(container);

    const themeObserver = new MutationObserver(() => {
      controller.refreshTheme();
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });

    const mediaQuery =
      typeof window.matchMedia === "function"
        ? window.matchMedia("(prefers-color-scheme: light)")
        : null;
    const onSchemeChange = () => {
      controller.refreshTheme();
    };
    mediaQuery?.addEventListener("change", onSchemeChange);

    const onPointerDown = (e: PointerEvent) => {
      controller.handlePointerDown(e);
    };
    const onPointerMove = (e: PointerEvent) => {
      controller.handlePointerMove(e);
    };
    const onPointerUp = (e: PointerEvent) => {
      controller.handlePointerUp(e);
    };
    const onDoubleClick = (e: MouseEvent) => {
      controller.handleDoubleClick(e);
    };
    const onWheel = (e: WheelEvent) => {
      controller.handleWheel(e);
    };

    canvas.addEventListener("pointerdown", onPointerDown);
    canvas.addEventListener("pointermove", onPointerMove);
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("pointercancel", onPointerUp);
    canvas.addEventListener("dblclick", onDoubleClick);
    canvas.addEventListener("wheel", onWheel, { passive: false });

    let provider: BoardWsProvider | null = null;
    const metaAbort = new AbortController();

    if (apiClient !== null) {
      const syncBoardRole = async () => {
        try {
          const board = await apiClient.getBoard(boardId, metaAbort.signal);
          if (metaAbort.signal.aborted) return;
          const isViewer = board.myRole === "viewer";
          setServerReadOnly(isViewer);
          provider?.setReadOnly(Boolean(readOnly) || isViewer);
        } catch (err) {
          if (metaAbort.signal.aborted) return;
          if (err instanceof ApiError && (err.status === 404 || err.status === 403)) {
            provider?.disconnect();
            setFatalBoardError(err);
          } else if (err instanceof ApiError && err.status === 401) {
            provider?.disconnect();
            setFatalBoardError(err);
          }
        }
      };

      provider = new BoardWsProvider({
        boardId,
        doc: controller.doc,
        fetchTicket: (idParam, signal) => apiClient.createWsTicket(idParam, signal),
        readOnly: Boolean(readOnly),
        ...(createWebSocket !== undefined ? { createWebSocket } : {}),
        onStatusChange: (status) => {
          setConnectionStatus(status);
        },
        onLiveStroke: (frame) => {
          controller.applyRemoteLiveStroke(frame);
        },
        onControl: (msg) => {
          if (msg.code === "read_only") {
            setServerReadOnly(true);
            provider?.setReadOnly(true);
            toastRef.current?.pushToast({ title: EDITOR_CONTENT.viewOnlyBanner });
          } else if (msg.code === "role_changed") {
            void syncBoardRole();
          } else if (msg.code === "limit_reached") {
            toastRef.current?.pushToast({
              title: ERROR_CONTENT.objectLimitReached,
              variant: "error",
            });
          } else {
            toastRef.current?.pushToast({ title: ERROR_CONTENT.serverRestarting });
          }
        },
        onFatalError: (reason) => {
          if (reason === "forbidden") {
            setServerReadOnly(true);
            provider?.setReadOnly(true);
            toastRef.current?.pushToast({
              title: ERROR_CONTENT.removedFromBoard,
              variant: "error",
            });
          } else if (reason === "not_found") {
            setFatalBoardError(
              new ApiError({
                status: 404,
                code: "not_found",
                detail: ERROR_CONTENT.notFound,
              }),
            );
          } else {
            setFatalBoardError(
              new ApiError({
                status: 401,
                code: "unauthenticated",
                detail: ERROR_CONTENT.sessionExpired,
              }),
            );
          }
        },
      });
      providerRef.current = provider;
      controller.setLiveStrokeEmitter((frame) => {
        provider?.sendLiveStroke(frame);
      });
      setConnectionStatus(provider.getStatus());
      provider.connect();
      void syncBoardRole();
    }

    return () => {
      metaAbort.abort();
      controller.setLiveStrokeEmitter(null);
      provider?.dispose();
      providerRef.current = null;
      setConnectionStatus(null);
      unsubscribeStore();
      canvas.removeEventListener("pointerdown", onPointerDown);
      canvas.removeEventListener("pointermove", onPointerMove);
      canvas.removeEventListener("pointerup", onPointerUp);
      canvas.removeEventListener("pointercancel", onPointerUp);
      canvas.removeEventListener("dblclick", onDoubleClick);
      canvas.removeEventListener("wheel", onWheel);
      resizeObserver?.disconnect();
      themeObserver.disconnect();
      mediaQuery?.removeEventListener("change", onSchemeChange);
      controller.dispose();
      controllerRef.current = null;
    };
  }, [
    parsedId.success,
    parsedId.data,
    userId,
    onControllerReady,
    readOnly,
    apiClient,
    createWebSocket,
  ]);

  // Global keyboard shortcuts for tools, zoom, selection, and undo/redo
  useEffect(() => {
    if (!parsedId.success) {
      return;
    }

    const onKeyDown = (e: KeyboardEvent) => {
      const store = useEditorStore.getState();
      if (isEditableTarget(e.target) || store.shortcutsOpen) {
        return;
      }

      const controller = controllerRef.current;
      if (controller === null) {
        return;
      }

      if (e.code === "Space") {
        e.preventDefault();
        if (!e.repeat) {
          store.setSpacePanActive(true);
        }
        return;
      }

      if (e.key === "?") {
        e.preventDefault();
        store.setShortcutsOpen(true);
        return;
      }

      if (e.key === "Escape") {
        e.preventDefault();
        store.setEditingObjectId(null);
        store.clearSelection();
        store.setTool("select");
        controller.markDirty();
        return;
      }

      const hasMod = e.ctrlKey || e.metaKey;
      const lower = e.key.toLowerCase();

      if (hasMod && lower === "z") {
        e.preventDefault();
        if (e.shiftKey) {
          controller.redo();
        } else {
          controller.undo();
        }
        return;
      }

      if (hasMod && lower === "y") {
        e.preventDefault();
        controller.redo();
        return;
      }

      if (hasMod && lower === "d") {
        e.preventDefault();
        const created = controller.duplicateSelection();
        if (created.length > 0) {
          store.announce(EDITOR_CONTENT.announcements.duplicatedObjects(created.length));
        }
        return;
      }

      if (hasMod || e.altKey) {
        return;
      }

      if (e.key === "Delete" || e.key === "Backspace") {
        e.preventDefault();
        const count = controller.deleteSelection();
        if (count > 0) {
          store.announce(EDITOR_CONTENT.announcements.deletedObjects(count));
        }
        return;
      }

      if (e.key === "[" || e.key === "{") {
        e.preventDefault();
        controller.reorderSelection(e.shiftKey ? "back" : "backward");
        return;
      }

      if (e.key === "]" || e.key === "}") {
        e.preventDefault();
        controller.reorderSelection(e.shiftKey ? "front" : "forward");
        return;
      }

      if (e.key === "+" || e.key === "=") {
        e.preventDefault();
        controller.handleZoomShortcut("in");
        store.announce(
          EDITOR_CONTENT.announcements.zoomChanged(
            Math.round(useEditorStore.getState().camera.zoom * 100),
          ),
        );
        return;
      }

      if (e.key === "-" || e.key === "_") {
        e.preventDefault();
        controller.handleZoomShortcut("out");
        store.announce(
          EDITOR_CONTENT.announcements.zoomChanged(
            Math.round(useEditorStore.getState().camera.zoom * 100),
          ),
        );
        return;
      }

      if (e.key === "0") {
        e.preventDefault();
        controller.handleZoomShortcut("reset");
        store.announce(EDITOR_CONTENT.announcements.zoomChanged(100));
        return;
      }

      const mappedTool = TOOL_KEY_MAP[lower];
      if (mappedTool !== undefined) {
        e.preventDefault();
        store.setTool(mappedTool.id);
        store.announce(EDITOR_CONTENT.announcements.toolSelected(mappedTool.label));
      }
    };

    const onKeyUp = (e: KeyboardEvent) => {
      if (e.code === "Space") {
        useEditorStore.getState().setSpacePanActive(false);
      }
    };

    const onBlur = () => {
      useEditorStore.getState().setSpacePanActive(false);
    };

    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);

    return () => {
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [parsedId.success]);

  const handleUndo = useCallback(() => {
    controllerRef.current?.undo();
  }, []);

  const handleRedo = useCallback(() => {
    controllerRef.current?.redo();
  }, []);

  const handleColorChange = useCallback((color: string) => {
    controllerRef.current?.applyColorToSelection(color);
  }, []);

  const handleFillChange = useCallback((fill: string) => {
    controllerRef.current?.applyFillToSelection(fill);
  }, []);

  const handleStickyColorChange = useCallback((color: string) => {
    controllerRef.current?.applyStickyColorToSelection(color);
  }, []);

  const handleStrokeWidthChange = useCallback((width: number) => {
    controllerRef.current?.applyStrokeWidthToSelection(width);
  }, []);

  const handleFontSizeChange = useCallback((size: number) => {
    controllerRef.current?.applyFontSizeToSelection(size);
  }, []);

  const handleDuplicate = useCallback(() => {
    const created = controllerRef.current?.duplicateSelection() ?? [];
    if (created.length > 0) {
      useEditorStore
        .getState()
        .announce(EDITOR_CONTENT.announcements.duplicatedObjects(created.length));
    }
  }, []);

  const handleReorder = useCallback((dir: ZOrderDirection) => {
    controllerRef.current?.reorderSelection(dir);
  }, []);

  const handleDelete = useCallback(() => {
    const count = controllerRef.current?.deleteSelection() ?? 0;
    if (count > 0) {
      useEditorStore.getState().announce(EDITOR_CONTENT.announcements.deletedObjects(count));
    }
  }, []);

  if (!parsedId.success) {
    return <NotFoundPage />;
  }

  if (fatalBoardError !== null) {
    return (
      <div className="mx-auto max-w-lg px-4 py-12">
        <ErrorBanner error={fatalBoardError} />
      </div>
    );
  }

  const zoomPercent = Math.round(camera.zoom * 100);
  const cursorClass =
    spacePanActive || tool === "hand"
      ? "cursor-grab active:cursor-grabbing"
      : tool === "text"
        ? "cursor-text"
        : tool === "select"
          ? "cursor-default"
          : "cursor-crosshair";

  return (
    <section
      ref={containerRef}
      className="relative h-[calc(100vh-3.5rem)] w-full overflow-hidden bg-board-canvas select-none"
    >
      <h1 className="sr-only">{EDITOR_CONTENT.canvasAriaLabel}</h1>
      <canvas
        ref={canvasRef}
        aria-label={EDITOR_CONTENT.canvasAriaLabel}
        tabIndex={0}
        className={`block h-full w-full touch-none outline-none ${cursorClass}`}
      />

      {editingObject !== null && (
        <TextOverlay
          object={editingObject}
          camera={camera}
          onChange={(objId, text) => {
            controllerRef.current?.updateTextContent(objId, text);
          }}
          onFinish={(objId, finalText) => {
            controllerRef.current?.finishTextEditing(objId, finalText);
          }}
        />
      )}

      {objectCount === 0 && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center px-4">
          <p className="rounded-lg border border-hairline bg-surface-1/90 px-4 py-2 type-body text-ink-muted">
            {EDITOR_CONTENT.emptyHint}
          </p>
        </div>
      )}

      <div className="pointer-events-none absolute top-3 left-3 z-10">
        <StyleInspector
          selectedObjects={selectedObjects}
          onColorChange={handleColorChange}
          onFillChange={handleFillChange}
          onStickyColorChange={handleStickyColorChange}
          onStrokeWidthChange={handleStrokeWidthChange}
          onFontSizeChange={handleFontSizeChange}
          onDuplicate={handleDuplicate}
          onReorder={handleReorder}
          onDelete={handleDelete}
        />
      </div>

      <div className="pointer-events-auto absolute top-3 right-3 z-10 flex items-center gap-1 rounded-lg border border-hairline bg-surface-1 p-1 shadow-[var(--menu-shadow)]">
        {connectionStatus !== null && (
          <div className="px-1">
            <ConnectionStatusChip status={connectionStatus} />
          </div>
        )}

        {readOnly === undefined && !serverReadOnly && (
          <Tooltip content={EDITOR_CONTENT.viewOnlyToggleLabel}>
            <button
              type="button"
              aria-label={EDITOR_CONTENT.viewOnlyToggleLabel}
              aria-pressed={localReadOnlyPreview}
              onClick={() => {
                setLocalReadOnlyPreview((prev) => {
                  const next = !prev;
                  useEditorStore
                    .getState()
                    .announce(
                      next
                        ? EDITOR_CONTENT.announcements.readOnlyOn
                        : EDITOR_CONTENT.announcements.readOnlyOff,
                    );
                  return next;
                });
              }}
              className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                localReadOnlyPreview
                  ? "bg-accent-tint text-accent"
                  : "text-ink-muted hover:bg-surface-2 hover:text-ink"
              }`}
            >
              <Eye className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
            </button>
          </Tooltip>
        )}

        <Tooltip content={EDITOR_CONTENT.toggleGrid}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.toggleGrid}
            aria-pressed={showGrid}
            onClick={() => {
              useEditorStore.getState().toggleGrid();
              controllerRef.current?.markDirty();
            }}
            className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
              showGrid
                ? "bg-surface-2 text-ink"
                : "text-ink-muted hover:bg-surface-2 hover:text-ink"
            }`}
          >
            <Grid3x3 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>

        <div className="mx-0.5 h-5 w-px bg-hairline" aria-hidden="true" />

        <Tooltip content={EDITOR_CONTENT.zoomOut}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.zoomOut}
            onClick={() => {
              controllerRef.current?.handleZoomShortcut("out");
            }}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
          >
            <Minus className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>

        <Tooltip content={EDITOR_CONTENT.zoomReset}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.zoomReset}
            onClick={() => {
              controllerRef.current?.handleZoomShortcut("reset");
            }}
            className="inline-flex h-8 min-w-12 items-center justify-center rounded-md px-1.5 type-mono text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
          >
            {zoomPercent}%
          </button>
        </Tooltip>

        <Tooltip content={EDITOR_CONTENT.zoomIn}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.zoomIn}
            onClick={() => {
              controllerRef.current?.handleZoomShortcut("in");
            }}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
          >
            <Plus className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>

        <div className="mx-0.5 h-5 w-px bg-hairline" aria-hidden="true" />

        <Tooltip content={EDITOR_CONTENT.shortcutsButton}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.shortcutsButton}
            onClick={() => {
              useEditorStore.getState().setShortcutsOpen(true);
            }}
            className="inline-flex h-8 w-8 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
          >
            <HelpCircle className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>
      </div>

      <div className="pointer-events-none absolute bottom-4 left-1/2 z-10 -translate-x-1/2">
        <EditorToolbar onUndo={handleUndo} onRedo={handleRedo} />
      </div>

      <ShortcutsDialog
        open={shortcutsOpen}
        onOpenChange={(open) => {
          useEditorStore.getState().setShortcutsOpen(open);
        }}
      />

      <div role="status" aria-live="polite" className="sr-only">
        {liveAnnouncement}
      </div>
    </section>
  );
}
