use std::sync::Arc;

use fa_game::PixelRect;
use fa_render::{
    rasterize_cpu, DrawItem, GpuOffscreenRenderer, RenderLayer, RenderScene, TextureResource,
};

fn atlas() -> TextureResource {
    // 2x2 RGBA: red, green, blue, translucent white
    TextureResource {
        id: 7,
        width: 2,
        height: 2,
        rgba: Arc::from(vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 128,
        ]),
        label: "atlas-2x2".into(),
    }
}

#[test]
fn cpu_and_gpu_match_on_simple_scene() {
    let scene = RenderScene {
        logical_width: 16.0,
        logical_height: 16.0,
        dpi_scale: 1.0,
        physical_width: 16,
        physical_height: 16,
        clear_color: [0.1, 0.2, 0.3, 1.0],
        items: vec![
            DrawItem::Quad {
                layer: RenderLayer::World,
                rect: PixelRect {
                    x: 0.0,
                    y: 0.0,
                    w: 8.0,
                    h: 8.0,
                },
                color: [1.0, 1.0, 1.0, 1.0],
            },
            DrawItem::TexQuad {
                layer: RenderLayer::World,
                texture: 7,
                dest: PixelRect {
                    x: 2.0,
                    y: 2.0,
                    w: 8.0,
                    h: 8.0,
                },
                uv: PixelRect {
                    x: 0.0,
                    y: 0.0,
                    w: 1.0,
                    h: 1.0,
                },
                color: [1.0, 1.0, 1.0, 1.0],
                angle_rad: 0.0,
                pivot_x: 0.0,
                pivot_y: 0.0,
            },
        ],
        textures: vec![atlas()],
        texts: vec![],
        missing_textures: vec![],
    };
    let cpu = rasterize_cpu(&scene).expect("cpu");
    let mut gpu = GpuOffscreenRenderer::new().expect("gpu renderer");
    let frame = gpu.render(&scene).expect("gpu render");
    assert_eq!(frame.image.width, 16);
    assert_eq!(frame.image.height, 16);
    assert_eq!(frame.submit_seq, 1);
    assert_eq!(frame.readback_seq, 1);
    assert!(!frame.adapter_name.is_empty());
    let mut max_delta = 0i32;
    let mut mismatches = 0usize;
    for (a, b) in cpu.pixels.iter().zip(&frame.image.pixels) {
        let d = (*a as i32 - *b as i32).abs();
        if d != 0 {
            mismatches += 1;
        }
        max_delta = max_delta.max(d);
    }
    eprintln!(
        "cpu={} gpu={} mismatches={mismatches} max_delta={max_delta} device={}",
        cpu.digest(),
        frame.image.digest(),
        gpu.device_identity()
    );
    assert!(
        max_delta <= 1,
        "mismatches={mismatches} max_delta={max_delta} cpu={:?} gpu={:?}",
        cpu.pixels,
        frame.image.pixels
    );
}

#[test]
fn synthetic_render_cases_pass() {
    let out = std::env::temp_dir().join(format!("fa-render-cases-test-{}", std::process::id()));
    let reports = fa_render::run_synthetic_cases(&out).expect("run synthetic render cases");
    for report in &reports {
        eprintln!(
            "{} status={} assertions={}/{} numeric={:?}",
            report.case_id,
            report.status,
            report.actual_assertions,
            report.required_assertions,
            report.numeric
        );
        assert_eq!(
            report.status, "passed",
            "{} failed: {:?}",
            report.case_id, report.assertions
        );
    }
    assert_eq!(reports.len(), 10);
    let _ = std::fs::remove_dir_all(&out);
}
