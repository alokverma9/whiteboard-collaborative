//! Constant-width stroke unpacking and quadratic mid-point smoothing.
//!
//! Matches `web/src/lib/geometry/stroke-points.ts` and `fixtures/stroke-vectors.json`
//! so server-side SVG/PNG/PDF exports have rendering parity with the `Canvas2D` client.

use serde::{Deserialize, Serialize};

/// Fixed-point quantization scale (4 = quarter-pixel precision).
pub const STROKE_QUANT_SCALE: f64 = 4.0;

/// 2D point in world or relative coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// Horizontal coordinate.
    pub x: f64,
    /// Vertical coordinate.
    pub y: f64,
}

/// Segment of a smoothed stroke path.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SmoothSegment {
    /// Straight line segment to `to`.
    Line {
        /// Target endpoint.
        to: Point,
    },
    /// Quadratic Bezier segment with control point `cp` and endpoint `to`.
    Quad {
        /// Quadratic control point.
        cp: Point,
        /// Target endpoint (mid-point or final point).
        to: Point,
    },
}

/// Output of [`smooth_stroke_points`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SmoothedStroke {
    /// Starting point (`None` if input had no points).
    pub start: Option<Point>,
    /// Subsequent path segments.
    pub segments: Vec<SmoothSegment>,
}

/// Relative bounding span of unpacked stroke points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeSpan {
    /// Width of the point cloud.
    pub width: f64,
    /// Height of the point cloud.
    pub height: f64,
}

/// Maximum packed stroke payload size (50,000 points * 4 bytes).
pub const MAX_STROKE_BYTES: usize = 200_000;

/// Unpack big-endian `int16` delta-quantized stroke bytes back into points
/// relative to `(origin_x, origin_y)`.
///
/// Matches `web/src/lib/geometry/stroke-points.ts` (`unpackStrokePoints`).
/// Returns `None` for empty, misaligned (`% 4 != 0`), or oversized buffers.
pub fn unpack_stroke_points(bytes: &[u8], origin_x: f64, origin_y: f64) -> Option<Vec<Point>> {
    if bytes.len() < 4 || !bytes.len().is_multiple_of(4) || bytes.len() > MAX_STROKE_BYTES {
        return None;
    }

    let count = bytes.len() / 4;
    let mut points = Vec::with_capacity(count);
    let mut qx: i64 = 0;
    let mut qy: i64 = 0;

    for chunk in bytes.as_chunks::<4>().0 {
        let dx = i64::from(i16::from_be_bytes([chunk[0], chunk[1]]));
        let dy = i64::from(i16::from_be_bytes([chunk[2], chunk[3]]));
        qx = qx.checked_add(dx)?;
        qy = qy.checked_add(dy)?;
        #[allow(clippy::cast_precision_loss)]
        points.push(Point {
            x: origin_x + (qx as f64) / STROKE_QUANT_SCALE,
            y: origin_y + (qy as f64) / STROKE_QUANT_SCALE,
        });
    }

    Some(points)
}

/// Measure the relative bounding span of unpacked points.
pub fn measure_relative_stroke_span(points: &[Point]) -> StrokeSpan {
    let Some(first) = points.first() else {
        return StrokeSpan {
            width: 0.0,
            height: 0.0,
        };
    };

    let mut min_x = first.x;
    let mut min_y = first.y;
    let mut max_x = first.x;
    let mut max_y = first.y;

    for pt in &points[1..] {
        if pt.x < min_x {
            min_x = pt.x;
        }
        if pt.y < min_y {
            min_y = pt.y;
        }
        if pt.x > max_x {
            max_x = pt.x;
        }
        if pt.y > max_y {
            max_y = pt.y;
        }
    }

    StrokeSpan {
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    }
}

/// Resolve world-space stroke points, scaling uniformly if `(w, h)` differs from
/// the packed points' natural span (matching `resolveStrokeWorldPoints` on client).
pub fn resolve_stroke_world_points(
    origin_x: f64,
    origin_y: f64,
    w: f64,
    h: f64,
    relative_points: &[Point],
    natural_span: StrokeSpan,
) -> Vec<Point> {
    let scale_x = if natural_span.width > 0.0 {
        w / natural_span.width
    } else {
        1.0
    };
    let scale_y = if natural_span.height > 0.0 {
        h / natural_span.height
    } else {
        1.0
    };

    relative_points
        .iter()
        .map(|pt| Point {
            x: origin_x + pt.x * scale_x,
            y: origin_y + pt.y * scale_y,
        })
        .collect()
}

/// Quadratic mid-point stroke smoothing shared verbatim with the TypeScript client.
///
/// - 0 points -> `start: None`, empty segments
/// - 1 point  -> `start: Some(p0)`, empty segments (drawn as a filled circle of diameter `width`)
/// - 2 points -> `start: Some(p0)`, `Line { to: p1 }`
/// - >= 3 pts -> `start: Some(p0)`, `Line { to: midpoint(p0, p1) }`, `Quad { cp: p[i], to: midpoint(p[i], p[i+1]) }`, ending with `Line { to: p[last] }`.
pub fn smooth_stroke_points(points: &[Point]) -> SmoothedStroke {
    if points.is_empty() {
        return SmoothedStroke {
            start: None,
            segments: Vec::new(),
        };
    }

    let p0 = points[0];
    if points.len() == 1 {
        return SmoothedStroke {
            start: Some(p0),
            segments: Vec::new(),
        };
    }

    if points.len() == 2 {
        return SmoothedStroke {
            start: Some(p0),
            segments: vec![SmoothSegment::Line { to: points[1] }],
        };
    }

    let mut segments = Vec::with_capacity(points.len());
    let p1 = points[1];
    segments.push(SmoothSegment::Line {
        to: Point {
            x: f64::midpoint(p0.x, p1.x),
            y: f64::midpoint(p0.y, p1.y),
        },
    });
    for i in 1..(points.len() - 1) {
        let curr = points[i];
        let next = points[i + 1];
        segments.push(SmoothSegment::Quad {
            cp: curr,
            to: Point {
                x: f64::midpoint(curr.x, next.x),
                y: f64::midpoint(curr.y, next.y),
            },
        });
    }
    let last = points[points.len() - 1];
    segments.push(SmoothSegment::Line { to: last });

    SmoothedStroke {
        start: Some(p0),
        segments,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct StrokeVectorFile {
        quant_scale: f64,
        vectors: Vec<StrokeVector>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct StrokeVector {
        name: String,
        origin: Point,
        packed_hex: String,
        unpacked_points: Vec<Point>,
        smoothed: SmoothedStroke,
    }

    fn decode_hex(hex: &str) -> Vec<u8> {
        let bytes = hex.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.as_chunks::<2>().0 {
            let s = std::str::from_utf8(pair).unwrap_or("00");
            out.push(u8::from_str_radix(s, 16).unwrap_or(0));
        }
        out
    }

    #[test]
    fn matches_shared_stroke_vectors() {
        let raw = include_str!("../../../fixtures/stroke-vectors.json");
        let file: StrokeVectorFile = serde_json::from_str(raw).expect("valid stroke-vectors.json");
        assert!((file.quant_scale - STROKE_QUANT_SCALE).abs() < f64::EPSILON);

        for vec in &file.vectors {
            let packed = decode_hex(&vec.packed_hex);
            let unpacked = unpack_stroke_points(&packed, vec.origin.x, vec.origin.y)
                .expect("valid packed stroke bytes");
            assert_eq!(unpacked, vec.unpacked_points, "vector {}", vec.name);

            let smoothed = smooth_stroke_points(&unpacked);
            assert_eq!(smoothed, vec.smoothed, "smoothed {}", vec.name);
        }
    }
}
