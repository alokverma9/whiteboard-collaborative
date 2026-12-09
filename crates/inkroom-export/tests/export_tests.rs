//! Integration tests for `inkroom-export`.

use inkroom_export::{
    ExportBackground, ExportBounds, ExportError, ExportOptions, ExportScope, SafeColor, Scene,
    SceneObject, SceneObjectKind, export_pdf, export_png, validate_pixel_area, write_svg,
};
use yrs::{Doc, Map, MapPrelim, Text, TextPrelim, Transact, WriteTxn};

fn sample_scene() -> Scene {
    Scene::from_objects(vec![
        SceneObject {
            id: "rect-1".to_owned(),
            x: 20.0,
            y: 20.0,
            w: 160.0,
            h: 100.0,
            z: "a0".to_owned(),
            kind: SceneObjectKind::Rect {
                fill: SafeColor::Hex("#eef2ff".to_owned()),
                stroke: SafeColor::Hex("#3e63dd".to_owned()),
                stroke_width: 2.0,
            },
        },
        SceneObject {
            id: "ellipse-1".to_owned(),
            x: 220.0,
            y: 30.0,
            w: 120.0,
            h: 80.0,
            z: "a1".to_owned(),
            kind: SceneObjectKind::Ellipse {
                fill: SafeColor::Transparent,
                stroke: SafeColor::Hex("#30a46c".to_owned()),
                stroke_width: 2.5,
            },
        },
        SceneObject {
            id: "arrow-1".to_owned(),
            x: 40.0,
            y: 160.0,
            w: 180.0,
            h: 40.0,
            z: "a2".to_owned(),
            kind: SceneObjectKind::Line {
                is_arrow: true,
                stroke: SafeColor::Hex("#1b1c1f".to_owned()),
                stroke_width: 2.0,
                x1: 0.0,
                y1: 0.5,
                x2: 1.0,
                y2: 0.5,
            },
        },
        SceneObject {
            id: "stroke-1".to_owned(),
            x: 260.0,
            y: 140.0,
            w: 60.0,
            h: 40.0,
            z: "a3".to_owned(),
            kind: SceneObjectKind::Stroke {
                points: vec![
                    inkroom_export::Point { x: 260.0, y: 140.0 },
                    inkroom_export::Point { x: 290.0, y: 165.0 },
                    inkroom_export::Point { x: 320.0, y: 150.0 },
                ],
                color: SafeColor::Hex("#e5484d".to_owned()),
                width: 3.0,
            },
        },
        SceneObject {
            id: "sticky-1".to_owned(),
            x: 20.0,
            y: 230.0,
            w: 180.0,
            h: 120.0,
            z: "a4".to_owned(),
            kind: SceneObjectKind::Sticky {
                text: "Sprint review".to_owned(),
                color: SafeColor::Hex("#fef08a".to_owned()),
            },
        },
        SceneObject {
            id: "text-1".to_owned(),
            x: 230.0,
            y: 240.0,
            w: 160.0,
            h: 40.0,
            z: "a5".to_owned(),
            kind: SceneObjectKind::Text {
                text: "Hello Inkroom".to_owned(),
                font_size: 18.0,
                color: SafeColor::Hex("#1b1c1f".to_owned()),
            },
        },
    ])
}

#[test]
fn svg_golden_snapshot() {
    let scene = sample_scene();
    let opts = ExportOptions {
        scope: ExportScope::Bounds,
        bounds: Some(ExportBounds {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 380.0,
        }),
        background: ExportBackground::White,
        padding: 32.0,
    };
    let svg = write_svg(&scene, &opts).expect("svg render");
    insta::assert_snapshot!("sample_scene_svg", svg);
}

#[test]
fn hostile_text_and_colors_are_escaped_or_rejected() {
    let doc = Doc::new();
    {
        let mut txn = doc.transact_mut();
        let objects = txn.get_or_insert_map("objects");

        let text_obj = objects.insert(&mut txn, "hostile-text", MapPrelim::default());
        text_obj.insert(&mut txn, "type", "text");
        text_obj.insert(&mut txn, "x", 10.0);
        text_obj.insert(&mut txn, "y", 10.0);
        text_obj.insert(&mut txn, "w", 200.0);
        text_obj.insert(&mut txn, "h", 50.0);
        text_obj.insert(&mut txn, "z", "a0");
        text_obj.insert(&mut txn, "fontSize", 16.0);
        text_obj.insert(&mut txn, "color", "#1b1c1f");
        let ytext = text_obj.insert(&mut txn, "text", TextPrelim::new(""));
        ytext.push(
            &mut txn,
            r"<script>alert(1)</script><foreignObject>url(https://evil.test)</foreignObject>",
        );

        let bad_color = objects.insert(&mut txn, "bad-color", MapPrelim::default());
        bad_color.insert(&mut txn, "type", "rect");
        bad_color.insert(&mut txn, "x", 0.0);
        bad_color.insert(&mut txn, "y", 0.0);
        bad_color.insert(&mut txn, "w", 50.0);
        bad_color.insert(&mut txn, "h", 50.0);
        bad_color.insert(&mut txn, "z", "a1");
        bad_color.insert(&mut txn, "fill", "url(https://evil.test/x)");
        bad_color.insert(&mut txn, "stroke", "#000000");
        bad_color.insert(&mut txn, "strokeWidth", 1.0);
    }

    let scene = Scene::from_yrs_doc(&doc);
    assert_eq!(scene.objects().len(), 1);
    assert_eq!(scene.rejected_count(), 1);

    let svg = write_svg(&scene, &ExportOptions::default()).expect("svg render");
    let lower = svg.to_ascii_lowercase();
    assert!(!lower.contains("<script"));
    assert!(!lower.contains("<foreignobject"));
    assert!(!lower.contains("url(https://evil.test/x)"));
    assert!(svg.contains("&lt;script&gt;"));
}

#[test]
fn rstar_region_filter_culls_outside_objects() {
    let scene = sample_scene();
    let filtered = scene.filter_bounds(ExportBounds {
        x: 0.0,
        y: 0.0,
        w: 190.0,
        h: 130.0,
    });
    let ids: Vec<&str> = filtered.iter().map(|o| o.id.as_str()).collect();
    assert_eq!(ids, vec!["rect-1"]);
}

#[test]
fn png_and_pdf_render_and_enforce_40mp_cap() {
    let scene = sample_scene();
    let opts = ExportOptions {
        scope: ExportScope::Bounds,
        bounds: Some(ExportBounds {
            x: 0.0,
            y: 0.0,
            w: 420.0,
            h: 380.0,
        }),
        background: ExportBackground::White,
        padding: 32.0,
    };

    let png = export_png(&scene, &opts, 1.0).expect("png render");
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));

    let pdf = export_pdf(&scene, &opts).expect("pdf render");
    assert!(pdf.starts_with(b"%PDF-"));

    let err = validate_pixel_area(
        ExportBounds {
            x: 0.0,
            y: 0.0,
            w: 10_000.0,
            h: 5_000.0,
        },
        1.0,
    )
    .expect_err("50 MP should be rejected");
    assert!(matches!(err, ExportError::PixelAreaExceeded));
}

#[test]
fn reads_shared_v1_sample_fixture_without_error() {
    let raw = include_bytes!("../../../fixtures/board-v1-sample.bin");
    let doc = Doc::new();
    {
        let mut txn = doc.transact_mut();
        let update = yrs::updates::decoder::Decode::decode_v1(raw).expect("valid v1 fixture");
        let _ = txn.apply_update(update);
    }
    let scene = Scene::from_yrs_doc(&doc);
    assert_ne!(scene.objects(), []);
    assert_eq!(scene.rejected_count(), 0);

    let svg = write_svg(&scene, &ExportOptions::default()).expect("svg from fixture");
    let png = export_png(&scene, &ExportOptions::default(), 1.0).expect("png from fixture");
    assert!(svg.contains("<svg"));
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
}
