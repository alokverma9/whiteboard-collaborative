import { z } from "zod";
import { MAX_STROKE_BYTES } from "../geometry/stroke-points";

export const SCHEMA_VERSION = 1 as const;
export const MAX_COORDINATE = 1_000_000;
export const MAX_DIMENSION = 1_000_000;
export const MAX_TEXT_LENGTH = 20_000;
export const MAX_Z_LENGTH = 128;
export const MAX_AUTHOR_LENGTH = 128;

const FORBIDDEN_KEYS = new Set(["__proto__", "constructor", "prototype"]);

const HEX_COLOR_RE = /^#[0-9a-fA-F]{6}$/;
const FRACTIONAL_Z_RE = /^[0-9A-Za-z]{1,128}$/;

const finiteCoord = z.number().min(-MAX_COORDINATE).max(MAX_COORDINATE);
const nonNegDim = z.number().min(0).max(MAX_DIMENSION);
const finiteRotation = z
  .number()
  .min(-Math.PI * 4)
  .max(Math.PI * 4);
const strokeWidthSchema = z.number().gt(0).max(256);
const shapeStrokeWidthSchema = z.number().min(0).max(256);
const fontSizeSchema = z.number().min(8).max(128);
const unitRatioSchema = z.number().min(0).max(1);

export const SafeObjectIdSchema = z
  .string()
  .min(1)
  .max(64)
  .refine((id) => !FORBIDDEN_KEYS.has(id), "Forbidden object key");

export const HexColorSchema = z.string().regex(HEX_COLOR_RE, "Expected #rrggbb hex color");

export const FillColorSchema = z.union([z.literal("transparent"), HexColorSchema]);

export const FractionalZSchema = z
  .string()
  .min(1)
  .max(MAX_Z_LENGTH)
  .regex(FRACTIONAL_Z_RE, "Invalid fractional z-index");

export const BoardMetaSchema = z.object({
  schemaVersion: z.literal(SCHEMA_VERSION),
});

const CommonObjectFields = {
  id: SafeObjectIdSchema,
  x: finiteCoord,
  y: finiteCoord,
  w: nonNegDim,
  h: nonNegDim,
  rotation: finiteRotation,
  z: FractionalZSchema,
  createdBy: z.string().min(1).max(MAX_AUTHOR_LENGTH),
  createdAt: z.number().nonnegative(),
};

export const StrokeBytesSchema = z
  .custom<Uint8Array>((val) => val instanceof Uint8Array, "Expected Uint8Array")
  .refine(
    (bytes) =>
      bytes.byteLength >= 4 && bytes.byteLength % 4 === 0 && bytes.byteLength <= MAX_STROKE_BYTES,
    "Invalid quantized stroke buffer",
  );

export const StrokeObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("stroke"),
  points: StrokeBytesSchema,
  color: HexColorSchema,
  width: strokeWidthSchema,
});

export const RectObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("rect"),
  fill: FillColorSchema,
  stroke: HexColorSchema,
  strokeWidth: shapeStrokeWidthSchema,
});

export const EllipseObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("ellipse"),
  fill: FillColorSchema,
  stroke: HexColorSchema,
  strokeWidth: shapeStrokeWidthSchema,
});

export const LineObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("line"),
  fill: FillColorSchema,
  stroke: HexColorSchema,
  strokeWidth: strokeWidthSchema,
  x1: unitRatioSchema,
  y1: unitRatioSchema,
  x2: unitRatioSchema,
  y2: unitRatioSchema,
});

export const ArrowObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("arrow"),
  fill: FillColorSchema,
  stroke: HexColorSchema,
  strokeWidth: strokeWidthSchema,
  x1: unitRatioSchema,
  y1: unitRatioSchema,
  x2: unitRatioSchema,
  y2: unitRatioSchema,
});

export const TextObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("text"),
  text: z.string().max(MAX_TEXT_LENGTH),
  fontSize: fontSizeSchema,
  color: HexColorSchema,
});

export const StickyObjectSchema = z.object({
  ...CommonObjectFields,
  type: z.literal("sticky"),
  text: z.string().max(MAX_TEXT_LENGTH),
  color: HexColorSchema,
});

export const BoardObjectSchema = z.discriminatedUnion("type", [
  StrokeObjectSchema,
  RectObjectSchema,
  EllipseObjectSchema,
  LineObjectSchema,
  ArrowObjectSchema,
  TextObjectSchema,
  StickyObjectSchema,
]);

export type BoardObject = z.infer<typeof BoardObjectSchema>;
export type StrokeObject = z.infer<typeof StrokeObjectSchema>;
export type RectObject = z.infer<typeof RectObjectSchema>;
export type EllipseObject = z.infer<typeof EllipseObjectSchema>;
export type LineObject = z.infer<typeof LineObjectSchema>;
export type ArrowObject = z.infer<typeof ArrowObjectSchema>;
export type TextObject = z.infer<typeof TextObjectSchema>;
export type StickyObject = z.infer<typeof StickyObjectSchema>;
export type BoardObjectType = BoardObject["type"];

export type CreateStrokeInput = Omit<StrokeObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateRectInput = Omit<RectObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateEllipseInput = Omit<EllipseObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateLineInput = Omit<LineObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateArrowInput = Omit<ArrowObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateTextInput = Omit<TextObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateStickyInput = Omit<StickyObject, "id" | "z" | "createdAt"> & {
  readonly id?: string;
  readonly z?: string;
  readonly createdAt?: number;
};

export type CreateBoardObjectInput =
  | CreateStrokeInput
  | CreateRectInput
  | CreateEllipseInput
  | CreateLineInput
  | CreateArrowInput
  | CreateTextInput
  | CreateStickyInput;

export interface BoardObjectPatch {
  readonly x?: number;
  readonly y?: number;
  readonly w?: number;
  readonly h?: number;
  readonly rotation?: number;
  readonly z?: string;
  readonly color?: string;
  readonly width?: number;
  readonly fill?: string;
  readonly stroke?: string;
  readonly strokeWidth?: number;
  readonly fontSize?: number;
  readonly text?: string;
  readonly x1?: number;
  readonly y1?: number;
  readonly x2?: number;
  readonly y2?: number;
}
