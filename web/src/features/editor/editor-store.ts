import { create } from "zustand";
import {
  DEFAULT_ZOOM,
  clampZoom,
  createDefaultCamera,
  zoomAtPoint,
  type Camera,
} from "../../lib/geometry";
import { DEFAULT_INK_HEX, DEFAULT_STICKY_HEX } from "../../lib/render";

export type ToolId =
  "select" | "pen" | "rect" | "ellipse" | "line" | "arrow" | "text" | "sticky" | "hand";

export interface EditorState {
  readonly tool: ToolId;
  readonly camera: Camera;
  readonly selectedIds: ReadonlySet<string>;
  readonly editingObjectId: string | null;
  readonly strokeColor: string;
  readonly fillColor: string;
  readonly stickyColor: string;
  readonly strokeWidth: number;
  readonly fontSize: number;
  readonly showGrid: boolean;
  readonly spacePanActive: boolean;
  readonly readOnly: boolean;
  readonly objectCount: number;
  readonly shortcutsOpen: boolean;
  readonly liveAnnouncement: string;
  readonly canUndo: boolean;
  readonly canRedo: boolean;

  setTool: (tool: ToolId) => void;
  setCamera: (camera: Camera) => void;
  zoomBy: (factor: number, centerX: number, centerY: number) => void;
  resetZoom: (viewportWidth: number, viewportHeight: number) => void;
  setSelection: (ids: ReadonlySet<string>) => void;
  toggleSelection: (id: string) => void;
  clearSelection: () => void;
  setEditingObjectId: (id: string | null) => void;
  setStrokeColor: (color: string) => void;
  setFillColor: (color: string) => void;
  setStickyColor: (color: string) => void;
  setStrokeWidth: (width: number) => void;
  setFontSize: (size: number) => void;
  toggleGrid: () => void;
  setSpacePanActive: (active: boolean) => void;
  setReadOnly: (readOnly: boolean) => void;
  setObjectCount: (count: number) => void;
  setShortcutsOpen: (open: boolean) => void;
  setHistoryFlags: (canUndo: boolean, canRedo: boolean) => void;
  announce: (message: string) => void;
  resetForBoard: (readOnly: boolean) => void;
}

export const useEditorStore = create<EditorState>((set) => ({
  tool: "select",
  camera: createDefaultCamera(),
  selectedIds: new Set<string>(),
  editingObjectId: null,
  strokeColor: DEFAULT_INK_HEX,
  fillColor: "transparent",
  stickyColor: DEFAULT_STICKY_HEX,
  strokeWidth: 3,
  fontSize: 20,
  showGrid: true,
  spacePanActive: false,
  readOnly: false,
  objectCount: 0,
  shortcutsOpen: false,
  liveAnnouncement: "",
  canUndo: false,
  canRedo: false,

  setTool: (tool) => {
    set((state) => {
      if (state.readOnly && tool !== "select" && tool !== "hand") {
        return state;
      }
      return {
        tool,
        editingObjectId: null,
        selectedIds: tool === "select" ? state.selectedIds : new Set<string>(),
      };
    });
  },

  setCamera: (camera) => {
    set({ camera });
  },

  zoomBy: (factor, centerX, centerY) => {
    set((state) => ({
      camera: zoomAtPoint(state.camera, centerX, centerY, clampZoom(state.camera.zoom * factor)),
    }));
  },

  resetZoom: (viewportWidth, viewportHeight) => {
    set((state) => ({
      camera: zoomAtPoint(state.camera, viewportWidth / 2, viewportHeight / 2, DEFAULT_ZOOM),
    }));
  },

  setSelection: (ids) => {
    set({ selectedIds: new Set(ids) });
  },

  toggleSelection: (id) => {
    set((state) => {
      const next = new Set(state.selectedIds);
      if (next.has(id)) {
        next.delete(id);
      } else {
        next.add(id);
      }
      return { selectedIds: next };
    });
  },

  clearSelection: () => {
    set((state) => (state.selectedIds.size === 0 ? state : { selectedIds: new Set<string>() }));
  },

  setEditingObjectId: (id) => {
    set({ editingObjectId: id });
  },
  setStrokeColor: (strokeColor) => {
    set({ strokeColor });
  },
  setFillColor: (fillColor) => {
    set({ fillColor });
  },
  setStickyColor: (stickyColor) => {
    set({ stickyColor });
  },
  setStrokeWidth: (strokeWidth) => {
    set({ strokeWidth });
  },
  setFontSize: (fontSize) => {
    set({ fontSize });
  },
  toggleGrid: () => {
    set((state) => ({ showGrid: !state.showGrid }));
  },
  setSpacePanActive: (spacePanActive) => {
    set({ spacePanActive });
  },

  setReadOnly: (readOnly) => {
    set((state) => ({
      readOnly,
      editingObjectId: readOnly ? null : state.editingObjectId,
      tool: readOnly && state.tool !== "select" && state.tool !== "hand" ? "hand" : state.tool,
      selectedIds: readOnly ? new Set<string>() : state.selectedIds,
    }));
  },

  setObjectCount: (objectCount) => {
    set({ objectCount });
  },
  setShortcutsOpen: (shortcutsOpen) => {
    set({ shortcutsOpen });
  },
  setHistoryFlags: (canUndo, canRedo) => {
    set({ canUndo, canRedo });
  },
  announce: (liveAnnouncement) => {
    set({ liveAnnouncement });
  },

  resetForBoard: (readOnly) => {
    set({
      tool: readOnly ? "hand" : "select",
      camera: createDefaultCamera(),
      selectedIds: new Set<string>(),
      editingObjectId: null,
      spacePanActive: false,
      readOnly,
      objectCount: 0,
      shortcutsOpen: false,
      liveAnnouncement: "",
      canUndo: false,
      canRedo: false,
    });
  },
}));
