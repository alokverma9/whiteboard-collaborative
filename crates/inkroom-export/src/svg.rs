//! Hardened SVG writer for Inkroom export scenes (`S-21`).
//!
//! - Emits only allowlisted geometric/text elements (`svg`, `rect`, `ellipse`, `line`, `path`, `circle`, `text`, `tspan`).
//! - Escapes all text and attribute values; strips ASCII control characters.
//! - Rejects/never emits `<script>`, `<foreignObject>`, `href`, `xlink:href`, or `url(...)`.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::scene::{ExportBounds, SafeColor, Scene, SceneObject, SceneObjectKind};
use crate::stroke::{Point, SmoothSegment, smooth_stroke_points};

/// Background fill mode for exported SVG/PNG/PDF.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportBackground {
    /// Transparent background (no background `<rect>`).
    Transparent,
    /// Light canvas background (`#fcfcfd`).
    #[default]
    White,
    /// Dark canvas background (`#121316`).
    Dark,
}

impl ExportBackground {
    /// Hex color for the background, or `None` for transparent.
    pub const fn hex(self) -> Option<&'static str> {
        match self {
            Self::Transparent => None,
            Self::White => Some("#fcfcfd"),
            Self::Dark => Some("#121316"),
        }
    }

    /// Ink color for objects using default dark ink on a dark background.
    pub fn resolve_display_hex(self, color: &SafeColor) -> &str {
        match color {
            SafeColor::Transparent => "none",
            SafeColor::Hex(s) => {
                if matches!(self, Self::Dark) && s.eq_ignore_ascii_case("#1b1c1f") {
                    "#f7f8f8"
                } else {
                    s.as_str()
                }
            }
        }
    }
}

/// Export region scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ExportScope {
    /// Fit all objects on the board with padding.
    #[default]
    All,
    /// Crop to explicit world-space `bounds`.
    Bounds,
}

/// Options controlling SVG/PNG/PDF export generation.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportOptions {
    /// Region scope (`All` or `Bounds`).
    pub scope: ExportScope,
    /// Explicit world bounds when `scope == ExportScope::Bounds`.
    pub bounds: Option<ExportBounds>,
    /// Background fill.
    pub background: ExportBackground,
    /// Padding around content bounds when `scope == ExportScope::All`.
    pub padding: f64,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            scope: ExportScope::All,
            bounds: None,
            background: ExportBackground::White,
            padding: 32.0,
        }
    }
}

/// Errors produced during scene validation or export rendering.
#[derive(Debug, Error)]
pub enum ExportError {
    /// Requested export bounds are missing or invalid (`w <= 0`, `h <= 0`, non-finite).
    #[error("invalid export bounds")]
    InvalidBounds,
    /// Raster scale is outside allowed range (`0.25..=8.0`).
    #[error("invalid export scale")]
    InvalidScale,
    /// Resulting raster pixel area exceeds the 40 MP cap.
    #[error("export pixel area exceeds 40 MP limit")]
    PixelAreaExceeded,
    /// SVG parsing or rasterization failed.
    #[error("render failed: {0}")]
    RenderFailed(String),
}

/// Resolve the effective world bounds for `opts` and `scene`.
pub fn resolve_export_bounds(
    scene: &Scene,
    opts: &ExportOptions,
) -> Result<ExportBounds, ExportError> {
    match opts.scope {
        ExportScope::All => {
            let b = scene.content_bounds(opts.padding);
            if b.is_valid() {
                Ok(b)
            } else {
                Err(ExportError::InvalidBounds)
            }
        }
        ExportScope::Bounds => {
            let b = opts.bounds.ok_or(ExportError::InvalidBounds)?;
            if b.is_valid() {
                Ok(b)
            } else {
                Err(ExportError::InvalidBounds)
            }
        }
    }
}

/// Render `scene` to a self-contained, XSS-safe SVG string.
pub fn write_svg(scene: &Scene, opts: &ExportOptions) -> Result<String, ExportError> {
    let bounds = resolve_export_bounds(scene, opts)?;
    let visible = scene.filter_bounds(bounds);

    let mut out = String::with_capacity(1024 + visible.len() * 128);
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}">"#,
        fmt_num(bounds.w),
        fmt_num(bounds.h),
        fmt_num(bounds.x),
        fmt_num(bounds.y),
        fmt_num(bounds.w),
        fmt_num(bounds.h),
    );

    if let Some(bg_hex) = opts.background.hex() {
        let _ = writeln!(
            out,
            r#"  <rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
            fmt_num(bounds.x),
            fmt_num(bounds.y),
            fmt_num(bounds.w),
            fmt_num(bounds.h),
            bg_hex,
        );
    }

    for obj in visible {
        write_object_svg(&mut out, obj, opts.background);
    }

    out.push_str("</svg>\n");
    Ok(out)
}

#[allow(clippy::too_many_lines)]
fn write_object_svg(out: &mut String, obj: &SceneObject, bg: ExportBackground) {
    match &obj.kind {
        SceneObjectKind::Stroke {
            points,
            color,
            width,
        } => {
            let stroke_hex = bg.resolve_display_hex(color);
            let smoothed = smooth_stroke_points(points);
            let Some(start) = smoothed.start else {
                return;
            };
            if smoothed.segments.is_empty() {
                let _ = writeln!(
                    out,
                    r#"  <circle cx="{}" cy="{}" r="{}" fill="{}"/>"#,
                    fmt_num(start.x),
                    fmt_num(start.y),
                    fmt_num((width / 2.0).max(0.5)),
                    stroke_hex,
                );
                return;
            }
            let mut d = String::with_capacity(smoothed.segments.len() * 24 + 16);
            let _ = write!(d, "M {} {}", fmt_num(start.x), fmt_num(start.y));
            for seg in &smoothed.segments {
                match seg {
                    SmoothSegment::Line { to } => {
                        let _ = write!(d, " L {} {}", fmt_num(to.x), fmt_num(to.y));
                    }
                    SmoothSegment::Quad { cp, to } => {
                        let _ = write!(
                            d,
                            " Q {} {} {} {}",
                            fmt_num(cp.x),
                            fmt_num(cp.y),
                            fmt_num(to.x),
                            fmt_num(to.y)
                        );
                    }
                }
            }
            let _ = writeln!(
                out,
                r#"  <path d="{}" fill="none" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                d,
                stroke_hex,
                fmt_num(*width),
            );
        }
        SceneObjectKind::Rect {
            fill,
            stroke,
            stroke_width,
        } => {
            let fill_hex = bg.resolve_display_hex(fill);
            let stroke_hex = if *stroke_width > 0.0 {
                bg.resolve_display_hex(stroke)
            } else {
                "none"
            };
            let _ = writeln!(
                out,
                r#"  <rect x="{}" y="{}" width="{}" height="{}" fill="{}" stroke="{}" stroke-width="{}" stroke-linejoin="miter"/>"#,
                fmt_num(obj.x),
                fmt_num(obj.y),
                fmt_num(obj.w),
                fmt_num(obj.h),
                fill_hex,
                stroke_hex,
                fmt_num(*stroke_width),
            );
        }
        SceneObjectKind::Ellipse {
            fill,
            stroke,
            stroke_width,
        } => {
            let rx = (obj.w / 2.0).max(0.5);
            let ry = (obj.h / 2.0).max(0.5);
            let cx = obj.x + obj.w / 2.0;
            let cy = obj.y + obj.h / 2.0;
            let fill_hex = bg.resolve_display_hex(fill);
            let stroke_hex = if *stroke_width > 0.0 {
                bg.resolve_display_hex(stroke)
            } else {
                "none"
            };
            let _ = writeln!(
                out,
                r#"  <ellipse cx="{}" cy="{}" rx="{}" ry="{}" fill="{}" stroke="{}" stroke-width="{}"/>"#,
                fmt_num(cx),
                fmt_num(cy),
                fmt_num(rx),
                fmt_num(ry),
                fill_hex,
                stroke_hex,
                fmt_num(*stroke_width),
            );
        }
        SceneObjectKind::Line {
            is_arrow,
            stroke,
            stroke_width,
            x1,
            y1,
            x2,
            y2,
        } => {
            let p1 = Point {
                x: obj.x + x1 * obj.w,
                y: obj.y + y1 * obj.h,
            };
            let p2 = Point {
                x: obj.x + x2 * obj.w,
                y: obj.y + y2 * obj.h,
            };
            let stroke_hex = bg.resolve_display_hex(stroke);
            let _ = writeln!(
                out,
                r#"  <line x1="{}" y1="{}" x2="{}" y2="{}" stroke="{}" stroke-width="{}" stroke-linecap="round"/>"#,
                fmt_num(p1.x),
                fmt_num(p1.y),
                fmt_num(p2.x),
                fmt_num(p2.y),
                stroke_hex,
                fmt_num(*stroke_width),
            );
            if *is_arrow {
                let angle = (p2.y - p1.y).atan2(p2.x - p1.x);
                let head_len = (stroke_width * 4.0).max(10.0);
                let spread = std::f64::consts::PI / 7.0;
                let a1x = p2.x - head_len * (angle - spread).cos();
                let a1y = p2.y - head_len * (angle - spread).sin();
                let a2x = p2.x - head_len * (angle + spread).cos();
                let a2y = p2.y - head_len * (angle + spread).sin();
                let _ = writeln!(
                    out,
                    r#"  <path d="M {} {} L {} {} M {} {} L {} {}" fill="none" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    fmt_num(p2.x),
                    fmt_num(p2.y),
                    fmt_num(a1x),
                    fmt_num(a1y),
                    fmt_num(p2.x),
                    fmt_num(p2.y),
                    fmt_num(a2x),
                    fmt_num(a2y),
                    stroke_hex,
                    fmt_num(*stroke_width),
                );
            }
        }
        SceneObjectKind::Text {
            text,
            font_size,
            color,
        } => {
            if text.is_empty() {
                return;
            }
            let fill_hex = bg.resolve_display_hex(color);
            let lines = wrap_text_approx(text, obj.w.max(24.0), *font_size);
            let line_height = font_size * 1.3;
            write_text_lines(
                out,
                obj.x,
                obj.y,
                *font_size,
                line_height,
                fill_hex,
                &lines,
                None,
            );
        }
        SceneObjectKind::Sticky { text, color } => {
            let fill_hex = color.as_svg_attr();
            let _ = writeln!(
                out,
                r#"  <rect x="{}" y="{}" width="{}" height="{}" rx="8" ry="8" fill="{}" stroke="rgba(0,0,0,0.14)" stroke-width="1"/>"#,
                fmt_num(obj.x),
                fmt_num(obj.y),
                fmt_num(obj.w),
                fmt_num(obj.h),
                fill_hex,
            );
            if !text.is_empty() {
                let pad = 12.0;
                let font_size = 15.0;
                let line_height = 21.0;
                let max_w = (obj.w - pad * 2.0).max(24.0);
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let max_lines = (((obj.h - pad * 2.0) / line_height).floor().max(1.0)) as usize;
                let lines = wrap_text_approx(text, max_w, font_size);
                write_text_lines(
                    out,
                    obj.x + pad,
                    obj.y + pad,
                    font_size,
                    line_height,
                    "#1b1c1f",
                    &lines,
                    Some(max_lines),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn write_text_lines(
    out: &mut String,
    x: f64,
    y: f64,
    font_size: f64,
    line_height: f64,
    fill_hex: &str,
    lines: &[String],
    max_lines: Option<usize>,
) {
    let limit = max_lines.unwrap_or(lines.len()).min(lines.len());
    let _ = writeln!(
        out,
        r#"  <text x="{}" y="{}" fill="{}" font-family="Noto Sans, sans-serif" font-size="{}" dominant-baseline="text-before-edge">"#,
        fmt_num(x),
        fmt_num(y),
        fill_hex,
        fmt_num(font_size),
    );
    for (idx, line) in lines.iter().take(limit).enumerate() {
        if line.is_empty() {
            continue;
        }
        #[allow(clippy::cast_precision_loss)]
        let line_y = y + (idx as f64) * line_height;
        let _ = writeln!(
            out,
            r#"    <tspan x="{}" y="{}">{}</tspan>"#,
            fmt_num(x),
            fmt_num(line_y),
            escape_xml_text(line),
        );
    }
    out.push_str("  </text>\n");
}

/// Approximate word-wrap matching client `wrapLines` using conservative Noto Sans metrics.
fn wrap_text_approx(text: &str, max_width: f64, font_size: f64) -> Vec<String> {
    let avg_char_w = (font_size * 0.56).max(1.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let max_chars = ((max_width / avg_char_w).floor().max(1.0)) as usize;
    let mut lines = Vec::new();

    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        let mut current_len = 0usize;
        for word in paragraph.split_whitespace() {
            let word_len = word.chars().count();
            if current.is_empty() {
                current.push_str(word);
                current_len = word_len;
            } else if current_len + 1 + word_len <= max_chars {
                current.push(' ');
                current.push_str(word);
                current_len += 1 + word_len;
            } else {
                lines.push(std::mem::take(&mut current));
                current.push_str(word);
                current_len = word_len;
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }

    lines
}

/// Escape XML special characters and strip ASCII control chars (`S-21`).
pub fn escape_xml_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\n' | '\r' | '\t' => out.push(ch),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_owned();
    }
    let rounded = (v * 100.0).round() / 100.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    let s = format!("{clean:.2}");
    let trimmed = s.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}
