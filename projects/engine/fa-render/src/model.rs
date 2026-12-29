//! 渲染 Harness 通用场景模型（与具体游戏/GPU 后端解耦）。

use std::collections::BTreeSet;
use std::sync::Arc;

use fa_game::{PixelRect, RenderPacket};
use serde::{Deserialize, Serialize};

pub const RENDER_REPORT_SCHEMA: &str = "factorio.render.report/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenderLayer {
    World,
    Hud,
}

#[derive(Clone, Debug)]
pub enum DrawItem {
    Quad {
        layer: RenderLayer,
        rect: PixelRect,
        color: [f32; 4],
    },
    TexQuad {
        layer: RenderLayer,
        texture: u32,
        dest: PixelRect,
        uv: PixelRect,
        color: [f32; 4],
        angle_rad: f32,
        pivot_x: f32,
        pivot_y: f32,
    },
}

#[derive(Clone, Debug)]
pub struct TextureResource {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct RenderScene {
    pub logical_width: f32,
    pub logical_height: f32,
    pub dpi_scale: f32,
    pub physical_width: u32,
    pub physical_height: u32,
    pub clear_color: [f32; 4],
    pub items: Vec<DrawItem>,
    pub textures: Vec<TextureResource>,
    pub texts: Vec<fa_game::RenderText>,
    pub missing_textures: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl FrameImage {
    pub fn digest(&self) -> String {
        let mut hash = 0xcbf29ce484222325u64;
        for byte in self
            .width
            .to_le_bytes()
            .into_iter()
            .chain(self.height.to_le_bytes())
            .chain(self.pixels.iter().copied())
        {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
        format!("{hash:016x}")
    }

    pub fn pixel_at(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y as usize) * (self.width as usize) + x as usize) * 4;
        Some([
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ])
    }
}

#[derive(Clone, Debug)]
pub struct GpuFrame {
    pub image: FrameImage,
    pub adapter_name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub submit_seq: u64,
    pub readback_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    MissingTexture(u32),
    InvalidScene(String),
    GpuUnavailable(String),
    Gpu(String),
    Readback(String),
    Io(String),
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingTexture(id) => write!(f, "missing_texture: texture id {id} is not bound"),
            Self::InvalidScene(reason) => write!(f, "invalid_scene: {reason}"),
            Self::GpuUnavailable(reason) => write!(f, "gpu_unavailable: {reason}"),
            Self::Gpu(reason) => write!(f, "gpu_error: {reason}"),
            Self::Readback(reason) => write!(f, "readback_error: {reason}"),
            Self::Io(reason) => write!(f, "io_error: {reason}"),
        }
    }
}

impl std::error::Error for RenderError {}

fn fnv_hex(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

pub fn texture_digest(width: u32, height: u32, rgba: &[u8]) -> String {
    let mut bytes = Vec::with_capacity(8 + rgba.len());
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    bytes.extend_from_slice(rgba);
    fnv_hex(&bytes)
}

fn stable_uv(uv: PixelRect, tex_width: u32, tex_height: u32) -> PixelRect {
    // 最近邻在像素中心恰好落在纹素边界时（如 1/2 缩放），GPU 插值误差可能选到相邻纹素。
    // 统一给 UV 起点加 0.02 纹素的确定性偏置，使 CPU 与 GPU 都稳定选上界纹素。
    let eps_u = 0.02 / tex_width.max(1) as f32;
    let eps_v = 0.02 / tex_height.max(1) as f32;
    PixelRect {
        x: uv.x + eps_u,
        y: uv.y + eps_v,
        w: uv.w,
        h: uv.h,
    }
}

impl RenderScene {
    pub fn from_packet(packet: &RenderPacket) -> Self {
        let mut items = Vec::new();
        let tex_size = |id: u32| {
            packet
                .textures
                .iter()
                .find(|t| t.id == id)
                .map(|t| (t.width, t.height))
                .unwrap_or((1, 1))
        };
        for quad in &packet.world_quads {
            items.push(DrawItem::Quad {
                layer: RenderLayer::World,
                rect: quad.rect,
                color: quad.color,
            });
        }
        for quad in &packet.world_tex_quads {
            let (tw, th) = tex_size(quad.texture);
            items.push(DrawItem::TexQuad {
                layer: RenderLayer::World,
                texture: quad.texture,
                dest: quad.dest,
                uv: stable_uv(quad.uv, tw, th),
                color: quad.color,
                angle_rad: quad.angle_rad,
                pivot_x: quad.pivot_x,
                pivot_y: quad.pivot_y,
            });
        }
        for quad in &packet.hud_quads {
            items.push(DrawItem::Quad {
                layer: RenderLayer::Hud,
                rect: quad.rect,
                color: quad.color,
            });
        }
        for quad in &packet.hud_tex_quads {
            let (tw, th) = tex_size(quad.texture);
            items.push(DrawItem::TexQuad {
                layer: RenderLayer::Hud,
                texture: quad.texture,
                dest: quad.dest,
                uv: stable_uv(quad.uv, tw, th),
                color: quad.color,
                angle_rad: quad.angle_rad,
                pivot_x: quad.pivot_x,
                pivot_y: quad.pivot_y,
            });
        }
        Self {
            logical_width: packet.logical_width,
            logical_height: packet.logical_height,
            dpi_scale: packet.dpi_scale,
            physical_width: packet.physical_width,
            physical_height: packet.physical_height,
            clear_color: packet.clear_color,
            items,
            textures: packet
                .textures
                .iter()
                .map(|texture| TextureResource {
                    id: texture.id,
                    width: texture.width,
                    height: texture.height,
                    rgba: texture.rgba.clone(),
                    label: format!("tex-{}", texture.id),
                })
                .collect(),
            texts: packet.texts.clone(),
            missing_textures: packet.missing_textures.clone(),
        }
    }

    pub fn validate(&self) -> Result<(), RenderError> {
        if self.logical_width <= 0.0
            || self.logical_height <= 0.0
            || !self.logical_width.is_finite()
            || !self.logical_height.is_finite()
        {
            return Err(RenderError::InvalidScene(
                "logical dimensions must be finite and positive".into(),
            ));
        }
        if self.dpi_scale <= 0.0 || !self.dpi_scale.is_finite() {
            return Err(RenderError::InvalidScene(
                "dpi scale must be finite and positive".into(),
            ));
        }
        if self.physical_width == 0 || self.physical_height == 0 {
            return Err(RenderError::InvalidScene(
                "physical dimensions must be positive".into(),
            ));
        }
        if self.clear_color.iter().any(|n| !n.is_finite()) {
            return Err(RenderError::InvalidScene(
                "clear color contains non-finite values".into(),
            ));
        }
        let mut valid_ids = BTreeSet::new();
        for texture in &self.textures {
            if texture.width == 0 || texture.height == 0 {
                return Err(RenderError::InvalidScene(format!(
                    "texture {} has zero dimension",
                    texture.id
                )));
            }
            let expected = texture.width as usize * texture.height as usize * 4;
            if texture.rgba.len() != expected {
                return Err(RenderError::InvalidScene(format!(
                    "texture {} byte length {} != {}",
                    texture.id,
                    texture.rgba.len(),
                    expected
                )));
            }
            valid_ids.insert(texture.id);
        }
        for (index, item) in self.items.iter().enumerate() {
            match item {
                DrawItem::Quad { rect, color, .. } => {
                    if !rect.x.is_finite()
                        || !rect.y.is_finite()
                        || !rect.w.is_finite()
                        || !rect.h.is_finite()
                    {
                        return Err(RenderError::InvalidScene(format!(
                            "item {index} quad has non-finite rect"
                        )));
                    }
                    if color.iter().any(|n| !n.is_finite()) {
                        return Err(RenderError::InvalidScene(format!(
                            "item {index} quad has non-finite color"
                        )));
                    }
                }
                DrawItem::TexQuad {
                    texture,
                    dest,
                    uv,
                    color,
                    angle_rad,
                    pivot_x,
                    pivot_y,
                    ..
                } => {
                    if !valid_ids.contains(texture) {
                        return Err(RenderError::MissingTexture(*texture));
                    }
                    let finite = [
                        dest.x, dest.y, dest.w, dest.h, uv.x, uv.y, uv.w, uv.h, *angle_rad,
                        *pivot_x, *pivot_y,
                    ]
                    .iter()
                    .all(|n| n.is_finite());
                    if !finite || color.iter().any(|n| !n.is_finite()) {
                        return Err(RenderError::InvalidScene(format!(
                            "item {index} textured quad has non-finite values"
                        )));
                    }
                }
            }
        }
        self.physical_width
            .checked_mul(self.physical_height)
            .and_then(|n| n.checked_mul(4))
            .ok_or_else(|| RenderError::InvalidScene("physical size overflow".into()))?;
        Ok(())
    }

    pub fn texture(&self, id: u32) -> Option<&TextureResource> {
        self.textures.iter().find(|texture| texture.id == id)
    }
}
