//! Vector scene model and SVG/PNG/PDF export pipeline for Inkroom.

#![forbid(unsafe_code)]

pub mod render;
pub mod scene;
pub mod stroke;
pub mod svg;

pub use render::{MAX_EXPORT_PIXELS, export_pdf, export_png, validate_pixel_area};
pub use scene::{ExportBounds, SafeColor, Scene, SceneObject, SceneObjectKind};
pub use stroke::{
    Point, SmoothSegment, SmoothedStroke, smooth_stroke_points, unpack_stroke_points,
};
pub use svg::{
    ExportBackground, ExportError, ExportOptions, ExportScope, escape_xml_text, write_svg,
};

/// Returns the core domain version wired into the export crate.
pub fn core_version() -> &'static str {
    inkroom_core::crate_version()
}
