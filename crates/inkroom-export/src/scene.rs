//! Export scene model extracted from a `yrs::Doc` with `rstar` spatial filtering.

use std::sync::Arc;

use rstar::{AABB, RTree, RTreeObject};
use serde::{Deserialize, Serialize};
use yrs::{Any, Doc, GetString, Map, Out, ReadTxn, Transact, Update, updates::decoder::Decode};

use crate::stroke::{
    Point, measure_relative_stroke_span, resolve_stroke_world_points, unpack_stroke_points,
};

/// Maximum text length accepted per text/sticky object (matches client `MAX_TEXT_LENGTH`).
pub const MAX_TEXT_LENGTH: usize = 4_096;

/// Default export bounds when a board is empty.
pub const DEFAULT_EXPORT_WIDTH: f64 = 1_200.0;
/// Default export height when a board is empty.
pub const DEFAULT_EXPORT_HEIGHT: f64 = 800.0;

/// Axis-aligned world-space export bounds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExportBounds {
    /// Left X coordinate.
    pub x: f64,
    /// Top Y coordinate.
    pub y: f64,
    /// Width (must be finite and `> 0`).
    pub w: f64,
    /// Height (must be finite and `> 0`).
    pub h: f64,
}

impl ExportBounds {
    /// Returns `true` when all components are finite and dimensions are positive.
    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.w.is_finite()
            && self.h.is_finite()
            && self.w > 0.0
            && self.h > 0.0
    }
}

/// Validated color value (hex `#rrggbb` / `#rrggbbaa` or `"transparent"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SafeColor {
    /// Transparent / no fill or stroke.
    Transparent,
    /// Normalized `#rrggbb` or `#rrggbbaa` hex string.
    Hex(String),
}

impl SafeColor {
    /// Parse a color string, rejecting non-hex / CSS-injection values (`url()`, etc.).
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("transparent") || trimmed.eq_ignore_ascii_case("none") {
            return Some(Self::Transparent);
        }
        let hex = trimmed.strip_prefix('#')?;
        if (hex.len() == 6 || hex.len() == 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(Self::Hex(format!("#{}", hex.to_ascii_lowercase())));
        }
        None
    }

    /// Returns the SVG attribute string (`"none"` or `#rrggbb...`).
    pub fn as_svg_attr(&self) -> &str {
        match self {
            Self::Transparent => "none",
            Self::Hex(s) => s.as_str(),
        }
    }
}

/// Kind-specific properties of a [`SceneObject`].
#[derive(Debug, Clone, PartialEq)]
pub enum SceneObjectKind {
    /// Freehand constant-width stroke.
    Stroke {
        /// Resolved world-space points.
        points: Vec<Point>,
        /// Stroke color.
        color: SafeColor,
        /// Stroke width in world units.
        width: f64,
    },
    /// Rectangle.
    Rect {
        /// Fill color.
        fill: SafeColor,
        /// Border color.
        stroke: SafeColor,
        /// Border width.
        stroke_width: f64,
    },
    /// Ellipse.
    Ellipse {
        /// Fill color.
        fill: SafeColor,
        /// Border color.
        stroke: SafeColor,
        /// Border width.
        stroke_width: f64,
    },
    /// Straight line or arrow.
    Line {
        /// Whether to draw an arrowhead at `(x2, y2)`.
        is_arrow: bool,
        /// Stroke color.
        stroke: SafeColor,
        /// Stroke width.
        stroke_width: f64,
        /// Normalized start X (`0..=1` within `w`).
        x1: f64,
        /// Normalized start Y (`0..=1` within `h`).
        y1: f64,
        /// Normalized end X (`0..=1` within `w`).
        x2: f64,
        /// Normalized end Y (`0..=1` within `h`).
        y2: f64,
    },
    /// Text box.
    Text {
        /// Plain text content.
        text: String,
        /// Font size in world px.
        font_size: f64,
        /// Text fill color.
        color: SafeColor,
    },
    /// Sticky note.
    Sticky {
        /// Plain text content.
        text: String,
        /// Sticky background color.
        color: SafeColor,
    },
}

/// Validated whiteboard object in an export [`Scene`].
#[derive(Debug, Clone, PartialEq)]
pub struct SceneObject {
    /// Stable object ID.
    pub id: String,
    /// Top-left world X.
    pub x: f64,
    /// Top-left world Y.
    pub y: f64,
    /// World width.
    pub w: f64,
    /// World height.
    pub h: f64,
    /// Fractional index z-order key.
    pub z: String,
    /// Kind-specific geometry and styling.
    pub kind: SceneObjectKind,
}

impl SceneObject {
    /// World-space bounding box padded for stroke thickness / arrowheads.
    pub fn world_bbox(&self) -> [f64; 4] {
        let pad = match &self.kind {
            SceneObjectKind::Stroke { width, .. } => width / 2.0 + 2.0,
            SceneObjectKind::Rect { stroke_width, .. }
            | SceneObjectKind::Ellipse { stroke_width, .. } => stroke_width / 2.0 + 2.0,
            SceneObjectKind::Line {
                is_arrow,
                stroke_width,
                ..
            } => stroke_width / 2.0 + if *is_arrow { 10.0 } else { 2.0 },
            SceneObjectKind::Text { .. } | SceneObjectKind::Sticky { .. } => 2.0,
        };
        [
            self.x - pad,
            self.y - pad,
            self.x + self.w + pad,
            self.y + self.h + pad,
        ]
    }
}

#[derive(Debug, Clone)]
struct IndexedObject {
    index: usize,
    bbox: [f64; 4],
}

impl RTreeObject for IndexedObject {
    type Envelope = AABB<[f64; 2]>;

    fn envelope(&self) -> Self::Envelope {
        AABB::from_corners([self.bbox[0], self.bbox[1]], [self.bbox[2], self.bbox[3]])
    }
}

/// Immutable, z-ordered, `rstar`-indexed whiteboard scene ready for SVG/PNG/PDF rendering.
#[derive(Debug, Clone)]
pub struct Scene {
    objects: Vec<SceneObject>,
    rtree: RTree<IndexedObject>,
    rejected_count: usize,
}

impl Scene {
    /// Build a [`Scene`] by reading and validating `"objects"` from a `yrs::Doc`.
    pub fn from_yrs_doc(doc: &Doc) -> Self {
        let txn = doc.transact();
        let Some(objects_map) = txn.get_map("objects") else {
            return Self::from_objects_with_rejected(Vec::new(), 0);
        };

        let mut objects = Vec::new();
        let mut rejected_count = 0usize;

        for (id, value) in objects_map.iter(&txn) {
            if let Some(obj) = parse_yrs_object(&txn, id, value) {
                objects.push(obj);
            } else {
                rejected_count += 1;
            }
        }

        Self::from_objects_with_rejected(objects, rejected_count)
    }

    /// Decode a Yjs V2 snapshot into a `yrs::Doc` and extract a [`Scene`].
    pub fn from_yrs_v2_snapshot(v2_bytes: &[u8]) -> Result<Self, String> {
        let update = Update::decode_v2(v2_bytes).map_err(|e| e.to_string())?;
        let doc = Doc::new();
        {
            let mut txn = yrs::Transact::transact_mut(&doc);
            txn.apply_update(update).map_err(|e| e.to_string())?;
        }
        Ok(Self::from_yrs_doc(&doc))
    }

    /// Build a [`Scene`] directly from pre-constructed [`SceneObject`]s.
    pub fn from_objects(objects: Vec<SceneObject>) -> Self {
        Self::from_objects_with_rejected(objects, 0)
    }

    fn from_objects_with_rejected(mut objects: Vec<SceneObject>, rejected_count: usize) -> Self {
        objects.sort_by(|a, b| a.z.cmp(&b.z).then_with(|| a.id.cmp(&b.id)));
        let entries: Vec<IndexedObject> = objects
            .iter()
            .enumerate()
            .map(|(index, obj)| IndexedObject {
                index,
                bbox: obj.world_bbox(),
            })
            .collect();
        let rtree = RTree::bulk_load(entries);
        Self {
            objects,
            rtree,
            rejected_count,
        }
    }

    /// All valid objects sorted in canonical z-order.
    pub fn objects(&self) -> &[SceneObject] {
        &self.objects
    }

    /// Count of malformed objects skipped during `yrs::Doc` extraction.
    pub fn rejected_count(&self) -> usize {
        self.rejected_count
    }

    /// Query objects intersecting `bounds` using the `rstar` R*-tree, returned in z-order.
    pub fn filter_bounds(&self, bounds: ExportBounds) -> Vec<&SceneObject> {
        let query = AABB::from_corners(
            [bounds.x, bounds.y],
            [bounds.x + bounds.w, bounds.y + bounds.h],
        );
        let mut indices: Vec<usize> = self
            .rtree
            .locate_in_envelope_intersecting(query)
            .map(|entry| entry.index)
            .collect();
        indices.sort_unstable();
        indices.into_iter().map(|i| &self.objects[i]).collect()
    }

    /// Compute the bounding box enclosing all objects (plus `padding`), or a default
    /// `1200x800` viewport if the scene is empty.
    pub fn content_bounds(&self, padding: f64) -> ExportBounds {
        if self.objects.is_empty() {
            return ExportBounds {
                x: 0.0,
                y: 0.0,
                w: DEFAULT_EXPORT_WIDTH,
                h: DEFAULT_EXPORT_HEIGHT,
            };
        }

        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;

        for obj in &self.objects {
            let [b_min_x, b_min_y, b_max_x, b_max_y] = obj.world_bbox();
            min_x = min_x.min(b_min_x);
            min_y = min_y.min(b_min_y);
            max_x = max_x.max(b_max_x);
            max_y = max_y.max(b_max_y);
        }

        let pad = padding.max(0.0);
        ExportBounds {
            x: min_x - pad,
            y: min_y - pad,
            w: (max_x - min_x + pad * 2.0).max(1.0),
            h: (max_y - min_y + pad * 2.0).max(1.0),
        }
    }
}

fn parse_yrs_object<T: ReadTxn>(txn: &T, id: &str, raw: Out) -> Option<SceneObject> {
    if id.is_empty() || id.len() > 128 {
        return None;
    }
    let Out::YMap(map) = raw else {
        return None;
    };

    let obj_type = read_string(&map.get(txn, "type")?)?;
    let pos_x = read_finite_f64(&map.get(txn, "x")?)?;
    let pos_y = read_finite_f64(&map.get(txn, "y")?)?;
    let width = read_non_neg_f64(&map.get(txn, "w")?)?;
    let height = read_non_neg_f64(&map.get(txn, "h")?)?;
    let z_key = read_string(&map.get(txn, "z")?)?;

    let kind = match obj_type.as_str() {
        "stroke" => {
            let bytes = read_bytes(&map.get(txn, "points")?)?;
            let color = SafeColor::parse(&read_string(&map.get(txn, "color")?)?)?;
            let stroke_width = read_pos_f64(&map.get(txn, "width")?, 256.0)?;
            let relative = unpack_stroke_points(&bytes, 0.0, 0.0)?;
            let span = measure_relative_stroke_span(&relative);
            let points = resolve_stroke_world_points(pos_x, pos_y, width, height, &relative, span);
            SceneObjectKind::Stroke {
                points,
                color,
                width: stroke_width,
            }
        }
        "rect" => {
            let fill = SafeColor::parse(&read_string(&map.get(txn, "fill")?)?)?;
            let stroke = SafeColor::parse(&read_string(&map.get(txn, "stroke")?)?)?;
            let stroke_width = read_non_neg_bounded_f64(&map.get(txn, "strokeWidth")?, 256.0)?;
            SceneObjectKind::Rect {
                fill,
                stroke,
                stroke_width,
            }
        }
        "ellipse" => {
            let fill = SafeColor::parse(&read_string(&map.get(txn, "fill")?)?)?;
            let stroke = SafeColor::parse(&read_string(&map.get(txn, "stroke")?)?)?;
            let stroke_width = read_non_neg_bounded_f64(&map.get(txn, "strokeWidth")?, 256.0)?;
            SceneObjectKind::Ellipse {
                fill,
                stroke,
                stroke_width,
            }
        }
        "line" | "arrow" => {
            let stroke = SafeColor::parse(&read_string(&map.get(txn, "stroke")?)?)?;
            let stroke_width = read_non_neg_bounded_f64(&map.get(txn, "strokeWidth")?, 256.0)?;
            let x1 = read_finite_f64(&map.get(txn, "x1")?)?;
            let y1 = read_finite_f64(&map.get(txn, "y1")?)?;
            let x2 = read_finite_f64(&map.get(txn, "x2")?)?;
            let y2 = read_finite_f64(&map.get(txn, "y2")?)?;
            SceneObjectKind::Line {
                is_arrow: obj_type == "arrow",
                stroke,
                stroke_width,
                x1,
                y1,
                x2,
                y2,
            }
        }
        "text" => {
            let raw_text = read_ytext_or_string(txn, map.get(txn, "text")?)?;
            let text: String = raw_text.chars().take(MAX_TEXT_LENGTH).collect();
            let font_size = read_pos_f64(&map.get(txn, "fontSize")?, 512.0)?;
            let color = SafeColor::parse(&read_string(&map.get(txn, "color")?)?)?;
            SceneObjectKind::Text {
                text,
                font_size,
                color,
            }
        }
        "sticky" => {
            let raw_text = read_ytext_or_string(txn, map.get(txn, "text")?)?;
            let text: String = raw_text.chars().take(MAX_TEXT_LENGTH).collect();
            let color = SafeColor::parse(&read_string(&map.get(txn, "color")?)?)?;
            SceneObjectKind::Sticky { text, color }
        }
        _ => return None,
    };

    Some(SceneObject {
        id: id.to_owned(),
        x: pos_x,
        y: pos_y,
        w: width,
        h: height,
        z: z_key,
        kind,
    })
}

fn read_string(out: &Out) -> Option<String> {
    match out {
        Out::Any(Any::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

fn read_ytext_or_string<T: ReadTxn>(txn: &T, out: Out) -> Option<String> {
    match out {
        Out::YText(t) => Some(t.get_string(txn)),
        Out::Any(Any::String(s)) => Some(s.to_string()),
        _ => None,
    }
}

fn read_bytes(out: &Out) -> Option<Arc<[u8]>> {
    match out {
        Out::Any(Any::Buffer(buf)) => Some(Arc::clone(buf)),
        _ => None,
    }
}

fn read_finite_f64(out: &Out) -> Option<f64> {
    let val: f64 = match out {
        Out::Any(Any::Number(yrs::Number::Float(v))) => *v,
        #[allow(clippy::cast_precision_loss)]
        Out::Any(Any::Number(yrs::Number::Int(v))) => *v as f64,
        _ => return None,
    };
    if val.is_finite() && val.abs() <= 1e7 {
        Some(val)
    } else {
        None
    }
}

fn read_non_neg_f64(out: &Out) -> Option<f64> {
    let v = read_finite_f64(out)?;
    if v >= 0.0 { Some(v) } else { None }
}

fn read_non_neg_bounded_f64(out: &Out, max: f64) -> Option<f64> {
    let v = read_non_neg_f64(out)?;
    if v <= max { Some(v) } else { None }
}

fn read_pos_f64(out: &Out, max: f64) -> Option<f64> {
    let v = read_finite_f64(out)?;
    if v > 0.0 && v <= max { Some(v) } else { None }
}
