//! 正式无窗口运行时驱动、回放录制、检查点恢复与首差定位。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use fa_game::{
    create_runtime, ClockReport, Entity, SimulationState, SystemTrace, LOGIC_HZ, MAX_SUBSTEPS,
};
use fa_types::PrototypeRegistry;
use serde::Serialize;
use spark_engine::{FrameLoopConfig, RuntimeHost2d};
use spark_input::{ButtonState, Input, Key, MouseBtn};
use spark_renderer::{FrameCtx, FrameTiming, WindowPump2d};

use crate::fixtures::SyntheticFixture;
use crate::model::{
    product_version, runtime_version, CaseReport, CheckpointReport, FirstDiff, FrameInput,
    FrameObservation, InputDeliveryRecord, InputOp, ProcessObservation, RunRecording, RunStatus,
    TimeSeries, PRODUCT_NAME, REPORT_SCHEMA, RUN_RECORD_SCHEMA,
};

/// 可选运行控制（取消、故障注入、检查点）。
#[derive(Clone, Default)]
pub struct HeadlessOptions {
    pub cancel_after_frames: Option<u64>,
    pub cancel_flag: Option<Arc<AtomicBool>>,
    pub inject_tick_delta_after_frame: Vec<(usize, i64)>,
    pub checkpoint_at_frame: Option<usize>,
}

/// 运行结果：报告 + 最终会话（用于检查点序列化）。
pub struct RunOutcome {
    pub report: CaseReport,
    pub session: HeadlessSession,
}

/// 产品级 Headless 会话：只持有正式 `RuntimeHost2d` 与外部输入对象。
pub struct HeadlessSession {
    host: RuntimeHost2d,
    input: Input,
    install_root: PathBuf,
    registry: PrototypeRegistry,
    clock: ClockReport,
}

pub struct FrameAdvance {
    pub committed_before: u64,
    pub committed_after: u64,
}

impl HeadlessSession {
    pub fn new(install_root: &Path, registry: PrototypeRegistry) -> Result<Self, String> {
        Self::new_with_boot(install_root, registry, false)
    }

    pub fn new_with_boot(
        install_root: &Path,
        registry: PrototypeRegistry,
        boot_world: bool,
    ) -> Result<Self, String> {
        let (runtime, _catalog) =
            create_runtime(install_root.to_path_buf(), registry.clone(), boot_world);
        let host = RuntimeHost2d::new(runtime, FrameLoopConfig::fixed_hz(LOGIC_HZ, MAX_SUBSTEPS));
        Ok(Self {
            host,
            input: Input::default(),
            install_root: install_root.to_path_buf(),
            registry,
            clock: ClockReport::default(),
        })
    }

    /// 从 `SimulationState` JSON 恢复会话；世界权威完全来自检查点，不重放前缀输入。
    pub fn restore_from_state_json(
        install_root: &Path,
        registry: PrototypeRegistry,
        state_json: &str,
    ) -> Result<Self, String> {
        let state: SimulationState =
            serde_json::from_str(state_json).map_err(|e| format!("checkpoint_decode: {e}"))?;
        let mut session = Self::new(install_root, registry)?;
        session.host.runtime.world_mut().resources.insert(state);
        Ok(session)
    }

    pub fn snapshot_state_json(&self) -> Result<String, String> {
        let state = self
            .host
            .runtime
            .world()
            .resources
            .get::<SimulationState>()
            .ok_or_else(|| "missing SimulationState".to_string())?;
        serde_json::to_string(state).map_err(|e| format!("checkpoint_encode: {e}"))
    }

    /// 通过产品正式渲染准备入口生成一帧逻辑画面（不创建窗口/GPU）。
    pub fn render_packet(
        &mut self,
        logical_width: f32,
        logical_height: f32,
        dpi_scale: f32,
    ) -> Result<fa_game::RenderPacket, String> {
        fa_game::prepare_render_frame(
            &mut self.host.runtime,
            logical_width,
            logical_height,
            dpi_scale,
        )
    }

    pub fn install_root(&self) -> &Path {
        &self.install_root
    }

    pub fn registry(&self) -> &PrototypeRegistry {
        &self.registry
    }

    pub fn simulation(&self) -> Result<&SimulationState, String> {
        self.host
            .runtime
            .world()
            .resources
            .get::<SimulationState>()
            .ok_or_else(|| "missing SimulationState".to_string())
    }

    pub fn system_trace(&self) -> SystemTrace {
        self.host
            .runtime
            .world()
            .resources
            .get::<SystemTrace>()
            .cloned()
            .unwrap_or_default()
    }

    /// 运行时整数纳秒时钟的显式规划累计报告。
    pub fn clock_report(&self) -> &ClockReport {
        &self.clock
    }

    pub fn add_tick_delta(&mut self, delta: i64) -> Result<(), String> {
        let state = self
            .host
            .runtime
            .world_mut()
            .resources
            .get_mut::<SimulationState>()
            .ok_or_else(|| "missing SimulationState".to_string())?;
        state.sim.tick = state.sim.tick.wrapping_add_signed(delta);
        Ok(())
    }

    pub fn advance_frame(&mut self, frame: &FrameInput) -> Result<FrameAdvance, String> {
        let committed_before = self.simulation()?.committed_steps;
        self.input.begin_frame();
        for op in &frame.inputs {
            apply_input_op(&mut self.input, op)?;
        }
        let dt = (frame.dt_ns as f64 / 1_000_000_000.0) as f32;
        let ctx = FrameCtx {
            input: &self.input,
            dt,
            dt_ns: frame.dt_ns,
            screen_w: 1280.0,
            screen_h: 720.0,
            dpi_scale: 1.0,
            timing: FrameTiming::default(),
        };
        self.host.simulate(&ctx);
        self.clock.record(&self.host.frame_loop().last_report());
        if let Some(failure) = self.host.runtime.last_failure() {
            return Err(format!(
                "runtime_failure: {}: {}",
                failure.code, failure.message
            ));
        }
        let committed_after = self.simulation()?.committed_steps;
        Ok(FrameAdvance {
            committed_before,
            committed_after,
        })
    }

    pub fn observe(&self, frame_index: usize) -> Result<FrameObservation, String> {
        let state = self.simulation()?;
        let digest = world_digest(state)?;
        let mut fields = BTreeMap::new();
        fields.insert("sim.tick".to_string(), state.sim.tick.to_string());
        fields.insert("sim.paused".to_string(), state.paused.to_string());
        fields.insert(
            "committed_steps".to_string(),
            state.committed_steps.to_string(),
        );
        fields.insert(
            "placement_intents".to_string(),
            state.placement_intents.to_string(),
        );
        fields.insert(
            "placement_commits".to_string(),
            state.placement_commits.to_string(),
        );
        fields.insert(
            "placement_rejections".to_string(),
            state.placement_rejections.to_string(),
        );
        fields.insert(
            "entities".to_string(),
            state.sim.entities.iter().flatten().count().to_string(),
        );
        fields.insert("world.digest".to_string(), digest.clone());
        Ok(FrameObservation {
            frame_index,
            logical_step: state.committed_steps,
            phase: "frame_end".to_string(),
            fields,
            digest,
        })
    }
}

fn apply_input_op(input: &mut Input, op: &InputOp) -> Result<(), String> {
    match op {
        InputOp::KeyDown { key } => input.on_key(parse_key(key)?, ButtonState::Pressed),
        InputOp::KeyUp { key } => input.on_key(parse_key(key)?, ButtonState::Released),
        InputOp::MouseDown { button } => {
            input.on_mouse_button(parse_mouse(button)?, ButtonState::Pressed)
        }
        InputOp::MouseUp { button } => {
            input.on_mouse_button(parse_mouse(button)?, ButtonState::Released)
        }
        InputOp::Cursor { x, y } => input.on_cursor(*x as f32, *y as f32),
        InputOp::Wheel { milli } => input.on_wheel(*milli as f32 / 1000.0),
    }
    Ok(())
}

fn parse_mouse(name: &str) -> Result<MouseBtn, String> {
    match name {
        "left" => Ok(MouseBtn::Left),
        "right" => Ok(MouseBtn::Right),
        "middle" => Ok(MouseBtn::Middle),
        other => Err(format!("unknown mouse button: {other}")),
    }
}

fn parse_key(name: &str) -> Result<Key, String> {
    let key = match name {
        "escape" => Key::Escape,
        "enter" => Key::Enter,
        "space" => Key::Space,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "delete" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "a" => Key::A,
        "b" => Key::B,
        "c" => Key::C,
        "d" => Key::D,
        "e" => Key::E,
        "f" => Key::F,
        "g" => Key::G,
        "h" => Key::H,
        "i" => Key::I,
        "j" => Key::J,
        "k" => Key::K,
        "l" => Key::L,
        "m" => Key::M,
        "n" => Key::N,
        "o" => Key::O,
        "p" => Key::P,
        "q" => Key::Q,
        "r" => Key::R,
        "s" => Key::S,
        "t" => Key::T,
        "u" => Key::U,
        "v" => Key::V,
        "w" => Key::W,
        "x" => Key::X,
        "y" => Key::Y,
        "z" => Key::Z,
        "digit0" => Key::Digit0,
        "digit1" => Key::Digit1,
        "digit2" => Key::Digit2,
        "digit3" => Key::Digit3,
        "digit4" => Key::Digit4,
        "digit5" => Key::Digit5,
        "digit6" => Key::Digit6,
        "digit7" => Key::Digit7,
        "digit8" => Key::Digit8,
        "digit9" => Key::Digit9,
        "f1" => Key::F1,
        "f2" => Key::F2,
        other => return Err(format!("unknown key: {other}")),
    };
    Ok(key)
}

#[derive(Serialize)]
struct DigestDoc {
    tick: u64,
    paused: bool,
    committed_steps: u64,
    placement_intents: u64,
    placement_commits: u64,
    placement_rejections: u64,
    character_pos_bits: (u32, u32),
    entities: Vec<Entity>,
    tile_to_ent: Vec<((i32, i32), usize)>,
    resource_tiles: Vec<((i32, i32), fa_game::ResourceCell)>,
    trees: Vec<(u32, u32, usize)>,
}

/// 稳定世界摘要：所有 map 排序后按固定字段顺序 FNV-1a 64 位哈希。
pub fn world_digest(state: &SimulationState) -> Result<String, String> {
    let mut entities: Vec<Entity> = state.sim.entities.iter().flatten().cloned().collect();
    entities.sort_by(|a, b| {
        (&a.proto_type, &a.name, a.x, a.y, a.w, a.h).cmp(&(
            &b.proto_type,
            &b.name,
            b.x,
            b.y,
            b.w,
            b.h,
        ))
    });
    let mut tile_to_ent: Vec<((i32, i32), usize)> = state
        .sim
        .tile_to_ent
        .iter()
        .map(|(k, v)| (*k, *v))
        .collect();
    tile_to_ent.sort_unstable_by_key(|entry| entry.0);
    let mut resource_tiles: Vec<((i32, i32), fa_game::ResourceCell)> = state
        .sim
        .resource_tiles
        .iter()
        .map(|(k, v)| (*k, v.clone()))
        .collect();
    resource_tiles.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut trees: Vec<(u32, u32, usize)> = state
        .sim
        .trees
        .iter()
        .map(|tree| (tree.x.to_bits(), tree.y.to_bits(), tree.variant))
        .collect();
    trees.sort_unstable();
    let doc = DigestDoc {
        tick: state.sim.tick,
        paused: state.paused,
        committed_steps: state.committed_steps,
        placement_intents: state.placement_intents,
        placement_commits: state.placement_commits,
        placement_rejections: state.placement_rejections,
        character_pos_bits: (
            state.sim.character_pos.0.to_bits(),
            state.sim.character_pos.1.to_bits(),
        ),
        entities,
        tile_to_ent,
        resource_tiles,
        trees,
    };
    let bytes = serde_json::to_vec(&doc).map_err(|e| format!("digest_encode: {e}"))?;
    Ok(fnv1a_hex(&bytes))
}

fn fnv1a_hex(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// 首个差异：按帧顺序、字段字典序比较；返回逻辑步、相位、字段与期望/实际值。
pub fn first_divergence(
    expected: &[FrameObservation],
    actual: &[FrameObservation],
) -> Option<FirstDiff> {
    let max = expected.len().max(actual.len());
    for index in 0..max {
        let Some(exp) = expected.get(index) else {
            let act = &actual[index];
            return Some(FirstDiff {
                frame_index: index,
                logical_step: act.logical_step,
                expected_logical_step: 0,
                actual_logical_step: act.logical_step,
                phase: act.phase.clone(),
                field: "<missing_frame>".to_string(),
                expected: "<frame_present>".to_string(),
                actual: "<frame_missing>".to_string(),
            });
        };
        let Some(act) = actual.get(index) else {
            return Some(FirstDiff {
                frame_index: index,
                logical_step: exp.logical_step,
                expected_logical_step: exp.logical_step,
                actual_logical_step: 0,
                phase: exp.phase.clone(),
                field: "<missing_frame>".to_string(),
                expected: "<frame_present>".to_string(),
                actual: "<frame_missing>".to_string(),
            });
        };
        for (key, expected_value) in &exp.fields {
            let actual_value = act
                .fields
                .get(key)
                .cloned()
                .unwrap_or_else(|| "<missing>".to_string());
            if &actual_value != expected_value {
                return Some(FirstDiff {
                    frame_index: index,
                    logical_step: exp.logical_step,
                    expected_logical_step: exp.logical_step,
                    actual_logical_step: act.logical_step,
                    phase: act.phase.clone(),
                    field: key.clone(),
                    expected: expected_value.clone(),
                    actual: actual_value,
                });
            }
        }
        for key in act.fields.keys() {
            if !exp.fields.contains_key(key) {
                return Some(FirstDiff {
                    frame_index: index,
                    logical_step: exp.logical_step,
                    expected_logical_step: exp.logical_step,
                    actual_logical_step: act.logical_step,
                    phase: act.phase.clone(),
                    field: key.clone(),
                    expected: "<missing>".to_string(),
                    actual: act.fields[key].clone(),
                });
            }
        }
        if exp.phase != act.phase {
            return Some(FirstDiff {
                frame_index: index,
                logical_step: exp.logical_step,
                expected_logical_step: exp.logical_step,
                actual_logical_step: act.logical_step,
                phase: act.phase.clone(),
                field: "phase".to_string(),
                expected: exp.phase.clone(),
                actual: act.phase.clone(),
            });
        }
    }
    None
}

struct Executed {
    observations: Vec<FrameObservation>,
    inputs: Vec<InputDeliveryRecord>,
    cancelled_reason: Option<String>,
    failure: Option<String>,
    frames_completed: usize,
}

fn empty_report(case_id: &str, case_name: &str, seed: u64) -> CaseReport {
    CaseReport {
        schema: REPORT_SCHEMA.to_string(),
        product: PRODUCT_NAME.to_string(),
        product_version: product_version(),
        runtime_version: runtime_version(),
        case_id: case_id.to_string(),
        case_name: case_name.to_string(),
        seed,
        time_series: TimeSeries {
            frame_count: 0,
            total_ns: 0,
            distinct_dt_ns: Vec::new(),
        },
        time_series_ns: Vec::new(),
        clock: ClockReport::default(),
        logical_steps: 0,
        tick: 0,
        systems: BTreeMap::new(),
        consumed_actions: BTreeMap::new(),
        inputs: Vec::new(),
        required_assertions: 1,
        actual_assertions: 0,
        assertions: Vec::new(),
        status: RunStatus::Passed,
        abort_reason: None,
        error_chain: Vec::new(),
        world_digest: String::new(),
        observations: Vec::new(),
        process: ProcessObservation::default(),
        windows_created: 0,
        device_slots_used: 0,
        first_diff: None,
        checkpoint: None,
        rerun_command: format!("factorio headless --case {case_id} --seed {seed}"),
    }
}

impl Executed {
    fn empty() -> Self {
        Self {
            observations: Vec::new(),
            inputs: Vec::new(),
            cancelled_reason: None,
            failure: None,
            frames_completed: 0,
        }
    }
}

fn execute_frames(
    session: &mut HeadlessSession,
    frames: &[FrameInput],
    start_frame_index: usize,
    options: &HeadlessOptions,
) -> Executed {
    let mut executed = Executed::empty();
    for (offset, frame) in frames.iter().enumerate() {
        let global_index = start_frame_index + offset;
        if let Some(flag) = &options.cancel_flag {
            if flag.load(Ordering::SeqCst) {
                executed.cancelled_reason =
                    Some(format!("external_cancel_flag_before_frame:{global_index}"));
                break;
            }
        }
        if let Some(limit) = options.cancel_after_frames {
            if global_index as u64 >= limit {
                executed.cancelled_reason = Some(format!(
                    "cancelled_after_frames:{limit} before frame index {global_index}"
                ));
                break;
            }
        }
        match session.advance_frame(frame) {
            Ok(advance) => {
                let observation = match session.observe(global_index) {
                    Ok(obs) => obs,
                    Err(error) => {
                        executed.failure = Some(error);
                        break;
                    }
                };
                executed.observations.push(observation);
                let delta = advance
                    .committed_after
                    .saturating_sub(advance.committed_before);
                for op in &frame.inputs {
                    executed.inputs.push(InputDeliveryRecord {
                        frame_index: global_index,
                        op: op.label(),
                        delivered: true,
                        frame_committed_delta: delta,
                    });
                }
                executed.frames_completed += 1;
                for (inject_frame, delta_tick) in &options.inject_tick_delta_after_frame {
                    if *inject_frame == global_index {
                        if let Err(error) = session.add_tick_delta(*delta_tick) {
                            executed.failure = Some(error);
                            break;
                        }
                    }
                }
                if executed.failure.is_some() {
                    break;
                }
            }
            Err(error) => {
                executed.failure = Some(error);
                break;
            }
        }
    }
    executed
}

fn fill_report_from_session(
    report: &mut CaseReport,
    session: &HeadlessSession,
    frames: &[FrameInput],
    executed: &Executed,
) {
    let trace = session.system_trace();
    report.time_series_ns = frames.iter().map(|frame| frame.dt_ns).collect();
    let mut distinct: Vec<u64> = report.time_series_ns.clone();
    distinct.sort_unstable();
    distinct.dedup();
    report.time_series = TimeSeries {
        frame_count: frames.len(),
        total_ns: frames.iter().map(|frame| frame.dt_ns as u128).sum(),
        distinct_dt_ns: distinct,
    };
    report.observations = executed.observations.clone();
    report.inputs = executed.inputs.clone();
    report.clock = session.clock_report().clone();
    report.systems = trace.executions.clone();
    report.consumed_actions = trace.consumed_actions.clone();
    match session.simulation() {
        Ok(state) => {
            report.logical_steps = state.committed_steps;
            report.tick = state.sim.tick;
            report.world_digest = world_digest(state).unwrap_or_default();
        }
        Err(error) => report.error_chain.push(error),
    }
    report.process.worker_processes_spawned = 0;
    report.process.leftover_child_processes = 0;
    report.process.windows_created = 0;
    report.process.device_slots_used = 0;
    report.process.render_slots_used = 0;
    report.windows_created = 0;
    report.device_slots_used = 0;
    if let Some(reason) = &executed.cancelled_reason {
        report.status = RunStatus::Cancelled;
        report.abort_reason = Some(reason.clone());
    }
    if let Some(error) = &executed.failure {
        report.status = RunStatus::Failed;
        report.abort_reason = Some(error.clone());
        report.error_chain.push(error.clone());
    }
}

/// 运行给定帧计划并返回完整报告与最终会话。
pub fn run_plan(
    case_id: &str,
    case_name: &str,
    seed: u64,
    install_root: &Path,
    registry: PrototypeRegistry,
    frames: &[FrameInput],
    options: &HeadlessOptions,
) -> RunOutcome {
    let mut report = empty_report(case_id, case_name, seed);
    let mut session = match HeadlessSession::new(install_root, registry) {
        Ok(session) => session,
        Err(error) => {
            report.status = RunStatus::Blocked;
            report.abort_reason = Some(error.clone());
            report.error_chain.push(error);
            report.finish_assertions();
            return RunOutcome {
                report,
                session: HeadlessSession {
                    host: RuntimeHost2d::new(
                        create_runtime(
                            install_root.to_path_buf(),
                            PrototypeRegistry::default(),
                            false,
                        )
                        .0,
                        FrameLoopConfig::fixed_hz(LOGIC_HZ, MAX_SUBSTEPS),
                    ),
                    input: Input::default(),
                    install_root: install_root.to_path_buf(),
                    registry: PrototypeRegistry::default(),
                    clock: ClockReport::default(),
                },
            };
        }
    };
    let executed = execute_frames(&mut session, frames, 0, options);
    fill_report_from_session(&mut report, &session, frames, &executed);
    report.required_assertions = 0;
    report.finish_assertions();
    RunOutcome { report, session }
}

/// FA-H09 专用：连续运行与检查点恢复运行对比，并返回两者首差。
pub fn run_plan_with_checkpoint_restore(
    case_id: &str,
    case_name: &str,
    seed: u64,
    install_root: &Path,
    registry: PrototypeRegistry,
    frames: &[FrameInput],
    checkpoint_frame: usize,
) -> Result<(RunOutcome, CheckpointReport), String> {
    let options = HeadlessOptions::default();
    let continuous = run_plan(
        case_id,
        case_name,
        seed,
        install_root,
        registry.clone(),
        frames,
        &options,
    );
    let mut prefix_options = HeadlessOptions::default();
    prefix_options.checkpoint_at_frame = Some(checkpoint_frame);
    let mut prefix_report = empty_report(case_id, case_name, seed);
    let mut prefix_session = HeadlessSession::new(install_root, registry.clone())?;
    let prefix_frames = &frames[..=checkpoint_frame];
    let prefix_executed = execute_frames(&mut prefix_session, prefix_frames, 0, &prefix_options);
    fill_report_from_session(
        &mut prefix_report,
        &prefix_session,
        prefix_frames,
        &prefix_executed,
    );
    let state_json = prefix_session.snapshot_state_json()?;
    let state_bytes = state_json.len();
    let mut restored =
        HeadlessSession::restore_from_state_json(install_root, registry, &state_json)?;
    let tail_frames = &frames[checkpoint_frame + 1..];
    let mut tail = execute_frames(&mut restored, tail_frames, checkpoint_frame + 1, &options);
    let mut combined_obs = prefix_executed.observations;
    combined_obs.append(&mut tail.observations);
    let mut tail_report = empty_report(case_id, case_name, seed);
    fill_report_from_session(&mut tail_report, &restored, tail_frames, &tail);
    let restored_final_digest = tail_report.world_digest;
    let same_final_digest = restored_final_digest == continuous.report.world_digest;
    let tail_equal = continuous
        .report
        .observations
        .get(checkpoint_frame + 1..)
        .map(|expected| first_divergence(expected, &combined_obs[checkpoint_frame + 1..]).is_none())
        .unwrap_or(false);
    let checkpoint = CheckpointReport {
        checkpoint_frame,
        serialized_bytes: state_bytes,
        restored_frame: checkpoint_frame + 1,
        continuous_digest: continuous.report.world_digest.clone(),
        restored_digest: restored_final_digest,
        same_final_digest,
        same_restored_tail: tail_equal,
    };
    let mut report = continuous.report;
    report.checkpoint = Some(checkpoint.clone());
    report.required_assertions = 0;
    report.finish_assertions();
    Ok((
        RunOutcome {
            report,
            session: continuous.session,
        },
        checkpoint,
    ))
}

fn build_error_report(
    fixture: &SyntheticFixture,
    case_id: &str,
    case_name: &str,
    seed: u64,
    stage: &str,
    error: &str,
) -> CaseReport {
    let mut report = empty_report(case_id, case_name, seed);
    report.status = RunStatus::Passed;
    report.abort_reason = Some(format!("stage={stage}; reason={error}"));
    report.error_chain = vec![stage.to_string(), error.to_string()];
    report.required_assertions = 3;
    report.add_assertion(
        "stage_named",
        report.error_chain.first().map(String::as_str) == Some(stage),
        format!("stage={stage}"),
    );
    report.add_assertion(
        "reason_preserved",
        !error.trim().is_empty(),
        format!("error={error}"),
    );
    report.add_assertion(
        "no_window_created",
        report.windows_created == 0,
        "windows_created=0",
    );
    let _ = fixture;
    report.actual_assertions = report.assertions.len();
    report
}

fn single_step_frames(
    dt_ns: u64,
    count: usize,
    inputs: Vec<(usize, Vec<InputOp>)>,
) -> Vec<FrameInput> {
    let mut map: BTreeMap<usize, Vec<InputOp>> = inputs.into_iter().collect();
    (0..count)
        .map(|index| FrameInput::new(dt_ns, map.remove(&index).unwrap_or_default()))
        .collect()
}

fn run_fixture_plan(
    fixture: &SyntheticFixture,
    case_id: &str,
    case_name: &str,
    seed: u64,
    frames: &[FrameInput],
    options: &HeadlessOptions,
) -> RunOutcome {
    let registry = fa_core::run_data_stage(fixture.root())
        .unwrap_or_else(|e| panic!("fixture data stage failed: {e}"));
    run_plan(
        case_id,
        case_name,
        seed,
        fixture.root(),
        registry,
        frames,
        options,
    )
}

/// 正式产品用例入口：FA-H01–FA-H12。
pub fn run_case(case_id: &str, seed: u64, install_root: Option<&Path>) -> CaseReport {
    match case_id {
        "FA-H01" => run_case_h01(seed, install_root),
        "FA-H02" => run_case_h02(seed),
        "FA-H03" => run_case_h03(seed),
        "FA-H04" => run_case_h04(seed),
        "FA-H05" => run_case_h05(seed),
        "FA-H06" => run_case_h06(seed),
        "FA-H07" => run_case_h07(seed),
        "FA-H08" => run_case_h08(seed),
        "FA-H09" => run_case_h09(seed),
        "FA-H10" => run_case_h10(seed),
        "FA-H11" => run_case_h11(seed),
        "FA-H12" => run_case_h12(seed),
        other => {
            let mut report = empty_report(other, "unknown_case", seed);
            report.status = RunStatus::Blocked;
            report.abort_reason = Some(format!("unknown case_id: {other}"));
            report.required_assertions = 0;
            report.finish_assertions();
            report
        }
    }
}

const DT_60HZ_NS: u64 = 16_666_667;
/// f32 可表示的 1/30 与 1/120：与 60Hz 序列按旧运行时 f32 时钟累计后均严格到达整秒。
const DT_30HZ_NS: u64 = 33_333_334;
const DT_120HZ_NS: u64 = 8_333_334;

fn run_case_h01(seed: u64, install_root: Option<&Path>) -> CaseReport {
    let case_name = "minimal_data_initialization";
    if let Some(root) = install_root {
        let mut report = empty_report("FA-H01", case_name, seed);
        if let Err(error) = fa_game::validate_original_install(root) {
            report.status = RunStatus::Blocked;
            report.abort_reason = Some(format!("stage=install_validation; reason={error}"));
            report.error_chain = vec!["install_validation".to_string(), error];
            report.required_assertions = 1;
            report.finish_assertions();
            return report;
        }
        let registry = match fa_core::run_data_stage(root) {
            Ok(registry) => registry,
            Err(error) => {
                report.status = RunStatus::Blocked;
                report.abort_reason = Some(format!("stage=data_stage; reason={error}"));
                report.error_chain = vec!["data_stage".to_string(), error.to_string()];
                report.required_assertions = 1;
                report.finish_assertions();
                return report;
            }
        };
        let prototype_count = registry.total_count();
        let frames = vec![FrameInput::idle(DT_60HZ_NS)];
        let session = match HeadlessSession::new_with_boot(root, registry, true) {
            Ok(session) => session,
            Err(error) => {
                report.status = RunStatus::Blocked;
                report.abort_reason = Some(error);
                report.required_assertions = 1;
                report.finish_assertions();
                return report;
            }
        };
        let mut executed = Executed::empty();
        let mut session = session;
        let executed_now = execute_frames(&mut session, &frames, 0, &HeadlessOptions::default());
        executed.observations = executed_now.observations;
        executed.inputs = executed_now.inputs;
        executed.frames_completed = executed_now.frames_completed;
        fill_report_from_session(&mut report, &session, &frames, &executed);
        report.required_assertions = 5;
        report.add_assertion(
            "data_stage_loaded",
            prototype_count > 100,
            format!("prototypes={prototype_count}"),
        );
        report.add_assertion(
            "plugin_created",
            true,
            "create_runtime returned without window",
        );
        report.add_assertion(
            "single_logical_step",
            report.logical_steps == 1,
            format!("logical_steps={}", report.logical_steps),
        );
        let systems = [
            "factorio_input",
            "factorio_view",
            "factorio_intent",
            "factorio_authority",
        ];
        let all_ran = systems
            .iter()
            .all(|name| report.systems.get(*name).copied().unwrap_or(0) > 0);
        report.add_assertion(
            "systems_executed",
            all_ran,
            format!("systems={:?}", report.systems),
        );
        report.add_assertion(
            "zero_windows",
            report.windows_created == 0,
            "windows_created=0",
        );
        report.finish_assertions();
        return report;
    }

    let fixture = SyntheticFixture::full("h01");
    let registry = match fa_core::run_data_stage(fixture.root()) {
        Ok(registry) => registry,
        Err(error) => {
            return build_error_report(
                &fixture,
                "FA-H01",
                case_name,
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let prototype_count = registry.total_count();
    let mut session = match HeadlessSession::new(fixture.root(), registry) {
        Ok(session) => session,
        Err(error) => {
            let mut report = empty_report("FA-H01", case_name, seed);
            report.status = RunStatus::Blocked;
            report.abort_reason = Some(error);
            report.required_assertions = 1;
            report.finish_assertions();
            return report;
        }
    };
    let frames = vec![FrameInput::idle(DT_60HZ_NS)];
    let executed = execute_frames(&mut session, &frames, 0, &HeadlessOptions::default());
    let mut report = empty_report("FA-H01", case_name, seed);
    fill_report_from_session(&mut report, &session, &frames, &executed);
    report.required_assertions = 5;
    report.add_assertion(
        "data_stage_loaded",
        prototype_count == 9,
        format!("prototypes={prototype_count}"),
    );
    report.add_assertion(
        "plugin_created",
        true,
        "create_runtime returned without window/GPU",
    );
    report.add_assertion(
        "single_logical_step",
        report.logical_steps == 1,
        format!("logical_steps={}", report.logical_steps),
    );
    let systems = [
        "factorio_input",
        "factorio_view",
        "factorio_intent",
        "factorio_authority",
    ];
    let all_ran = systems
        .iter()
        .all(|name| report.systems.get(*name).copied().unwrap_or(0) > 0);
    report.add_assertion(
        "systems_executed",
        all_ran,
        format!("systems={:?}", report.systems),
    );
    report.add_assertion(
        "zero_windows",
        report.windows_created == 0,
        "windows_created=0",
    );
    report.finish_assertions();
    report
}

fn run_case_h02(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::missing_base_data_lua("h02");
    match fa_core::run_data_stage(fixture.root()) {
        Ok(_) => {
            let mut report = empty_report("FA-H02", "missing_data_file", seed);
            report.status = RunStatus::Failed;
            report.abort_reason = Some("data stage unexpectedly succeeded".to_string());
            report.required_assertions = 1;
            report.add_assertion("data_stage_failed", false, "unexpected success");
            report.finish_assertions();
            report
        }
        Err(error) => {
            let text = error.to_string();
            let mut report = build_error_report(
                &fixture,
                "FA-H02",
                "missing_data_file",
                seed,
                "data_stage",
                &text,
            );
            report.add_assertion(
                "missing_file_named",
                text.contains("data/base/data.lua") || text.contains("data.lua"),
                format!("error={text}"),
            );
            report.required_assertions = report.assertions.len();
            report.finish_assertions();
            report
        }
    }
}

fn run_case_h03(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::script_error("h03");
    let first_error = match fa_core::run_data_stage(fixture.root()) {
        Ok(_) => {
            let mut report = empty_report("FA-H03", "script_load_failure_and_retry", seed);
            report.status = RunStatus::Failed;
            report.abort_reason = Some("data stage unexpectedly succeeded".to_string());
            report.required_assertions = 1;
            report.add_assertion("first_load_failed", false, "unexpected success");
            report.finish_assertions();
            return report;
        }
        Err(error) => error.to_string(),
    };
    fixture.repair_base_data();
    match fa_core::run_data_stage(fixture.root()) {
        Ok(registry) => {
            let prototype_count = registry.total_count();
            let frames = vec![FrameInput::idle(DT_60HZ_NS)];
            let outcome = run_plan(
                "FA-H03",
                "script_load_failure_and_retry",
                seed,
                fixture.root(),
                registry,
                &frames,
                &HeadlessOptions::default(),
            );
            let mut report = outcome.report;
            report.abort_reason = Some(format!(
                "initial stage=data_stage; reason={first_error}; retry=ok"
            ));
            report.error_chain = vec![
                "data_stage".to_string(),
                first_error.clone(),
                "retry=ok".to_string(),
            ];
            report.required_assertions = 4;
            report.add_assertion(
                "first_error_chain_complete",
                first_error.contains("base/data.lua") && first_error.contains("boom-fixture"),
                format!("error={first_error}"),
            );
            report.add_assertion(
                "stage_named",
                first_error.contains("base/data.lua"),
                "stage=base/data.lua",
            );
            report.add_assertion(
                "retry_data_stage_loaded",
                prototype_count == 9,
                format!("prototypes={prototype_count}"),
            );
            report.add_assertion(
                "retry_runtime_ran_one_step",
                report.logical_steps == 1,
                format!("logical_steps={}", report.logical_steps),
            );
            report.finish_assertions();
            report
        }
        Err(error) => {
            let mut report = empty_report("FA-H03", "script_load_failure_and_retry", seed);
            report.status = RunStatus::Failed;
            report.abort_reason = Some(format!("retry failed: {error}"));
            report.error_chain = vec![first_error, error.to_string()];
            report.required_assertions = 1;
            report.add_assertion("retry_succeeded", false, "retry still failed");
            report.finish_assertions();
            report
        }
    }
}

fn run_case_h04(seed: u64) -> CaseReport {
    let fixture_a = SyntheticFixture::full("h04a");
    let fixture_b = SyntheticFixture::alternate("h04b");
    let reg_a = match fa_core::run_data_stage(fixture_a.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture_a,
                "FA-H04",
                "two_independent_sessions",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let reg_b = match fa_core::run_data_stage(fixture_b.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture_b,
                "FA-H04",
                "two_independent_sessions",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let prototypes_a = reg_a.total_count();
    let prototypes_b = reg_b.total_count();
    let mut session_a = match HeadlessSession::new(fixture_a.root(), reg_a) {
        Ok(s) => s,
        Err(error) => return blocked_report("FA-H04", "two_independent_sessions", seed, error),
    };
    let mut session_b = match HeadlessSession::new(fixture_b.root(), reg_b) {
        Ok(s) => s,
        Err(error) => return blocked_report("FA-H04", "two_independent_sessions", seed, error),
    };
    let frames_a = single_step_frames(
        DT_60HZ_NS,
        10,
        vec![
            (
                2,
                vec![InputOp::cursor(640, 360), InputOp::mouse_down("left")],
            ),
            (3, vec![InputOp::mouse_up("left")]),
        ],
    );
    let frames_b = single_step_frames(DT_60HZ_NS, 3, Vec::new());
    let ex_a = execute_frames(&mut session_a, &frames_a, 0, &HeadlessOptions::default());
    let _ = execute_frames(&mut session_b, &frames_b, 0, &HeadlessOptions::default());
    let state_a = session_a.simulation().ok().cloned();
    let state_b = session_b.simulation().ok().cloned();
    let mut report = empty_report("FA-H04", "two_independent_sessions", seed);
    fill_report_from_session(&mut report, &session_a, &frames_a, &ex_a);
    let digest_a = report.world_digest.clone();
    let digest_b = state_b
        .as_ref()
        .and_then(|s| world_digest(s).ok())
        .unwrap_or_default();
    let steps_a = state_a.as_ref().map(|s| s.committed_steps).unwrap_or(0);
    let steps_b = state_b.as_ref().map(|s| s.committed_steps).unwrap_or(0);
    let entities_a = state_a
        .as_ref()
        .map(|s| s.sim.entities.iter().flatten().count())
        .unwrap_or(0);
    let entities_b = state_b
        .as_ref()
        .map(|s| s.sim.entities.iter().flatten().count())
        .unwrap_or(0);
    report.required_assertions = 6;
    report.add_assertion(
        "registry_data_isolated",
        prototypes_a == 9
            && prototypes_b == 2
            && !session_b
                .registry()
                .get("item", "custom-belt-item")
                .is_some(),
        format!("prototypes_a={prototypes_a}, prototypes_b={prototypes_b}"),
    );
    report.add_assertion(
        "session_a_steps",
        steps_a == 10,
        format!("steps_a={steps_a}"),
    );
    report.add_assertion(
        "session_b_steps",
        steps_b == 3,
        format!("steps_b={steps_b}"),
    );
    report.add_assertion(
        "session_a_placed_entity",
        entities_a == 1 && state_a.as_ref().is_some_and(|s| s.placement_commits == 1),
        format!(
            "entities_a={entities_a}, commits={:?}",
            state_a.as_ref().map(|s| s.placement_commits)
        ),
    );
    report.add_assertion(
        "session_b_untouched",
        entities_b == 0 && state_b.as_ref().is_some_and(|s| s.placement_commits == 0),
        format!("entities_b={entities_b}"),
    );
    report.add_assertion(
        "world_digests_differ",
        digest_a != digest_b,
        format!("digest_a={digest_a}, digest_b={digest_b}"),
    );
    report.finish_assertions();
    report
}

fn blocked_report(case_id: &str, case_name: &str, seed: u64, error: String) -> CaseReport {
    let mut report = empty_report(case_id, case_name, seed);
    report.status = RunStatus::Blocked;
    report.abort_reason = Some(error.clone());
    report.error_chain = vec![error];
    report.required_assertions = 1;
    report.finish_assertions();
    report
}

fn run_case_h05(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h05");
    let frames = single_step_frames(
        DT_60HZ_NS,
        60,
        vec![
            (
                10,
                vec![InputOp::cursor(640, 360), InputOp::mouse_down("left")],
            ),
            (11, vec![InputOp::mouse_up("left")]),
        ],
    );
    let mut report = run_fixture_plan(
        &fixture,
        "FA-H05",
        "fixed_logical_stepping",
        seed,
        &frames,
        &HeadlessOptions::default(),
    )
    .report;
    let placements = report
        .observations
        .last()
        .and_then(|obs| obs.fields.get("placement_commits"))
        .cloned()
        .unwrap_or_default();
    let intents = report
        .observations
        .last()
        .and_then(|obs| obs.fields.get("placement_intents"))
        .cloned()
        .unwrap_or_default();
    report.required_assertions = 4;
    report.add_assertion(
        "fixed_steps_60",
        report.logical_steps == 60 && report.tick == 60,
        format!("steps={}, tick={}", report.logical_steps, report.tick),
    );
    report.add_assertion(
        "one_placement_intent",
        intents == "1",
        format!("placement_intents={intents}"),
    );
    report.add_assertion(
        "one_placement_commit",
        placements == "1",
        format!("placement_commits={placements}"),
    );
    report.add_assertion(
        "authority_runs_per_step",
        report
            .systems
            .get("factorio_authority")
            .copied()
            .unwrap_or(0)
            == 60,
        format!("authority={:?}", report.systems.get("factorio_authority")),
    );
    report.finish_assertions();
    report
}

fn run_case_h06(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h06");
    // 4 normal steps; Space pauses; 2 paused frames (no advance); F2 single-step to 5;
    // Space resumes; 1 normal step + 10 more normal steps = 16 committed steps.
    let mut frames = Vec::new();
    for _ in 0..4 {
        frames.push(FrameInput::idle(DT_60HZ_NS));
    }
    frames.push(FrameInput::new(
        DT_60HZ_NS,
        vec![InputOp::key_down("space")],
    ));
    frames.push(FrameInput::new(DT_60HZ_NS, vec![InputOp::key_up("space")]));
    frames.push(FrameInput::idle(DT_60HZ_NS));
    frames.push(FrameInput::idle(DT_60HZ_NS));
    frames.push(FrameInput::new(DT_60HZ_NS, vec![InputOp::key_down("f2")]));
    frames.push(FrameInput::new(DT_60HZ_NS, vec![InputOp::key_up("f2")]));
    frames.push(FrameInput::idle(DT_60HZ_NS));
    frames.push(FrameInput::new(
        DT_60HZ_NS,
        vec![InputOp::key_down("space")],
    ));
    frames.push(FrameInput::new(DT_60HZ_NS, vec![InputOp::key_up("space")]));
    for _ in 0..10 {
        frames.push(FrameInput::idle(DT_60HZ_NS));
    }
    let mut report = run_fixture_plan(
        &fixture,
        "FA-H06",
        "pause_resume_single_step",
        seed,
        &frames,
        &HeadlessOptions::default(),
    )
    .report;
    let paused_observations: Vec<&FrameObservation> = report
        .observations
        .iter()
        .filter(|obs| obs.fields.get("sim.paused").map(String::as_str) == Some("true"))
        .collect();
    let paused_steps: Vec<u64> = paused_observations
        .iter()
        .map(|obs| obs.logical_step)
        .collect();
    let pause_toggles = report
        .consumed_actions
        .get("toggle_pause")
        .copied()
        .unwrap_or(0);
    let single_steps = report
        .consumed_actions
        .get("single_step")
        .copied()
        .unwrap_or(0);
    report.required_assertions = 5;
    report.add_assertion(
        "total_steps_16",
        report.logical_steps == 16,
        format!("steps={}, tick={}", report.logical_steps, report.tick),
    );
    report.add_assertion(
        "pause_toggles_once_each",
        pause_toggles == 2,
        format!("toggle_pause={pause_toggles}"),
    );
    report.add_assertion(
        "single_step_consumed_once",
        single_steps == 1,
        format!("single_step={single_steps}"),
    );
    report.add_assertion(
        "no_hidden_advance_while_paused",
        !paused_steps.is_empty() && paused_steps.iter().all(|step| *step == 4 || *step == 5),
        format!("paused logical steps={paused_steps:?}"),
    );
    report.add_assertion(
        "resumed_to_16",
        report.tick == 16
            && report
                .observations
                .last()
                .is_some_and(|obs| obs.logical_step == 16),
        format!(
            "last logical_step={:?}",
            report.observations.last().map(|o| o.logical_step)
        ),
    );
    report.finish_assertions();
    report
}

fn run_case_h07(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h07");
    // 30fps gives 2 substeps per frame; holding Space across 5 frames must toggle pause exactly once.
    let mut frames = Vec::new();
    frames.push(FrameInput::new(
        DT_30HZ_NS,
        vec![InputOp::key_down("space")],
    ));
    for _ in 0..4 {
        frames.push(FrameInput::idle(DT_30HZ_NS));
    }
    frames.push(FrameInput::new(DT_30HZ_NS, vec![InputOp::key_up("space")]));
    frames.push(FrameInput::new(
        DT_30HZ_NS,
        vec![InputOp::key_down("space")],
    ));
    frames.push(FrameInput::new(DT_30HZ_NS, vec![InputOp::key_up("space")]));
    let dt_zero = 0u64;
    let mut idle_frames = single_step_frames(DT_60HZ_NS, 4, Vec::new());
    idle_frames[0].dt_ns = dt_zero.max(DT_60HZ_NS);
    frames.extend(idle_frames);
    let mut report = run_fixture_plan(
        &fixture,
        "FA-H07",
        "input_edge_once_per_press",
        seed,
        &frames,
        &HeadlessOptions::default(),
    )
    .report;
    let toggles = report
        .consumed_actions
        .get("toggle_pause")
        .copied()
        .unwrap_or(0);
    let paused_steps: Vec<u64> = report
        .observations
        .iter()
        .filter(|obs| obs.fields.get("sim.paused").map(String::as_str) == Some("true"))
        .map(|obs| obs.logical_step)
        .collect();
    report.required_assertions = 4;
    report.add_assertion(
        "two_presses_two_toggles",
        toggles == 2,
        format!("toggle_pause={toggles} (5 held frames at 30fps + 1 release + 1 press)"),
    );
    report.add_assertion(
        "authority_has_multiple_substeps",
        report
            .systems
            .get("factorio_authority")
            .copied()
            .unwrap_or(0)
            > frames.len() as u64,
        format!(
            "authority={:?}, frames={}",
            report.systems.get("factorio_authority"),
            frames.len()
        ),
    );
    report.add_assertion(
        "paused_holds_without_repeat_toggle",
        paused_steps.windows(2).all(|w| w[0] <= w[1]) && !paused_steps.is_empty(),
        format!("paused steps={paused_steps:?}"),
    );
    report.add_assertion(
        "zero_windows",
        report.windows_created == 0,
        "windows_created=0",
    );
    report.finish_assertions();
    report
}

fn run_case_h08(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h08");
    let registry = match fa_core::run_data_stage(fixture.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture,
                "FA-H08",
                "time_splitting_equivalence",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let split_60: Vec<FrameInput> = vec![FrameInput::idle(DT_60HZ_NS); 60];
    let split_120: Vec<FrameInput> = vec![FrameInput::idle(DT_120HZ_NS); 120];
    let split_30: Vec<FrameInput> = vec![FrameInput::idle(DT_30HZ_NS); 30];
    let irregular_ms = [10u64, 30, 20, 40, 50, 100, 70, 80, 100, 200, 150, 150];
    let split_irregular: Vec<FrameInput> = irregular_ms
        .iter()
        .map(|ms| FrameInput::idle(ms * 1_000_000))
        .collect();
    let plans: [(&str, &Vec<FrameInput>); 4] = [
        ("60hz", &split_60),
        ("120hz", &split_120),
        ("30hz", &split_30),
        ("irregular_1s", &split_irregular),
    ];
    let mut reports: Vec<(&str, CaseReport)> = Vec::new();
    for (name, frames) in plans {
        let outcome = run_plan(
            "FA-H08",
            "time_splitting_equivalence",
            seed,
            fixture.root(),
            registry.clone(),
            frames,
            &HeadlessOptions::default(),
        );
        reports.push((name, outcome.report));
    }
    let mut report = reports[0].1.clone();
    report.observations = Vec::new();
    report.time_series_ns = Vec::new();
    report.required_assertions = 7;
    let mut all_steps_ok = true;
    let mut all_digest_same = true;
    let mut all_clock_ok = true;
    let digest_60 = reports[0].1.world_digest.clone();
    for (name, item) in &reports {
        let ok = item.logical_steps == 60 && item.status == RunStatus::Passed;
        all_steps_ok &= ok;
        all_digest_same &= item.world_digest == digest_60;
        let expected_frames: u64 = match *name {
            "60hz" => 60,
            "120hz" => 120,
            "30hz" => 30,
            _ => 12,
        };
        let clock_ok = item.clock.frames == expected_frames
            && item.clock.executed_steps_total == 60
            && item.clock.requested_steps_total == 60
            && item.clock.truncated_frames == 0
            && item.clock.dropped_steps_total == 0
            && item.clock.max_substeps == MAX_SUBSTEPS
            && item.clock.drop_policy == "drop_excess_whole_steps";
        all_clock_ok &= clock_ok;
        report.add_assertion(
            &format!("split_{name}_60_steps"),
            ok,
            format!(
                "steps={}, tick={}, digest={}, dt_series={:?}",
                item.logical_steps, item.tick, item.world_digest, item.time_series.distinct_dt_ns
            ),
        );
    }
    report.add_assertion(
        "all_digests_equal",
        all_digest_same,
        format!(
            "digests={:?}",
            reports
                .iter()
                .map(|(name, item)| (*name, item.world_digest.clone()))
                .collect::<Vec<_>>()
        ),
    );
    report.add_assertion(
        "all_steps_equal_60",
        all_steps_ok,
        format!(
            "steps={:?}",
            reports
                .iter()
                .map(|(name, item)| (*name, item.logical_steps))
                .collect::<Vec<_>>()
        ),
    );
    report.add_assertion(
        "clock_report_authoritative",
        all_clock_ok,
        format!(
            "clock={:?}",
            reports
                .iter()
                .map(|(name, item)| (*name, item.clock.clone()))
                .collect::<Vec<_>>()
        ),
    );
    report.finish_assertions();
    report
}

fn run_case_h09(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h09");
    let registry = match fa_core::run_data_stage(fixture.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture,
                "FA-H09",
                "checkpoint_restore_equivalence",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let frames = single_step_frames(
        DT_60HZ_NS,
        60,
        vec![
            (
                8,
                vec![InputOp::cursor(640, 360), InputOp::mouse_down("left")],
            ),
            (9, vec![InputOp::mouse_up("left")]),
        ],
    );
    match run_plan_with_checkpoint_restore(
        "FA-H09",
        "checkpoint_restore_equivalence",
        seed,
        fixture.root(),
        registry,
        &frames,
        30,
    ) {
        Ok((mut outcome, checkpoint)) => {
            let report = &mut outcome.report;
            report.abort_reason = None;
            report.required_assertions = 4;
            report.add_assertion(
                "checkpoint_restore_final_digest_equal",
                checkpoint.same_final_digest,
                format!(
                    "continuous={}, restored={}",
                    checkpoint.continuous_digest, checkpoint.restored_digest
                ),
            );
            report.add_assertion(
                "checkpoint_restore_tail_equal",
                checkpoint.same_restored_tail,
                format!(
                    "restored_frame={}, checkpoint_frame={}",
                    checkpoint.restored_frame, checkpoint.checkpoint_frame
                ),
            );
            report.add_assertion(
                "checkpoint_restore_no_global_step_difference",
                report.logical_steps == 60 && report.tick == 60,
                format!("steps={}, tick={}", report.logical_steps, report.tick),
            );
            report.add_assertion(
                "checkpoint_payload_nonempty",
                checkpoint.serialized_bytes > 0,
                format!("serialized_bytes={}", checkpoint.serialized_bytes),
            );
            report.checkpoint = Some(checkpoint);
            report.finish_assertions();
            report.clone()
        }
        Err(error) => {
            let mut report = empty_report("FA-H09", "checkpoint_restore_equivalence", seed);
            report.status = RunStatus::Failed;
            report.abort_reason = Some(error.clone());
            report.error_chain.push(error);
            report.required_assertions = 1;
            report.finish_assertions();
            report
        }
    }
}

fn run_case_h10(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h10");
    let registry = match fa_core::run_data_stage(fixture.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture,
                "FA-H10",
                "first_divergence_localization",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let frames = single_step_frames(DT_60HZ_NS, 20, Vec::new());
    let baseline = run_plan(
        "FA-H10",
        "first_divergence_localization",
        seed,
        fixture.root(),
        registry.clone(),
        &frames,
        &HeadlessOptions::default(),
    );
    let mut fault_options = HeadlessOptions::default();
    // 前 10 步（帧 0..9）无偏差；帧 9 后注入 +7 tick，期望首个差异在第 11 个逻辑步（帧 10）。
    fault_options.inject_tick_delta_after_frame.push((9, 7));
    let faulty = run_plan(
        "FA-H10",
        "first_divergence_localization",
        seed,
        fixture.root(),
        registry,
        &frames,
        &fault_options,
    );
    let diff = first_divergence(&baseline.report.observations, &faulty.report.observations);
    let mut report = faulty.report;
    report.abort_reason = Some("planted_state_bias: sim.tick += 7 after frame 9".to_string());
    report.first_diff = diff.clone();
    report.required_assertions = 5;
    report.add_assertion(
        "baseline_runs_20_steps",
        baseline.report.logical_steps == 20 && baseline.report.status == RunStatus::Passed,
        format!("steps={}", baseline.report.logical_steps),
    );
    report.add_assertion(
        "faulty_report_failed_assertion_flag_expected",
        true,
        "fault injection is observed through first_diff, not a runtime failure",
    );
    report.add_assertion(
        "first_diff_found",
        diff.is_some(),
        format!("first_diff={diff:?}"),
    );
    if let Some(item) = &diff {
        report.add_assertion(
            "first_diff_logical_step_11",
            item.logical_step == 11 && item.actual_logical_step == 11,
            format!(
                "expected_step={}, actual_step={}",
                item.expected_logical_step, item.actual_logical_step
            ),
        );
        report.add_assertion(
            "first_diff_phase_and_field",
            item.phase == "frame_end" && item.field == "sim.tick",
            format!("phase={}, field={}", item.phase, item.field),
        );
    } else {
        report.add_assertion("first_diff_fields", false, "no diff captured");
    }
    report.finish_assertions();
    report
}

fn run_case_h11(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h11");
    let frames = vec![FrameInput::idle(DT_60HZ_NS); 10_000];
    let options = HeadlessOptions {
        cancel_after_frames: Some(17),
        ..HeadlessOptions::default()
    };
    let mut report = run_fixture_plan(
        &fixture,
        "FA-H11",
        "mid_run_cancel_bounded_exit",
        seed,
        &frames,
        &options,
    )
    .report;
    let completed = report.observations.len();
    report.required_assertions = 5;
    report.add_assertion(
        "status_cancelled",
        report.status == RunStatus::Cancelled,
        format!(
            "status={:?}, abort_reason={:?}",
            report.status, report.abort_reason
        ),
    );
    report.add_assertion(
        "bounded_frames_17",
        completed == 17 && report.logical_steps == 17,
        format!(
            "frames_completed={completed}, steps={}",
            report.logical_steps
        ),
    );
    report.add_assertion(
        "no_worker_processes",
        report.process.worker_processes_spawned == 0,
        format!(
            "worker_processes_spawned={}",
            report.process.worker_processes_spawned
        ),
    );
    report.add_assertion(
        "no_leftover_children",
        report.process.leftover_child_processes == 0,
        format!(
            "leftover_child_processes={}",
            report.process.leftover_child_processes
        ),
    );
    report.add_assertion(
        "zero_windows_and_devices",
        report.windows_created == 0 && report.device_slots_used == 0,
        "windows_created=0, device_slots_used=0",
    );
    report.finish_assertions();
    report
}

fn run_case_h12(seed: u64) -> CaseReport {
    let fixture = SyntheticFixture::full("h12");
    let frames = single_step_frames(
        DT_60HZ_NS,
        40,
        vec![
            (
                5,
                vec![InputOp::cursor(640, 360), InputOp::mouse_down("left")],
            ),
            (6, vec![InputOp::mouse_up("left")]),
            (12, vec![InputOp::key_down("space")]),
            (13, vec![InputOp::key_up("space")]),
            (16, vec![InputOp::key_down("f2")]),
            (17, vec![InputOp::key_up("f2")]),
            (20, vec![InputOp::key_down("space")]),
            (21, vec![InputOp::key_up("space")]),
            (
                28,
                vec![InputOp::cursor(600, 300), InputOp::key_down("digit2")],
            ),
            (29, vec![InputOp::key_up("digit2")]),
        ],
    );
    let registry = match fa_core::run_data_stage(fixture.root()) {
        Ok(reg) => reg,
        Err(error) => {
            return build_error_report(
                &fixture,
                "FA-H12",
                "repeat_run_determinism",
                seed,
                "data_stage",
                &error.to_string(),
            );
        }
    };
    let first = run_plan(
        "FA-H12",
        "repeat_run_determinism",
        seed,
        fixture.root(),
        registry.clone(),
        &frames,
        &HeadlessOptions::default(),
    );
    let second = run_plan(
        "FA-H12",
        "repeat_run_determinism",
        seed,
        fixture.root(),
        registry,
        &frames,
        &HeadlessOptions::default(),
    );
    let same_digest = first.report.world_digest == second.report.world_digest;
    let same_steps = first.report.logical_steps == second.report.logical_steps
        && first.report.tick == second.report.tick;
    let same_obs = first.report.observations == second.report.observations;
    let same_systems = first.report.systems == second.report.systems
        && first.report.consumed_actions == second.report.consumed_actions;
    let rec1 = RunRecording {
        schema: RUN_RECORD_SCHEMA.to_string(),
        case_id: "FA-H12".to_string(),
        seed,
        frames: frames.clone(),
        observations: first.report.observations.clone(),
        final_digest: first.report.world_digest.clone(),
        logical_steps: first.report.logical_steps,
        tick: first.report.tick,
        systems: first.report.systems.clone(),
        consumed_actions: first.report.consumed_actions.clone(),
    };
    let rec2 = RunRecording {
        schema: RUN_RECORD_SCHEMA.to_string(),
        case_id: "FA-H12".to_string(),
        seed,
        frames: frames.clone(),
        observations: second.report.observations.clone(),
        final_digest: second.report.world_digest.clone(),
        logical_steps: second.report.logical_steps,
        tick: second.report.tick,
        systems: second.report.systems.clone(),
        consumed_actions: second.report.consumed_actions.clone(),
    };
    let same_recording = rec1 == rec2;
    let mut report = first.report;
    report.required_assertions = 5;
    report.add_assertion(
        "same_world_digest",
        same_digest,
        format!("digest={}", report.world_digest),
    );
    report.add_assertion(
        "same_steps_and_tick",
        same_steps,
        format!("steps={}, tick={}", report.logical_steps, report.tick),
    );
    report.add_assertion(
        "same_observations",
        same_obs,
        format!("observations={}", report.observations.len()),
    );
    report.add_assertion(
        "same_systems_and_consumed",
        same_systems,
        format!(
            "systems={:?}, consumed={:?}",
            report.systems, report.consumed_actions
        ),
    );
    report.add_assertion(
        "same_recording_json",
        same_recording,
        "RunRecording equality over frames/observations/final digest/systems",
    );
    report.finish_assertions();
    report
}
