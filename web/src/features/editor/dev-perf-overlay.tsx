import { useEffect, useState } from "react";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import type { RenderFrameStats } from "../../lib/render";

export interface DevPerfOverlayProps {
  readonly getStats: () => RenderFrameStats | null;
  readonly onSeed20k: () => void;
}

/**
 * Dev-only / `?perf=1` performance HUD showing rolling FPS, last frame draw time,
 * visible vs. total object count, static layer cache hit/miss, and a 20k-object seeder.
 */
export function DevPerfOverlay({ getStats, onSeed20k }: DevPerfOverlayProps) {
  const [fps, setFps] = useState(0);
  const [stats, setStats] = useState<RenderFrameStats>({
    frameMs: 0,
    visibleCount: 0,
    totalCount: 0,
    staticCacheHit: false,
  });

  useEffect(() => {
    let rafId = 0;
    let frames = 0;
    let windowStart = performance.now();

    const tick = (now: number) => {
      frames += 1;
      const elapsed = now - windowStart;
      if (elapsed >= 250) {
        setFps(Math.round((frames * 1000) / elapsed));
        frames = 0;
        windowStart = now;
        const latest = getStats();
        if (latest !== null) {
          setStats(latest);
        }
      }
      rafId = requestAnimationFrame(tick);
    };

    rafId = requestAnimationFrame(tick);
    return () => {
      cancelAnimationFrame(rafId);
    };
  }, [getStats]);

  return (
    <aside
      data-testid="dev-perf-overlay"
      className="pointer-events-auto fixed bottom-16 left-4 z-40 flex items-center gap-3 rounded-lg border border-hairline bg-surface-1 px-3 py-1.5 type-mono text-xs text-ink shadow-sm"
    >
      <span className="font-semibold text-accent">{EDITOR_CONTENT.perfOverlay.title}</span>
      <span data-testid="perf-fps">
        {EDITOR_CONTENT.perfOverlay.fpsLabel}: {fps}
      </span>
      <span data-testid="perf-frame-ms">
        {EDITOR_CONTENT.perfOverlay.frameLabel}: {stats.frameMs.toFixed(1)}ms
      </span>
      <span data-testid="perf-visible">
        {EDITOR_CONTENT.perfOverlay.visibleLabel}: {stats.visibleCount}/{stats.totalCount}
      </span>
      <span data-testid="perf-cache">
        {EDITOR_CONTENT.perfOverlay.cacheLabel}:{" "}
        {stats.staticCacheHit
          ? EDITOR_CONTENT.perfOverlay.cacheHit
          : EDITOR_CONTENT.perfOverlay.cacheMiss}
      </span>
      <button
        type="button"
        data-testid="perf-seed-20k"
        onClick={onSeed20k}
        className="rounded-md border border-hairline bg-surface-2 px-2 py-0.5 text-xs font-medium text-ink hover:bg-surface-1 cursor-pointer"
      >
        {EDITOR_CONTENT.perfOverlay.seed20k}
      </button>
    </aside>
  );
}
