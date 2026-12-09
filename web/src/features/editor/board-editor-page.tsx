import { QueryClientContext } from "@tanstack/react-query";
import {
  AlertTriangle,
  Download,
  Eye,
  Grid3x3,
  HelpCircle,
  History,
  Minus,
  Plus,
  Share2,
  WifiOff,
} from "lucide-react";
import { useCallback, useContext, useEffect, useMemo, useRef, useState } from "react";
import { Link, useParams } from "react-router";
import * as Y from "yjs";
import { z } from "zod";
import { NotFoundPage } from "../../app/not-found-page";
import { ErrorBanner } from "../../components/error-banner";
import { AvatarStack } from "../../components/ui/avatar";
import { Button } from "../../components/ui/button";
import { useOptionalToast } from "../../components/ui/toast-context";
import { Tooltip } from "../../components/ui/tooltip";
import { useOptionalApi } from "../../lib/api/api-context";
import { ApiError } from "../../lib/api/client";
import { describeApiError } from "../../lib/api/error-messages";
import type { Board, BoardVersion, ExportFormat } from "../../lib/api/types";
import { useAuthSession } from "../../lib/auth/auth-context";
import {
  EDITOR_CONTENT,
  ERROR_CONTENT,
  NAV_CONTENT,
  SHARE_CONTENT,
  VERSION_HISTORY_CONTENT,
} from "../../lib/content/strings";
import {
  buildLocalBoardSnapshot,
  createBoardDoc,
  downloadLocalBoardSnapshot,
  openBoardOfflinePersistence,
  readAllObjects,
  type BoardObject,
  type StickyObject,
  type TextObject,
  type ZOrderDirection,
} from "../../lib/crdt";
import { BoardWsProvider, type ConnectionStatus, type WebSocketLike } from "../../lib/ws";
import { PresenceSendThrottler, presenceColorForUser, type RemotePeerInfo } from "../presence";
import { ShareDialog } from "../sharing/share-dialog";
import { ExportDialog } from "../export/export-dialog";
import { VersionHistoryPanel } from "../versions/version-history-panel";
import { resolveVersionDisplayLabel } from "../versions/version-label";
import { BoardController } from "./canvas-controller";
import { ConnectionStatusChip } from "./connection-status-chip";
import { DevPerfOverlay } from "./dev-perf-overlay";
import { populateBenchmarkScene } from "./benchmark-scene";
import { useEditorStore, type ToolId } from "./editor-store";
import { EditorToolbar } from "./editor-toolbar";
import { ShortcutsDialog } from "./shortcuts-dialog";
import { StyleInspector } from "./style-inspector";
import { TextOverlay } from "./text-overlay";

const BoardIdParamSchema = z.uuid();

const DEFAULT_DOC_LIMITS = {
  maxObjectsPerBoard: 2_000 as number | null,
  maxDocBytes: 2 * 1024 * 1024,
};
const DOC_SIZE_CHECK_INTERVAL_MS = 1_000;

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
  const { userId, displayName, avatarUrl } = useAuthSession();
  const apiClient = useOptionalApi();
  const queryClient = useContext(QueryClientContext);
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
  const [accessRevoked, setAccessRevoked] = useState(false);
  const [boardMeta, setBoardMeta] = useState<Board | null>(null);
  const [shareOpen, setShareOpen] = useState(false);
  const [historyOpen, setHistoryOpen] = useState(false);
  const [previewVersion, setPreviewVersion] = useState<{
    readonly id: string;
    readonly label: string;
  } | null>(null);
  const [hasVersionHistory, setHasVersionHistory] = useState(true);
  const [exportOpen, setExportOpen] = useState(false);
  const [allowedExportFormats, setAllowedExportFormats] = useState<readonly ExportFormat[]>([
    "png",
    "svg",
  ]);
  const [connectionStatus, setConnectionStatus] = useState<ConnectionStatus | null>(null);
  const [remoteCollaborators, setRemoteCollaborators] = useState<readonly RemotePeerInfo[]>([]);
  const [localPresenceUser, setLocalPresenceUser] = useState<{
    readonly id: string;
    readonly name: string;
    readonly avatarUrl: string | null;
  } | null>(null);
  const [fatalBoardError, setFatalBoardError] = useState<unknown>(null);
  const [docCapExceeded, setDocCapExceeded] = useState(false);

  const effectiveReadOnly =
    readOnly ?? (serverReadOnly || localReadOnlyPreview || previewVersion !== null);

  const tool = useEditorStore((s) => s.tool);
  const camera = useEditorStore((s) => s.camera);
  const showGrid = useEditorStore((s) => s.showGrid);
  const spacePanActive = useEditorStore((s) => s.spacePanActive);
  const objectCount = useEditorStore((s) => s.objectCount);
  const shortcutsOpen = useEditorStore((s) => s.shortcutsOpen);
  const liveAnnouncement = useEditorStore((s) => s.liveAnnouncement);

  // Sync prop/role-driven read-only state into Zustand store and WS provider
  useEffect(() => {
    if (effectiveReadOnly) {
      controllerRef.current?.cancelMutatingGesture();
    }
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
    setAccessRevoked(false);
    setBoardMeta(null);
    setShareOpen(false);
    setRemoteCollaborators([]);
    setLocalPresenceUser(null);
    setFatalBoardError(null);
    setDocCapExceeded(false);
    useEditorStore.getState().resetForBoard(readOnly ?? false);
    let controller: BoardController | null = null;
    let unmounted = false;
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

    const offlinePersistence = openBoardOfflinePersistence({
      boardId,
      doc: controller.doc,
    });

    let planLimits = { ...DEFAULT_DOC_LIMITS };
    let sizeCheckTimer: ReturnType<typeof setTimeout> | null = null;
    let lastSizeCheckAt = 0;

    const evaluateDocCap = () => {
      if (unmounted) return;
      lastSizeCheckAt = Date.now();
      const docBytes = Y.encodeStateAsUpdate(controller.doc).byteLength;
      const objCount = useEditorStore.getState().objectCount;
      const overBytes = docBytes > planLimits.maxDocBytes;
      const overObjects =
        planLimits.maxObjectsPerBoard !== null && objCount > planLimits.maxObjectsPerBoard;
      setDocCapExceeded(overBytes || overObjects);
    };

    const scheduleDocCapCheck = () => {
      if (unmounted) return;
      const elapsed = Date.now() - lastSizeCheckAt;
      if (elapsed >= DOC_SIZE_CHECK_INTERVAL_MS) {
        if (sizeCheckTimer !== null) {
          clearTimeout(sizeCheckTimer);
          sizeCheckTimer = null;
        }
        evaluateDocCap();
        return;
      }
      if (sizeCheckTimer === null) {
        sizeCheckTimer = setTimeout(() => {
          sizeCheckTimer = null;
          evaluateDocCap();
        }, DOC_SIZE_CHECK_INTERVAL_MS - elapsed);
      }
    };

    controller.doc.on("afterTransaction", scheduleDocCapCheck);

    const unsubscribeStore = useEditorStore.subscribe((state, prev) => {
      if (
        state.selectedIds !== prev.selectedIds ||
        state.editingObjectId !== prev.editingObjectId
      ) {
        syncUiOverlays();
      }
      if (state.selectedIds !== prev.selectedIds || state.tool !== prev.tool) {
        controller.emitCurrentPresence();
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
    const onMouseDown = (e: MouseEvent) => {
      controller.handleMouseDown(e);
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
    canvas.addEventListener("mousedown", onMouseDown);
    canvas.addEventListener("pointermove", onPointerMove);
    canvas.addEventListener("pointerup", onPointerUp);
    canvas.addEventListener("pointercancel", onPointerUp);
    canvas.addEventListener("dblclick", onDoubleClick);
    canvas.addEventListener("wheel", onWheel, { passive: false });

    let provider: BoardWsProvider | null = null;
    let presenceThrottler: PresenceSendThrottler | null = null;
    let wasDisconnected = false;
    const metaAbort = new AbortController();

    if (apiClient !== null) {
      let lastServerReadOnly = false;
      const syncBoardRole = async (notifyOnChange = false) => {
        try {
          const board = await apiClient.getBoard(boardId, metaAbort.signal);
          if (metaAbort.signal.aborted) return;
          setBoardMeta(board);
          const isViewer = board.myRole === "viewer";
          const changed = lastServerReadOnly !== isViewer;
          lastServerReadOnly = isViewer;
          setServerReadOnly(isViewer);
          provider?.setReadOnly(Boolean(readOnly) || isViewer);
          if (notifyOnChange && changed) {
            const msg = isViewer
              ? EDITOR_CONTENT.viewOnlyBanner
              : EDITOR_CONTENT.announcements.readOnlyOff;
            useEditorStore.getState().announce(msg);
            toastRef.current?.pushToast({ title: msg });
          }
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
          if (status === "connected") {
            if (wasDisconnected) {
              wasDisconnected = false;
              useEditorStore.getState().announce(EDITOR_CONTENT.backOnlineToast);
              toastRef.current?.pushToast({ title: EDITOR_CONTENT.backOnlineToast });
            } else {
              useEditorStore
                .getState()
                .announce(
                  EDITOR_CONTENT.announcements.connectionStatusChanged(
                    EDITOR_CONTENT.statusChip.connected,
                  ),
                );
            }
          } else if (
            status === "reconnecting" ||
            status === "offline" ||
            status === "disconnected"
          ) {
            if (status === "offline" || status === "reconnecting") {
              wasDisconnected = true;
            }
            presenceThrottler?.resetSequence();
            if (controller.clearPresence()) {
              setRemoteCollaborators([]);
            }
            if (status === "reconnecting") {
              useEditorStore
                .getState()
                .announce(
                  EDITOR_CONTENT.announcements.connectionStatusChanged(
                    EDITOR_CONTENT.statusChip.reconnecting,
                  ),
                );
            } else if (status === "offline") {
              useEditorStore
                .getState()
                .announce(
                  EDITOR_CONTENT.announcements.connectionStatusChanged(
                    EDITOR_CONTENT.statusChip.offline,
                  ),
                );
            }
          }
        },
        onLiveStroke: (frame) => {
          controller.applyRemoteLiveStroke(frame);
        },
        onPresenceBatch: (batch) => {
          const res = controller.applyPresenceBatch(batch);
          if (res.peersChanged) {
            setRemoteCollaborators(controller.getRemoteCollaborators());
          }
          const messages = [
            ...res.joinedNames.map((name) => EDITOR_CONTENT.announcements.userJoined(name)),
            ...res.leftNames.map((name) => EDITOR_CONTENT.announcements.userLeft(name)),
          ];
          if (messages.length > 0) {
            useEditorStore.getState().announce(messages.join(" "));
          }
        },
        onControl: (msg) => {
          if (msg.code === "read_only") {
            setServerReadOnly(true);
            provider?.setReadOnly(true);
            toastRef.current?.pushToast({ title: EDITOR_CONTENT.viewOnlyBanner });
          } else if (msg.code === "role_changed") {
            void syncBoardRole(true);
          } else if (msg.code === "version_restored") {
            controllerRef.current?.setPreviewObjects(null);
            setPreviewVersion(null);
            toastRef.current?.pushToast({ title: msg.detail });
            void queryClient?.invalidateQueries({ queryKey: ["boards", boardId, "versions"] });
          } else if (msg.code === "limit_reached") {
            useEditorStore.getState().announce(EDITOR_CONTENT.announcements.limitReached);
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
            setAccessRevoked(true);
            setShareOpen(false);
            setHistoryOpen(false);
            controllerRef.current?.setPreviewObjects(null);
            setPreviewVersion(null);
            provider?.setReadOnly(true);
            useEditorStore.getState().announce(ERROR_CONTENT.removedFromBoard);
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
      presenceThrottler = new PresenceSendThrottler((msg) => {
        provider?.sendPresenceLocal(msg);
      });
      controller.setLiveStrokeEmitter((frame) => {
        provider?.sendLiveStroke(frame);
      });
      controller.setLocalPresenceEmitter((input) => {
        presenceThrottler?.push(input);
      });
      setConnectionStatus(provider.getStatus());
      // Load local IndexedDB copy before opening WS so SYNC_STEP1 includes offline edits.
      void offlinePersistence.whenSynced.then(() => {
        if (unmounted) return;
        evaluateDocCap();
        provider?.connect();
      });
      void syncBoardRole();
      void apiClient
        .getMe(metaAbort.signal)
        .then((me) => {
          if (metaAbort.signal.aborted) return;
          planLimits = {
            maxObjectsPerBoard: me.limits.maxObjectsPerBoard,
            maxDocBytes: me.limits.maxDocBytes,
          };
          setHasVersionHistory(me.limits.versionHistoryDays !== null || me.limits.configurable);
          setAllowedExportFormats(me.limits.exportFormats);
          evaluateDocCap();
          setLocalPresenceUser({
            id: me.id,
            name: me.displayName,
            avatarUrl: me.avatarUrl,
          });
        })
        .catch(() => {
          // Non-fatal fallback to auth session metadata when /me is unavailable.
        });
    }

    return () => {
      unmounted = true;
      metaAbort.abort();
      if (sizeCheckTimer !== null) {
        clearTimeout(sizeCheckTimer);
        sizeCheckTimer = null;
      }
      controller.doc.off("afterTransaction", scheduleDocCapCheck);
      void offlinePersistence.dispose();
      controller.setLiveStrokeEmitter(null);
      controller.setLocalPresenceEmitter(null);
      presenceThrottler?.dispose();
      provider?.dispose();
      providerRef.current = null;
      setConnectionStatus(null);
      setRemoteCollaborators([]);
      setLocalPresenceUser(null);
      unsubscribeStore();
      canvas.removeEventListener("pointerdown", onPointerDown);
      canvas.removeEventListener("mousedown", onMouseDown);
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
    queryClient,
  ]);

  // Global keyboard shortcuts for tools, zoom, selection, and undo/redo
  useEffect(() => {
    if (!parsedId.success) {
      return;
    }

    const onKeyDown = (e: KeyboardEvent) => {
      const store = useEditorStore.getState();
      if (isEditableTarget(e.target) || store.shortcutsOpen || shareOpen) {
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
        controller.finishActiveTextEditing();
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
        if (store.readOnly && mappedTool.id !== "select" && mappedTool.id !== "hand") {
          return;
        }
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
  }, [parsedId.success, shareOpen]);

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

  const handleDownloadLocalCopy = useCallback(() => {
    if (!parsedId.success) return;
    const objects = controllerRef.current?.getObjects() ?? [];
    const snapshot = buildLocalBoardSnapshot({
      boardId: parsedId.data,
      title: boardMeta?.title ?? "Untitled board",
      objects,
    });
    downloadLocalBoardSnapshot(snapshot);
    toastRef.current?.pushToast({ title: EDITOR_CONTENT.localCopyDownloaded });
  }, [parsedId, boardMeta]);

  const handleExitPreview = useCallback(() => {
    controllerRef.current?.setPreviewObjects(null);
    setPreviewVersion(null);
  }, []);

  const handlePreviewVersion = useCallback(
    (version: BoardVersion) => {
      if (!parsedId.success || apiClient === null) return;
      const boardId = parsedId.data;
      const label = resolveVersionDisplayLabel(version);
      void apiClient
        .getVersionSnapshot(boardId, version.id)
        .then((bytes) => {
          const scratchDoc = createBoardDoc({ initializeMeta: false });
          try {
            Y.applyUpdate(scratchDoc, bytes);
            const { valid } = readAllObjects(scratchDoc);
            controllerRef.current?.setPreviewObjects(valid);
            setPreviewVersion({ id: version.id, label });
          } finally {
            scratchDoc.destroy();
          }
        })
        .catch((err: unknown) => {
          toastRef.current?.pushToast({
            title: describeApiError(err).message,
            variant: "error",
          });
        });
    },
    [parsedId, apiClient],
  );

  const avatarUsers = useMemo(() => {
    const out: { id: string; name: string; avatarUrl?: string | null; color?: string }[] = [];
    const seenIds = new Set<string>();
    const selfId = localPresenceUser?.id ?? userId;
    if (connectionStatus === "connected" && selfId !== null) {
      seenIds.add(selfId);
      out.push({
        id: selfId,
        name: localPresenceUser?.name ?? displayName ?? EDITOR_CONTENT.presenceSelfFallback,
        avatarUrl: localPresenceUser?.avatarUrl ?? avatarUrl,
        color: presenceColorForUser(selfId),
      });
    }
    for (const peer of remoteCollaborators) {
      if (seenIds.has(peer.userId)) {
        continue;
      }
      seenIds.add(peer.userId);
      out.push({
        id: peer.userId,
        name: peer.name,
        color: peer.color,
      });
    }
    return out;
  }, [connectionStatus, localPresenceUser, userId, displayName, avatarUrl, remoteCollaborators]);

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
          key={editingObject.id}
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

      {objectCount === 0 && !effectiveReadOnly && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center px-4">
          <p className="rounded-lg border border-hairline bg-surface-1/90 px-4 py-2 type-body text-ink-muted">
            {EDITOR_CONTENT.emptyHint}
          </p>
        </div>
      )}

      {(accessRevoked ||
        connectionStatus === "offline" ||
        docCapExceeded ||
        previewVersion !== null) && (
        <div className="pointer-events-none absolute top-14 left-1/2 z-10 flex w-full max-w-xl -translate-x-1/2 flex-col items-center gap-2 px-4">
          {previewVersion !== null && (
            <div
              role="status"
              data-testid="version-preview-banner"
              className="pointer-events-auto flex w-full items-center justify-between gap-3 rounded-lg border border-accent/40 bg-surface-1 px-3 py-2 shadow-[var(--menu-shadow)]"
            >
              <div className="flex items-center gap-2 type-caption text-ink">
                <Eye className="h-4 w-4 shrink-0 text-accent" aria-hidden="true" />
                <span>{VERSION_HISTORY_CONTENT.previewBanner(previewVersion.label)}</span>
              </div>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={handleExitPreview}
                data-testid="exit-version-preview-button"
              >
                {VERSION_HISTORY_CONTENT.exitPreviewButton}
              </Button>
            </div>
          )}
          {accessRevoked && (
            <div
              role="alert"
              data-testid="access-revoked-banner"
              className="pointer-events-auto flex w-full items-center justify-between gap-3 rounded-lg border border-danger/30 bg-surface-1 px-3 py-2 shadow-[var(--menu-shadow)]"
            >
              <div className="flex items-center gap-2 type-caption text-ink">
                <AlertTriangle className="h-4 w-4 shrink-0 text-danger" aria-hidden="true" />
                <span>{ERROR_CONTENT.removedFromBoard}</span>
              </div>
              <Button
                type="button"
                variant="secondary"
                size="sm"
                onClick={handleDownloadLocalCopy}
                data-testid="download-local-copy-button"
              >
                <Download className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{EDITOR_CONTENT.exportLocalCopy}</span>
              </Button>
            </div>
          )}

          {!accessRevoked && connectionStatus === "offline" && (
            <div
              role="status"
              data-testid="offline-banner"
              className="pointer-events-auto flex items-center gap-2 rounded-lg border border-warning/40 bg-surface-1 px-3 py-2 type-caption text-ink shadow-[var(--menu-shadow)]"
            >
              <WifiOff className="h-4 w-4 shrink-0 text-warning" aria-hidden="true" />
              <span>{EDITOR_CONTENT.offlineBanner}</span>
            </div>
          )}

          {!accessRevoked && docCapExceeded && (
            <div
              role="status"
              data-testid="doc-limit-banner"
              className="pointer-events-auto flex w-full items-center justify-between gap-3 rounded-lg border border-warning/40 bg-surface-1 px-3 py-2 shadow-[var(--menu-shadow)]"
            >
              <div className="flex items-center gap-2 type-caption text-ink">
                <AlertTriangle className="h-4 w-4 shrink-0 text-warning" aria-hidden="true" />
                <span>{EDITOR_CONTENT.docLimitWarning}</span>
              </div>
              <Link
                to="/pricing"
                className="inline-flex h-7 shrink-0 items-center rounded-md border border-hairline bg-surface-2 px-2.5 type-caption font-medium text-ink transition-colors hover:bg-surface-3 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
              >
                {EDITOR_CONTENT.docLimitUpgrade}
              </Link>
            </div>
          )}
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
        {avatarUsers.length > 0 && (
          <div className="px-1.5" data-testid="presence-avatar-stack">
            <AvatarStack users={avatarUsers} maxVisible={4} />
          </div>
        )}

        {connectionStatus !== null && (
          <div className="px-1">
            <ConnectionStatusChip status={connectionStatus} />
          </div>
        )}

        {boardMeta !== null && !accessRevoked && (
          <>
            <Tooltip content={NAV_CONTENT.exportLabel}>
              <button
                type="button"
                aria-label={NAV_CONTENT.exportLabel}
                onClick={() => {
                  setExportOpen(true);
                }}
                data-testid="export-button"
                className="inline-flex h-8 w-8 items-center justify-center rounded-md text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
              >
                <Download className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>

            <Tooltip content={VERSION_HISTORY_CONTENT.button}>
              <button
                type="button"
                aria-label={VERSION_HISTORY_CONTENT.button}
                aria-pressed={historyOpen}
                onClick={() => {
                  setHistoryOpen((prev) => !prev);
                }}
                data-testid="version-history-button"
                className={`inline-flex h-8 w-8 items-center justify-center rounded-md transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                  historyOpen
                    ? "bg-accent-tint text-accent"
                    : "text-ink-muted hover:bg-surface-2 hover:text-ink"
                }`}
              >
                <History className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>

            <Button
              type="button"
              variant="primary"
              size="sm"
              onClick={() => {
                setShareOpen(true);
              }}
            >
              <Share2 className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{SHARE_CONTENT.button}</span>
            </Button>
          </>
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

      {(import.meta.env.DEV ||
        (typeof window !== "undefined" &&
          new URLSearchParams(window.location.search).get("perf") === "1")) && (
        <DevPerfOverlay
          getStats={() => controllerRef.current?.getRenderStats() ?? null}
          onSeed20k={() => {
            const ctrl = controllerRef.current;
            if (ctrl !== null) {
              populateBenchmarkScene(ctrl.doc, 20_000, userId ?? "bench-user");
            }
          }}
        />
      )}

      <ShortcutsDialog
        open={shortcutsOpen}
        onOpenChange={(open) => {
          useEditorStore.getState().setShortcutsOpen(open);
        }}
      />

      {boardMeta !== null && (
        <ShareDialog
          open={shareOpen}
          onOpenChange={setShareOpen}
          board={boardMeta}
          currentUserId={localPresenceUser?.id ?? null}
        />
      )}

      {boardMeta !== null && !accessRevoked && (
        <ExportDialog
          open={exportOpen}
          onOpenChange={setExportOpen}
          boardId={boardMeta.id}
          boardTitle={boardMeta.title}
          allowedFormats={allowedExportFormats}
          versionId={previewVersion?.id ?? null}
        />
      )}

      {boardMeta !== null && !accessRevoked && (
        <VersionHistoryPanel
          open={historyOpen}
          boardId={boardMeta.id}
          myRole={boardMeta.myRole}
          hasVersionHistory={hasVersionHistory}
          previewingVersionId={previewVersion?.id ?? null}
          onPreview={handlePreviewVersion}
          onExitPreview={handleExitPreview}
          onClose={() => {
            setHistoryOpen(false);
          }}
        />
      )}

      <div role="status" aria-live="polite" className="sr-only">
        {liveAnnouncement}
      </div>
    </section>
  );
}
