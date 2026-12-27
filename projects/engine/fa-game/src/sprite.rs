//! 按 `data.raw` 精灵表（sheet / animation / layers）字段解析并绘制原版贴图。

use std::path::{Path, PathBuf};

use fa_types::resolve_mod_path;
use serde_json::Value;
use spark_types::Rect;

#[derive(Clone, Debug)]
pub struct SpriteSpec {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub shift: [f32; 2],
    pub frame_count: usize,
    pub line_length: Option<usize>,
    pub direction_count: usize,
    pub draw_as_shadow: bool,
}

fn size_pair(v: &Value) -> Option<(u32, u32)> {
    if let Some(n) = v.as_u64() {
        return Some((n as u32, n as u32));
    }
    if let Some(arr) = v.as_array() {
        let w = arr.first().and_then(Value::as_u64).unwrap_or(64) as u32;
        let h = arr.get(1).and_then(Value::as_u64).unwrap_or(w as u64) as u32;
        return Some((w, h));
    }
    None
}

impl SpriteSpec {
    pub fn from_value(install_root: &Path, v: &Value) -> Option<Self> {
        let Some(obj) = v.as_object() else {
            return None;
        };
        if let Some(inner) = obj.get("sheet") {
            return Self::from_value(install_root, inner);
        }
        if let Some(arr) = obj.get("sheets").and_then(Value::as_array) {
            if let Some(first) = arr.first() {
                return Self::from_value(install_root, first);
            }
        }
        if !obj.contains_key("filename") {
            if let Some(inner) = obj.get("animation") {
                return Self::from_value(install_root, inner);
            }
            return None;
        }
        let filename = obj.get("filename")?.as_str()?;
        let path = resolve_mod_path(install_root, filename)?;
        let size = obj.get("size").and_then(size_pair);
        let width = obj
            .get("width")
            .and_then(Value::as_u64)
            .map(|w| w as u32)
            .or(size.map(|s| s.0))
            .unwrap_or(64);
        let height = obj
            .get("height")
            .and_then(Value::as_u64)
            .map(|h| h as u32)
            .or(size.map(|s| s.1))
            .unwrap_or(width);
        let scale = obj
            .get("scale")
            .and_then(Value::as_f64)
            .unwrap_or(1.0) as f32;
        let shift = obj
            .get("shift")
            .and_then(Value::as_array)
            .map(|a| {
                [
                    a.first().and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    a.get(1).and_then(Value::as_f64).unwrap_or(0.0) as f32,
                ]
            })
            .unwrap_or([0.0, 0.0]);
        let frame_count = obj
            .get("frame_count")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let line_length = obj
            .get("line_length")
            .and_then(Value::as_u64)
            .map(|l| l.max(1) as usize);
        let direction_count = obj
            .get("direction_count")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let draw_as_shadow = obj
            .get("draw_as_shadow")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Some(Self {
            path,
            width: width.max(1),
            height: height.max(1),
            scale,
            shift,
            frame_count,
            line_length,
            direction_count,
            draw_as_shadow,
        })
    }
}

/// 从 `layers` 数组或单个 `animation` / `sheet` / `filename` 对象提取所有贴图规格。
pub fn layers_from_value(install_root: &Path, v: &Value) -> Vec<SpriteSpec> {
    let mut out = Vec::new();
    if let Some(arr) = v.get("layers").and_then(Value::as_array) {
        for item in arr {
            out.extend(layers_from_value(install_root, item));
        }
        return out;
    }
    if v.get("filename").is_some() || v.get("sheet").is_some() {
        if let Some(spec) = SpriteSpec::from_value(install_root, v) {
            out.push(spec);
        }
        return out;
    }
    if let Some(inner) = v.get("animation") {
        return layers_from_value(install_root, inner);
    }
    out
}

/// 从 `animation` 对象（支持 `east`/`north`/`south`/`west` 分方向字段）取当前方向的图层。
pub fn directional_layers(install_root: &Path, anim_obj: &Value, dir_key: &str) -> Vec<SpriteSpec> {
    if let Some(dv) = anim_obj.get(dir_key) {
        return layers_from_value(install_root, dv);
    }
    layers_from_value(install_root, anim_obj)
}

/// 计算帧 `frame`、方向行 `dir_row` 的归一化 UV；越界返回 `None`（绝不采样错行或贴图外）。
pub fn uv_rect(spec: &SpriteSpec, tex_w: u32, tex_h: u32, frame: usize, dir_row: usize) -> Option<Rect> {
    let tw = tex_w as usize;
    let th = tex_h as usize;
    let cw = spec.width as usize;
    let ch = spec.height as usize;
    if cw == 0 || ch == 0 || tw < cw || th < ch {
        return None;
    }
    let max_cols = (tw / cw).max(1);
    let cols = spec.line_length.unwrap_or(max_cols).min(max_cols).max(1);
    let f = frame.min(spec.frame_count.saturating_sub(1));
    let rows_per_dir = (spec.frame_count + cols - 1) / cols;
    let d = dir_row.min(spec.direction_count.max(1) - 1);
    let row = d * rows_per_dir + f / cols;
    let col = f % cols;
    let sx = col * cw;
    let sy = row * ch;
    if sx + cw > tw || sy + ch > th {
        return None;
    }
    Some(Rect::new(
        sx as f32 / tw as f32,
        sy as f32 / th as f32,
        cw as f32 / tw as f32,
        ch as f32 / th as f32,
    ))
}
