//! Factorio 客户端运行时装配：资源单一职责、输入意图、固定步提交与只读渲染。

use std::collections::{BTreeMap, HashSet};
use std::ops::Deref;
use std::path::PathBuf;

use fa_types::PrototypeRegistry;
use serde::{Deserialize, Serialize};
use spark_ecs::World;
use spark_engine::{
    AppExit, FrameReport, NativeGamePlugin, RenderFrame2d, RustPhase, SparkRuntime, SystemContext,
    SystemOrder, UiBuffer2d,
};
use spark_input::{Key, MouseBtn};
use spark_renderer::{DrawList, TextureId, UiRenderBatch};

use crate::assets::TextureCache;
use crate::capability::{CapabilityCatalog, HOTBAR_SLOTS, PlaceableItem};
use crate::desktop::{DesktopGate, DesktopInputFilter, DesktopProbe, FrameActions};
use crate::render::SpriteCatalog;
use crate::sim::{Dir, FactorySim, TILE};

/// 逻辑频率：60Hz 固定步，由 SparkRuntime 的 FrameLoopConfig 驱动。
pub const LOGIC_HZ: u32 = 60;
/// 单墙钟帧最多运行的固定子步数；超出按运行时策略丢弃整步并显式写入时钟报告。
pub const MAX_SUBSTEPS: u32 = 16;
pub const LOGIC_STEP_SECONDS: f32 = 1.0 / LOGIC_HZ as f32;

/// 逻辑模拟权威：只由 FixedUpdate 系统推进。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimulationState {
    pub sim: FactorySim,
    pub paused: bool,
    pub committed_steps: u64,
    pub placement_intents: u64,
    pub placement_commits: u64,
    pub placement_rejections: u64,
}

/// 实际执行过的系统计数；供 Headless 报告与桌面诊断读取，不参与模拟判定。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SystemTrace {
    pub executions: BTreeMap<String, u64>,
    pub consumed_actions: BTreeMap<String, u64>,
}

fn record_system(world: &mut spark_ecs::World, name: &str) {
    let mut trace = world.resources.remove::<SystemTrace>().unwrap_or_default();
    *trace.executions.entry(name.to_string()).or_default() += 1;
    world.resources.insert(trace);
}

fn record_consumed_action(world: &mut spark_ecs::World, name: &str) {
    let mut trace = world.resources.remove::<SystemTrace>().unwrap_or_default();
    *trace.consumed_actions.entry(name.to_string()).or_default() += 1;
    world.resources.insert(trace);
}

pub struct RegistryState {
    pub registry: PrototypeRegistry,
}

/// 视图与交互状态；不含世界权威数据。
#[derive(Clone)]
pub struct ViewState {
    pub place_dir: Dir,
    pub cam_x: f32,
    pub cam_y: f32,
    pub zoom: f32,
    pub screen_w: f32,
    pub screen_h: f32,
    pub mouse_pos: (f32, f32),
    pub exit_requested: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            place_dir: Dir::East,
            cam_x: 3.0 * TILE,
            cam_y: 1.8 * TILE,
            zoom: 1.0,
            screen_w: 1280.0,
            screen_h: 720.0,
            mouse_pos: (640.0, 360.0),
            exit_requested: false,
        }
    }
}

impl ViewState {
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
}

/// 快捷栏只从能力目录的 supported 集合生成。
pub struct HotbarState {
    pub items: Vec<PlaceableItem>,
    pub selected: usize,
}

/// 表现层持久缓存与精灵目录；渲染只读世界资源，不取出权威模拟。
pub struct PresentationState {
    pub catalog: SpriteCatalog,
    pub textures: TextureCache,
    pub hotbar_icons: Vec<PathBuf>,
    pub hotbar_tex: Vec<Option<TextureId>>,
}

/// 上一子步输入快照的按键/鼠标状态，用于在重复子步中只消费一次按下沿。
#[derive(Default)]
pub struct InputEdgeState {
    keys: HashSet<Key>,
    mouse: HashSet<MouseBtn>,
    /// 本帧 `Input::key_pressed` 已消费的键（同一帧多个固定子步只生效一次）。
    pressed_keys: HashSet<Key>,
    pressed_mouse: HashSet<MouseBtn>,
}

#[derive(Debug, Clone, Default)]
pub struct InputActions {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom_wheel: f32,
    pub select: Option<usize>,
    pub rotate: bool,
    pub recenter: bool,
    pub toggle_pause: bool,
    pub single_step: bool,
    pub exit: bool,
    pub mouse_left_pressed: bool,
    pub mouse_left_down: bool,
    pub mouse_right_down: bool,
    pub mouse_screen: (f32, f32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementIntent {
    Place {
        entity: String,
        tile: (i32, i32),
        dir: Dir,
    },
    Remove {
        tile: (i32, i32),
    },
}

#[derive(Default)]
pub struct PlacementQueue {
    pub intents: Vec<PlacementIntent>,
}

/// 构建无窗口/无 GPU 的最小运行时；窗口入口只在此之上调用 `run_runtime_with`。
pub fn create_runtime(
    install_root: PathBuf,
    registry: PrototypeRegistry,
    boot_world: bool,
) -> (SparkRuntime, CapabilityCatalog) {
    create_runtime_with_probe(install_root, registry, boot_world, None)
}

/// 与 [`create_runtime`] 相同，可选接入桌面窗口诊断探针。
pub fn create_runtime_with_probe(
    install_root: PathBuf,
    registry: PrototypeRegistry,
    boot_world: bool,
    probe: Option<DesktopProbe>,
) -> (SparkRuntime, CapabilityCatalog) {
    let mut sim = FactorySim::new(install_root.clone(), &registry);
    if boot_world {
        sim.build_starter_world();
    }
    let catalog = SpriteCatalog::build(&install_root, &registry);
    let capability = CapabilityCatalog::assess(&registry, &sim, &catalog);
    let hotbar = capability.hotbar_items(HOTBAR_SLOTS);

    let mut runtime = SparkRuntime::new();
    runtime.insert_resource(SimulationState {
        sim,
        paused: false,
        committed_steps: 0,
        placement_intents: 0,
        placement_commits: 0,
        placement_rejections: 0,
    });
    runtime.insert_resource(RegistryState { registry });
    runtime.insert_resource(PresentationState {
        catalog,
        textures: TextureCache::new(),
        hotbar_icons: Vec::new(),
        hotbar_tex: Vec::new(),
    });
    runtime.insert_resource(ViewState::default());
    runtime.insert_resource(HotbarState {
        items: hotbar,
        selected: 0,
    });
    runtime.insert_resource(InputEdgeState::default());
    runtime.insert_resource(InputActions::default());
    runtime.insert_resource(PlacementQueue::default());
    runtime.insert_resource(capability.clone());
    runtime.insert_resource(SystemTrace::default());
    if let Some(probe) = probe {
        runtime.insert_resource(DesktopGate);
        runtime.insert_resource(DesktopInputFilter::default());
        runtime.insert_resource(probe);
    }
    runtime.register_native(&FactorioNativePlugin);
    (runtime, capability)
}

/// Factorio 原生玩法插件：登记系统与绘制，不拥有主循环或完整应用状态。
pub struct FactorioNativePlugin;

impl NativeGamePlugin for FactorioNativePlugin {
    fn build(&self, runtime: &mut SparkRuntime) {
        let input_order = SystemOrder {
            before: vec!["native/factorio_view"],
            reads: vec!["factorio.input.snapshot"],
            writes: vec!["factorio.input.actions", "factorio.input.edges"],
            ..SystemOrder::default()
        };
        let view_order = SystemOrder {
            before: vec!["native/factorio_intent"],
            after: vec!["native/factorio_input"],
            reads: vec!["factorio.input.actions"],
            writes: vec![
                "factorio.view.state",
                "factorio.hotbar.selection",
                "factorio.exit.request",
            ],
            ..SystemOrder::default()
        };
        let intent_order = SystemOrder {
            after: vec!["native/factorio_view"],
            reads: vec![
                "factorio.input.actions",
                "factorio.view.state",
                "factorio.hotbar.selection",
                "factorio.simulation.world",
            ],
            writes: vec!["factorio.placement.queue"],
            ..SystemOrder::default()
        };
        let authority_order = SystemOrder {
            reads: vec![
                "factorio.input.actions",
                "factorio.placement.queue",
                "factorio.simulation.paused",
            ],
            writes: vec![
                "factorio.simulation.world",
                "factorio.simulation.steps",
                "factorio.placement.metrics",
            ],
            ..SystemOrder::default()
        };
        runtime.add_system_ctx_with_order(
            RustPhase::PreUpdate,
            "factorio_input",
            input_order,
            factorio_input,
        );
        runtime.add_system_ctx_with_order(
            RustPhase::PreUpdate,
            "factorio_view",
            view_order,
            factorio_view,
        );
        runtime.add_system_ctx_with_order(
            RustPhase::PreUpdate,
            "factorio_intent",
            intent_order,
            factorio_intent,
        );
        runtime.add_system_ctx_with_order(
            RustPhase::PreUpdate,
            "factorio_probe",
            SystemOrder {
                after: vec!["native/factorio_view"],
                reads: vec![
                    "factorio.input.actions",
                    "factorio.view.state",
                    "factorio.input.focus",
                ],
                ..SystemOrder::default()
            },
            factorio_probe,
        );
        runtime.add_system_ctx_with_order(
            RustPhase::FixedUpdate,
            "factorio_authority",
            authority_order,
            factorio_authority,
        );
        runtime.add_render_fn("factorio_draw", factorio_draw);
    }
}

const TRACKED_KEYS: [Key; 24] = [
    Key::A,
    Key::D,
    Key::W,
    Key::S,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::Digit1,
    Key::Digit2,
    Key::Digit3,
    Key::Digit4,
    Key::Digit5,
    Key::Digit6,
    Key::Digit7,
    Key::Digit8,
    Key::Digit9,
    Key::R,
    Key::Q,
    Key::Space,
    Key::Escape,
    Key::F1,
    Key::F2,
    Key::Enter,
];

fn factorio_input(ctx: &mut SystemContext<'_>) {
    record_system(&mut ctx.world, "factorio_input");
    let mut edges = ctx
        .world
        .resources
        .remove::<InputEdgeState>()
        .unwrap_or_default();
    let input = &ctx.input;
    let desktop_enabled = ctx.world.resources.get::<DesktopGate>().is_some();

    let make_actions = |edges: &mut InputEdgeState,
                        key_down: &dyn Fn(Key) -> bool,
                        key_pressed_raw: &dyn Fn(Key) -> bool,
                        key_blocked: &dyn Fn(Key) -> bool,
                        mouse_left_down: bool,
                        mouse_left_pressed_raw: bool,
                        mouse_left_blocked: bool,
                        mouse_right_down: bool|
     -> InputActions {
        let key_pressed = |key: Key| {
            (key_down(key) && !edges.keys.contains(&key))
                || (key_pressed_raw(key)
                    && !key_blocked(key)
                    && !edges.pressed_keys.contains(&key))
        };
        let mouse_left_pressed = (mouse_left_down && !edges.mouse.contains(&MouseBtn::Left))
            || (mouse_left_pressed_raw
                && !mouse_left_blocked
                && !edges.pressed_mouse.contains(&MouseBtn::Left));
        let pan_x = ((key_down(Key::D) || key_down(Key::Right)) as i32
            - (key_down(Key::A) || key_down(Key::Left)) as i32) as f32;
        let pan_y = ((key_down(Key::S) || key_down(Key::Down)) as i32
            - (key_down(Key::W) || key_down(Key::Up)) as i32) as f32;
        let select = [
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
        .position(|key| key_pressed(key));
        let actions = InputActions {
            pan_x,
            pan_y,
            zoom_wheel: input.wheel(),
            select,
            rotate: key_pressed(Key::R),
            recenter: key_pressed(Key::Q),
            toggle_pause: key_pressed(Key::Space),
            single_step: key_pressed(Key::F2),
            exit: key_pressed(Key::Escape),
            mouse_left_pressed,
            mouse_left_down,
            mouse_right_down,
            mouse_screen: input.mouse_pos(),
        };
        edges.keys.clear();
        for key in TRACKED_KEYS {
            if key_down(key) {
                edges.keys.insert(key);
            }
        }
        edges.mouse.clear();
        if mouse_left_down {
            edges.mouse.insert(MouseBtn::Left);
        }
        if mouse_right_down {
            edges.mouse.insert(MouseBtn::Right);
        }
        edges
            .pressed_keys
            .retain(|key| key_pressed_raw(*key));
        for key in TRACKED_KEYS {
            if key_pressed_raw(key) {
                edges.pressed_keys.insert(key);
            }
        }
        edges
            .pressed_mouse
            .retain(|button| *button == MouseBtn::Left && mouse_left_pressed_raw);
        if mouse_left_pressed_raw {
            edges.pressed_mouse.insert(MouseBtn::Left);
        }
        actions
    };

    let (actions, focused) = if desktop_enabled {
        let raw_focus = crate::desktop::is_foreground();
        let mut filter = ctx
            .world
            .resources
            .remove::<DesktopInputFilter>()
            .unwrap_or_default();
        let focused = filter.update(raw_focus, input);
        let actions = {
            let key_down = |key: Key| filter.key_down(input, key, focused);
            let key_pressed_raw = |key: Key| focused && input.key_pressed(key);
            let key_blocked = |key: Key| filter.is_key_blocked(key);
            let mouse_left_down = filter.mouse_down(input, MouseBtn::Left, focused);
            let mouse_left_pressed_raw = focused && input.mouse_pressed(MouseBtn::Left);
            let mouse_left_blocked = filter.is_mouse_blocked(MouseBtn::Left);
            let mouse_right_down = filter.mouse_down(input, MouseBtn::Right, focused);
            let mut actions = make_actions(
                &mut edges,
                &key_down,
                &key_pressed_raw,
                &key_blocked,
                mouse_left_down,
                mouse_left_pressed_raw,
                mouse_left_blocked,
                mouse_right_down,
            );
            if !focused {
                actions.zoom_wheel = 0.0;
            }
            actions
        };
        ctx.world.resources.insert(filter);
        (actions, focused)
    } else {
        let actions = {
            let key_down = |key: Key| input.key_down(key);
            let key_pressed_raw = |key: Key| input.key_pressed(key);
            let key_blocked = |_key: Key| false;
            let mouse_left_down = input.mouse_down(MouseBtn::Left);
            let mouse_left_pressed_raw = input.mouse_pressed(MouseBtn::Left);
            let mouse_right_down = input.mouse_down(MouseBtn::Right);
            make_actions(
                &mut edges,
                &key_down,
                &key_pressed_raw,
                &key_blocked,
                mouse_left_down,
                mouse_left_pressed_raw,
                false,
                mouse_right_down,
            )
        };
        (actions, true)
    };
    let _ = focused;

    for (name, active) in [
        ("toggle_pause", actions.toggle_pause),
        ("single_step", actions.single_step),
        ("rotate", actions.rotate),
        ("recenter", actions.recenter),
        ("select", actions.select.is_some()),
        ("exit", actions.exit),
        ("mouse_left_pressed", actions.mouse_left_pressed),
        ("mouse_right_down", actions.mouse_right_down),
    ] {
        if active {
            record_consumed_action(&mut ctx.world, name);
        }
    }

    ctx.world.resources.insert(actions);
    ctx.world.resources.insert(edges);
}

fn factorio_probe(ctx: &mut SystemContext<'_>) {
    let Some(probe) = ctx.world.resources.get::<DesktopProbe>().cloned() else {
        return;
    };
    let focused = ctx
        .world
        .resources
        .get::<DesktopInputFilter>()
        .map(DesktopInputFilter::current_focus)
        .unwrap_or(true);
    let actions = ctx
        .world
        .resources
        .get::<InputActions>()
        .cloned()
        .unwrap_or_default();
    let cam = ctx
        .world
        .resources
        .get::<ViewState>()
        .map(|view| (view.cam_x, view.cam_y))
        .unwrap_or((0.0, 0.0));
    let frame_actions = FrameActions {
        pan_x: actions.pan_x,
        pan_y: actions.pan_y,
        zoom_wheel: actions.zoom_wheel,
        select: actions.select,
        rotate: actions.rotate,
        recenter: actions.recenter,
        toggle_pause: actions.toggle_pause,
        single_step: actions.single_step,
        exit: actions.exit,
        mouse_left_pressed: actions.mouse_left_pressed,
        mouse_right_down: actions.mouse_right_down,
    };
    let mut report = probe.0.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(clock) = ctx.world.resources.get::<FrameReport>().copied() {
        report.record_clock(&clock);
    }
    report.record_frame(
        ctx.screen_w,
        ctx.screen_h,
        ctx.dpi_scale,
        focused,
        &frame_actions,
        cam,
    );
}

fn factorio_view(ctx: &mut SystemContext<'_>) {
    record_system(&mut ctx.world, "factorio_view");
    let actions = ctx
        .world
        .resources
        .get::<InputActions>()
        .cloned()
        .unwrap_or_default();
    let Some(mut view) = ctx.world.resources.remove::<ViewState>() else {
        return;
    };
    let mut hotbar = ctx.world.resources.remove::<HotbarState>();

    view.screen_w = ctx.screen_w;
    view.screen_h = ctx.screen_h;
    view.mouse_pos = actions.mouse_screen;
    let pan_speed = 540.0 * ctx.dt / view.zoom;
    view.cam_x += actions.pan_x * pan_speed;
    view.cam_y += actions.pan_y * pan_speed;
    if actions.zoom_wheel.abs() > 1e-4 {
        let factor = (1.0 + (actions.zoom_wheel * 0.1).clamp(-0.25, 0.25)).max(0.5);
        view.zoom = (view.zoom * factor).clamp(0.55, 2.2);
    }
    if let Some(index) = actions.select {
        if let Some(state) = hotbar.as_mut() {
            if index < state.items.len() {
                state.selected = index;
            }
        }
    }
    if actions.rotate {
        view.place_dir = view.place_dir.cw();
    }
    if actions.recenter {
        view.cam_x = 3.0 * TILE;
        view.cam_y = 1.8 * TILE;
        view.zoom = 1.0;
    }
    if actions.exit {
        view.exit_requested = true;
        if let Some(exit) = ctx.world.resources.get_mut::<AppExit>() {
            exit.request();
        }
    }

    ctx.world.resources.insert(view);
    if let Some(state) = hotbar {
        ctx.world.resources.insert(state);
    }
}

fn factorio_intent(ctx: &mut SystemContext<'_>) {
    record_system(&mut ctx.world, "factorio_intent");
    let actions = ctx
        .world
        .resources
        .get::<InputActions>()
        .cloned()
        .unwrap_or_default();
    let Some(view) = ctx.world.resources.get::<ViewState>() else {
        return;
    };
    let Some(hotbar) = ctx.world.resources.get::<HotbarState>() else {
        return;
    };
    let selected = hotbar.items.get(hotbar.selected).cloned();
    let sim_belt_speed = ctx.world.resources.get::<SimulationState>().map(|state| {
        selected
            .as_ref()
            .map(|entry| state.sim.belt_speed_for(&entry.entity) > 0.0)
            .unwrap_or(false)
    });
    let (mx, my) = view.mouse_pos;
    let tile = view.screen_to_world_tile(mx, my);
    let mut pending = Vec::new();
    if let (Some(entry), Some(is_belt)) = (selected, sim_belt_speed) {
        if actions.mouse_left_pressed || (is_belt && actions.mouse_left_down) {
            pending.push(PlacementIntent::Place {
                entity: entry.entity,
                tile,
                dir: view.place_dir,
            });
        }
    }
    if actions.mouse_right_down {
        pending.push(PlacementIntent::Remove { tile });
    }
    if pending.is_empty() {
        return;
    }
    let mut queue = ctx
        .world
        .resources
        .remove::<PlacementQueue>()
        .unwrap_or_default();
    queue.intents.extend(pending);
    ctx.world.resources.insert(queue);
}

fn factorio_authority(ctx: &mut SystemContext<'_>) {
    record_system(&mut ctx.world, "factorio_authority");
    let actions = ctx
        .world
        .resources
        .get::<InputActions>()
        .cloned()
        .unwrap_or_default();
    let Some(mut state) = ctx.world.resources.remove::<SimulationState>() else {
        return;
    };
    let mut pause_changed = false;
    if actions.toggle_pause {
        state.paused = !state.paused;
        pause_changed = true;
    }
    let mut queue = ctx
        .world
        .resources
        .remove::<PlacementQueue>()
        .unwrap_or_default();
    for intent in queue.intents.drain(..) {
        match intent {
            PlacementIntent::Place { entity, tile, dir } => {
                state.placement_intents += 1;
                if state.sim.place_at_tile(&entity, tile.0, tile.1, dir) {
                    state.placement_commits += 1;
                } else {
                    state.placement_rejections += 1;
                }
            }
            PlacementIntent::Remove { tile } => {
                state.sim.remove_at_tile(tile.0, tile.1);
            }
        }
    }
    let single_step = state.paused && !pause_changed && actions.single_step;
    if single_step || (!state.paused && !pause_changed) {
        state.sim.tick();
        state.committed_steps += 1;
    }
    ctx.world.resources.insert(queue);
    ctx.world.resources.insert(state);
}

/// 渲染上下文：只借出世界只读视图与表现缓存，不拥有或替换世界权威。
pub struct RenderCtx<'a> {
    pub sim: &'a FactorySim,
    pub paused: bool,
    pub registry: &'a PrototypeRegistry,
    pub catalog: &'a SpriteCatalog,
    pub textures: &'a mut TextureCache,
    pub view: &'a ViewState,
    pub hotbar: &'a HotbarState,
    pub hotbar_icons: &'a mut Vec<PathBuf>,
    pub hotbar_tex: &'a mut Vec<Option<TextureId>>,
}

impl<'a> RenderCtx<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sim: &'a FactorySim,
        paused: bool,
        registry: &'a PrototypeRegistry,
        catalog: &'a SpriteCatalog,
        textures: &'a mut TextureCache,
        view: &'a ViewState,
        hotbar: &'a HotbarState,
        hotbar_icons: &'a mut Vec<PathBuf>,
        hotbar_tex: &'a mut Vec<Option<TextureId>>,
    ) -> Self {
        Self {
            sim,
            paused,
            registry,
            catalog,
            textures,
            view,
            hotbar,
            hotbar_icons,
            hotbar_tex,
        }
    }
}

impl Deref for RenderCtx<'_> {
    type Target = ViewState;

    fn deref(&self) -> &Self::Target {
        self.view
    }
}

fn factorio_draw(world: &mut World, _frame: &RenderFrame2d, draw: &mut DrawList) {
    record_system(world, "factorio_draw");
    let Some(mut presentation) = world.resources.remove::<PresentationState>() else {
        return;
    };
    let (sim, registry, view, hotbar) = (
        world.resources.get::<SimulationState>(),
        world.resources.get::<RegistryState>(),
        world.resources.get::<ViewState>(),
        world.resources.get::<HotbarState>(),
    );
    let (Some(sim), Some(registry), Some(view), Some(hotbar)) = (sim, registry, view, hotbar)
    else {
        world.resources.insert(presentation);
        return;
    };
    let PresentationState {
        catalog,
        textures,
        hotbar_icons,
        hotbar_tex,
    } = &mut presentation;
    let mut ctx = RenderCtx::new(
        &sim.sim,
        sim.paused,
        &registry.registry,
        catalog,
        textures,
        view,
        hotbar,
        hotbar_icons,
        hotbar_tex,
    );
    ctx.draw_world(draw);
    let mut ui_batch = UiRenderBatch::new();
    ctx.draw_ui(&mut ui_batch);
    drop(ctx);
    world.resources.insert(presentation);
    world.resources.insert(UiBuffer2d {
        batch: Some(ui_batch),
    });
}
