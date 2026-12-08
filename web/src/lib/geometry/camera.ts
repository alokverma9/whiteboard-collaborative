import type { BBox } from "./bounds";
import type { Point } from "./stroke-points";

export interface Camera {
  /** World-space X coordinate at the top-left of the viewport. */
  readonly x: number;
  /** World-space Y coordinate at the top-left of the viewport. */
  readonly y: number;
  /** Scale factor from world units to CSS pixels. */
  readonly zoom: number;
}

export const MIN_ZOOM = 0.1;
export const MAX_ZOOM = 8;
export const DEFAULT_ZOOM = 1;
export const ZOOM_STEP = 1.25;

export function createDefaultCamera(): Camera {
  return { x: 0, y: 0, zoom: DEFAULT_ZOOM };
}

export function clampZoom(zoom: number): number {
  if (!Number.isFinite(zoom)) {
    return DEFAULT_ZOOM;
  }
  return Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom));
}

export function screenToWorld(camera: Camera, screenX: number, screenY: number): Point {
  return {
    x: camera.x + screenX / camera.zoom,
    y: camera.y + screenY / camera.zoom,
  };
}

export function worldToScreen(camera: Camera, worldX: number, worldY: number): Point {
  return {
    x: (worldX - camera.x) * camera.zoom,
    y: (worldY - camera.y) * camera.zoom,
  };
}

export function panByScreenDelta(camera: Camera, dxScreen: number, dyScreen: number): Camera {
  return {
    x: camera.x - dxScreen / camera.zoom,
    y: camera.y - dyScreen / camera.zoom,
    zoom: camera.zoom,
  };
}

/**
 * Zoom while keeping the world point under `(screenX, screenY)` fixed on screen.
 */
export function zoomAtPoint(
  camera: Camera,
  screenX: number,
  screenY: number,
  targetZoom: number,
): Camera {
  const nextZoom = clampZoom(targetZoom);
  if (nextZoom === camera.zoom) {
    return camera;
  }
  const anchorWorldX = camera.x + screenX / camera.zoom;
  const anchorWorldY = camera.y + screenY / camera.zoom;
  return {
    x: anchorWorldX - screenX / nextZoom,
    y: anchorWorldY - screenY / nextZoom,
    zoom: nextZoom,
  };
}

/** Reset zoom to 100% while keeping the viewport center stationary. */
export function resetZoomAtCenter(
  camera: Camera,
  viewportWidth: number,
  viewportHeight: number,
): Camera {
  return zoomAtPoint(camera, viewportWidth / 2, viewportHeight / 2, DEFAULT_ZOOM);
}

/** Compute the visible world-space bounding box for viewport culling. */
export function getVisibleWorldBounds(
  camera: Camera,
  viewportWidth: number,
  viewportHeight: number,
  paddingWorld = 0,
): BBox {
  const safeW = Math.max(0, viewportWidth);
  const safeH = Math.max(0, viewportHeight);
  return {
    minX: camera.x - paddingWorld,
    minY: camera.y - paddingWorld,
    maxX: camera.x + safeW / camera.zoom + paddingWorld,
    maxY: camera.y + safeH / camera.zoom + paddingWorld,
  };
}
