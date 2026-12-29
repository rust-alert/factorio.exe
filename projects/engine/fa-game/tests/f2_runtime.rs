use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use fa_game::{
    LOGIC_STEP_SECONDS, MAX_SUBSTEPS, PresentationState, RegistryState, SimulationState,
    create_runtime,
};
use spark_engine::{FrameLoopConfig, RuntimeHost2d, UiBuffer2d};
use spark_input::{ButtonState, Input, Key, MouseBtn};
use spark_renderer::{DrawList, FrameCtx, UiRenderBatch, WindowPump2d};
use spark_types::Color;

mod support;

fn new_host(name: &str) -> (RuntimeHost2d, std::path::PathBuf) {
    let root = support::fixture_root(name);
    let registry = support::synthetic_registry(&root);
    let (runtime, _) = create_runtime(root.clone(), registry, false);
    let host = RuntimeHost2d::new(
        runtime,
        FrameLoopConfig::fixed(LOGIC_STEP_SECONDS, MAX_SUBSTEPS),
    );
    (host, root)
}

fn simulate(host: &mut RuntimeHost2d, dt: f32, input: &Input) {
    let frame = FrameCtx {
        input,
        dt,
        screen_w: 1280.0,
        screen_h: 720.0,
        dpi_scale: 1.0,
        timing: Default::default(),
    };
    host.simulate(&frame);
}

fn state(host: &RuntimeHost2d) -> &SimulationState {
    host.runtime
        .world()
        .resources
        .get::<SimulationState>()
        .expect("simulation state")
}

fn run_seconds(host: &mut RuntimeHost2d, frames: &[f32]) {
    let input = Input::default();
    for dt in frames {
        simulate(host, *dt, &input);
    }
}

#[test]
fn fixed_step_contract_holds_for_60_120_30_and_irregular_nanosecond_frames() {
    {
        let (mut host, _) = new_host("f2-60fps");
        run_seconds(&mut host, &vec![1.0 / 60.0; 60]);
        assert_eq!(state(&host).committed_steps, 60);
        assert_eq!(state(&host).sim.tick, 60);
    }
    {
        let (mut host, _) = new_host("f2-120fps");
        run_seconds(&mut host, &vec![1.0 / 120.0; 120]);
        assert_eq!(state(&host).committed_steps, 60);
        assert_eq!(state(&host).sim.tick, 60);
    }
    {
        let (mut host, _) = new_host("f2-30fps");
        run_seconds(&mut host, &vec![1.0 / 30.0; 30]);
        assert_eq!(state(&host).committed_steps, 60);
        assert_eq!(state(&host).sim.tick, 60);
    }
    {
        let (mut host, _) = new_host("f2-irregular");
        // 整数纳秒帧切分，合计 1_000_000_000ns；由运行时固定步而非游戏内累加器推进。
        let ns = [
            10_000_000u64,
            30_000_000,
            20_000_000,
            40_000_000,
            50_000_000,
            100_000_000,
            70_000_000,
            80_000_000,
            100_000_000,
            200_000_000,
            150_000_000,
            150_000_000,
        ];
        let frames: Vec<f32> = ns.iter().map(|n| *n as f32 / 1e9).collect();
        run_seconds(&mut host, &frames);
        assert_eq!(state(&host).committed_steps, 60);
        assert_eq!(state(&host).sim.tick, 60);
    }
}

#[test]
fn zero_step_frame_does_not_commit_or_advance_world() {
    let (mut host, _) = new_host("f2-zero-step");
    let input = Input::default();
    simulate(&mut host, 0.001, &input);
    assert_eq!(state(&host).committed_steps, 0);
    assert_eq!(state(&host).sim.tick, 0);

    simulate(&mut host, 1.0 / 60.0, &input);
    assert!(state(&host).committed_steps >= 1);
}

#[test]
fn pause_toggle_edge_is_consumed_once_across_substeps_and_pause_freezes_ticks() {
    let (mut host, _) = new_host("f2-pause");
    let mut input = Input::default();

    input.begin_frame();
    input.on_key(Key::Space, ButtonState::Pressed);
    // 30fps 一帧会被固定步运行时拆成 2 个子步；按下沿只能翻转一次。
    simulate(&mut host, 1.0 / 30.0, &input);
    assert!(state(&host).paused);
    assert_eq!(state(&host).committed_steps, 0);
    assert_eq!(state(&host).sim.tick, 0);

    // 长按不重复翻转。
    for _ in 0..10 {
        input.begin_frame();
        simulate(&mut host, 1.0 / 60.0, &input);
    }
    assert!(state(&host).paused);
    assert_eq!(state(&host).sim.tick, 0);

    input.begin_frame();
    input.on_key(Key::Space, ButtonState::Released);
    simulate(&mut host, 1.0 / 60.0, &input);
    assert!(state(&host).paused);

    input.begin_frame();
    input.on_key(Key::Space, ButtonState::Pressed);
    simulate(&mut host, 1.0 / 60.0, &input);
    assert!(!state(&host).paused);
    // 恢复的这一子步只解除暂停，不把同一步算成已推进。
    assert_eq!(state(&host).committed_steps, 0);

    input.begin_frame();
    input.on_key(Key::Space, ButtonState::Released);
    for _ in 0..60 {
        input.begin_frame();
        simulate(&mut host, 1.0 / 60.0, &input);
    }
    assert_eq!(state(&host).committed_steps, 60);
    assert_eq!(state(&host).sim.tick, 60);
}

#[test]
fn short_press_within_one_frame_is_consumed_once_across_substeps() {
    let (mut host, _) = new_host("f2-short-press");
    let mut input = Input::default();
    input.begin_frame();
    input.on_key(Key::Space, ButtonState::Pressed);
    input.on_key(Key::Space, ButtonState::Released);
    // 同一帧内按下并抬起且被拆成两个固定子步：翻转暂停只能发生一次。
    simulate(&mut host, 1.0 / 30.0, &input);
    assert!(state(&host).paused);
    assert_eq!(state(&host).committed_steps, 0);

    input.begin_frame();
    simulate(&mut host, 1.0 / 60.0, &input);
    assert!(state(&host).paused, "下一帧不得重复消费同一按下沿");
}

#[test]
fn placement_input_becomes_intent_and_commits_once_in_fixed_phase() {
    let (mut host, _) = new_host("f2-placement");
    let mut input = Input::default();
    input.on_cursor(640.0, 360.0);

    // 选中第二个 supported 物品（自定义命名插入器），验证快捷栏来自能力目录。
    input.begin_frame();
    input.on_key(Key::Digit2, ButtonState::Pressed);
    simulate(&mut host, 1.0 / 60.0, &input);
    let hotbar = host
        .runtime
        .world()
        .resources
        .get::<fa_game::HotbarState>()
        .expect("hotbar");
    assert_eq!(hotbar.selected, 1);
    assert_eq!(hotbar.items[1].entity, "custom-inserter");

    // 30fps 两子步的同一鼠标按下快照只生成一个放置意图。
    input.begin_frame();
    input.on_key(Key::Digit2, ButtonState::Released);
    input.on_mouse_button(MouseBtn::Left, ButtonState::Pressed);
    simulate(&mut host, 1.0 / 30.0, &input);
    assert_eq!(state(&host).placement_intents, 1);
    assert_eq!(state(&host).placement_commits, 1);
    assert_eq!(state(&host).placement_rejections, 0);
    assert_eq!(state(&host).sim.entities.len(), 1);
    let idx = *state(&host)
        .sim
        .tile_to_ent
        .get(&(3, 1))
        .expect("placement committed at cursor tile");
    let ent = state(&host).sim.entities[idx].as_ref().expect("entity");
    assert_eq!(ent.name, "custom-inserter");
    assert_eq!(ent.proto_type, "inserter");
}

fn digest(host: &RuntimeHost2d) -> u64 {
    let sim = &state(host).sim;
    let mut h = DefaultHasher::new();
    sim.tick.hash(&mut h);
    state(host).committed_steps.hash(&mut h);
    state(host).paused.hash(&mut h);
    sim.entities.len().hash(&mut h);
    sim.character_pos.0.to_bits().hash(&mut h);
    sim.character_pos.1.to_bits().hash(&mut h);
    let mut tiles: Vec<((i32, i32), usize)> =
        sim.tile_to_ent.iter().map(|(k, v)| (*k, *v)).collect();
    tiles.sort_unstable();
    tiles.hash(&mut h);
    let mut resources: Vec<((i32, i32), String, u32)> = sim
        .resource_tiles
        .iter()
        .map(|(k, v)| (*k, v.name.clone(), v.amount))
        .collect();
    resources.sort_unstable();
    resources.hash(&mut h);
    for ent in sim.entities.iter().flatten() {
        ent.name.hash(&mut h);
        ent.x.hash(&mut h);
        ent.y.hash(&mut h);
        ent.dir.key().hash(&mut h);
        ent.belt_items.len().hash(&mut h);
    }
    h.finish()
}

#[test]
fn render_prepare_reads_same_logical_version_and_never_advances_simulation() {
    let (mut host, _) = new_host("f2-render-read");
    run_seconds(&mut host, &vec![1.0 / 60.0; 3]);
    let before = digest(&host);
    let tick_before = state(&host).sim.tick;
    let steps_before = state(&host).committed_steps;

    for round in 0..100 {
        let mut draw = DrawList::new(Color::rgb(0.0, 0.0, 0.0));
        host.present_world(&mut draw);
        if round == 0 {
            assert!(
                host.runtime
                    .world()
                    .resources
                    .get::<UiBuffer2d>()
                    .and_then(|buffer| buffer.batch.as_ref())
                    .is_some(),
                "present_world must prepare the UI batch from the same logical version"
            );
        }
        let mut ui = UiRenderBatch::new();
        host.present_ui(&mut ui);
    }

    assert_eq!(digest(&host), before);
    assert_eq!(state(&host).sim.tick, tick_before);
    assert_eq!(state(&host).committed_steps, steps_before);
    assert!(
        host.runtime
            .world()
            .resources
            .get::<PresentationState>()
            .is_some(),
        "render cache must be restored after read-only render"
    );
    assert!(
        host.runtime
            .world()
            .resources
            .get::<RegistryState>()
            .is_some()
    );
}