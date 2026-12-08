import { ArrowDown, ArrowUp, Copy, Trash2 } from "lucide-react";
import { Tooltip } from "../../components/ui/tooltip";
import type { BoardObject, ZOrderDirection } from "../../lib/crdt";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import { OBJECT_PALETTE, STICKY_PALETTE } from "../../lib/render";
import { useEditorStore } from "./editor-store";

const STROKE_WIDTHS = [2, 4, 6, 10] as const;
const FONT_SIZES = [14, 20, 28, 40, 64] as const;

export interface StyleInspectorProps {
  readonly selectedObjects: readonly BoardObject[];
  readonly onColorChange: (color: string) => void;
  readonly onFillChange: (fill: string) => void;
  readonly onStickyColorChange: (color: string) => void;
  readonly onStrokeWidthChange: (width: number) => void;
  readonly onFontSizeChange: (size: number) => void;
  readonly onDuplicate: () => void;
  readonly onReorder: (dir: ZOrderDirection) => void;
  readonly onDelete: () => void;
}

export function StyleInspector({
  selectedObjects,
  onColorChange,
  onFillChange,
  onStickyColorChange,
  onStrokeWidthChange,
  onFontSizeChange,
  onDuplicate,
  onReorder,
  onDelete,
}: StyleInspectorProps) {
  const tool = useEditorStore((s) => s.tool);
  const readOnly = useEditorStore((s) => s.readOnly);
  const isEditingText = useEditorStore((s) => s.editingObjectId !== null);
  const strokeColor = useEditorStore((s) => s.strokeColor);
  const fillColor = useEditorStore((s) => s.fillColor);
  const stickyColor = useEditorStore((s) => s.stickyColor);
  const strokeWidth = useEditorStore((s) => s.strokeWidth);
  const fontSize = useEditorStore((s) => s.fontSize);

  if (readOnly) {
    return null;
  }

  const hasSelection = selectedObjects.length > 0;
  const isDrawingTool =
    tool === "pen" ||
    tool === "rect" ||
    tool === "ellipse" ||
    tool === "line" ||
    tool === "arrow" ||
    tool === "text" ||
    tool === "sticky";

  if (!hasSelection && !isDrawingTool) {
    return null;
  }

  const showStickyPalette =
    tool === "sticky" || selectedObjects.some((obj) => obj.type === "sticky");
  const showObjectColor =
    (isDrawingTool && tool !== "sticky") || selectedObjects.some((obj) => obj.type !== "sticky");
  const showFill =
    tool === "rect" ||
    tool === "ellipse" ||
    selectedObjects.some((obj) => obj.type === "rect" || obj.type === "ellipse");
  const showStrokeWidth =
    tool === "pen" ||
    tool === "rect" ||
    tool === "ellipse" ||
    tool === "line" ||
    tool === "arrow" ||
    selectedObjects.some(
      (obj) =>
        obj.type === "stroke" ||
        obj.type === "rect" ||
        obj.type === "ellipse" ||
        obj.type === "line" ||
        obj.type === "arrow",
    );
  const showFontSize = tool === "text" || selectedObjects.some((obj) => obj.type === "text");

  return (
    <aside
      aria-label={EDITOR_CONTENT.inspectorAriaLabel}
      onMouseDown={(e) => {
        if (isEditingText) {
          e.preventDefault();
        }
      }}
      className="pointer-events-auto flex w-56 flex-col gap-3 rounded-lg border border-hairline bg-surface-1 p-3 shadow-[var(--menu-shadow)]"
    >
      {showObjectColor && (
        <div>
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.strokeColor}</p>
          <div className="mt-1.5 grid grid-cols-4 gap-1.5">
            {OBJECT_PALETTE.map((swatch) => {
              const active = strokeColor === swatch.hex;
              return (
                <Tooltip key={swatch.id} content={swatch.label}>
                  <button
                    type="button"
                    aria-label={`${EDITOR_CONTENT.inspector.strokeColor}: ${swatch.label}`}
                    aria-pressed={active}
                    onClick={() => {
                      onColorChange(swatch.hex);
                    }}
                    className={`flex h-7 w-full items-center justify-center rounded-md border transition-transform duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                      active ? "border-accent ring-1 ring-accent" : "border-hairline-strong"
                    }`}
                  >
                    <span
                      className="h-4 w-4 rounded-full border border-hairline"
                      style={{ backgroundColor: swatch.cssVar }}
                      aria-hidden="true"
                    />
                  </button>
                </Tooltip>
              );
            })}
          </div>
        </div>
      )}

      {showFill && (
        <div>
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.fillColor}</p>
          <div className="mt-1.5 flex flex-wrap gap-1.5">
            <button
              type="button"
              aria-pressed={fillColor === "transparent"}
              onClick={() => {
                onFillChange("transparent");
              }}
              className={`rounded-md border px-2 py-1 type-caption transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                fillColor === "transparent"
                  ? "border-accent bg-accent-tint text-accent"
                  : "border-hairline text-ink-muted hover:bg-surface-2"
              }`}
            >
              {EDITOR_CONTENT.inspector.fillTransparent}
            </button>
            {STICKY_PALETTE.map((swatch) => {
              const active = fillColor === swatch.hex;
              return (
                <button
                  key={swatch.id}
                  type="button"
                  aria-label={`${EDITOR_CONTENT.inspector.fillColor}: ${swatch.label}`}
                  aria-pressed={active}
                  onClick={() => {
                    onFillChange(swatch.hex);
                  }}
                  className={`flex h-7 w-7 items-center justify-center rounded-md border focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                    active ? "border-accent ring-1 ring-accent" : "border-hairline-strong"
                  }`}
                >
                  <span
                    className="h-4 w-4 rounded-xs border border-hairline"
                    style={{ backgroundColor: swatch.cssVar }}
                    aria-hidden="true"
                  />
                </button>
              );
            })}
          </div>
        </div>
      )}

      {showStickyPalette && (
        <div>
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.stickyColor}</p>
          <div className="mt-1.5 flex gap-1.5">
            {STICKY_PALETTE.map((swatch) => {
              const active = stickyColor === swatch.hex;
              return (
                <Tooltip key={swatch.id} content={swatch.label}>
                  <button
                    type="button"
                    aria-label={`${EDITOR_CONTENT.inspector.stickyColor}: ${swatch.label}`}
                    aria-pressed={active}
                    onClick={() => {
                      onStickyColorChange(swatch.hex);
                    }}
                    className={`flex h-7 w-8 items-center justify-center rounded-md border focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                      active ? "border-accent ring-1 ring-accent" : "border-hairline-strong"
                    }`}
                  >
                    <span
                      className="h-4 w-4 rounded-xs border border-hairline"
                      style={{ backgroundColor: swatch.cssVar }}
                      aria-hidden="true"
                    />
                  </button>
                </Tooltip>
              );
            })}
          </div>
        </div>
      )}

      {showStrokeWidth && (
        <div>
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.strokeWidth}</p>
          <div className="mt-1.5 grid grid-cols-4 gap-1.5">
            {STROKE_WIDTHS.map((w) => {
              const active = strokeWidth === w;
              return (
                <button
                  key={w}
                  type="button"
                  aria-pressed={active}
                  onClick={() => {
                    onStrokeWidthChange(w);
                  }}
                  className={`rounded-md border py-1 type-mono transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                    active
                      ? "border-accent bg-accent-tint text-accent"
                      : "border-hairline text-ink-muted hover:bg-surface-2"
                  }`}
                >
                  {w}
                </button>
              );
            })}
          </div>
        </div>
      )}

      {showFontSize && (
        <div>
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.fontSize}</p>
          <div className="mt-1.5 flex flex-wrap gap-1">
            {FONT_SIZES.map((sz) => {
              const active = fontSize === sz;
              return (
                <button
                  key={sz}
                  type="button"
                  aria-pressed={active}
                  onClick={() => {
                    onFontSizeChange(sz);
                  }}
                  className={`rounded-md border px-2 py-1 type-mono transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                    active
                      ? "border-accent bg-accent-tint text-accent"
                      : "border-hairline text-ink-muted hover:bg-surface-2"
                  }`}
                >
                  {sz}
                </button>
              );
            })}
          </div>
        </div>
      )}

      {hasSelection && (
        <div className="border-t border-hairline pt-2.5">
          <p className="type-caption text-ink-subtle">{EDITOR_CONTENT.inspector.actions}</p>
          <div className="mt-1.5 flex items-center gap-1">
            <Tooltip content={EDITOR_CONTENT.inspector.duplicate}>
              <button
                type="button"
                aria-label={EDITOR_CONTENT.inspector.duplicate}
                onClick={onDuplicate}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md border border-hairline text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
              >
                <Copy className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>
            <Tooltip content={EDITOR_CONTENT.inspector.bringForward}>
              <button
                type="button"
                aria-label={EDITOR_CONTENT.inspector.bringForward}
                onClick={() => {
                  onReorder("forward");
                }}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md border border-hairline text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
              >
                <ArrowUp className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>
            <Tooltip content={EDITOR_CONTENT.inspector.sendBackward}>
              <button
                type="button"
                aria-label={EDITOR_CONTENT.inspector.sendBackward}
                onClick={() => {
                  onReorder("backward");
                }}
                className="inline-flex h-8 w-8 items-center justify-center rounded-md border border-hairline text-ink-muted transition-colors hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
              >
                <ArrowDown className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>
            <Tooltip content={EDITOR_CONTENT.inspector.deleteSelection}>
              <button
                type="button"
                aria-label={EDITOR_CONTENT.inspector.deleteSelection}
                onClick={onDelete}
                className="ml-auto inline-flex h-8 w-8 items-center justify-center rounded-md border border-hairline text-danger transition-colors hover:bg-surface-2 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
              >
                <Trash2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
              </button>
            </Tooltip>
          </div>
        </div>
      )}
    </aside>
  );
}
