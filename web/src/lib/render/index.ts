export {
  BoardRenderer,
  DEFAULT_MAX_FRAME_DRAW_MS,
  DOT_GRID_SPACING,
  MAX_DRAWN_OBJECTS_PER_FRAME,
  MAX_REMOTE_LIVE_STROKES_PER_FRAME,
  type EphemeralDraft,
  type RemoteCursorOverlay,
  type RemoteLiveStrokeDraft,
  type RemoteSelectionOverlay,
  type RenderFrameStats,
  type RenderSceneState,
} from "./canvas-renderer";
export {
  DEFAULT_INK_HEX,
  DEFAULT_STICKY_HEX,
  OBJECT_PALETTE,
  STICKY_PALETTE,
  resolveCanvasDisplayColor,
  resolveCanvasThemeColors,
  type CanvasThemeColors,
  type PaletteSwatch,
} from "./palette";
export { StrokePointCache, drawSmoothedStroke } from "./stroke";
export { measureTextBox, wrapLines } from "./text-metrics";
