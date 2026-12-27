//! 按原型精灵图层、`shift`/`scale`、方向行与帧号渲染世界与 HUD（无程序化假贴图兜底）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fa_types::PrototypeRegistry;
use serde_json::Value;
use spark_renderer::{DrawList, UiRenderBatch};
use spark_types::{Color, Rect};

use crate::app::FactorioApp;
use crate::sim::{Entity, TILE};
use crate::sprite::{directional_layers, layers_from_value, SpriteSpec};

#[derive(Default, Clone)]
pub struct CatalogEntry {
    pub base_layers: Vec<SpriteSpec>,
    pub dir_layers: HashMap<String, Vec<SpriteSpec>>,
    pub fire_layers: Vec<SpriteSpec>,
    pub inserter_platform: Vec<SpriteSpec>,
    pub inserter_open: Vec<SpriteSpec>,
    pub inserter_closed: Vec<SpriteSpec>,
    pub integration_dir: HashMap<String, Vec<SpriteSpec>>,
    pub work_dir: HashMap<String, Vec<SpriteSpec>>,
}

pub struct SpriteCatalog {
    pub belt_sheets: HashMap<String, SpriteSpec>,
    pub entries: HashMap<String, CatalogEntry>,
    pub tree_trunks: Vec<SpriteSpec>,
    pub tree_leaves: Vec<SpriteSpec>,
    pub resource_sheets: HashMap<String, SpriteSpec>,
    pub char_layers: Vec<SpriteSpec>,
}

fn entity_animation_layers(install_root: &Path, raw: &Value, entry: &mut CatalogEntry) {
    if let Some(gs) = raw.get("graphics_set") {
        if let Some(anim) = gs.get("animation") {
            let is_single = anim.get("layers").is_some()
                || anim.get("filename").is_some()
                || anim.get("sheet").is_some();
            if is_single {
                entry.base_layers = layers_from_value(install_root, anim);
            } else {
                for k in ["north", "east", "south", "west"] {
                    let ls = directional_layers(install_root, anim, k);
                    if !ls.is_empty() {
                        entry.dir_layers.insert(k.to_string(), ls);
                    }
                }
            }
        } else if gs.get("layers").is_some() {
            entry.base_layers = layers_from_value(install_root, gs);
        }
        if let Some(wv) = gs.get("working_visualisations").and_then(Value::as_array) {
            for item in wv {
                if let Some(anim) = item.get("animation") {
                    for l in layers_from_value(install_root, anim) {
                        if l.frame_count > 1 && !l.draw_as_shadow {
                            entry.fire_layers.push(l);
                        }
                    }
                }
            }
        }
    }
    if entry.base_layers.is_empty() && entry.dir_layers.is_empty() {
        if let Some(pic) = raw.get("picture") {
            entry.base_layers = layers_from_value(install_root, pic);
        }
    }
    if entry.base_layers.is_empty() {
        if let Some(off) = raw.get("off_animation") {
            entry.base_layers = layers_from_value(install_root, off);
        }
    }
    if entry.base_layers.is_empty() {
        if let Some(pics) = raw.get("pictures") {
            entry.base_layers = layers_from_value(install_root, pics);
        }
    }
}

impl SpriteCatalog {
    pub fn build(install_root: &Path, registry: &PrototypeRegistry) -> Self {
        let mut cat = Self {
            belt_sheets: HashMap::new(),
            entries: HashMap::new(),
            tree_trunks: Vec::new(),
            tree_leaves: Vec::new(),
            resource_sheets: HashMap::new(),
            char_layers: Vec::new(),
        };

        let entity_types = [
            "transport-belt",
            "inserter",
            "furnace",
            "assembling-machine",
            "container",
            "lab",
            "mining-drill",
            "electric-pole",
        ];
        for ty in entity_types {
            let Some(protos) = registry.by_type.get(ty) else {
                continue;
            };
            for (name, proto) in protos {
                let raw = &proto.raw;
                if ty == "transport-belt" {
                    if let Some(spec) = raw
                        .get("belt_animation_set")
                        .and_then(|b| b.get("animation_set"))
                        .and_then(|a| SpriteSpec::from_value(install_root, a))
                        .or_else(|| {
                            raw.get("belt_animation_set")
                                .and_then(|b| layers_from_value(install_root, b).into_iter().next())
                        })
                    {
                        cat.belt_sheets.insert(name.clone(), spec);
                    }
                }
                let mut entry = CatalogEntry::default();
                entity_animation_layers(install_root, raw, &mut entry);
                if ty == "inserter" {
                    if let Some(p) = raw.get("platform_picture") {
                        entry.inserter_platform = layers_from_value(install_root, p);
                    }
                    if let Some(p) = raw.get("hand_open_picture").or_else(|| raw.get("hand_base_picture")) {
                        entry.inserter_open = layers_from_value(install_root, p);
                    }
                    if let Some(p) = raw.get("hand_closed_picture") {
                        entry.inserter_closed = layers_from_value(install_root, p);
                    }
                }
                if ty == "mining-drill" {
                    // 电钻机身主体在 working_visualisations（always_draw 且非状态染色层），
                    // integration_patch 是贴地阴影板，不能拿 normal/导轨层冒充机身。
                    if let Some(ip) = raw.get("integration_patch") {
                        for k in ["north", "east", "south", "west"] {
                            let ls: Vec<SpriteSpec> = directional_layers(install_root, ip, k)
                                .into_iter()
                                .filter(|l| !l.draw_as_shadow)
                                .collect();
                            if !ls.is_empty() {
                                entry.integration_dir.insert(k.to_string(), ls);
                            }
                        }
                    }
                    if let Some(wv) = raw
                        .get("graphics_set")
                        .and_then(|g| g.get("working_visualisations"))
                        .and_then(Value::as_array)
                    {
                        for item in wv {
                            if item.get("always_draw").and_then(Value::as_bool) != Some(true)
                                || item.get("apply_tint").is_some()
                            {
                                continue;
                            }
                            for k in ["north", "east", "south", "west"] {
                                if let Some(anim) = item.get(format!("{k}_animation")) {
                                    let ls: Vec<SpriteSpec> = layers_from_value(install_root, anim)
                                        .into_iter()
                                        .filter(|l| !l.draw_as_shadow)
                                        .collect();
                                    if !ls.is_empty() {
                                        entry
                                            .work_dir
                                            .entry(k.to_string())
                                            .or_default()
                                            .extend(ls);
                                    }
                                }
                            }
                        }
                    }
                }
                cat.entries.insert(name.clone(), entry);
            }
        }

        if let Some(tree) = registry.get("tree", "tree-01") {
            // normal 是法线贴图（蓝色），albedo 由 trunk + leaves 两层组成。
            if let Some(vars) = tree.raw.get("variations").and_then(Value::as_array) {
                for v in vars {
                    let trunk = v
                        .get("trunk")
                        .map(|t| layers_from_value(install_root, t))
                        .and_then(|mut ls| if ls.is_empty() { None } else { Some(ls.remove(0)) });
                    let leaves = v
                        .get("leaves")
                        .map(|t| layers_from_value(install_root, t))
                        .and_then(|mut ls| if ls.is_empty() { None } else { Some(ls.remove(0)) });
                    if let (Some(tr), Some(lf)) = (trunk, leaves) {
                        cat.tree_trunks.push(tr);
                        cat.tree_leaves.push(lf);
                    }
                }
            }
        }

        if let Some(res) = registry.by_type.get("resource") {
            for (name, proto) in res {
                if let Some(spec) = proto
                    .raw
                    .get("stages")
                    .and_then(|s| s.get("sheet").or_else(|| Some(s)))
                    .and_then(|s| SpriteSpec::from_value(install_root, s))
                {
                    cat.resource_sheets.insert(name.clone(), spec);
                }
            }
        }

        if let Some(ch) = registry.get("character", "character") {
            if let Some(anims) = ch.raw.get("animations").and_then(Value::as_array) {
                let idle = anims
                    .iter()
                    .find_map(|a| a.get("idle"))
                    .or_else(|| anims.iter().find_map(|a| a.get("running")));
                if let Some(idle) = idle {
                    cat.char_layers = layers_from_value(install_root, idle);
                }
            }
        }

        cat
    }
}

fn draw_layers_zoom(
    draw: &mut DrawList,
    app: &mut FactorioApp,
    layers: &[SpriteSpec],
    cx_s: f32,
    cy_s: f32,
    frame: usize,
    dir_row: usize,
    tint: Color,
) {
    for spec in layers {
        if spec.draw_as_shadow {
            continue;
        }
        let f = if spec.frame_count <= 1 { 0 } else { frame % spec.frame_count };
        draw_one_spec_zoom(draw, app, spec, cx_s, cy_s, f, dir_row, tint);
    }
}

fn draw_one_spec_zoom(
    draw: &mut DrawList,
    app: &mut FactorioApp,
    spec: &SpriteSpec,
    cx_s: f32,
    cy_s: f32,
    frame: usize,
    dir_row: usize,
    tint: Color,
) -> bool {
    let Some((tex, tw, th)) = app.textures.get_or_upload(draw, &spec.path) else {
        return false;
    };
    let Some(uv) = crate::sprite::uv_rect(spec, tw, th, frame, dir_row) else {
        return false;
    };
    let dw = spec.width as f32 * spec.scale * app.zoom;
    let dh = spec.height as f32 * spec.scale * app.zoom;
    let dx = cx_s - dw * 0.5 + spec.shift[0] * TILE * app.zoom;
    let dy = cy_s - dh * 0.5 + spec.shift[1] * TILE * app.zoom;
    draw.tex_rect(tex, Rect::new(dx, dy, dw, dh), uv, tint);
    true
}

fn draw_shadow_zoom(
    draw: &mut DrawList,
    app: &mut FactorioApp,
    layers: &[SpriteSpec],
    cx_s: f32,
    cy_s: f32,
) {
    let shadow_tint = Color::rgba(1.0, 1.0, 1.0, 0.45);
    for spec in layers {
        if spec.draw_as_shadow {
            draw_one_spec_zoom(draw, app, spec, cx_s, cy_s, 0, 0, shadow_tint);
        }
    }
}

impl FactorioApp {
    pub fn world_to_screen(&self, wx: f32, wy: f32) -> (f32, f32) {
        (
            (wx - self.cam_x) * self.zoom + self.screen_w * 0.5,
            (wy - self.cam_y) * self.zoom + self.screen_h * 0.5,
        )
    }

    pub fn screen_to_world_tile(&self, sx: f32, sy: f32) -> (i32, i32) {
        let wx = (sx - self.screen_w * 0.5) / self.zoom + self.cam_x;
        let wy = (sy - self.screen_h * 0.5) / self.zoom + self.cam_y;
        ((wx / TILE).floor() as i32, (wy / TILE).floor() as i32)
    }

    pub fn draw_world(&mut self, draw: &mut DrawList) {
        draw.begin_world();
        draw.fill_rect(
            Rect::new(0.0, 0.0, self.screen_w, self.screen_h),
            Color::rgb(0.22, 0.26, 0.17),
        );

        // 1) 地形 tile 变体贴图（1x1 源格 64x64 * scale 0.5 = 32 世界像素）。
        let x0 = ((self.cam_x - self.screen_w * 0.5 / self.zoom) / TILE).floor() as i32 - 1;
        let x1 = ((self.cam_x + self.screen_w * 0.5 / self.zoom) / TILE).ceil() as i32 + 1;
        let y0 = ((self.cam_y - self.screen_h * 0.5 / self.zoom) / TILE).floor() as i32 - 1;
        let y1 = ((self.cam_y + self.screen_h * 0.5 / self.zoom) / TILE).ceil() as i32 + 1;

        for ty in y0..=y1 {
            for tx in x0..=x1 {
                let tname = self.sim.terrain_tile_name(tx, ty);
                let variants = self
                    .sim
                    .terrain_variants
                    .get(tname)
                    .filter(|v| !v.is_empty())
                    .or_else(|| self.sim.terrain_variants.get("grass-1"));
                let Some(vars) = variants else {
                    continue;
                };
                let vidx = (crate::sim::hash2(tx, ty, 91) as usize) % vars.len();
                let var = &vars[vidx];
                let frame_idx = (crate::sim::hash2(tx, ty, 92) as usize) % var.count;
                let col = frame_idx % var.line_length;
                let row = frame_idx / var.line_length;
                let sx = col * var.cell_px;
                let sy = var.y_off + row * var.cell_px;
                if let Some((tex, tw, th)) = self.textures.get_or_upload(draw, &var.path) {
                    if sx + var.cell_px <= tw as usize && sy + var.cell_px <= th as usize {
                        let uv = Rect::new(
                            sx as f32 / tw as f32,
                            sy as f32 / th as f32,
                            var.cell_px as f32 / tw as f32,
                            var.cell_px as f32 / th as f32,
                        );
                        let (dx, dy) = self.world_to_screen(tx as f32 * TILE, ty as f32 * TILE);
                        draw.tex_rect(
                            tex,
                            Rect::new(dx, dy, TILE * self.zoom, TILE * self.zoom),
                            uv,
                            Color::rgb(1.0, 1.0, 1.0),
                        );
                    }
                }
            }
        }

        // 2) 矿脉资源（原版 stages.sheet 8x8 格，交错叠放成矿堆）。
        let mut resource_cells: Vec<((i32, i32), String, u32)> = Vec::new();
        for (&(tx, ty), rc) in &self.sim.resource_tiles {
            if tx < x0 - 2 || tx > x1 + 2 || ty < y0 - 2 || ty > y1 + 2 {
                continue;
            }
            resource_cells.push(((tx, ty), rc.name.clone(), rc.amount));
        }
        resource_cells.sort_unstable_by(|a, b| (a.0).cmp(&b.0));
        for ((tx, ty), rname, amount) in resource_cells {
            let Some(spec) = self.catalog.resource_sheets.get(&rname).cloned() else {
                continue;
            };
            let variation = (crate::sim::hash2(tx, ty, 33) % spec.direction_count.max(1) as u32) as usize;
            let max_stage = 7usize.min(spec.frame_count.saturating_sub(1));
            let stage = (1000u32.saturating_sub(amount) / 130) as usize;
            let stage = stage.min(max_stage);
            let (cx, cy) = self.world_to_screen((tx as f32 + 0.5) * TILE, (ty as f32 + 0.5) * TILE);
            draw_one_spec_zoom(draw, self, &spec, cx, cy, stage, variation, Color::rgb(1.0, 1.0, 1.0));
        }

        // 3) 传送带底座与带上物品（第一遍：底座）。
        let mut belt_slots: Vec<(usize, usize)> = Vec::new(); // (slot_idx, row)
        for idx in 0..self.sim.entities.len() {
            let Some(ent) = self.sim.entities[idx].as_ref() else {
                continue;
            };
            if !ent.is_belt() {
                continue;
            }
            if ent.x < x0 - 1 || ent.x > x1 + 1 || ent.y < y0 - 1 || ent.y > y1 + 1 {
                continue;
            }
            let Some(spec) = self.catalog.belt_sheets.get(&ent.name).cloned() else {
                continue;
            };
            let row = self.sim.belt_row(idx);
            let anim_frame = ((self.sim.tick as f32 * ent.belt_speed * spec.frame_count as f32)
                as usize)
                % spec.frame_count;
            let (cx, cy) = self.world_to_screen(
                (ent.x as f32 + 0.5) * TILE,
                (ent.y as f32 + 0.5) * TILE,
            );
            draw_one_spec_zoom(draw, self, &spec, cx, cy, anim_frame, row, Color::rgb(1.0, 1.0, 1.0));
            belt_slots.push((idx, row));
        }

        // 带上物品图标（上传并画在世界层，直接跟随车道偏移）。
        for (slot_idx, _row) in &belt_slots {
            let Some(ent) = self.sim.entities[*slot_idx].as_ref() else {
                continue;
            };
            let (fx, fy) = (ent.dir.dx() as f32, ent.dir.dy() as f32);
            let (lx, ly) = (ent.dir.dy() as f32, -ent.dir.dx() as f32);
            for it in &ent.belt_items {
                let Some(icon_path) = self.sim.item_icon_path(&self.registry, &it.item) else {
                    continue;
                };
                let Some((tex, _, _)) = self.textures.get_or_upload(draw, &icon_path) else {
                    continue;
                };
                let lane_off = if it.lane == 0 { 0.21 } else { -0.21 };
                let wx = (ent.x as f32 + 0.5 + fx * (it.pos - 0.5) + lx * lane_off) * TILE;
                let wy = (ent.y as f32 + 0.5 + fy * (it.pos - 0.5) + ly * lane_off) * TILE;
                let (ix, iy) = self.world_to_screen(wx, wy);
                let sz = 0.56 * TILE * self.zoom;
                draw.tex_rect(
                    tex,
                    Rect::new(ix - sz * 0.5, iy - sz * 0.5, sz, sz),
                    Rect::new(0.0, 0.0, 1.0, 1.0),
                    Color::rgb(1.0, 1.0, 1.0),
                );
            }
        }

        // 4) 非传送带实体（机械臂最后画以位于传送带上层）。
        for pass_inserter in [false, true] {
            for idx in 0..self.sim.entities.len() {
                let Some(ent_ref) = self.sim.entities[idx].as_ref() else {
                    continue;
                };
                if ent_ref.is_belt() || (ent_ref.inserter.is_some()) != pass_inserter {
                    continue;
                }
                if ent_ref.x < x0 - 4 || ent_ref.x > x1 + 4 || ent_ref.y < y0 - 4 || ent_ref.y > y1 + 4 {
                    continue;
                }
                let ent_owned = ent_ref.clone();
                self.draw_entity_sprite(draw, &ent_owned);
            }
        }

        // 5) 树木（按 y 排序遮挡）。
        let mut trees: Vec<_> = self
            .sim
            .trees
            .iter()
            .filter(|t| t.x >= x0 as f32 - 4.0 && t.x <= x1 as f32 + 4.0 && t.y >= y0 as f32 - 6.0 && t.y <= y1 as f32 + 6.0)
            .cloned()
            .collect();
        trees.sort_by(|a, b| a.y.partial_cmp(&b.y).unwrap_or(std::cmp::Ordering::Equal));
        for t in &trees {
            let idx = t.variant % self.catalog.tree_leaves.len().max(1);
            let Some(trunk) = self.catalog.tree_trunks.get(idx).cloned() else {
                continue;
            };
            let leaves = self.catalog.tree_leaves.get(idx).cloned();
            let (cx, cy) = self.world_to_screen(t.x * TILE, t.y * TILE);
            draw_one_spec_zoom(draw, self, &trunk, cx, cy, 0, 0, Color::rgb(1.0, 1.0, 1.0));
            if let Some(lf) = leaves {
                let f = t.variant % lf.frame_count.max(1);
                draw_one_spec_zoom(draw, self, &lf, cx, cy, f, 0, Color::rgb(1.0, 1.0, 1.0));
            }
        }

        // 6) 角色真实精灵（站立姿态）。
        let char_layers = self.catalog.char_layers.clone();
        if !char_layers.is_empty() {
            let (cx, cy) = self.world_to_screen(
                self.sim.character_pos.0 * TILE,
                self.sim.character_pos.1 * TILE,
            );
            draw_layers_zoom(
                draw,
                self,
                &char_layers,
                cx,
                cy,
                0,
                3,
                Color::rgb(1.0, 1.0, 1.0),
            );
        }

        // 7) 预热快捷栏图标纹理，供 UiRenderBatch 使用。
        self.hotbar_tex.clear();
        self.hotbar_icons.clear();
        for item_name in &self.hotbar_items {
            if let Some(p) = self.sim.item_icon_path(&self.registry, item_name) {
                let tex = self.textures.get_or_upload(draw, &p).map(|(t, _, _)| t);
                self.hotbar_icons.push(p);
                self.hotbar_tex.push(tex);
            } else {
                self.hotbar_icons.push(PathBuf::new());
                self.hotbar_tex.push(None);
            }
        }
    }

    fn draw_entity_sprite(&mut self, draw: &mut DrawList, ent: &Entity) {
        let Some(entry) = self.catalog.entries.get(&ent.name).cloned() else {
            return;
        };
        let (cx_w, cy_w) = (ent.center_tiles().0 * TILE, ent.center_tiles().1 * TILE);
        let (cx, cy) = self.world_to_screen(cx_w, cy_w);

        if let Some(ins) = &ent.inserter {
            draw_layers_zoom(draw, self, &entry.inserter_platform, cx, cy, 0, 0, Color::rgb(1.0, 1.0, 1.0));

            let (sx, sy) = ent.center_tiles();
            let pickup_angle = (-(ent.dir.dy() as f32)).atan2(-(ent.dir.dx() as f32));
            let cur_a = pickup_angle + ins.swing_sign * ins.angle;
            // 机械臂当前朝向单位向量（世界 y 向下）。
            let arm_dx = cur_a.cos();
            let arm_dy = cur_a.sin();
            // 手臂贴图朝上绘制，pivot 在离底边 0.74*dh 处对应爪尖位置。
            let reach_px = 1.0 * TILE * self.zoom;
            let hands = if ins.holding.is_some() && !entry.inserter_closed.is_empty() {
                &entry.inserter_closed
            } else if !entry.inserter_open.is_empty() {
                &entry.inserter_open
            } else {
                &entry.inserter_platform
            };
            for spec in hands {
                if spec.draw_as_shadow {
                    continue;
                }
                let Some((tex, tw, th)) = self.textures.get_or_upload(draw, &spec.path) else {
                    continue;
                };
                let Some(uv) = crate::sprite::uv_rect(spec, tw, th, 0, 0) else {
                    continue;
                };
                let dw = spec.width as f32 * spec.scale * self.zoom;
                let dh = spec.height as f32 * spec.scale * self.zoom;
                let pivot_ratio = 0.74f32;
                let py_off = dh * pivot_ratio;
                // dest 未旋转时底边向上延伸，使 pivot 恰好落在肩部屏幕位置。
                let dest = Rect::new(
                    cx - dw * 0.5 + spec.shift[0] * TILE * self.zoom,
                    cy - py_off + spec.shift[1] * TILE * self.zoom * 0.2,
                    dw,
                    dh,
                );
                // 贴图默认朝 12 点 (-y)：angle_from_up = atan2(dx, -dy)。
                let angle_from_up = arm_dx.atan2(-arm_dy);
                draw.tex_rect_rot(
                    tex,
                    dest,
                    uv,
                    Color::rgb(1.0, 1.0, 1.0),
                    angle_from_up,
                    dw * 0.5,
                    py_off,
                );
            }
            // 爪尖持物（与 sim 的 reach = 1.0 格对应）。
            if let Some(held) = &ins.holding {
                if let Some(ipath) = self.sim.item_icon_path(&self.registry, held) {
                    if let Some((tex, _, _)) = self.textures.get_or_upload(draw, &ipath) {
                        let hx = cx + arm_dx * reach_px;
                        let hy = cy + arm_dy * reach_px;
                        let sz = 18.0 * self.zoom;
                        draw.tex_rect(
                            tex,
                            Rect::new(hx - sz * 0.5, hy - sz * 0.5, sz, sz),
                            Rect::new(0.0, 0.0, 1.0, 1.0),
                            Color::rgb(1.0, 1.0, 1.0),
                        );
                    }
                }
            }
            let _ = (sx, sy);
            return;
        }

        let layers: Vec<SpriteSpec> = if entry.dir_layers.is_empty() {
            entry.base_layers.clone()
        } else {
            entry
                .dir_layers
                .get(ent.dir.key())
                .cloned()
                .unwrap_or_else(|| entry.base_layers.clone())
        };
        draw_shadow_zoom(draw, self, &layers, cx, cy);
        if !entry.integration_dir.is_empty() {
            let integ = entry
                .integration_dir
                .get(ent.dir.key())
                .cloned()
                .unwrap_or_default();
            draw_layers_zoom(draw, self, &integ, cx, cy, 0, 0, Color::rgb(1.0, 1.0, 1.0));
        }
        let frame = if ent.crafting || ent.drill.is_some() {
            let phase = if ent.crafting { ent.anim_phase as usize } else { (self.sim.tick / 2) as usize };
            phase
        } else {
            0
        };
        let solid: Vec<SpriteSpec> = layers.iter().filter(|l| !l.draw_as_shadow).cloned().collect();
        draw_layers_zoom(draw, self, &solid, cx, cy, frame, 0, Color::rgb(1.0, 1.0, 1.0));
        if !entry.work_dir.is_empty() {
            let work = entry
                .work_dir
                .get(ent.dir.key())
                .cloned()
                .unwrap_or_default();
            draw_layers_zoom(draw, self, &work, cx, cy, frame, 0, Color::rgb(1.0, 1.0, 1.0));
        }
        if ent.crafting && !entry.fire_layers.is_empty() {
            let f = (self.sim.tick / 2) as usize;
            for spec in &entry.fire_layers {
                draw_one_spec_zoom(draw, self, spec, cx, cy, f % spec.frame_count, 0, Color::rgb(1.0, 1.0, 1.0));
            }
        }
    }

    pub fn draw_ui(&mut self, ui: &mut UiRenderBatch) {
        // 底部居中快捷栏（真实物品图标）。
        let count = self.hotbar_items.len().max(1);
        let cell = 52.0f32;
        let gap = 4.0f32;
        let bar_w = count as f32 * cell + (count as f32 - 1.0) * gap + 12.0;
        let bar_x = (self.screen_w - bar_w) * 0.5;
        let bar_y = self.screen_h - cell - 14.0;
        ui.fill_rect(
            Rect::new(bar_x - 4.0, bar_y - 4.0, bar_w + 8.0, cell + 8.0),
            Color::rgba(0.09, 0.10, 0.11, 0.88),
        );
        for i in 0..self.hotbar_items.len() {
            let x = bar_x + 6.0 + i as f32 * (cell + gap);
            let selected = i == self.selected;
            let border = if selected {
                Color::rgb(0.95, 0.78, 0.30)
            } else {
                Color::rgb(0.34, 0.35, 0.38)
            };
            let bg = if selected {
                Color::rgb(0.30, 0.25, 0.14)
            } else {
                Color::rgb(0.16, 0.17, 0.19)
            };
            ui.fill_rect(Rect::new(x - 1.5, bar_y - 1.5, cell + 3.0, cell + 3.0), border);
            ui.fill_rect(Rect::new(x, bar_y, cell, cell), bg);
            if let Some(Some(tex)) = self.hotbar_tex.get(i).copied() {
                let pad = 6.0;
                ui.tex_rect(
                    tex,
                    Rect::new(x + pad, bar_y + pad, cell - pad * 2.0, cell - pad * 2.0),
                    Rect::new(0.0, 0.0, 1.0, 1.0),
                    Color::rgb(1.0, 1.0, 1.0),
                );
            }
            let label = if i < 9 { (i + 1).to_string() } else { "0".to_string() };
            ui.text(x + 3.0, bar_y + 1.0, 11.0, Color::rgb(0.92, 0.93, 0.95), label);
        }

        // 左下状态面板（紧凑、无世界遮挡文字刷屏）。
        let panel_h = 68.0;
        ui.fill_rect(
            Rect::new(10.0, self.screen_h - panel_h - 10.0, 520.0, panel_h),
            Color::rgba(0.08, 0.09, 0.10, 0.84),
        );
        let sel_name = self
            .hotbar_items
            .get(self.selected)
            .map(|n| self.sim.display_name(n).to_string())
            .unwrap_or_default();
        let pause_txt = if self.paused { "已暂停" } else { "运行中" };
        ui.text(
            18.0,
            self.screen_h - panel_h - 3.0,
            14.0,
            Color::rgb(0.96, 0.88, 0.62),
            format!("手持：{}  朝向：{}  ({})", sel_name, self.place_dir.label(), pause_txt),
        );
        ui.text(
            18.0,
            self.screen_h - panel_h + 16.0,
            12.0,
            Color::rgb(0.80, 0.83, 0.86),
            "WASD 平移 | 滚轮缩放 | R 转向 | 左键建造(可拖拽) | 右键拆除 | 空格暂停 | Q 回中",
        );
        ui.text(
            18.0,
            self.screen_h - panel_h + 34.0,
            12.0,
            Color::rgb(0.70, 0.76, 0.80),
            format!(
                "Tick {}  实体 {}  原型注册表 {}",
                self.sim.tick,
                self.sim.tile_to_ent.len(),
                self.registry.total_count()
            ),
        );

        // 悬停实体信息卡（仅光标所在实体）。
        let (mx, my) = self.mouse_pos;
        if my < self.screen_h - cell - 22.0 {
            let (htx, hty) = self.screen_to_world_tile(mx, my);
            if let Some(&idx) = self.sim.tile_to_ent.get(&(htx, hty)) {
                if let Some(Some(ent)) = self.sim.entities.get(idx) {
                    let disp = self.sim.display_name(&ent.name).to_string();
                    let mut detail = String::new();
                    if let Some(ins) = &ent.inserter {
                        if let Some(h) = &ins.holding {
                            detail = format!("手持 {}", self.sim.display_name(h));
                        } else {
                            detail = "空载运行".to_string();
                        }
                    } else if ent.is_belt() {
                        detail = format!("带上物品 {} 件", ent.belt_items.len());
                    } else if !ent.out_inv.is_empty() || ent.crafting {
                        let outs: Vec<String> = ent
                            .out_inv
                            .iter()
                            .map(|(k, v)| format!("{}×{}", self.sim.display_name(k), v))
                            .collect();
                        detail = if ent.crafting {
                            format!("生产中 {}", outs.join(" "))
                        } else {
                            format!("缓存 {}", outs.join(" "))
                        };
                    } else if !ent.inv.is_empty() {
                        let ins: Vec<String> = ent
                            .inv
                            .iter()
                            .take(3)
                            .map(|(k, v)| format!("{}×{}", self.sim.display_name(k), v))
                            .collect();
                        detail = ins.join(" ");
                    }
                    ui.fill_rect(
                        Rect::new(10.0, self.screen_h - panel_h - 76.0, 300.0, 36.0),
                        Color::rgba(0.08, 0.09, 0.10, 0.80),
                    );
                    ui.text(
                        18.0,
                        self.screen_h - panel_h - 74.0,
                        14.0,
                        Color::rgb(0.95, 0.95, 0.92),
                        disp,
                    );
                    ui.text(
                        18.0,
                        self.screen_h - panel_h - 57.0,
                        12.0,
                        Color::rgb(0.78, 0.82, 0.85),
                        detail,
                    );
                }
            }

            // 建造 ghost 预览（真实物品图标 + 占地有效/无效色框）。
            if let Some(item_name) = self.hotbar_items.get(self.selected) {
                let ghost_name = item_name.clone();
                if let Some(Some(tex)) = self.hotbar_tex.get(self.selected).copied() {
                    let (tx, ty) = (htx, hty);
                    let valid = self.sim.can_place(&ghost_name, tx, ty);
                    let (w_t, h_t) = self.sim.footprint_size(&ghost_name);
                    let x0_tile = tx - w_t / 2;
                    let y0_tile = ty - h_t / 2;
                    let (sx, sy) = self.world_to_screen(x0_tile as f32 * TILE, y0_tile as f32 * TILE);
                    let sz_w = w_t as f32 * TILE * self.zoom;
                    let sz_h = h_t as f32 * TILE * self.zoom;
                    let fill = if valid {
                        Color::rgba(0.30, 0.95, 0.45, 0.20)
                    } else {
                        Color::rgba(0.95, 0.25, 0.25, 0.22)
                    };
                    ui.fill_rect(Rect::new(sx, sy, sz_w, sz_h), fill);
                    ui.tex_rect(
                        tex,
                        Rect::new(sx + sz_w * 0.18, sy + sz_h * 0.18, sz_w * 0.64, sz_h * 0.64),
                        Rect::new(0.0, 0.0, 1.0, 1.0),
                        Color::rgba(1.0, 1.0, 1.0, 0.85),
                    );
                }
            }
        }
    }
}
