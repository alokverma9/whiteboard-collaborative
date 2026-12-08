const MIN_TEXT_BOX_WIDTH = 24;
const TEXT_BOX_PAD_X = 4;
const FALLBACK_CHAR_WIDTH_RATIO = 0.58;
const TEXT_LINE_HEIGHT_RATIO = 1.3;

let cachedMeasureCtx: CanvasRenderingContext2D | null | undefined;

function getMeasureContext(): CanvasRenderingContext2D | null {
  if (cachedMeasureCtx !== undefined) {
    return cachedMeasureCtx;
  }
  if (typeof document === "undefined") {
    cachedMeasureCtx = null;
    return null;
  }
  const canvas = document.createElement("canvas");
  cachedMeasureCtx = canvas.getContext("2d");
  return cachedMeasureCtx;
}

function measureWidth(
  ctx: CanvasRenderingContext2D | null,
  text: string,
  fontSize: number,
): number {
  if (ctx !== null) {
    return ctx.measureText(text).width;
  }
  return text.length * fontSize * FALLBACK_CHAR_WIDTH_RATIO;
}

/**
 * Wrap `text` into visual lines constrained by `maxWidth` using Canvas2D text
 * metrics (or a deterministic character-width fallback when no 2D context exists).
 */
export function wrapLines(
  ctx: CanvasRenderingContext2D | null,
  text: string,
  maxWidth: number,
  fontSize = 20,
): string[] {
  const safeMax = Math.max(MIN_TEXT_BOX_WIDTH, maxWidth);
  const paragraphs = text.split("\n");
  const lines: string[] = [];

  for (const para of paragraphs) {
    if (para.length === 0) {
      lines.push("");
      continue;
    }
    const words = para.split(" ");
    let current = "";
    for (const word of words) {
      const candidate = current.length === 0 ? word : `${current} ${word}`;
      if (measureWidth(ctx, candidate, fontSize) <= safeMax) {
        current = candidate;
      } else {
        if (current.length > 0) {
          lines.push(current);
          current = word;
        } else {
          // Break single very long word by characters
          let slice = "";
          for (const ch of word) {
            if (measureWidth(ctx, slice + ch, fontSize) > safeMax && slice.length > 0) {
              lines.push(slice);
              slice = ch;
            } else {
              slice += ch;
            }
          }
          current = slice;
        }
      }
    }
    lines.push(current);
  }

  return lines;
}

/**
 * Measure the tight world-space bounding box `(w, h)` of a text object.
 * When `maxWidth` is provided, wraps lines to that width; otherwise fits width
 * to the longest explicit line.
 */
export function measureTextBox(
  text: string,
  fontSize: number,
  fontSans: string,
  maxWidth?: number,
): { readonly w: number; readonly h: number } {
  const ctx = getMeasureContext();
  if (ctx !== null) {
    ctx.font = `400 ${String(fontSize)}px ${fontSans}`;
  }
  const lineHeight = fontSize * TEXT_LINE_HEIGHT_RATIO;

  if (maxWidth !== undefined) {
    const safeMax = Math.max(MIN_TEXT_BOX_WIDTH, maxWidth);
    const lines = wrapLines(ctx, text, safeMax, fontSize);
    return {
      w: safeMax,
      h: Math.max(Math.ceil(lineHeight), Math.ceil(lines.length * lineHeight)),
    };
  }

  const lines = text.split("\n");
  let maxLineW = 0;
  for (const line of lines) {
    const lineW = measureWidth(ctx, line, fontSize);
    if (lineW > maxLineW) {
      maxLineW = lineW;
    }
  }
  return {
    w: Math.max(MIN_TEXT_BOX_WIDTH, Math.ceil(maxLineW + TEXT_BOX_PAD_X)),
    h: Math.max(Math.ceil(lineHeight), Math.ceil(lines.length * lineHeight)),
  };
}
