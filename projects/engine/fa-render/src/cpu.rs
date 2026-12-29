//! 独立 CPU 参照光栅器（V1）：按场景顺序逐像素计算期望图像，不调用 GPU 后端。

use crate::model::{DrawItem, FrameImage, RenderError, RenderScene};

fn to_u8(value: f32) -> u8 {
    // 与 GPU UNORM 写回一致：半值取偶。
    (value.clamp(0.0, 1.0) * 255.0).round_ties_even() as u8
}

fn clear_image(scene: &RenderScene) -> FrameImage {
    let width = scene.physical_width;
    let height = scene.physical_height;
    let c = scene.clear_color;
    let rgba = [to_u8(c[0]), to_u8(c[1]), to_u8(c[2]), to_u8(c[3])];
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    for px in pixels.chunks_exact_mut(4) {
        px.copy_from_slice(&rgba);
    }
    FrameImage {
        width,
        height,
        pixels,
    }
}

#[inline]
fn blend_pixel(canvas: &mut [u8], index: usize, src: [f32; 4]) {
    let dst_index = index * 4;
    let sa = src[3].clamp(0.0, 1.0);
    let sr = src[0].clamp(0.0, 1.0);
    let sg = src[1].clamp(0.0, 1.0);
    let sb = src[2].clamp(0.0, 1.0);
    let dr = f32::from(canvas[dst_index]) / 255.0;
    let dg = f32::from(canvas[dst_index + 1]) / 255.0;
    let db = f32::from(canvas[dst_index + 2]) / 255.0;
    let da = f32::from(canvas[dst_index + 3]) / 255.0;
    let inv = 1.0 - sa;
    canvas[dst_index] = to_u8(sr * sa + dr * inv);
    canvas[dst_index + 1] = to_u8(sg * sa + dg * inv);
    canvas[dst_index + 2] = to_u8(sb * sa + db * inv);
    canvas[dst_index + 3] = to_u8(sa + da * inv);
}

fn raster_quad(
    scene: &RenderScene,
    rect: fa_game::PixelRect,
    color: [f32; 4],
    canvas: &mut FrameImage,
) {
    let s = scene.dpi_scale;
    let x0 = rect.x * s;
    let y0 = rect.y * s;
    let x1 = (rect.x + rect.w) * s;
    let y1 = (rect.y + rect.h) * s;
    let min_x = x0.floor().max(0.0) as i32;
    let min_y = y0.floor().max(0.0) as i32;
    let max_x = x1.ceil().min(canvas.width as f32) as i32;
    let max_y = y1.ceil().min(canvas.height as f32) as i32;
    for py in min_y..max_y {
        let cy = py as f32 + 0.5;
        if cy < y0 || cy >= y1 {
            continue;
        }
        for px in min_x..max_x {
            let cx = px as f32 + 0.5;
            if cx < x0 || cx >= x1 {
                continue;
            }
            let index = py as usize * canvas.width as usize + px as usize;
            blend_pixel(&mut canvas.pixels, index, color);
        }
    }
}

fn rotate_point(px: f32, py: f32, cx: f32, cy: f32, sin: f32, cos: f32) -> (f32, f32) {
    let dx = px - cx;
    let dy = py - cy;
    (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos)
}

#[allow(clippy::too_many_arguments)]
fn raster_tex_quad(
    scene: &RenderScene,
    texture_id: u32,
    dest: fa_game::PixelRect,
    uv: fa_game::PixelRect,
    color: [f32; 4],
    angle_rad: f32,
    pivot_x: f32,
    pivot_y: f32,
    canvas: &mut FrameImage,
) -> Result<(), RenderError> {
    let texture = scene
        .texture(texture_id)
        .ok_or(RenderError::MissingTexture(texture_id))?;
    let s = scene.dpi_scale;
    let x0 = dest.x * s;
    let y0 = dest.y * s;
    let w = dest.w * s;
    let h = dest.h * s;
    let x1 = x0 + w;
    let y1 = y0 + h;
    let (min_x, min_y, max_x, max_y) = if angle_rad.abs() < 1e-8 {
        (
            x0.floor().max(0.0) as i32,
            y0.floor().max(0.0) as i32,
            x1.ceil().min(canvas.width as f32) as i32,
            y1.ceil().min(canvas.height as f32) as i32,
        )
    } else {
        let (sin, cos) = angle_rad.sin_cos();
        let cx = x0 + pivot_x * s;
        let cy = y0 + pivot_y * s;
        let corners = [
            rotate_point(x0, y0, cx, cy, sin, cos),
            rotate_point(x1, y0, cx, cy, sin, cos),
            rotate_point(x1, y1, cx, cy, sin, cos),
            rotate_point(x0, y1, cx, cy, sin, cos),
        ];
        let min_x = corners
            .iter()
            .map(|p| p.0)
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0) as i32;
        let min_y = corners
            .iter()
            .map(|p| p.1)
            .fold(f32::INFINITY, f32::min)
            .floor()
            .max(0.0) as i32;
        let max_x = corners
            .iter()
            .map(|p| p.0)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(canvas.width as f32) as i32;
        let max_y = corners
            .iter()
            .map(|p| p.1)
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil()
            .min(canvas.height as f32) as i32;
        (min_x, min_y, max_x, max_y)
    };
    let (sin, cos) = angle_rad.sin_cos();
    let cx = x0 + pivot_x * s;
    let cy = y0 + pivot_y * s;
    let tw = texture.width as f32;
    let th = texture.height as f32;
    for py in min_y..max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..max_x {
            let fx = px as f32 + 0.5;
            let (lx, ly) = if angle_rad.abs() < 1e-8 {
                (fx - x0, fy - y0)
            } else {
                let dx = fx - cx;
                let dy = fy - cy;
                let rx = dx * cos + dy * sin;
                let ry = -dx * sin + dy * cos;
                (rx + pivot_x * s, ry + pivot_y * s)
            };
            if lx < 0.0 || lx >= w || ly < 0.0 || ly >= h {
                continue;
            }
            let u = (uv.x + (lx / w) * uv.w).clamp(0.0, 1.0);
            let v = (uv.y + (ly / h) * uv.h).clamp(0.0, 1.0);
            let tx = ((u * tw).floor() as i32).clamp(0, texture.width as i32 - 1) as u32;
            let ty = ((v * th).floor() as i32).clamp(0, texture.height as i32 - 1) as u32;
            let ti = ((ty * texture.width + tx) * 4) as usize;
            let sr = f32::from(texture.rgba[ti]) / 255.0 * color[0].clamp(0.0, 1.0);
            let sg = f32::from(texture.rgba[ti + 1]) / 255.0 * color[1].clamp(0.0, 1.0);
            let sb = f32::from(texture.rgba[ti + 2]) / 255.0 * color[2].clamp(0.0, 1.0);
            let sa = f32::from(texture.rgba[ti + 3]) / 255.0 * color[3].clamp(0.0, 1.0);
            let index = py as usize * canvas.width as usize + px as usize;
            blend_pixel(&mut canvas.pixels, index, [sr, sg, sb, sa]);
        }
    }
    Ok(())
}

/// CPU 独立参照光栅化；验证场景并拒绝缺失纹理。
pub fn rasterize_cpu(scene: &RenderScene) -> Result<FrameImage, RenderError> {
    scene.validate()?;
    let mut canvas = clear_image(scene);
    for item in &scene.items {
        match item {
            DrawItem::Quad { rect, color, .. } => raster_quad(scene, *rect, *color, &mut canvas),
            DrawItem::TexQuad {
                texture,
                dest,
                uv,
                color,
                angle_rad,
                pivot_x,
                pivot_y,
                ..
            } => raster_tex_quad(
                scene,
                *texture,
                *dest,
                *uv,
                *color,
                *angle_rad,
                *pivot_x,
                *pivot_y,
                &mut canvas,
            )?,
        }
    }
    Ok(canvas)
}
