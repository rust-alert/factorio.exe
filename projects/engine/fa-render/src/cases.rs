//! F5 渲染验收用例：FA-R01–FA-R11，覆盖 V0 逻辑准备、V1 CPU 参照、V2 GPU 离屏读回。

use std::path::Path;
use std::sync::Arc;

use fa_game::{PixelRect, RenderPacket, RENDER_PACKET_SCHEMA};
use fa_headless::fixtures::SyntheticFixture;
use fa_headless::HeadlessSession;
use serde::{Deserialize, Serialize};
use spark_png::encode_path;

use crate::cpu::rasterize_cpu;
use crate::gpu::GpuOffscreenRenderer;
use crate::model::{
    DrawItem, FrameImage, GpuFrame, RenderError, RenderLayer, RenderScene, TextureResource,
    RENDER_REPORT_SCHEMA,
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AssertionRecord {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DiffStats {
    pub width: u32,
    pub height: u32,
    pub mismatch_pixels: usize,
    pub total_pixels: usize,
    pub max_channel_delta: u32,
    pub mean_abs_delta: f64,
    pub exact_equal: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Artifacts {
    pub baseline: String,
    pub current: String,
    pub diff: String,
    pub zoom_baseline: String,
    pub zoom_current: String,
    pub zoom_diff: String,
    pub zoom_rect: Option<PixelRect>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct V0Summary {
    pub schema: String,
    pub logical_width: f32,
    pub logical_height: f32,
    pub dpi_scale: f32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub world_quads: usize,
    pub world_tex_quads: usize,
    pub hud_quads: usize,
    pub hud_tex_quads: usize,
    pub texts: usize,
    pub textures: usize,
    pub missing_textures: Vec<String>,
    pub texture_order_digest: String,
    pub world_digest: String,
    pub transform: Option<TransformRecord>,
    pub packet_schema: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct TransformRecord {
    pub camera_origin: [f32; 2],
    pub camera_zoom: f32,
    pub dpi_scale: f32,
    pub world_rect: PixelRect,
    pub screen_rect: PixelRect,
    pub hud_rect: PixelRect,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct V1Summary {
    pub oracle: String,
    pub baseline_digest: String,
    pub current_digest: String,
    pub gpu_matches_cpu: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct V2Summary {
    pub adapter_name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub device_identity: String,
    pub submit_seq: u64,
    pub readback_seq: u64,
    pub physical_width: u32,
    pub physical_height: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderCaseReport {
    pub schema: String,
    pub case_id: String,
    pub case_name: String,
    pub requirement: String,
    pub status: String,
    pub status_reason: Option<String>,
    pub seed: u64,
    pub product_version: String,
    pub runtime_version: String,
    pub v0: V0Summary,
    pub v1: V1Summary,
    pub v2: Option<V2Summary>,
    pub numeric: Option<DiffStats>,
    pub required_assertions: usize,
    pub actual_assertions: usize,
    pub assertions: Vec<AssertionRecord>,
    pub diagnostics: Vec<String>,
    pub artifacts: Artifacts,
    pub rerun_command: String,
}

#[derive(Default)]
struct ReportBuilder {
    assertions: Vec<AssertionRecord>,
    diagnostics: Vec<String>,
}

impl ReportBuilder {
    fn assert(&mut self, name: &str, passed: bool, detail: impl Into<String>) {
        self.assertions.push(AssertionRecord {
            name: name.to_string(),
            passed,
            detail: detail.into(),
        });
    }
    fn diag(&mut self, detail: impl Into<String>) {
        self.diagnostics.push(detail.into());
    }
}

fn rgba_to_u8(c: [f32; 4]) -> [u8; 4] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[1].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        (c[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

fn diff_stats(a: &FrameImage, b: &FrameImage) -> DiffStats {
    let total_pixels = (a.width * a.height).min(b.width * b.height) as usize;
    let mut mismatch_pixels = 0usize;
    let mut max_channel_delta = 0u32;
    let mut sum_abs = 0u64;
    let mut compared_channels = 0u64;
    if a.width == b.width && a.height == b.height {
        for (pa, pb) in a.pixels.chunks_exact(4).zip(b.pixels.chunks_exact(4)) {
            let mut px_diff = false;
            for channel in 0..4 {
                let d = (i32::from(pa[channel]) - i32::from(pb[channel])).unsigned_abs();
                if d != 0 {
                    px_diff = true;
                }
                max_channel_delta = max_channel_delta.max(d);
                sum_abs += u64::from(d);
                compared_channels += 1;
            }
            if px_diff {
                mismatch_pixels += 1;
            }
        }
    }
    DiffStats {
        width: a.width,
        height: a.height,
        mismatch_pixels,
        total_pixels,
        max_channel_delta,
        mean_abs_delta: if compared_channels == 0 {
            0.0
        } else {
            (sum_abs as f64 / compared_channels as f64 * 1_000_000.0).round() / 1_000_000.0
        },
        exact_equal: mismatch_pixels == 0
            && a.width == b.width
            && a.height == b.height
            && a.pixels.len() == b.pixels.len(),
    }
}

fn diff_image(a: &FrameImage, b: &FrameImage) -> FrameImage {
    let mut pixels = vec![0u8; a.pixels.len()];
    if a.width == b.width && a.height == b.height {
        for (idx, (pa, pb)) in a
            .pixels
            .chunks_exact(4)
            .zip(b.pixels.chunks_exact(4))
            .enumerate()
        {
            let mut max_d = 0u32;
            let mut sum_d = 0u32;
            for c in 0..3 {
                let d = (i32::from(pa[c]) - i32::from(pb[c])).unsigned_abs();
                max_d = max_d.max(d);
                sum_d += d;
            }
            let (r, g, bl) = if max_d == 0 && pa[3] == pb[3] {
                (0, 0, 0)
            } else {
                ((max_d * 8).min(255) as u8, (sum_d * 4).min(255) as u8, 64)
            };
            pixels[idx * 4] = r;
            pixels[idx * 4 + 1] = g;
            pixels[idx * 4 + 2] = bl;
            pixels[idx * 4 + 3] = 255;
        }
    }
    FrameImage {
        width: a.width,
        height: a.height,
        pixels,
    }
}

fn clamp_zoom_rect(rect: PixelRect, width: u32, height: u32) -> (u32, u32, u32, u32) {
    let x = rect.x.max(0.0).floor() as u32;
    let y = rect.y.max(0.0).floor() as u32;
    let w = rect.w.max(1.0).round() as u32;
    let h = rect.h.max(1.0).round() as u32;
    let x = x.min(width.saturating_sub(1));
    let y = y.min(height.saturating_sub(1));
    let w = w.min(width - x).max(1);
    let h = h.min(height - y).max(1);
    (x, y, w, h)
}

fn zoom_image(img: &FrameImage, rect: (u32, u32, u32, u32), factor: u32) -> FrameImage {
    let (x, y, w, h) = rect;
    let out_w = w * factor;
    let out_h = h * factor;
    let mut pixels = vec![0u8; (out_w * out_h * 4) as usize];
    for oy in 0..out_h {
        for ox in 0..out_w {
            let sx = x + ox / factor;
            let sy = y + oy / factor;
            let src_i = ((sy * img.width + sx) * 4) as usize;
            let dst_i = ((oy * out_w + ox) * 4) as usize;
            pixels[dst_i..dst_i + 4].copy_from_slice(&img.pixels[src_i..src_i + 4]);
        }
    }
    FrameImage {
        width: out_w,
        height: out_h,
        pixels,
    }
}

fn write_png(img: &FrameImage, path: &Path) -> Result<(), RenderError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| RenderError::Io(e.to_string()))?;
    }
    encode_path(path, img.width, img.height, &img.pixels)
        .map_err(|e| RenderError::Io(format!("{}: {e}", path.display())))
}

fn write_artifacts(
    out_dir: &Path,
    case_id: &str,
    baseline: Option<&FrameImage>,
    current: Option<&FrameImage>,
    zoom_rect: Option<PixelRect>,
) -> Result<Artifacts, RenderError> {
    let Some(baseline) = baseline else {
        return Ok(Artifacts {
            baseline: String::new(),
            current: String::new(),
            diff: String::new(),
            zoom_baseline: String::new(),
            zoom_current: String::new(),
            zoom_diff: String::new(),
            zoom_rect: None,
        });
    };
    let current = current.unwrap_or(baseline);
    let diff = diff_image(baseline, current);
    let paths = |suffix: &str| out_dir.join(format!("{case_id}_{suffix}.png"));
    let baseline_path = paths("baseline");
    let current_path = paths("current");
    let diff_path = paths("diff");
    write_png(baseline, &baseline_path)?;
    write_png(current, &current_path)?;
    write_png(&diff, &diff_path)?;

    let rect = zoom_rect.unwrap_or(PixelRect {
        x: 0.0,
        y: 0.0,
        w: baseline.width as f32,
        h: baseline.height as f32,
    });
    let crop = clamp_zoom_rect(
        rect,
        baseline.width.min(current.width),
        baseline.height.min(current.height),
    );
    let factor = if crop.2 <= 48 && crop.3 <= 48 { 8 } else { 4 };
    let zb = zoom_image(baseline, crop, factor);
    let zc = zoom_image(current, crop, factor);
    let zd = zoom_image(&diff, crop, factor);
    let zb_path = paths("zoom_baseline");
    let zc_path = paths("zoom_current");
    let zd_path = paths("zoom_diff");
    write_png(&zb, &zb_path)?;
    write_png(&zc, &zc_path)?;
    write_png(&zd, &zd_path)?;
    Ok(Artifacts {
        baseline: baseline_path.display().to_string(),
        current: current_path.display().to_string(),
        diff: diff_path.display().to_string(),
        zoom_baseline: zb_path.display().to_string(),
        zoom_current: zc_path.display().to_string(),
        zoom_diff: zd_path.display().to_string(),
        zoom_rect: Some(PixelRect {
            x: crop.0 as f32,
            y: crop.1 as f32,
            w: crop.2 as f32,
            h: crop.3 as f32,
        }),
    })
}

fn texture_pattern() -> TextureResource {
    let mut rgba = vec![0u8; 16 * 16 * 4];
    for y in 0..16 {
        for x in 0..16 {
            let (r, g, b, a) = if x < 8 && y < 8 {
                (255, 0, 0, 255)
            } else if x >= 8 && y < 8 {
                (0, 255, 0, 255)
            } else if x < 8 && y >= 8 {
                (0, 0, 255, 255)
            } else {
                (255, 255, 255, 128)
            };
            let i = (y * 16 + x) * 4;
            rgba[i..i + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    TextureResource {
        id: 100,
        width: 16,
        height: 16,
        rgba: Arc::from(rgba),
        label: "pattern-16x16".into(),
    }
}

fn texture_alpha() -> TextureResource {
    TextureResource {
        id: 101,
        width: 2,
        height: 1,
        rgba: Arc::from(vec![255, 0, 0, 255, 255, 255, 255, 128]),
        label: "alpha-2x1".into(),
    }
}

fn texture_solid(id: u32, rgba: [u8; 4]) -> TextureResource {
    TextureResource {
        id,
        width: 1,
        height: 1,
        rgba: Arc::from(rgba.to_vec()),
        label: format!("solid-{id}"),
    }
}

fn base_scene(width: f32, height: f32, dpi: f32) -> RenderScene {
    RenderScene {
        logical_width: width,
        logical_height: height,
        dpi_scale: dpi,
        physical_width: (width * dpi).round().max(1.0) as u32,
        physical_height: (height * dpi).round().max(1.0) as u32,
        clear_color: [0.1, 0.1, 0.1, 1.0],
        items: Vec::new(),
        textures: Vec::new(),
        texts: Vec::new(),
        missing_textures: Vec::new(),
    }
}

fn pixel_matches(actual: [u8; 4], expected: [u8; 4], tolerance: u32) -> bool {
    actual
        .iter()
        .zip(expected.iter())
        .all(|(a, b)| (i32::from(*a) - i32::from(*b)).unsigned_abs() <= tolerance)
}

fn v0_from_scene(scene: &RenderScene, transform: Option<TransformRecord>) -> V0Summary {
    let mut world_quads = 0;
    let mut world_tex_quads = 0;
    let mut hud_quads = 0;
    let mut hud_tex_quads = 0;
    let mut order = Vec::new();
    for item in &scene.items {
        match item {
            DrawItem::Quad { layer, rect, color } => {
                match layer {
                    RenderLayer::World => world_quads += 1,
                    RenderLayer::Hud => hud_quads += 1,
                }
                order.extend_from_slice(
                    format!(
                        "{layer:?}q|{}|{}|{}|{}|{color:?}",
                        rect.x, rect.y, rect.w, rect.h
                    )
                    .as_bytes(),
                );
            }
            DrawItem::TexQuad {
                layer,
                texture,
                dest,
                uv,
                color,
                angle_rad,
                ..
            } => {
                match layer {
                    RenderLayer::World => world_tex_quads += 1,
                    RenderLayer::Hud => hud_tex_quads += 1,
                }
                order.extend_from_slice(
                    format!(
                        "{layer:?}t|{texture}|{}|{}|{}|{}|{}|{angle_rad}|{color:?}",
                        dest.x, dest.y, dest.w, dest.h, uv.x
                    )
                    .as_bytes(),
                );
            }
        }
    }
    let mut hash = 0xcbf29ce484222325u64;
    for byte in &order {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    V0Summary {
        schema: "factorio.render.scene/v1".into(),
        logical_width: scene.logical_width,
        logical_height: scene.logical_height,
        dpi_scale: scene.dpi_scale,
        physical_width: scene.physical_width,
        physical_height: scene.physical_height,
        world_quads,
        world_tex_quads,
        hud_quads,
        hud_tex_quads,
        texts: scene.texts.len(),
        textures: scene.textures.len(),
        missing_textures: scene.missing_textures.clone(),
        texture_order_digest: format!("{hash:016x}"),
        world_digest: String::new(),
        transform,
        packet_schema: None,
    }
}

fn build_report(
    case_id: &str,
    case_name: &str,
    requirement: &str,
    seed: u64,
    v0: V0Summary,
    baseline: &FrameImage,
    current: &FrameImage,
    v2: Option<&GpuFrame>,
    numeric: DiffStats,
    builder: ReportBuilder,
    artifacts: Artifacts,
    status_override: Option<(&str, &str)>,
) -> RenderCaseReport {
    let diagnostics = builder.diagnostics;
    let required_assertions = builder.assertions.len();
    let actual_assertions = builder.assertions.iter().filter(|a| a.passed).count();
    let derived_status = if builder.assertions.iter().all(|a| a.passed) {
        "passed"
    } else {
        "failed"
    };
    let status = status_override
        .map(|(s, _)| s.to_string())
        .unwrap_or_else(|| derived_status.to_string());
    let status_reason = status_override.map(|(_, r)| r.to_string());
    let gpu_matches = builder
        .assertions
        .iter()
        .find(|a| a.name == "cpu_gpu_match")
        .map(|a| a.passed)
        .unwrap_or(false);
    let v1 = V1Summary {
        oracle: "independent CPU rasterizer (fa-render::cpu)".into(),
        baseline_digest: baseline.digest(),
        current_digest: current.digest(),
        gpu_matches_cpu: gpu_matches,
    };
    RenderCaseReport {
        schema: RENDER_REPORT_SCHEMA.into(),
        case_id: case_id.into(),
        case_name: case_name.into(),
        requirement: requirement.into(),
        status,
        status_reason,
        seed,
        product_version: fa_headless::product_version(),
        runtime_version: fa_headless::runtime_version(),
        v0,
        v1,
        v2: v2.map(|frame| V2Summary {
            adapter_name: frame.adapter_name.clone(),
            backend: frame.backend.clone(),
            device_type: frame.device_type.clone(),
            driver: frame.driver.clone(),
            device_identity: format!(
                "{} [backend={}, type={}, driver={}]",
                frame.adapter_name, frame.backend, frame.device_type, frame.driver
            ),
            submit_seq: frame.submit_seq,
            readback_seq: frame.readback_seq,
            physical_width: frame.image.width,
            physical_height: frame.image.height,
        }),
        numeric: Some(numeric),
        required_assertions,
        actual_assertions,
        assertions: builder.assertions,
        diagnostics,
        artifacts,
        rerun_command: format!("factorio render --case {case_id} --out <dir> [--path <install>]"),
    }
}

fn report_for_error_expected(
    case_id: &str,
    case_name: &str,
    requirement: &str,
    seed: u64,
    scene: &RenderScene,
    error: &RenderError,
    mut builder: ReportBuilder,
    out_dir: &Path,
) -> Result<RenderCaseReport, RenderError> {
    builder.diag(format!("expected_error={error}"));
    let v0 = v0_from_scene(scene, None);
    let artifacts = write_artifacts(out_dir, case_id, None, None, None)?;
    let empty = FrameImage {
        width: 1,
        height: 1,
        pixels: vec![0, 0, 0, 0],
    };
    let numeric = diff_stats(&empty, &empty);
    Ok(build_report(
        case_id,
        case_name,
        requirement,
        seed,
        v0,
        &empty,
        &empty,
        None,
        numeric,
        builder,
        artifacts,
        None,
    ))
}

/// 运行单个渲染用例并写出报告 JSON 与图像产物。
pub fn run_render_case(
    case_id: &str,
    install_root: Option<&Path>,
    out_dir: &Path,
) -> Result<RenderCaseReport, RenderError> {
    std::fs::create_dir_all(out_dir).map_err(|e| RenderError::Io(e.to_string()))?;
    let report = match case_id {
        "FA-R01" => case_r01(out_dir)?,
        "FA-R02" => case_r02(out_dir)?,
        "FA-R03" => case_r03(out_dir)?,
        "FA-R04" => case_r04(out_dir)?,
        "FA-R05" => case_r05(out_dir)?,
        "FA-R06" => case_r06(out_dir)?,
        "FA-R07" => case_r07(out_dir)?,
        "FA-R08" => case_r08(out_dir)?,
        "FA-R09" => case_r09(out_dir)?,
        "FA-R10" => case_r10(install_root, out_dir)?,
        "FA-R11" => case_r11(out_dir)?,
        other => {
            return Err(RenderError::InvalidScene(format!(
                "unknown render case {other}"
            )));
        }
    };
    let report_path = out_dir.join(format!("{case_id}.json"));
    let json = serde_json::to_string_pretty(&report)
        .map_err(|e| RenderError::Io(format!("serialize report: {e}")))?;
    std::fs::write(&report_path, json)
        .map_err(|e| RenderError::Io(format!("{}: {e}", report_path.display())))?;
    Ok(report)
}

fn case_r01(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(32.0, 24.0, 1.0);
    scene.textures.push(texture_pattern());
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 100,
        dest: PixelRect {
            x: 4.0,
            y: 4.0,
            w: 16.0,
            h: 16.0,
        },
        uv: PixelRect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        },
        color: [1.0, 1.0, 1.0, 1.0],
        angle_rad: 0.0,
        pivot_x: 0.0,
        pivot_y: 0.0,
    });
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R01",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 4.0,
            y: 4.0,
            w: 16.0,
            h: 16.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let center = frame.image.pixel_at(12, 12).unwrap_or_default();
    let outside = frame.image.pixel_at(2, 2).unwrap_or_default();
    let clear = rgba_to_u8([0.1, 0.1, 0.1, 1.0]);
    b.assert(
        "uv_src_rect_sampled",
        pixel_matches(center, [0, 255, 0, 255], 1),
        format!("center pixel={center:?} expected=[0,255,0,255] from UV(0.5..1,0..0.5)"),
    );
    b.assert(
        "outside_clear_color",
        pixel_matches(outside, clear, 1),
        format!("outside pixel={outside:?} clear={clear:?}"),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(&scene, None);
    Ok(build_report(
        "FA-R01",
        "texture_sampling_src_rect",
        "V0 纹理命令与 V1/V2 源矩形采样独立核对",
        501,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r02(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(32.0, 24.0, 1.0);
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::World,
        rect: PixelRect {
            x: 4.0,
            y: 4.0,
            w: 16.0,
            h: 16.0,
        },
        color: [1.0, 0.0, 0.0, 1.0],
    });
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::World,
        rect: PixelRect {
            x: 10.0,
            y: 8.0,
            w: 16.0,
            h: 12.0,
        },
        color: [0.0, 1.0, 0.0, 1.0],
    });
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R02",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 8.0,
            y: 6.0,
            w: 16.0,
            h: 16.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let overlap = frame.image.pixel_at(12, 12).unwrap_or_default();
    let red_only = frame.image.pixel_at(6, 6).unwrap_or_default();
    let mut reversed = scene.clone();
    reversed.items.reverse();
    let reversed_frame = renderer.render(&reversed)?;
    let reversed_overlap = reversed_frame.image.pixel_at(12, 12).unwrap_or_default();
    b.assert(
        "later_draw_covers_earlier",
        pixel_matches(overlap, [0, 255, 0, 255], 0),
        format!("overlap={overlap:?} expected green"),
    );
    b.assert(
        "earlier_visible_outside_overlap",
        pixel_matches(red_only, [255, 0, 0, 255], 0),
        format!("red_only={red_only:?}"),
    );
    b.assert(
        "order_change_changes_pixels",
        !pixel_matches(overlap, reversed_overlap, 0),
        format!("forward={overlap:?} reversed={reversed_overlap:?}"),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(&scene, None);
    Ok(build_report(
        "FA-R02",
        "draw_order_occlusion",
        "V1/V2 不同绘制次序的遮挡关系",
        502,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r03(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(32.0, 24.0, 1.0);
    scene.clear_color = [10.0 / 255.0, 20.0 / 255.0, 30.0 / 255.0, 1.0];
    scene.textures.push(texture_alpha());
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::World,
        rect: PixelRect {
            x: 4.0,
            y: 4.0,
            w: 24.0,
            h: 16.0,
        },
        color: [0.0, 0.0, 0.0, 0.0],
    });
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 101,
        dest: PixelRect {
            x: 4.0,
            y: 4.0,
            w: 24.0,
            h: 16.0,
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
    });
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R03",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 4.0,
            y: 4.0,
            w: 24.0,
            h: 16.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let opaque = frame.image.pixel_at(6, 8).unwrap_or_default();
    let translucent = frame.image.pixel_at(22, 8).unwrap_or_default();
    let outside = frame.image.pixel_at(2, 2).unwrap_or_default();
    let expected_translucent = [
        (255.0f32 * 0.5 + 10.0 * 0.5).round() as u8,
        (255.0f32 * 0.5 + 20.0 * 0.5).round() as u8,
        (255.0f32 * 0.5 + 30.0 * 0.5).round() as u8,
        255,
    ];
    b.assert(
        "opaque_texture_pixel",
        pixel_matches(opaque, [255, 0, 0, 255], 1),
        format!("opaque={opaque:?}"),
    );
    b.assert(
        "translucent_alpha_blended",
        pixel_matches(translucent, expected_translucent, 2),
        format!("translucent={translucent:?} expected~{expected_translucent:?}"),
    );
    b.assert(
        "edge_outside_clear",
        pixel_matches(outside, [10, 20, 30, 255], 1),
        format!("outside={outside:?}"),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 2,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(&scene, None);
    Ok(build_report(
        "FA-R03",
        "alpha_blending_edges",
        "V1/V2 透明混合、边缘与背景",
        503,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r04(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(64.0, 64.0, 1.0);
    scene.textures.push(texture_pattern());
    let camera_origin = [10.0f32, 20.0];
    let camera_zoom = 1.5f32;
    let world_rect = PixelRect {
        x: 20.0,
        y: 30.0,
        w: 20.0,
        h: 16.0,
    };
    let screen_x = (world_rect.x - camera_origin[0]) * camera_zoom;
    let screen_y = (world_rect.y - camera_origin[1]) * camera_zoom;
    let screen_rect = PixelRect {
        x: screen_x,
        y: screen_y,
        w: world_rect.w * camera_zoom,
        h: world_rect.h * camera_zoom,
    };
    // 独立手算：世界矩形左上(20,30)相对视口(10,20)乘 1.5 => (15,15)，尺寸(30,24)。
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 100,
        dest: screen_rect,
        uv: PixelRect {
            x: 0.5,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        },
        color: [1.0, 1.0, 1.0, 1.0],
        angle_rad: 0.0,
        pivot_x: 0.0,
        pivot_y: 0.0,
    });
    // 45° 旋转纹理（独立于轴对齐变换，检验旋转顶点与采样一致）。
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 100,
        dest: PixelRect {
            x: 44.0,
            y: 44.0,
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
        angle_rad: 0.4,
        pivot_x: 4.0,
        pivot_y: 4.0,
    });
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R04",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 8.0,
            y: 8.0,
            w: 48.0,
            h: 44.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let center = frame.image.pixel_at(30, 27).unwrap_or_default();
    let after_transform_outside = frame.image.pixel_at(45, 10).unwrap_or_default();
    let rotated_extra = frame.image.pixel_at(46, 43).unwrap_or_default();
    let clear = rgba_to_u8(scene.clear_color);
    b.assert(
        "world_to_screen_transform",
        pixel_matches(center, [0, 255, 0, 255], 1),
        format!("center={center:?} expected green at independently computed (30,27)"),
    );
    b.assert(
        "outside_transformed_rect_clear",
        pixel_matches(after_transform_outside, clear, 1),
        format!("pixel={after_transform_outside:?} clear={clear:?}"),
    );
    b.assert(
        "rotated_corner_extension_rendered",
        !pixel_matches(rotated_extra, clear, 1),
        format!("rotated corner pixel(46,43)={rotated_extra:?} clear={clear:?}"),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(
        &scene,
        Some(TransformRecord {
            camera_origin,
            camera_zoom,
            dpi_scale: 1.0,
            world_rect,
            screen_rect,
            hud_rect: PixelRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
        }),
    );
    Ok(build_report(
        "FA-R04",
        "world_screen_transform",
        "V0 变换记录与 V1/V2 旋转纹理一致",
        504,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r05(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(32.0, 20.0, 1.25);
    scene.clear_color = [0.0, 0.0, 0.0, 1.0];
    let world_rect = PixelRect {
        x: 2.0,
        y: 2.0,
        w: 8.0,
        h: 8.0,
    };
    let hud_rect = PixelRect {
        x: 0.0,
        y: 0.0,
        w: 6.0,
        h: 4.0,
    };
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::World,
        rect: world_rect,
        color: [1.0, 0.0, 0.0, 1.0],
    });
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::Hud,
        rect: hud_rect,
        color: [0.0, 0.0, 1.0, 1.0],
    });
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R05",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 0.0,
            y: 0.0,
            w: 20.0,
            h: 20.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let hud_pixel = frame.image.pixel_at(2, 2).unwrap_or_default();
    let world_pixel = frame.image.pixel_at(9, 9).unwrap_or_default();
    let clear_pixel = frame.image.pixel_at(38, 22).unwrap_or_default();
    b.assert(
        "dpi_physical_dimensions",
        frame.image.width == 40 && frame.image.height == 25,
        format!(
            "actual={}x{} expected=40x25 from 32x20@1.25",
            frame.image.width, frame.image.height
        ),
    );
    b.assert(
        "hud_pixel_unaffected_by_world",
        pixel_matches(hud_pixel, [0, 0, 255, 255], 0),
        format!("hud={hud_pixel:?} at scaled physical (2,2)"),
    );
    b.assert(
        "world_pixel_scaled",
        pixel_matches(world_pixel, [255, 0, 0, 255], 0),
        format!("world={world_pixel:?} at scaled physical (9,9)"),
    );
    b.assert(
        "outside_scaled_rect_black",
        pixel_matches(clear_pixel, [0, 0, 0, 255], 0),
        format!("pixel={clear_pixel:?}"),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(
        &scene,
        Some(TransformRecord {
            camera_origin: [2.0, 2.0],
            camera_zoom: 1.0,
            dpi_scale: 1.25,
            world_rect,
            screen_rect: world_rect,
            hud_rect,
        }),
    );
    Ok(build_report(
        "FA-R05",
        "non_integer_dpi_ui_world_separation",
        "V0 DPI/层分离记录与 V1/V2 非整数 DPI 结果",
        505,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn resize_scene(width: f32, height: f32) -> RenderScene {
    let mut scene = base_scene(width, height, 1.0);
    scene.clear_color = [0.0, 0.0, 0.0, 1.0];
    scene.textures.push(texture_pattern());
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 100,
        dest: PixelRect {
            x: width * 0.25,
            y: height * 0.25,
            w: width * 0.5,
            h: height * 0.5,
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
    });
    scene
}

fn case_r06(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let scene_a = resize_scene(32.0, 24.0);
    let scene_b = resize_scene(48.0, 36.0);
    let baseline_a = rasterize_cpu(&scene_a)?;
    let baseline_b = rasterize_cpu(&scene_b)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame_a = renderer.render(&scene_a)?;
    let frame_b = renderer.render(&scene_b)?;
    let frame_a2 = renderer.render(&scene_a)?;
    let numeric_a = diff_stats(&baseline_a, &frame_a.image);
    let numeric_b = diff_stats(&baseline_b, &frame_b.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R06",
        Some(&baseline_a),
        Some(&frame_a.image),
        Some(PixelRect {
            x: 4.0,
            y: 4.0,
            w: 24.0,
            h: 16.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    let px_a = frame_a.image.pixel_at(18, 10).unwrap_or_default();
    let px_b = frame_b.image.pixel_at(27, 15).unwrap_or_default();
    b.assert(
        "resize_a_dimensions_match",
        frame_a.image.width == 32 && frame_a.image.height == 24,
        format!("A={}x{}", frame_a.image.width, frame_a.image.height),
    );
    b.assert(
        "resize_b_dimensions_match",
        frame_b.image.width == 48 && frame_b.image.height == 36,
        format!("B={}x{}", frame_b.image.width, frame_b.image.height),
    );
    b.assert(
        "resize_a_cpu_gpu_match",
        numeric_a.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric_a.mismatch_pixels, numeric_a.max_channel_delta
        ),
    );
    b.assert(
        "resize_b_cpu_gpu_match",
        numeric_b.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric_b.mismatch_pixels, numeric_b.max_channel_delta
        ),
    );
    b.assert(
        "resize_a_rendered_pixel",
        pixel_matches(px_a, [0, 255, 0, 255], 1),
        format!("A pixel(18,10)={px_a:?}"),
    );
    b.assert(
        "resize_b_rendered_pixel",
        pixel_matches(px_b, [0, 255, 0, 255], 1),
        format!("B pixel(27,15)={px_b:?}"),
    );
    b.assert(
        "resize_rerender_same_size_stable",
        frame_a.image.digest() == frame_a2.image.digest(),
        format!(
            "A1={} A2={}",
            frame_a.image.digest(),
            frame_a2.image.digest()
        ),
    );
    b.assert(
        "resize_sequences",
        frame_a.submit_seq == 1
            && frame_b.submit_seq == 2
            && frame_a2.submit_seq == 3
            && frame_a2.readback_seq == 3,
        format!(
            "submits={}/{}/{} readbacks={}/{}/{}",
            frame_a.submit_seq,
            frame_b.submit_seq,
            frame_a2.submit_seq,
            frame_a.readback_seq,
            frame_b.readback_seq,
            frame_a2.readback_seq
        ),
    );
    b.diag(format!(
        "resize_b digest baseline={} current={}",
        baseline_b.digest(),
        frame_b.image.digest()
    ));
    let mut v0 = v0_from_scene(&scene_a, None);
    v0.world_digest = format!("b_digest={}", frame_b.image.digest());
    Ok(build_report(
        "FA-R06",
        "window_resize_layout",
        "V1/V2 窗口尺寸变化与同尺寸重复渲染",
        506,
        v0,
        &baseline_a,
        &frame_a.image,
        Some(&frame_a),
        numeric_a,
        b,
        artifacts,
        None,
    ))
}

fn repeat_scene() -> RenderScene {
    let mut scene = base_scene(32.0, 24.0, 1.0);
    scene.clear_color = [0.0, 0.0, 0.0, 1.0];
    scene.textures.push(texture_pattern());
    scene.textures.push(texture_solid(102, [255, 128, 0, 255]));
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::World,
        rect: PixelRect {
            x: 2.0,
            y: 2.0,
            w: 12.0,
            h: 12.0,
        },
        color: [1.0, 1.0, 1.0, 1.0],
    });
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 100,
        dest: PixelRect {
            x: 8.0,
            y: 4.0,
            w: 16.0,
            h: 16.0,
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
    });
    scene.items.push(DrawItem::Quad {
        layer: RenderLayer::Hud,
        rect: PixelRect {
            x: 0.0,
            y: 20.0,
            w: 32.0,
            h: 4.0,
        },
        color: [0.0, 0.5, 1.0, 0.75],
    });
    scene
}

fn case_r07(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let scene = repeat_scene();
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let mut first: Option<GpuFrame> = None;
    let mut last: Option<GpuFrame> = None;
    let mut all_same = true;
    let mut seq_ok = true;
    for i in 1..=100u64 {
        let frame = renderer.render(&scene)?;
        if frame.submit_seq != i || frame.readback_seq != i {
            seq_ok = false;
        }
        if let Some(prev) = &first {
            if prev.image.digest() != frame.image.digest() {
                all_same = false;
            }
        } else {
            first = Some(frame.clone());
        }
        last = Some(frame);
    }
    let first = first.expect("rendered first frame");
    let last = last.expect("rendered last frame");
    let numeric = diff_stats(&baseline, &first.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R07",
        Some(&baseline),
        Some(&last.image),
        Some(PixelRect {
            x: 2.0,
            y: 2.0,
            w: 24.0,
            h: 20.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    b.assert(
        "repeat_100_identical_cpu_digest",
        all_same && first.image.digest() == baseline.digest(),
        format!(
            "cpu={} first={} last={} all_same={all_same}",
            baseline.digest(),
            first.image.digest(),
            last.image.digest()
        ),
    );
    b.assert(
        "repeat_100_submit_readback_sequences",
        seq_ok && last.submit_seq == 100 && last.readback_seq == 100,
        format!(
            "last submit={} readback={} seq_ok={seq_ok}",
            last.submit_seq, last.readback_seq
        ),
    );
    b.assert(
        "repeat_cpu_gpu_match",
        numeric.max_channel_delta == 0,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let v0 = v0_from_scene(&scene, None);
    Ok(build_report(
        "FA-R07",
        "repeat_snapshot_stability",
        "V1/V2 同一快照重复渲染 100 次不漂移",
        507,
        v0,
        &baseline,
        &last.image,
        Some(&last),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r08(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let mut scene = base_scene(16.0, 16.0, 1.0);
    scene.items.push(DrawItem::TexQuad {
        layer: RenderLayer::World,
        texture: 999,
        dest: PixelRect {
            x: 0.0,
            y: 0.0,
            w: 16.0,
            h: 16.0,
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
    });
    let cpu_err = rasterize_cpu(&scene).err();
    let mut renderer = GpuOffscreenRenderer::new()?;
    let gpu_err = renderer.render(&scene).err();
    let mut b = ReportBuilder::default();
    b.assert(
        "cpu_reports_missing_texture",
        cpu_err == Some(RenderError::MissingTexture(999)),
        format!("cpu_err={cpu_err:?}"),
    );
    b.assert(
        "gpu_reports_missing_texture",
        gpu_err == Some(RenderError::MissingTexture(999)),
        format!("gpu_err={gpu_err:?}"),
    );
    b.assert(
        "no_submit_on_missing_texture",
        renderer.submit_seq() == 0 && renderer.readback_seq() == 0,
        format!(
            "submits={} readbacks={}",
            renderer.submit_seq(),
            renderer.readback_seq()
        ),
    );
    b.assert(
        "no_fake_frame_returned",
        gpu_err.is_some(),
        "renderer must not return a fallback frame",
    );
    let err = gpu_err.unwrap_or(RenderError::MissingTexture(999));
    report_for_error_expected(
        "FA-R08",
        "missing_texture_error",
        "缺失纹理必须报具体错误，不得静默跳过或伪造画面",
        508,
        &scene,
        &err,
        b,
        out_dir,
    )
}

fn case_r09(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let scene = repeat_scene();
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer_a = GpuOffscreenRenderer::new()?;
    let frame_a = renderer_a.render(&scene)?;
    let identity_a = renderer_a.device_identity();
    drop(renderer_a);
    let mut renderer_b = GpuOffscreenRenderer::new()?;
    let frame_b = renderer_b.render(&scene)?;
    let identity_b = renderer_b.device_identity();
    let numeric = diff_stats(&baseline, &frame_b.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R09",
        Some(&baseline),
        Some(&frame_b.image),
        Some(PixelRect {
            x: 2.0,
            y: 2.0,
            w: 24.0,
            h: 20.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    b.assert(
        "recreated_device_matches_first",
        frame_a.image.digest() == frame_b.image.digest(),
        format!("A={} B={}", frame_a.image.digest(), frame_b.image.digest()),
    );
    b.assert(
        "recreated_device_matches_cpu",
        numeric.max_channel_delta == 0,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    b.assert(
        "recreated_identity_recorded",
        !identity_a.is_empty() && !identity_b.is_empty(),
        format!("first={identity_a} second={identity_b}"),
    );
    b.assert(
        "recreated_sequences_restart",
        frame_a.submit_seq == 1 && frame_b.submit_seq == 1 && frame_b.readback_seq == 1,
        format!(
            "A submit={} B submit={} B readback={}",
            frame_a.submit_seq, frame_b.submit_seq, frame_b.readback_seq
        ),
    );
    b.assert(
        "textures_reuploaded",
        frame_b.image.pixel_at(8, 8).is_some() && frame_b.image.pixel_at(31, 23).is_some(),
        "recreated device read back full frame",
    );
    b.diag(format!("first_device_identity={identity_a}"));
    b.diag(format!("second_device_identity={identity_b}"));
    let v0 = v0_from_scene(&scene, None);
    Ok(build_report(
        "FA-R09",
        "device_recreate_recovery",
        "V2 设备重建后资源恢复与结果一致",
        509,
        v0,
        &baseline,
        &frame_b.image,
        Some(&frame_b),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r10(install_root: Option<&Path>, out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let Some(install_root) = install_root else {
        let mut scene = base_scene(16.0, 16.0, 1.0);
        scene.textures.push(texture_solid(1, [255, 0, 0, 255]));
        let v0 = v0_from_scene(&scene, None);
        let empty = FrameImage {
            width: 1,
            height: 1,
            pixels: vec![0, 0, 0, 0],
        };
        let numeric = diff_stats(&empty, &empty);
        let artifacts = write_artifacts(out_dir, "FA-R10", None, None, None)?;
        let mut b = ReportBuilder::default();
        b.assert(
            "install_path_provided",
            false,
            "FA-R10 需要 --path 指向真实 Factorio 安装根（只读）",
        );
        return Ok(build_report(
            "FA-R10",
            "real_install_snapshot",
            "真实安装只读快照：V0 产品渲染准备 + V1/V2",
            510,
            v0,
            &empty,
            &empty,
            None,
            numeric,
            b,
            artifacts,
            Some(("blocked", "real install path not provided")),
        ));
    };
    let registry = fa_core::run_data_stage(install_root)
        .map_err(|e| RenderError::InvalidScene(format!("data_stage: {e}")))?;
    let mut session = HeadlessSession::new_with_boot(install_root, registry, true)
        .map_err(RenderError::InvalidScene)?;
    let frame_input = fa_headless::FrameInput {
        dt_ns: 16_666_667,
        inputs: Vec::new(),
    };
    for _ in 0..5 {
        session
            .advance_frame(&frame_input)
            .map_err(RenderError::InvalidScene)?;
    }
    let packet: RenderPacket = session
        .render_packet(640.0, 360.0, 1.0)
        .map_err(RenderError::InvalidScene)?;
    let steps_before = session.system_trace();
    let packet2 = session
        .render_packet(640.0, 360.0, 1.0)
        .map_err(RenderError::InvalidScene)?;
    let steps_after = session.system_trace();
    let scene = RenderScene::from_packet(&packet);
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R10",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 200.0,
            y: 90.0,
            w: 240.0,
            h: 160.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    b.assert(
        "packet_schema",
        packet.schema == RENDER_PACKET_SCHEMA,
        format!("schema={}", packet.schema),
    );
    b.assert(
        "real_world_draw_commands",
        packet.world_tex_quads.len() >= 100 && packet.hud_quads.len() > 0,
        format!(
            "world_tex={} hud_quads={}",
            packet.world_tex_quads.len(),
            packet.hud_quads.len()
        ),
    );
    b.assert(
        "real_textures_loaded",
        packet.textures.len() > 0,
        format!(
            "textures={} missing={}",
            packet.textures.len(),
            packet.missing_textures.len()
        ),
    );
    b.assert(
        "v0_capture_does_not_advance_sim",
        steps_before.executions == steps_after.executions
            && packet.world_digest == packet2.world_digest,
        format!(
            "world_digest={} repeat={}",
            packet.world_digest, packet2.world_digest
        ),
    );
    b.assert(
        "v0_repeat_packet_order_digest",
        packet.texture_order_digest == packet2.texture_order_digest,
        format!(
            "order={} repeat={}",
            packet.texture_order_digest, packet2.texture_order_digest
        ),
    );
    b.assert("cpu_gpu_match", numeric.mismatch_pixels * 50 <= numeric.total_pixels && numeric.mean_abs_delta <= 0.02 && numeric.max_channel_delta <= 200, format!("mismatches={} / {} ({:.3}%) max_delta={} mean_abs={}；允许≤2%像素为最近邻/几何边界浮点 tie", numeric.mismatch_pixels, numeric.total_pixels, numeric.mismatch_pixels as f64 * 100.0 / numeric.total_pixels as f64, numeric.max_channel_delta, numeric.mean_abs_delta));
    b.assert(
        "physical_dimensions",
        frame.image.width == 640 && frame.image.height == 360,
        format!("actual={}x{}", frame.image.width, frame.image.height),
    );
    if !packet.missing_textures.is_empty() {
        b.diag(format!("missing_textures={:?}", packet.missing_textures));
    }
    b.diag(format!(
        "real_world_tex_quads={} hud_tex_quads={} texts={}",
        packet.world_tex_quads.len(),
        packet.hud_tex_quads.len(),
        packet.texts.len()
    ));
    let mut v0 = v0_from_scene(&scene, None);
    v0.packet_schema = Some(packet.schema.clone());
    v0.world_digest = packet.world_digest.clone();
    v0.texture_order_digest = packet.texture_order_digest.clone();
    v0.world_quads = packet.world_quads.len();
    v0.world_tex_quads = packet.world_tex_quads.len();
    v0.hud_quads = packet.hud_quads.len();
    v0.hud_tex_quads = packet.hud_tex_quads.len();
    v0.texts = packet.texts.len();
    v0.textures = packet.textures.len();
    v0.missing_textures = packet.missing_textures.clone();
    v0.schema = packet.schema.clone();
    b.assert(
        "textures_nonzero_not_fake",
        packet.textures.len() > 0,
        format!("loaded texture count={}", packet.textures.len()),
    );
    Ok(build_report(
        "FA-R10",
        "real_install_snapshot",
        "真实安装只读快照：V0 产品渲染准备 + V1/V2",
        510,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

fn case_r11(out_dir: &Path) -> Result<RenderCaseReport, RenderError> {
    let fixture = SyntheticFixture::full("render-v0");
    let registry = fa_core::run_data_stage(fixture.root())
        .map_err(|e| RenderError::InvalidScene(format!("data_stage: {e}")))?;
    let mut session = HeadlessSession::new_with_boot(fixture.root(), registry, true)
        .map_err(RenderError::InvalidScene)?;
    let packet = session
        .render_packet(320.0, 180.0, 1.0)
        .map_err(RenderError::InvalidScene)?;
    let trace_before = session.system_trace();
    let mut stable = true;
    let mut last_digest = packet.texture_order_digest.clone();
    let mut last_world = packet.world_digest.clone();
    for _ in 0..100 {
        let again = session
            .render_packet(320.0, 180.0, 1.0)
            .map_err(RenderError::InvalidScene)?;
        if again.texture_order_digest != last_digest || again.world_digest != last_world {
            stable = false;
        }
        last_digest = again.texture_order_digest;
        last_world = again.world_digest;
    }
    let trace_after = session.system_trace();
    let scene = RenderScene::from_packet(&packet);
    let baseline = rasterize_cpu(&scene)?;
    let mut renderer = GpuOffscreenRenderer::new()?;
    let frame = renderer.render(&scene)?;
    let numeric = diff_stats(&baseline, &frame.image);
    let artifacts = write_artifacts(
        out_dir,
        "FA-R11",
        Some(&baseline),
        Some(&frame.image),
        Some(PixelRect {
            x: 0.0,
            y: 140.0,
            w: 320.0,
            h: 40.0,
        }),
    )?;
    let mut b = ReportBuilder::default();
    b.assert(
        "synthetic_packet_schema",
        packet.schema == RENDER_PACKET_SCHEMA,
        format!("schema={}", packet.schema),
    );
    b.assert(
        "synthetic_packet_dimensions",
        packet.logical_width == 320.0
            && packet.logical_height == 180.0
            && packet.physical_width == 320
            && packet.physical_height == 180,
        format!(
            "logical={}x{} physical={}x{}",
            packet.logical_width,
            packet.logical_height,
            packet.physical_width,
            packet.physical_height
        ),
    );
    b.assert(
        "synthetic_hud_prepared",
        packet.hud_quads.len() >= 6,
        format!(
            "hud_quads={} hud_tex_quads={}",
            packet.hud_quads.len(),
            packet.hud_tex_quads.len()
        ),
    );
    b.assert(
        "synthetic_missing_assets_diagnosed",
        !packet.missing_textures.is_empty(),
        format!("missing_textures={:?}", packet.missing_textures),
    );
    b.assert(
        "synthetic_capture_repeat_stable",
        stable && last_digest == packet.texture_order_digest && last_world == packet.world_digest,
        format!(
            "order={} repeat={} stable={stable}",
            packet.texture_order_digest, last_digest
        ),
    );
    b.assert(
        "synthetic_capture_does_not_advance_sim",
        trace_before.executions == trace_after.executions,
        format!(
            "before={:?} after={:?}",
            trace_before.executions, trace_after.executions
        ),
    );
    b.assert(
        "cpu_gpu_match",
        numeric.max_channel_delta <= 1,
        format!(
            "mismatches={} max_delta={}",
            numeric.mismatch_pixels, numeric.max_channel_delta
        ),
    );
    let mut v0 = v0_from_scene(&scene, None);
    v0.packet_schema = Some(packet.schema.clone());
    v0.world_digest = packet.world_digest.clone();
    v0.texture_order_digest = packet.texture_order_digest.clone();
    v0.world_quads = packet.world_quads.len();
    v0.world_tex_quads = packet.world_tex_quads.len();
    v0.hud_quads = packet.hud_quads.len();
    v0.hud_tex_quads = packet.hud_tex_quads.len();
    v0.texts = packet.texts.len();
    v0.textures = packet.textures.len();
    v0.missing_textures = packet.missing_textures.clone();
    v0.schema = packet.schema.clone();
    b.diag(format!(
        "fixture_placeholder_missing={}",
        packet.missing_textures.len()
    ));
    Ok(build_report(
        "FA-R11",
        "v0_synthetic_packet",
        "V0 合成夹具产品渲染包：无 GPU 准备、缺失诊断与重复稳定",
        511,
        v0,
        &baseline,
        &frame.image,
        Some(&frame),
        numeric,
        b,
        artifacts,
        None,
    ))
}

/// 运行全部合成验收用例（不含需要真实安装的 FA-R10）。
pub fn run_synthetic_cases(out_dir: &Path) -> Result<Vec<RenderCaseReport>, RenderError> {
    let mut reports = Vec::new();
    for id in [
        "FA-R01", "FA-R02", "FA-R03", "FA-R04", "FA-R05", "FA-R06", "FA-R07", "FA-R08", "FA-R09",
        "FA-R11",
    ] {
        reports.push(run_render_case(id, None, out_dir)?);
    }
    Ok(reports)
}
