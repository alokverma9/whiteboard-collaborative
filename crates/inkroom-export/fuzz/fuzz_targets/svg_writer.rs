#![no_main]

use inkroom_export::{
    ExportBackground, ExportBounds, ExportOptions, ExportScope, Point, SafeColor, Scene,
    SceneObject, SceneObjectKind, unpack_stroke_points, write_svg,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let text = String::from_utf8_lossy(data).into_owned();
    let bg = match data.first().copied().unwrap_or(0) % 3 {
        0 => ExportBackground::Transparent,
        1 => ExportBackground::White,
        _ => ExportBackground::Dark,
    };
    let scope = if data.get(1).copied().unwrap_or(0) % 2 == 0 {
        ExportScope::All
    } else {
        ExportScope::Bounds
    };

    let b0 = f64::from(data.get(2).copied().unwrap_or(10));
    let b1 = f64::from(data.get(3).copied().unwrap_or(20));
    let bw = f64::from(data.get(4).copied().unwrap_or(100)) + 1.0;
    let bh = f64::from(data.get(5).copied().unwrap_or(100)) + 1.0;

    let stroke_points = unpack_stroke_points(data, b0, b1).unwrap_or_else(|| {
        vec![
            Point { x: 0.0, y: 0.0 },
            Point { x: b0, y: b1 },
            Point { x: bw, y: bh },
        ]
    });

    let color = SafeColor::parse(&text).unwrap_or_else(|| SafeColor::Hex("#1b1c1f".to_owned()));

    let scene = Scene::from_objects(vec![
        SceneObject {
            id: "fuzz-rect".to_owned(),
            x: b0,
            y: b1,
            w: bw,
            h: bh,
            z: "a0".to_owned(),
            kind: SceneObjectKind::Rect {
                fill: color.clone(),
                stroke: SafeColor::Hex("#3e63dd".to_owned()),
                stroke_width: 2.0,
            },
        },
        SceneObject {
            id: "fuzz-ellipse".to_owned(),
            x: b0 + 10.0,
            y: b1 + 10.0,
            w: bw,
            h: bh,
            z: "a1".to_owned(),
            kind: SceneObjectKind::Ellipse {
                fill: SafeColor::Transparent,
                stroke: color.clone(),
                stroke_width: 1.5,
            },
        },
        SceneObject {
            id: "fuzz-line".to_owned(),
            x: 0.0,
            y: 0.0,
            w: bw,
            h: bh,
            z: "a2".to_owned(),
            kind: SceneObjectKind::Line {
                is_arrow: data.get(6).copied().unwrap_or(0) % 2 == 0,
                stroke: color.clone(),
                stroke_width: 2.0,
                x1: 0.0,
                y1: 0.0,
                x2: 1.0,
                y2: 1.0,
            },
        },
        SceneObject {
            id: "fuzz-stroke".to_owned(),
            x: b0,
            y: b1,
            w: bw,
            h: bh,
            z: "a3".to_owned(),
            kind: SceneObjectKind::Stroke {
                points: stroke_points,
                color: color.clone(),
                width: 3.0,
            },
        },
        SceneObject {
            id: "fuzz-text".to_owned(),
            x: 10.0,
            y: 20.0,
            w: 240.0,
            h: 80.0,
            z: "a4".to_owned(),
            kind: SceneObjectKind::Text {
                text: text.clone(),
                font_size: 16.0,
                color,
            },
        },
        SceneObject {
            id: "fuzz-sticky".to_owned(),
            x: 50.0,
            y: 120.0,
            w: 180.0,
            h: 160.0,
            z: "a5".to_owned(),
            kind: SceneObjectKind::Sticky {
                text,
                color: SafeColor::Hex("#fef08a".to_owned()),
            },
        },
    ]);

    let opts = ExportOptions {
        scope,
        bounds: Some(ExportBounds {
            x: 0.0,
            y: 0.0,
            w: 400.0,
            h: 400.0,
        }),
        background: bg,
        padding: 16.0,
    };

    if let Ok(svg) = write_svg(&scene, &opts) {
        assert_svg_safe(&svg);
    }
});

fn assert_svg_safe(svg: &str) {
    let lower = svg.to_ascii_lowercase();
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("<foreignobject"));
    assert!(!lower.contains("href="));
    assert!(!lower.contains("url("));
}
