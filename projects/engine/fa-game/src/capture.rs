//! 供渲染 Harness 消费的逻辑画面准备（V0）。
//!
//! 直接复用产品 `RenderCtx::draw_world` / `draw_ui`，不在 Harness 内另造一套
//! Factorio 绘制逻辑；输出与 GPU 后端无关的命令列表、纹理资源和缺失诊断。

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use spark_engine::SparkRuntime;
use spark_renderer::{DrawList, UiRenderBatch};
use spark_types::{Color, Rect};

use crate::app::{
    HotbarState, PresentationState, RegistryState, RenderCtx, SimulationState, ViewState,
};

pub const RENDER_PACKET_SCHEMA: &str = "factorio.render.packet/v1";
const CLEAR_COLOR: [f32; 4] = [0.08, 0.09, 0.11, 1.0];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct PixelRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl From<Rect> for PixelRect {
    fn from(rect: Rect) -> Self {
        Self {
            x: rect.x,
            y: rect.y,
            w: rect.w,
            h: rect.h,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderQuad {
    pub rect: PixelRect,
    pub color: [f32; 4],
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderTexQuad {
    pub texture: u32,
    pub dest: PixelRect,
    pub uv: PixelRect,
    pub color: [f32; 4],
    pub angle_rad: f32,
    pub pivot_x: f32,
    pub pivot_y: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderText {
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub color: [f32; 4],
    pub text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderTexture {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub digest: String,
    #[serde(skip)]
    pub rgba: Arc<[u8]>,
}

fn color_array(color: Color) -> [f32; 4] {
    [color.r, color.g, color.b, color.a]
}

/// 一帧逻辑渲染包：世界层、HUD 层、文字、纹理和缺失纹理诊断。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct RenderPacket {
    pub schema: String,
    pub logical_width: f32,
    pub logical_height: f32,
    pub dpi_scale: f32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub clear_color: [f32; 4],
    pub world_quads: Vec<RenderQuad>,
    pub world_tex_quads: Vec<RenderTexQuad>,
    pub hud_quads: Vec<RenderQuad>,
    pub hud_tex_quads: Vec<RenderTexQuad>,
    pub texts: Vec<RenderText>,
    pub textures: Vec<RenderTexture>,
    pub missing_textures: Vec<String>,
    pub world_digest: String,
    pub texture_order_digest: String,
}

fn fnv_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn texture_digest(width: u32, height: u32, rgba: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(8 + rgba.len());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(rgba);
    fnv_hex(&bytes)
}

fn quads_from(draw_quads: &[spark_renderer::QuadCmd]) -> Vec<RenderQuad> {
    draw_quads
        .iter()
        .map(|quad| RenderQuad {
            rect: quad.rect.into(),
            color: color_array(quad.color),
        })
        .collect()
}

fn tex_quads_from(draw_quads: &[spark_renderer::TexQuadCmd]) -> Vec<RenderTexQuad> {
    draw_quads
        .iter()
        .map(|quad| RenderTexQuad {
            texture: quad.texture.0,
            dest: quad.dest.into(),
            uv: quad.uv.into(),
            color: color_array(quad.color),
            angle_rad: quad.angle_rad,
            pivot_x: quad.pivot_x,
            pivot_y: quad.pivot_y,
        })
        .collect()
}

/// 从正式运行时准备一帧逻辑画面；不创建窗口、不请求 GPU 设备。
pub fn prepare_render_frame(
    runtime: &mut SparkRuntime,
    logical_width: f32,
    logical_height: f32,
    dpi_scale: f32,
) -> Result<RenderPacket, String> {
    if !(logical_width.is_finite() && logical_height.is_finite())
        || logical_width <= 0.0
        || logical_height <= 0.0
    {
        return Err(format!(
            "invalid logical size {logical_width}x{logical_height}"
        ));
    }
    if !dpi_scale.is_finite() || dpi_scale <= 0.0 {
        return Err(format!("invalid dpi scale {dpi_scale}"));
    }
    let physical_width = (logical_width * dpi_scale).round().max(1.0) as u32;
    let physical_height = (logical_height * dpi_scale).round().max(1.0) as u32;

    let mut presentation = runtime
        .world_mut()
        .resources
        .remove::<PresentationState>()
        .ok_or_else(|| "missing PresentationState".to_string())?;
    let sim = runtime
        .world()
        .resources
        .get::<SimulationState>()
        .ok_or_else(|| "missing SimulationState".to_string())?;
    let registry = runtime
        .world()
        .resources
        .get::<RegistryState>()
        .ok_or_else(|| "missing RegistryState".to_string())?;
    let view = runtime
        .world()
        .resources
        .get::<ViewState>()
        .cloned()
        .ok_or_else(|| "missing ViewState".to_string())?;
    let hotbar = runtime
        .world()
        .resources
        .get::<HotbarState>()
        .ok_or_else(|| "missing HotbarState".to_string())?;

    let mut view = view;
    view.screen_w = logical_width;
    view.screen_h = logical_height;

    let mut draw = DrawList::new(Color::rgba(
        CLEAR_COLOR[0],
        CLEAR_COLOR[1],
        CLEAR_COLOR[2],
        CLEAR_COLOR[3],
    ));
    let mut ctx = RenderCtx::new(
        &sim.sim,
        sim.paused,
        &registry.registry,
        &mut presentation.catalog,
        &mut presentation.textures,
        &view,
        hotbar,
        &mut presentation.hotbar_icons,
        &mut presentation.hotbar_tex,
    );
    ctx.draw_world(&mut draw);
    let mut ui_batch = UiRenderBatch::new();
    ctx.draw_ui(&mut ui_batch);
    drop(ctx);

    let textures: Vec<RenderTexture> = presentation
        .textures
        .loaded()
        .into_iter()
        .map(|texture| RenderTexture {
            id: texture.id,
            width: texture.width,
            height: texture.height,
            digest: texture_digest(texture.width, texture.height, &texture.rgba),
            rgba: texture.rgba,
        })
        .collect();
    let missing_textures = presentation.textures.failed_paths();

    let world_quads = quads_from(&draw.quads);
    let world_tex_quads = tex_quads_from(&draw.tex_quads);
    let hud_quads = quads_from(&ui_batch.quads);
    let hud_tex_quads = tex_quads_from(&ui_batch.tex_quads);
    let mut texts: Vec<RenderText> = draw
        .texts
        .iter()
        .map(|text| RenderText {
            x: text.pos.x,
            y: text.pos.y,
            size: text.size,
            color: color_array(text.color),
            text: text.text.clone(),
        })
        .collect();
    texts.extend(ui_batch.texts.iter().map(|text| RenderText {
        x: text.pos.x,
        y: text.pos.y,
        size: text.size,
        color: color_array(text.color),
        text: text.text.clone(),
    }));

    let mut order_bytes = Vec::new();
    for quad in &world_quads {
        order_bytes.extend_from_slice(
            format!(
                "wq|{}|{}|{}|{}|{:?}",
                quad.rect.x, quad.rect.y, quad.rect.w, quad.rect.h, quad.color
            )
            .as_bytes(),
        );
    }
    for quad in &world_tex_quads {
        order_bytes.extend_from_slice(
            format!(
                "wt|{}|{}|{}|{}|{}|{}|{:?}",
                quad.texture,
                quad.dest.x,
                quad.dest.y,
                quad.dest.w,
                quad.dest.h,
                quad.angle_rad,
                quad.color
            )
            .as_bytes(),
        );
    }
    for quad in &hud_quads {
        order_bytes.extend_from_slice(
            format!(
                "hq|{}|{}|{}|{}|{:?}",
                quad.rect.x, quad.rect.y, quad.rect.w, quad.rect.h, quad.color
            )
            .as_bytes(),
        );
    }
    for quad in &hud_tex_quads {
        order_bytes.extend_from_slice(
            format!(
                "ht|{}|{}|{}|{}|{}|{:?}",
                quad.texture, quad.dest.x, quad.dest.y, quad.dest.w, quad.dest.h, quad.color
            )
            .as_bytes(),
        );
    }
    let texture_order_digest = fnv_hex(&order_bytes);
    let world_digest = fnv_hex(
        serde_json::to_string(&sim.sim)
            .unwrap_or_default()
            .as_bytes(),
    );

    runtime.world_mut().resources.insert(presentation);

    Ok(RenderPacket {
        schema: RENDER_PACKET_SCHEMA.to_string(),
        logical_width,
        logical_height,
        dpi_scale,
        physical_width,
        physical_height,
        clear_color: CLEAR_COLOR,
        world_quads,
        world_tex_quads,
        hud_quads,
        hud_tex_quads,
        texts,
        textures,
        missing_textures,
        world_digest,
        texture_order_digest,
    })
}
