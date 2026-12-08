import { useEffect, useRef, useState } from "react";
import type { StickyObject, TextObject } from "../../lib/crdt";
import { EDITOR_CONTENT } from "../../lib/content/strings";
import { worldToScreen, type Camera } from "../../lib/geometry";
import {
  measureTextBox,
  resolveCanvasDisplayColor,
  resolveCanvasThemeColors,
} from "../../lib/render";

export interface TextOverlayProps {
  readonly object: TextObject | StickyObject;
  readonly camera: Camera;
  readonly onChange: (id: string, nextText: string) => void;
  readonly onFinish: (id: string, finalText: string) => void;
}

export function TextOverlay({ object, camera, onChange, onFinish }: TextOverlayProps) {
  const [draftText, setDraftText] = useState(object.text);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);

  useEffect(() => {
    const el = textareaRef.current;
    if (el !== null) {
      el.focus();
      el.setSelectionRange(el.value.length, el.value.length);
    }
  }, [object.id]);

  const screenPos = worldToScreen(camera, object.x, object.y);
  const theme = resolveCanvasThemeColors(
    typeof document !== "undefined" ? document.documentElement : null,
  );

  const isSticky = object.type === "sticky";
  const fontSizePx = (isSticky ? 15 : object.fontSize) * camera.zoom;
  const paddingPx = isSticky ? 12 * camera.zoom : 0;
  const textColor = isSticky ? theme.stickyInk : resolveCanvasDisplayColor(object.color, theme);
  const textBox = isSticky
    ? null
    : measureTextBox(
        draftText.length > 0 ? draftText : EDITOR_CONTENT.textPlaceholder,
        object.fontSize,
        theme.fontSans,
      );
  const widthPx = isSticky
    ? Math.max(80, object.w * camera.zoom)
    : Math.max(40, (textBox?.w ?? object.w) * camera.zoom);
  const heightPx = isSticky
    ? Math.max(32, object.h * camera.zoom)
    : Math.max(Math.ceil(fontSizePx * 1.3), (textBox?.h ?? object.h) * camera.zoom);

  return (
    <textarea
      ref={textareaRef}
      rows={1}
      aria-label={EDITOR_CONTENT.textInputLabel}
      placeholder={EDITOR_CONTENT.textPlaceholder}
      value={draftText}
      onChange={(e) => {
        const next = e.target.value;
        setDraftText(next);
        onChange(object.id, next);
      }}
      onBlur={() => {
        onFinish(object.id, draftText);
      }}
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          onFinish(object.id, draftText);
        }
      }}
      style={{
        left: `${String(screenPos.x)}px`,
        top: `${String(screenPos.y)}px`,
        width: `${String(widthPx)}px`,
        ...(isSticky
          ? { minHeight: `${String(heightPx)}px` }
          : { height: `${String(heightPx)}px` }),
        fontSize: `${String(fontSizePx)}px`,
        lineHeight: isSticky ? "1.4" : "1.3",
        padding: `${String(paddingPx)}px`,
        color: textColor,
        backgroundColor: isSticky ? object.color : "transparent",
      }}
      className={`absolute z-20 resize-none rounded-md border border-accent font-sans outline-none ${
        isSticky ? "shadow-[var(--menu-shadow)]" : "overflow-hidden"
      }`}
    />
  );
}
