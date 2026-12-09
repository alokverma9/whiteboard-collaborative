//! PNG and PDF rendering from Inkroom SVG using `resvg` and `svg2pdf`
//! with bundled OFL fonts only (`S-21`: no system font probing).

use std::sync::{Arc, OnceLock};

use crate::scene::{ExportBounds, Scene};
use crate::svg::{ExportError, ExportOptions, resolve_export_bounds, write_svg};

/// Maximum raster pixel area allowed (`40 MP`, `API_SPEC.md` Export).
pub const MAX_EXPORT_PIXELS: u64 = 40_000_000;

/// Minimum raster scale factor.
pub const MIN_EXPORT_SCALE: f64 = 0.25;

/// Maximum raster scale factor.
pub const MAX_EXPORT_SCALE: f64 = 8.0;

static BUNDLED_NOTO_SANS: &[u8] = include_bytes!("../fonts/NotoSans-Regular.ttf");

static RESVG_FONT_RESOLVER: OnceLock<resvg::usvg::FontdbResolver> = OnceLock::new();
static PDF_FONTDB: OnceLock<Arc<svg2pdf::usvg::fontdb::Database>> = OnceLock::new();

fn resvg_font_resolver() -> &'static resvg::usvg::FontdbResolver {
    RESVG_FONT_RESOLVER.get_or_init(|| {
        resvg::usvg::FontdbResolver::new(|| {
            let mut db = resvg::usvg::fontdb::Database::new();
            db.load_font_data(BUNDLED_NOTO_SANS.to_vec());
            db
        })
    })
}

fn pdf_fontdb() -> Arc<svg2pdf::usvg::fontdb::Database> {
    PDF_FONTDB
        .get_or_init(|| {
            let mut db = svg2pdf::usvg::fontdb::Database::new();
            db.load_font_data(BUNDLED_NOTO_SANS.to_vec());
            Arc::new(db)
        })
        .clone()
}

/// Validate `scale` and ensure `(bounds.w * scale) * (bounds.h * scale) <= MAX_EXPORT_PIXELS`.
pub fn validate_pixel_area(bounds: ExportBounds, scale: f64) -> Result<(u32, u32), ExportError> {
    if !bounds.is_valid() {
        return Err(ExportError::InvalidBounds);
    }
    if !scale.is_finite() || !(MIN_EXPORT_SCALE..=MAX_EXPORT_SCALE).contains(&scale) {
        return Err(ExportError::InvalidScale);
    }

    let raw_w = (bounds.w * scale).ceil();
    let raw_h = (bounds.h * scale).ceil();
    if !raw_w.is_finite() || !raw_h.is_finite() || raw_w < 1.0 || raw_h < 1.0 {
        return Err(ExportError::InvalidBounds);
    }
    if raw_w > f64::from(u32::MAX) || raw_h > f64::from(u32::MAX) {
        return Err(ExportError::PixelAreaExceeded);
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px_w = raw_w as u32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let px_h = raw_h as u32;

    let area = u64::from(px_w).saturating_mul(u64::from(px_h));
    if area > MAX_EXPORT_PIXELS {
        return Err(ExportError::PixelAreaExceeded);
    }

    Ok((px_w, px_h))
}

/// Render `scene` to a PNG byte buffer using `resvg` + bundled Noto Sans font.
pub fn export_png(scene: &Scene, opts: &ExportOptions, scale: f64) -> Result<Vec<u8>, ExportError> {
    let bounds = resolve_export_bounds(scene, opts)?;
    let (px_w, px_h) = validate_pixel_area(bounds, scale)?;
    let svg = write_svg(scene, opts)?;

    let usvg_opts = resvg::usvg::Options {
        font_family: "Noto Sans".to_owned(),
        ..Default::default()
    };
    let resolvers = resvg::usvg::Resolvers {
        font: resvg_font_resolver(),
        ..Default::default()
    };
    let tree = resvg::usvg::Tree::from_str(&svg, &usvg_opts, &resolvers)
        .map_err(|e| ExportError::RenderFailed(e.to_string()))?;

    let mut pixmap = resvg::tiny_skia::Pixmap::new(px_w, px_h)
        .ok_or_else(|| ExportError::RenderFailed("pixmap allocation failed".to_owned()))?;

    #[allow(clippy::cast_possible_truncation)]
    let transform = resvg::tiny_skia::Transform::from_scale(scale as f32, scale as f32);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    pixmap
        .encode_png()
        .map_err(|e| ExportError::RenderFailed(e.to_string()))
}

/// Render `scene` to a PDF byte buffer using `svg2pdf` + bundled Noto Sans font.
pub fn export_pdf(scene: &Scene, opts: &ExportOptions) -> Result<Vec<u8>, ExportError> {
    let bounds = resolve_export_bounds(scene, opts)?;
    let _ = validate_pixel_area(bounds, 1.0)?;
    let svg = write_svg(scene, opts)?;

    let mut usvg_opts = svg2pdf::usvg::Options {
        font_family: "Noto Sans".to_owned(),
        ..Default::default()
    };
    *usvg_opts.fontdb_mut() = (*pdf_fontdb()).clone();

    let tree = svg2pdf::usvg::Tree::from_str(&svg, &usvg_opts)
        .map_err(|e| ExportError::RenderFailed(e.to_string()))?;

    svg2pdf::to_pdf(
        &tree,
        svg2pdf::ConversionOptions::default(),
        svg2pdf::PageOptions::default(),
    )
    .map_err(|e| ExportError::RenderFailed(e.to_string()))
}
