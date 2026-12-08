import {
  ArrowUpRight,
  Circle,
  Eye,
  Hand,
  Minus,
  MousePointer2,
  Pen,
  Redo2,
  Square,
  StickyNote,
  Type,
  Undo2,
} from "lucide-react";
import type { ReactNode } from "react";
import { Tooltip } from "../../components/ui/tooltip";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import { useEditorStore, type ToolId } from "./editor-store";

interface ToolDef {
  readonly id: ToolId;
  readonly label: string;
  readonly icon: ReactNode;
}

const TOOL_DEFS: readonly ToolDef[] = [
  {
    id: "select",
    label: EDITOR_CONTENT.tools.select,
    icon: <MousePointer2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "pen",
    label: EDITOR_CONTENT.tools.pen,
    icon: <Pen className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "rect",
    label: EDITOR_CONTENT.tools.rect,
    icon: <Square className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "ellipse",
    label: EDITOR_CONTENT.tools.ellipse,
    icon: <Circle className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "line",
    label: EDITOR_CONTENT.tools.line,
    icon: <Minus className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "arrow",
    label: EDITOR_CONTENT.tools.arrow,
    icon: <ArrowUpRight className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "text",
    label: EDITOR_CONTENT.tools.text,
    icon: <Type className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "sticky",
    label: EDITOR_CONTENT.tools.sticky,
    icon: <StickyNote className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
  {
    id: "hand",
    label: EDITOR_CONTENT.tools.hand,
    icon: <Hand className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />,
  },
];

export interface EditorToolbarProps {
  readonly onUndo: () => void;
  readonly onRedo: () => void;
}

export function EditorToolbar({ onUndo, onRedo }: EditorToolbarProps) {
  const tool = useEditorStore((s) => s.tool);
  const readOnly = useEditorStore((s) => s.readOnly);
  const canUndo = useEditorStore((s) => s.canUndo);
  const canRedo = useEditorStore((s) => s.canRedo);
  const setTool = useEditorStore((s) => s.setTool);
  const announce = useEditorStore((s) => s.announce);

  if (readOnly) {
    return (
      <div
        role="region"
        aria-label={EDITOR_CONTENT.toolbarAriaLabel}
        className="pointer-events-auto flex items-center gap-2 rounded-xl border border-hairline bg-surface-1 px-3 py-1.5 shadow-[var(--menu-shadow)]"
      >
        <Eye className="h-4 w-4 text-ink-muted" strokeWidth={1.5} aria-hidden="true" />
        <span className="type-body text-ink-muted">{EDITOR_CONTENT.viewOnlyBanner}</span>
        <div className="mx-1 h-5 w-px bg-hairline" aria-hidden="true" />
        <Tooltip content={EDITOR_CONTENT.tools.hand}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.tools.hand}
            aria-pressed={tool === "hand"}
            onClick={() => {
              setTool("hand");
              announce(EDITOR_CONTENT.announcements.toolSelected(EDITOR_CONTENT.tools.hand));
            }}
            className={`inline-flex h-10 w-10 items-center justify-center rounded-md transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent ${
              tool === "hand"
                ? "bg-accent-tint text-accent"
                : "text-ink-muted hover:bg-surface-2 hover:text-ink"
            }`}
          >
            <Hand className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>
        <Tooltip content={EDITOR_CONTENT.tools.select}>
          <button
            type="button"
            aria-label={EDITOR_CONTENT.tools.select}
            aria-pressed={tool === "select"}
            onClick={() => {
              setTool("select");
              announce(EDITOR_CONTENT.announcements.toolSelected(EDITOR_CONTENT.tools.select));
            }}
            className={`inline-flex h-10 w-10 items-center justify-center rounded-md transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent ${
              tool === "select"
                ? "bg-accent-tint text-accent"
                : "text-ink-muted hover:bg-surface-2 hover:text-ink"
            }`}
          >
            <MousePointer2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
          </button>
        </Tooltip>
      </div>
    );
  }

  return (
    <div
      role="toolbar"
      aria-label={EDITOR_CONTENT.toolbarAriaLabel}
      className="pointer-events-auto flex max-w-[calc(100vw-2rem)] flex-wrap items-center justify-center gap-1 rounded-xl border border-hairline bg-surface-1 p-1.5 shadow-[var(--menu-shadow)]"
    >
      {TOOL_DEFS.map((def) => {
        const active = tool === def.id;
        return (
          <Tooltip key={def.id} content={def.label}>
            <button
              type="button"
              aria-label={def.label}
              aria-pressed={active}
              onClick={() => {
                setTool(def.id);
                announce(EDITOR_CONTENT.announcements.toolSelected(def.label));
              }}
              className={`inline-flex h-10 w-10 items-center justify-center rounded-md transition-colors duration-[var(--duration-fast)] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer ${
                active
                  ? "bg-accent-tint text-accent"
                  : "text-ink-muted hover:bg-surface-2 hover:text-ink"
              }`}
            >
              {def.icon}
            </button>
          </Tooltip>
        );
      })}

      <div className="mx-1 h-6 w-px bg-hairline" aria-hidden="true" />

      <Tooltip content={EDITOR_CONTENT.undoLabel}>
        <button
          type="button"
          aria-label={EDITOR_CONTENT.undoLabel}
          disabled={!canUndo}
          onClick={onUndo}
          className="inline-flex h-10 w-10 items-center justify-center rounded-md text-ink-muted transition-colors duration-[var(--duration-fast)] hover:bg-surface-2 hover:text-ink disabled:pointer-events-none disabled:opacity-40 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
        >
          <Undo2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
        </button>
      </Tooltip>

      <Tooltip content={EDITOR_CONTENT.redoLabel}>
        <button
          type="button"
          aria-label={EDITOR_CONTENT.redoLabel}
          disabled={!canRedo}
          onClick={onRedo}
          className="inline-flex h-10 w-10 items-center justify-center rounded-md text-ink-muted transition-colors duration-[var(--duration-fast)] hover:bg-surface-2 hover:text-ink disabled:pointer-events-none disabled:opacity-40 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent cursor-pointer"
        >
          <Redo2 className="h-4 w-4" strokeWidth={1.5} aria-hidden="true" />
        </button>
      </Tooltip>
    </div>
  );
}
