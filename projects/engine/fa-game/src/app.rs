//! 俯视工厂最小壳：地形块网格 + 可放置实体 stub + 图标快捷栏，WASD 平移。

use fa_types::PrototypeRegistry;
use spark_ecs::World;
use spark_engine::{AppExit, FrameSnapshot, NativeGamePlugin, RenderFrame2d, RustPhase, SparkRuntime, UiBuffer2d};
use spark_types::{Color, Rect};
use spark_input::{Key, MouseBtn};
use spark_renderer::{DrawList, FrameCtx, TextureId, UiRenderBatch};

use crate::assets::{IconEntry, TextureCache, collect_proof_icons, resolve_icon};
use std::path::PathBuf;

const TILE: f32 = 32.0;
const HOTBAR_CELL: f32 = 40.0;

#[derive(Debug, Clone)]
struct WorldTile {
    name: String,
    color: Color,
    tex: Option<TextureId>,
    path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct PlacedEntity {
    name: String,
    tx: i32,
    ty: i32,
    path: Option<PathBuf>,
    tex: Option<TextureId>,
}

pub struct FactorioApp {
    install_root: PathBuf,
    registry: PrototypeRegistry,
    hotbar: Vec<IconEntry>,
    textures: TextureCache,
    hotbar_tex: Vec<Option<TextureId>>,
    /// 简易 chunk：固定 64×64 逻辑格。
    tiles: Vec<WorldTile>,
    map_w: i32,
    map_h: i32,
    entities: Vec<PlacedEntity>,
    selected: usize,
    cam_x: f32,
    cam_y: f32,
    screen_w: f32,
    screen_h: f32,
    exit: bool,
    status: String,
}

impl FactorioApp {
    pub fn new(install_root: PathBuf, registry: PrototypeRegistry) -> Self {
        Self {
            install_root,
            registry,
            hotbar: Vec::new(),
            textures: TextureCache::default(),
            hotbar_tex: Vec::new(),
            tiles: Vec::new(),
            map_w: 64,
            map_h: 64,
            entities: Vec::new(),
            selected: 0,
            cam_x: 0.0,
            cam_y: 0.0,
            screen_w: 1280.0,
            screen_h: 720.0,
            exit: false,
            status: String::new(),
        }
    }

    /// 采样图标与地形，进入可交互证明场景。
    pub fn boot_proof_scene(&mut self) {
        self.hotbar = collect_proof_icons(&self.install_root, &self.registry, 10);
        self.hotbar_tex = vec![None; self.hotbar.len()];
        self.build_tile_map();
        self.seed_entities();
        self.status = format!(
            "原型 {}｜item {}｜recipe {}｜tile {}｜地图 {}×{}｜实体 {}",
            self.registry.total_count(),
            self.registry.count_type("item"),
            self.registry.count_type("recipe"),
            self.registry.count_type("tile"),
            self.map_w,
            self.map_h,
            self.entities.len()
        );
        tracing::info!(%self.status, "证明场景就绪");
    }

    fn build_tile_map(&mut self) {
        self.tiles.clear();
        let grass = self
            .registry
            .get("tile", "grass-1")
            .or_else(|| self.registry.get("tile", "grass"))
            .or_else(|| {
                self.registry
                    .by_type
                    .get("tile")
                    .and_then(|m| m.values().next())
            });
        let (name, path, color) = if let Some(proto) = grass {
            let icon = proto.first_icon().unwrap_or("");
            let path = resolve_icon(&self.install_root, icon);
            (
                proto.name.clone(),
                path,
                Color::rgb(0.28, 0.42, 0.22),
            )
        } else {
            ("void".into(), None, Color::rgb(0.18, 0.2, 0.22))
        };
        let n = (self.map_w * self.map_h) as usize;
        self.tiles = Vec::with_capacity(n);
        for y in 0..self.map_h {
            for x in 0..self.map_w {
                let mut color = color;
                if (x + y) % 2 == 0 {
                    color = Color::rgb(0.26, 0.4, 0.2);
                }
                self.tiles.push(WorldTile {
                    name: name.clone(),
                    color,
                    tex: None,
                    path: path.clone(),
                });
            }
        }
    }

    fn seed_entities(&mut self) {
        self.entities.clear();
        let candidates = [
            ("assembling-machine", "assembling-machine-1"),
            ("transport-belt", "transport-belt"),
            ("inserter", "inserter"),
            ("container", "iron-chest"),
            ("furnace", "stone-furnace"),
            ("lab", "lab"),
        ];
        let mut placed = 0i32;
        for (ty, name) in candidates {
            let proto = self
                .registry
                .get(ty, name)
                .or_else(|| {
                    self.registry
                        .by_type
                        .values()
                        .find_map(|m| m.get(name))
                });
            let Some(proto) = proto else {
                continue;
            };
            let path = proto
                .first_icon()
                .and_then(|i| resolve_icon(&self.install_root, i));
            self.entities.push(PlacedEntity {
                name: proto.name.clone(),
                tx: 8 + placed * 3,
                ty: 8,
                path,
                tex: None,
            });
            placed += 1;
        }
    }

    fn tile_index(&self, tx: i32, ty: i32) -> Option<usize> {
        if tx < 0 || ty < 0 || tx >= self.map_w || ty >= self.map_h {
            return None;
        }
        Some((ty * self.map_w + tx) as usize)
    }

    fn try_place_at_cursor(&mut self, sx: f32, sy: f32) {
        if self.hotbar.is_empty() {
            return;
        }
        let world_x = sx + self.cam_x;
        let world_y = sy + self.cam_y - 48.0;
        let tx = (world_x / TILE).floor() as i32;
        let ty = (world_y / TILE).floor() as i32;
        if self.tile_index(tx, ty).is_none() {
            return;
        }
        let entry = &self.hotbar[self.selected.min(self.hotbar.len() - 1)];
        // 同格覆盖
        self.entities.retain(|e| !(e.tx == tx && e.ty == ty));
        self.entities.push(PlacedEntity {
            name: entry.name.clone(),
            tx,
            ty,
            path: Some(entry.path.clone()),
            tex: None,
        });
        self.status = format!(
            "放置 {} @ ({}, {})｜实体 {}｜{}",
            entry.name,
            tx,
            ty,
            self.entities.len(),
            self.registry.total_count()
        );
    }
}

impl FactorioApp {
    fn update_frame(&mut self, frame: &FrameCtx<'_>) {
        self.screen_w = frame.screen_w;
        self.screen_h = frame.screen_h;
        let speed = 320.0 * frame.dt;
        if frame.input.key_down(Key::A) || frame.input.key_down(Key::Left) {
            self.cam_x -= speed;
        }
        if frame.input.key_down(Key::D) || frame.input.key_down(Key::Right) {
            self.cam_x += speed;
        }
        if frame.input.key_down(Key::W) || frame.input.key_down(Key::Up) {
            self.cam_y -= speed;
        }
        if frame.input.key_down(Key::S) || frame.input.key_down(Key::Down) {
            self.cam_y += speed;
        }
        for (i, key) in [
            Key::Digit1,
            Key::Digit2,
            Key::Digit3,
            Key::Digit4,
            Key::Digit5,
            Key::Digit6,
            Key::Digit7,
            Key::Digit8,
            Key::Digit9,
            Key::Digit0,
        ]
        .into_iter()
        .enumerate()
        {
            if frame.input.key_pressed(key) && i < self.hotbar.len() {
                self.selected = i;
            }
        }
        if frame.input.mouse_pressed(MouseBtn::Left) {
            let (mx, my) = frame.input.mouse_pos();
            self.try_place_at_cursor(mx, my);
        }
        if frame.input.key_pressed(Key::Escape) {
            self.exit = true;
        }
    }

    fn draw_world(&mut self, draw: &mut DrawList) {
        draw.begin_world();
        draw.fill_rect(
            Rect::new(0.0, 0.0, self.screen_w, self.screen_h),
            Color::rgb(0.08, 0.09, 0.11),
        );

        // 地形
        let x0 = (self.cam_x / TILE).floor() as i32 - 1;
        let y0 = (self.cam_y / TILE).floor() as i32 - 1;
        let x1 = ((self.cam_x + self.screen_w) / TILE).ceil() as i32 + 1;
        let y1 = ((self.cam_y + self.screen_h) / TILE).ceil() as i32 + 1;
        for ty in y0..y1 {
            for tx in x0..x1 {
                let Some(idx) = self.tile_index(tx, ty) else {
                    continue;
                };
                let tile = &mut self.tiles[idx];
                let x = tx as f32 * TILE - self.cam_x;
                let y = ty as f32 * TILE - self.cam_y + 48.0;
                if tile.tex.is_none() {
                    if let Some(path) = &tile.path {
                        tile.tex = self.textures.get_or_upload(draw, path);
                    }
                }
                if let Some(tex) = tile.tex {
                    draw.tex_rect(
                        tex,
                        Rect::new(x, y, TILE, TILE),
                        Rect::new(0.0, 0.0, 1.0, 1.0),
                        Color::rgb(1.0, 1.0, 1.0),
                    );
                } else {
                    draw.fill_rect(Rect::new(x, y, TILE, TILE), tile.color);
                }
            }
        }

        // 实体 stub
        for ent in &mut self.entities {
            let x = ent.tx as f32 * TILE - self.cam_x;
            let y = ent.ty as f32 * TILE - self.cam_y + 48.0;
            if ent.tex.is_none() {
                if let Some(path) = &ent.path {
                    ent.tex = self.textures.get_or_upload(draw, path);
                }
            }
            if let Some(tex) = ent.tex {
                draw.tex_rect(
                    tex,
                    Rect::new(x, y, TILE * 2.0, TILE * 2.0),
                    Rect::new(0.0, 0.0, 1.0, 1.0),
                    Color::rgb(1.0, 1.0, 1.0),
                );
            } else {
                draw.fill_rect(
                    Rect::new(x, y, TILE * 2.0, TILE * 2.0),
                    Color::rgb(0.55, 0.55, 0.6),
                );
            }
            draw.text(
                x,
                y + TILE * 2.0,
                11.0,
                Color::rgb(0.9, 0.92, 0.95),
                &ent.name,
            );
        }

        // 快捷栏图标上传走世界 DrawList；绘制在 draw_ui。
        for (i, entry) in self.hotbar.iter().enumerate() {
            if self.hotbar_tex[i].is_none() {
                self.hotbar_tex[i] = self.textures.get_or_upload(draw, &entry.path);
            }
        }
    }

    fn draw_ui(&mut self, ui: &mut UiRenderBatch) {
        ui.fill_rect(
            Rect::new(0.0, 0.0, self.screen_w, 44.0),
            Color::rgba(0.05, 0.06, 0.08, 0.92),
        );
        ui.text(
            12.0,
            10.0,
            16.0,
            Color::rgb(0.95, 0.85, 0.45),
            "Factorio (Rust rewrite) — WASD 平移，1-9 选栏，左键放置，Esc 退出",
        );
        ui.text(
            12.0,
            28.0,
            13.0,
            Color::rgb(0.75, 0.8, 0.85),
            self.status.clone(),
        );

        let bar_y = self.screen_h - HOTBAR_CELL - 16.0;
        let bar_x = 16.0;
        for (i, _entry) in self.hotbar.iter().enumerate() {
            let x = bar_x + i as f32 * (HOTBAR_CELL + 6.0);
            let bg = if i == self.selected {
                Color::rgb(0.35, 0.32, 0.18)
            } else {
                Color::rgb(0.14, 0.15, 0.18)
            };
            ui.fill_rect(Rect::new(x - 2.0, bar_y - 2.0, HOTBAR_CELL + 4.0, HOTBAR_CELL + 4.0), bg);
            if let Some(tex) = self.hotbar_tex[i] {
                ui.tex_rect(
                    tex,
                    Rect::new(x, bar_y, HOTBAR_CELL, HOTBAR_CELL),
                    Rect::new(0.0, 0.0, 1.0, 1.0),
                    Color::rgb(1.0, 1.0, 1.0),
                );
            }
        }
    }
}

/// Factorio 原生玩法插件：只向 [`SparkRuntime`] 登记系统与绘制，不持有主循环。
pub struct FactorioNativePlugin;

impl NativeGamePlugin for FactorioNativePlugin {
    fn build(&self, runtime: &mut SparkRuntime) {
        runtime.add_system(RustPhase::Update, "factorio_update", factorio_update);
        runtime.add_render_fn("factorio_draw", factorio_draw);
    }
}

fn factorio_update(world: &mut World) {
    let Some(snap) = world.resources.get::<FrameSnapshot>().cloned() else {
        return;
    };
    let Some(mut app) = world.resources.remove::<FactorioApp>() else {
        return;
    };
    let frame = FrameCtx {
        input: &snap.input,
        dt: snap.dt,
        screen_w: snap.screen_w,
        screen_h: snap.screen_h,
        dpi_scale: snap.dpi_scale,
        timing: Default::default(),
    };
    app.update_frame(&frame);
    if app.exit {
        if let Some(exit) = world.resources.get_mut::<AppExit>() {
            exit.request();
        }
    }
    world.resources.insert(app);
}

fn factorio_draw(world: &mut World, _frame: &RenderFrame2d, draw: &mut DrawList) {
    let Some(mut app) = world.resources.remove::<FactorioApp>() else {
        return;
    };
    app.draw_world(draw);
    let mut ui_batch = UiRenderBatch::new();
    app.draw_ui(&mut ui_batch);
    world.resources.insert(UiBuffer2d { batch: Some(ui_batch) });
    world.resources.insert(app);
}
