//! Factorio 客户端应用层：驱动 `FactorySim` tick、摄像机输入与快捷栏放置。

use std::path::PathBuf;

use fa_types::PrototypeRegistry;
use spark_ecs::World;
use spark_engine::{
    AppExit, FrameSnapshot, NativeGamePlugin, RenderFrame2d, RustPhase, SparkRuntime, UiBuffer2d,
};
use spark_input::{Key, MouseBtn};
use spark_renderer::{DrawList, FrameCtx, TextureId, UiRenderBatch};

use crate::assets::TextureCache;
use crate::render::SpriteCatalog;
use crate::sim::{Dir, FactorySim, TILE};

pub struct FactorioApp {
    pub(crate) registry: PrototypeRegistry,
    pub(crate) sim: FactorySim,
    pub(crate) catalog: SpriteCatalog,
    pub(crate) textures: TextureCache,
    /// 快捷栏物品名（图标来源 `item.icon`）。
    pub(crate) hotbar_items: Vec<String>,
    /// 快捷栏物品对应的 `place_result` 实体原型名。
    hotbar_place: Vec<String>,
    pub(crate) hotbar_tex: Vec<Option<TextureId>>,
    pub(crate) hotbar_icons: Vec<PathBuf>,
    pub(crate) selected: usize,
    pub(crate) place_dir: Dir,
    pub(crate) cam_x: f32,
    pub(crate) cam_y: f32,
    pub(crate) zoom: f32,
    pub(crate) screen_w: f32,
    pub(crate) screen_h: f32,
    pub(crate) mouse_pos: (f32, f32),
    pub(crate) paused: bool,
    pub(crate) exit: bool,
    tick_acc: f32,
}

impl FactorioApp {
    pub fn new(install_root: PathBuf, registry: PrototypeRegistry) -> Self {
        let sim = FactorySim::new(install_root.clone(), &registry);
        let catalog = SpriteCatalog::build(&install_root, &registry);

        // 只放真实存在 `place_result` 的可建造物品，不用 technology/fluid 凑图标。
        let candidates = [
            "transport-belt",
            "fast-transport-belt",
            "inserter",
            "stone-furnace",
            "assembling-machine-1",
            "iron-chest",
            "electric-mining-drill",
            "lab",
            "small-electric-pole",
        ];
        let mut hotbar_items = Vec::new();
        let mut hotbar_place = Vec::new();
        for item_name in candidates {
            let Some(item_proto) = registry.get("item", item_name) else {
                continue;
            };
            let place_result = item_proto
                .raw
                .get("place_result")
                .and_then(|v| v.as_str())
                .unwrap_or(item_name);
            if sim.footprint_size(place_result) != (0, 0)
                && catalog.entries.contains_key(place_result)
            {
                hotbar_items.push(item_name.to_string());
                hotbar_place.push(place_result.to_string());
            }
        }

        Self {
            registry,
            sim,
            catalog,
            textures: TextureCache::new(),
            hotbar_items,
            hotbar_place,
            hotbar_tex: Vec::new(),
            hotbar_icons: Vec::new(),
            selected: 0,
            place_dir: Dir::East,
            cam_x: 3.0 * TILE,
            cam_y: 1.8 * TILE,
            zoom: 1.0,
            screen_w: 1280.0,
            screen_h: 720.0,
            mouse_pos: (640.0, 360.0),
            paused: false,
            exit: false,
            tick_acc: 0.0,
        }
    }

    /// 构建真实原型工厂场景（取代旧的证明图标假壳）。
    pub fn boot_world_scene(&mut self) {
        self.sim.build_starter_world();
    }

    fn update_frame(&mut self, frame: &FrameCtx<'_>) {
        self.screen_w = frame.screen_w;
        self.screen_h = frame.screen_h;
        self.mouse_pos = frame.input.mouse_pos();

        let pan_speed = 540.0 * frame.dt / self.zoom;
        if frame.input.key_down(Key::A) || frame.input.key_down(Key::Left) {
            self.cam_x -= pan_speed;
        }
        if frame.input.key_down(Key::D) || frame.input.key_down(Key::Right) {
            self.cam_x += pan_speed;
        }
        if frame.input.key_down(Key::W) || frame.input.key_down(Key::Up) {
            self.cam_y -= pan_speed;
        }
        if frame.input.key_down(Key::S) || frame.input.key_down(Key::Down) {
            self.cam_y += pan_speed;
        }

        let wheel = frame.input.wheel();
        if wheel.abs() > 1e-4 {
            let factor = (1.0 + (wheel * 0.1).clamp(-0.25, 0.25)).max(0.5);
            self.zoom = (self.zoom * factor).clamp(0.55, 2.2);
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
        ]
        .into_iter()
        .enumerate()
        {
            if frame.input.key_pressed(key) && i < self.hotbar_items.len() {
                self.selected = i;
            }
        }
        if frame.input.key_pressed(Key::R) {
            self.place_dir = self.place_dir.cw();
        }
        if frame.input.key_pressed(Key::Q) {
            self.cam_x = 3.0 * TILE;
            self.cam_y = 1.8 * TILE;
            self.zoom = 1.0;
        }
        if frame.input.key_pressed(Key::Space) {
            self.paused = !self.paused;
        }
        if frame.input.key_pressed(Key::Escape) {
            self.exit = true;
        }

        let (mx, my) = self.mouse_pos;
        let (htx, hty) = self.screen_to_world_tile(mx, my);
        if let Some(place_name) = self.hotbar_place.get(self.selected).cloned() {
            let is_belt = self.sim.belt_speed_for(&place_name) > 0.0;
            let trigger = frame.input.mouse_pressed(MouseBtn::Left)
                || (is_belt && frame.input.mouse_down(MouseBtn::Left));
            if trigger {
                self.sim.place_at_tile(&place_name, htx, hty, self.place_dir);
            }
        }
        if frame.input.mouse_down(MouseBtn::Right) {
            self.sim.remove_at_tile(htx, hty);
        }

        if !self.paused {
            self.tick_acc += frame.dt.min(0.1);
            let step = 1.0 / 60.0;
            let mut steps = 0;
            while self.tick_acc >= step && steps < 4 {
                self.sim.tick();
                self.tick_acc -= step;
                steps += 1;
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
