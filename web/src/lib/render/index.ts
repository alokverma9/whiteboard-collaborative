export {
  BoardRenderer,
  DOT_GRID_SPACING,
  type EphemeralDraft,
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
