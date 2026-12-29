//! 桌面窗口边界：前台判定、失焦输入抑制与桌面会话诊断。
//!
//! 输入快照由 SparkleEngine 持有；由于锁定版本的事件循环不转发焦点事件，
//! 产品层在窗口会话中显式读取 OS 前台状态，并在失焦期间抑制输入、把失焦时
//! 仍按下的键/鼠标键保持到真实抬起，避免焦点切换留下卡住的按键状态。
//! 无窗口的 Headless 运行时不会插入 [`DesktopGate`]，语义不受本模块影响。

use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use spark_engine::{FrameReport, RuntimeHost2d};
use spark_input::{Key, MouseBtn};
use spark_renderer::{DrawList, FrameCtx, UiRenderBatch, WindowPump2d};

use crate::clock::ClockReport;

/// 桌面窗口会话标记；仅真实窗口入口插入。
#[derive(Debug, Default)]
pub struct DesktopGate;

/// 桌面诊断数据的共享句柄。
#[derive(Clone, Debug, Default)]
pub struct DesktopProbe(pub Arc<Mutex<DesktopReport>>);

impl DesktopProbe {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> DesktopReport {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn write_failure(&self, stage: &str, error: &str) {
        let mut report = self.0.lock().unwrap_or_else(|p| p.into_inner());
        report.status = "failed".into();
        report.stage = stage.into();
        report.error = Some(error.into());
    }

    /// 记录运行时显式上报的一帧规划结果；必须在每个墙钟帧调用（含零步帧）。
    pub fn record_clock(&self, report: &FrameReport) {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .record_clock(report);
    }
}

/// 桌面运行时泵：把每帧的 [`FrameReport`] 在运行时 `simulate` 之后交给桌面诊断。
///
/// 逻辑系统只在存在固定子步时执行，不能用来观察零步墙钟帧；这里直接读取
/// [`RuntimeHost2d::frame_loop`] 的 `last_report()`，让桌面报告与 Headless
/// 同样按墙钟帧累计运行时报告，不在产品侧自行补算时间。
pub struct ObservedDesktopHost {
    host: RuntimeHost2d,
    probe: DesktopProbe,
}

impl ObservedDesktopHost {
    pub fn new(host: RuntimeHost2d, probe: DesktopProbe) -> Self {
        Self { host, probe }
    }

    pub fn host(&self) -> &RuntimeHost2d {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut RuntimeHost2d {
        &mut self.host
    }
}

impl WindowPump2d for ObservedDesktopHost {
    fn simulate(&mut self, frame: &FrameCtx<'_>) {
        self.host.simulate(frame);
        let report = self.host.frame_loop().last_report();
        self.probe.record_clock(&report);
    }

    fn present_world(&mut self, draw: &mut DrawList) {
        self.host.present_world(draw);
    }

    fn present_ui(&mut self, ui: &mut UiRenderBatch) {
        self.host.present_ui(ui);
    }

    fn should_exit(&self) -> bool {
        self.host.should_exit()
    }

    fn cursor_visible(&self) -> bool {
        self.host.cursor_visible()
    }

    fn cursor_grab(&self) -> bool {
        self.host.cursor_grab()
    }
}

/// 一帧视口指标。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameViewport {
    pub w: f32,
    pub h: f32,
    pub dpi_scale: f32,
}

/// 视口变化记录（窗口尺寸、表面尺寸或 DPI 任一变化）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ViewportChange {
    pub frame: u64,
    pub w: f32,
    pub h: f32,
    pub dpi_scale: f32,
}

/// 桌面会话诊断报告（`factorio emulate --report` 写出）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesktopReport {
    pub schema: String,
    /// `completed` / `failed` / `running`。
    pub status: String,
    /// `validate` / `data_stage` / `desktop` / `completed`。
    pub stage: String,
    pub frames: u64,
    pub first_frame: Option<FrameViewport>,
    pub last_frame: Option<FrameViewport>,
    /// 最多保留 128 条视口变化；超出后仍累计 `size_change_count`。
    pub viewport_changes: Vec<ViewportChange>,
    pub size_change_count: u64,
    pub foreground_frames: u64,
    pub background_frames: u64,
    pub focus_gains: u64,
    pub focus_losses: u64,
    /// 实际被产品层消费的动作次数（失焦与失焦残留按住不计）。
    pub actions: BTreeMap<String, u64>,
    pub pan: PanReport,
    /// SparkleEngine 运行时整数纳秒时钟的显式规划累计报告。
    pub clock: ClockReport,
    pub error: Option<String>,
    #[serde(skip)]
    last_focus: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PanReport {
    pub active_frames: u64,
    pub start_x: Option<f32>,
    pub start_y: Option<f32>,
    pub end_x: Option<f32>,
    pub end_y: Option<f32>,
}

impl Default for DesktopReport {
    fn default() -> Self {
        Self {
            schema: "factorio.desktop.report/v1".into(),
            status: "running".into(),
            stage: "desktop".into(),
            frames: 0,
            first_frame: None,
            last_frame: None,
            viewport_changes: Vec::new(),
            size_change_count: 0,
            foreground_frames: 0,
            background_frames: 0,
            focus_gains: 0,
            focus_losses: 0,
            actions: BTreeMap::new(),
            pan: PanReport::default(),
            clock: ClockReport::default(),
            error: None,
            last_focus: None,
        }
    }
}

impl DesktopReport {
    pub fn failed(stage: &str, error: &str) -> Self {
        Self {
            status: "failed".into(),
            stage: stage.into(),
            error: Some(error.into()),
            ..Self::default()
        }
    }

    /// 记录一帧运行时时钟规划报告（同一墙钟帧多子步的重复观测由 `ClockReport` 去重）。
    pub fn record_clock(&mut self, report: &spark_engine::FrameReport) {
        self.clock.record(report);
    }

    /// 记录一帧。`focused` 是产品层前台判定结果；`actions` 是本帧实际动作。
    pub fn record_frame(
        &mut self,
        w: f32,
        h: f32,
        dpi_scale: f32,
        focused: bool,
        actions: &FrameActions,
        cam: (f32, f32),
    ) {
        let frame = self.frames;
        self.frames += 1;
        let current = FrameViewport { w, h, dpi_scale };
        if self.first_frame.is_none() {
            self.first_frame = Some(current.clone());
            self.viewport_changes.push(ViewportChange {
                frame,
                w,
                h,
                dpi_scale,
            });
            self.pan.start_x = Some(cam.0);
            self.pan.start_y = Some(cam.1);
        } else if self.last_frame.as_ref() != Some(&current) {
            self.size_change_count += 1;
            if self.viewport_changes.len() < 128 {
                self.viewport_changes.push(ViewportChange {
                    frame,
                    w,
                    h,
                    dpi_scale,
                });
            }
        }
        self.last_frame = Some(current);
        if focused {
            self.foreground_frames += 1;
            if self.last_was_background() {
                self.focus_gains += 1;
            }
        } else {
            self.background_frames += 1;
            if self.frames == 1 || self.last_was_foreground() {
                self.focus_losses += 1;
            }
        }
        self.last_focus = Some(focused);
        for (name, count) in actions.counts() {
            *self.actions.entry(name.to_string()).or_default() += count;
        }
        if actions.pan_x != 0.0 || actions.pan_y != 0.0 {
            self.pan.active_frames += 1;
        }
        self.pan.end_x = Some(cam.0);
        self.pan.end_y = Some(cam.1);
    }

    fn last_was_background(&self) -> bool {
        self.last_focus == Some(false)
    }

    fn last_was_foreground(&self) -> bool {
        self.last_focus == Some(true)
    }
}

/// 本帧已进入产品层的动作摘要，用于报告计数。
#[derive(Clone, Debug, Default)]
pub struct FrameActions {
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
    pub mouse_right_down: bool,
}

impl FrameActions {
    pub fn counts(&self) -> Vec<(&'static str, u64)> {
        let mut out = Vec::new();
        if self.pan_x != 0.0 || self.pan_y != 0.0 {
            out.push(("pan", 1));
        }
        if self.zoom_wheel.abs() > 1e-4 {
            out.push(("zoom", 1));
        }
        if self.select.is_some() {
            out.push(("select", 1));
        }
        if self.rotate {
            out.push(("rotate", 1));
        }
        if self.recenter {
            out.push(("recenter", 1));
        }
        if self.toggle_pause {
            out.push(("toggle_pause", 1));
        }
        if self.single_step {
            out.push(("single_step", 1));
        }
        if self.exit {
            out.push(("exit", 1));
        }
        if self.mouse_left_pressed {
            out.push(("mouse_left_pressed", 1));
        }
        if self.mouse_right_down {
            out.push(("mouse_right_down", 1));
        }
        out
    }
}

/// 窗口会话的前台/按键状态过滤器。
#[derive(Default)]
pub struct DesktopInputFilter {
    focused: Option<bool>,
    blocked_keys: HashSet<Key>,
    blocked_mouse: HashSet<MouseBtn>,
}

impl DesktopInputFilter {
    /// 每帧调用：更新前台状态；失焦时把仍按下的键/鼠标键登记为阻断，
    /// 直到真实抬起后才解除。返回本帧是否聚焦。
    pub fn update(&mut self, focused: bool, input: &spark_input::Input) -> bool {
        if !focused {
            if self.focused != Some(false) {
                for key in ALL_KEYS {
                    if input.key_down(key) || key_physically_down(key) {
                        self.blocked_keys.insert(key);
                    }
                }
                for button in ALL_MOUSE {
                    if input.mouse_down(button) || mouse_physically_down(button) {
                        self.blocked_mouse.insert(button);
                    }
                }
            }
            self.focused = Some(false);
            return false;
        }
        if self.focused == Some(false) {
            self.blocked_keys.retain(|key| key_physically_down(*key));
            self.blocked_mouse.retain(|button| mouse_physically_down(*button));
        }
        self.focused = Some(true);
        true
    }

    pub fn key_down(&self, input: &spark_input::Input, key: Key, focused: bool) -> bool {
        if !focused || self.blocked_keys.contains(&key) {
            return false;
        }
        input.key_down(key) && key_physically_down(key)
    }

    pub fn mouse_down(&self, input: &spark_input::Input, button: MouseBtn, focused: bool) -> bool {
        if !focused || self.blocked_mouse.contains(&button) {
            return false;
        }
        input.mouse_down(button) && mouse_physically_down(button)
    }

    pub fn is_key_blocked(&self, key: Key) -> bool {
        self.blocked_keys.contains(&key)
    }

    pub fn is_mouse_blocked(&self, button: MouseBtn) -> bool {
        self.blocked_mouse.contains(&button)
    }

    /// 最近一帧的前台判定（插入桌面过滤器前视为聚焦）。
    pub fn current_focus(&self) -> bool {
        self.focused.unwrap_or(true)
    }
}

const ALL_MOUSE: [MouseBtn; 3] = [MouseBtn::Left, MouseBtn::Right, MouseBtn::Middle];

const ALL_KEYS: [Key; 64] = [
    Key::Escape,
    Key::Enter,
    Key::Space,
    Key::Tab,
    Key::Backspace,
    Key::Delete,
    Key::Home,
    Key::End,
    Key::Left,
    Key::Right,
    Key::Up,
    Key::Down,
    Key::A,
    Key::B,
    Key::C,
    Key::D,
    Key::E,
    Key::F,
    Key::G,
    Key::H,
    Key::I,
    Key::J,
    Key::K,
    Key::L,
    Key::M,
    Key::N,
    Key::O,
    Key::P,
    Key::Q,
    Key::R,
    Key::S,
    Key::T,
    Key::U,
    Key::V,
    Key::W,
    Key::X,
    Key::Y,
    Key::Z,
    Key::Digit0,
    Key::Digit1,
    Key::Digit2,
    Key::Digit3,
    Key::Digit4,
    Key::Digit5,
    Key::Digit6,
    Key::Digit7,
    Key::Digit8,
    Key::Digit9,
    Key::F1,
    Key::F2,
    Key::F3,
    Key::F4,
    Key::F5,
    Key::F6,
    Key::F7,
    Key::F8,
    Key::F9,
    Key::F10,
    Key::F11,
    Key::F12,
    Key::LShift,
    Key::RShift,
    Key::LCtrl,
    Key::RCtrl,
];

/// 按键对应的 Windows 虚拟键码。
pub fn key_vk(key: Key) -> u16 {
    match key {
        Key::Escape => 0x1b,
        Key::Enter => 0x0d,
        Key::Space => 0x20,
        Key::Tab => 0x09,
        Key::Backspace => 0x08,
        Key::Delete => 0x2e,
        Key::Home => 0x24,
        Key::End => 0x23,
        Key::Left => 0x25,
        Key::Right => 0x27,
        Key::Up => 0x26,
        Key::Down => 0x28,
        Key::A => b'A' as u16,
        Key::B => b'B' as u16,
        Key::C => b'C' as u16,
        Key::D => b'D' as u16,
        Key::E => b'E' as u16,
        Key::F => b'F' as u16,
        Key::G => b'G' as u16,
        Key::H => b'H' as u16,
        Key::I => b'I' as u16,
        Key::J => b'J' as u16,
        Key::K => b'K' as u16,
        Key::L => b'L' as u16,
        Key::M => b'M' as u16,
        Key::N => b'N' as u16,
        Key::O => b'O' as u16,
        Key::P => b'P' as u16,
        Key::Q => b'Q' as u16,
        Key::R => b'R' as u16,
        Key::S => b'S' as u16,
        Key::T => b'T' as u16,
        Key::U => b'U' as u16,
        Key::V => b'V' as u16,
        Key::W => b'W' as u16,
        Key::X => b'X' as u16,
        Key::Y => b'Y' as u16,
        Key::Z => b'Z' as u16,
        Key::Digit0 => b'0' as u16,
        Key::Digit1 => b'1' as u16,
        Key::Digit2 => b'2' as u16,
        Key::Digit3 => b'3' as u16,
        Key::Digit4 => b'4' as u16,
        Key::Digit5 => b'5' as u16,
        Key::Digit6 => b'6' as u16,
        Key::Digit7 => b'7' as u16,
        Key::Digit8 => b'8' as u16,
        Key::Digit9 => b'9' as u16,
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7a,
        Key::F12 => 0x7b,
        Key::LShift => 0xa0,
        Key::RShift => 0xa1,
        Key::LCtrl => 0xa2,
        Key::RCtrl => 0xa3,
    }
}

fn mouse_vk(button: MouseBtn) -> i32 {
    match button {
        MouseBtn::Left => 0x01,
        MouseBtn::Right => 0x02,
        MouseBtn::Middle => 0x04,
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(hwnd: *mut c_void, pid: *mut u32) -> u32;
        fn GetAsyncKeyState(vk: i32) -> i16;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    pub fn is_foreground() -> bool {
        // SAFETY: 只调用无副作用的 Win32 查询；空句柄/零 PID 表示当前没有前台窗口。
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            pid != 0 && pid == GetCurrentProcessId()
        }
    }

    pub fn vk_down(vk: i32) -> bool {
        // SAFETY: GetAsyncKeyState 只读查询。
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }
}

#[cfg(not(windows))]
mod os {
    pub fn is_foreground() -> bool {
        true
    }

    pub fn vk_down(_vk: i32) -> bool {
        true
    }
}

/// 当前进程是否拥有 OS 前台窗口。
pub fn is_foreground() -> bool {
    os::is_foreground()
}

/// 物理按键当前是否按下（Windows `GetAsyncKeyState`），用于识别失焦期间丢失的抬起。
pub fn key_physically_down(key: Key) -> bool {
    os::vk_down(key_vk(key) as i32)
}

pub fn mouse_physically_down(button: MouseBtn) -> bool {
    os::vk_down(mouse_vk(button))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_actions_report_only_consumed_edges() {
        let actions = FrameActions {
            rotate: true,
            toggle_pause: true,
            ..FrameActions::default()
        };
        let mut report = DesktopReport::default();
        report.record_frame(1280.0, 720.0, 1.5, true, &actions, (1.0, 2.0));
        assert_eq!(report.frames, 1);
        assert_eq!(report.actions.get("rotate"), Some(&1));
        assert_eq!(report.actions.get("toggle_pause"), Some(&1));
        assert_eq!(report.focus_gains, 0);
        assert_eq!(report.focus_losses, 0);
    }

    #[test]
    fn report_counts_focus_transitions_and_view_changes() {
        let mut report = DesktopReport::default();
        let none = FrameActions::default();
        report.record_frame(1280.0, 720.0, 1.5, true, &none, (0.0, 0.0));
        report.record_frame(1280.0, 720.0, 1.5, false, &none, (0.0, 0.0));
        report.record_frame(1280.0, 720.0, 1.5, false, &none, (0.0, 0.0));
        report.record_frame(1000.0, 600.0, 2.0, true, &none, (0.0, 0.0));
        assert_eq!(report.foreground_frames, 2);
        assert_eq!(report.background_frames, 2);
        assert_eq!(report.focus_losses, 1);
        assert_eq!(report.focus_gains, 1);
        assert_eq!(report.size_change_count, 1);
        assert_eq!(report.viewport_changes.len(), 2);
    }
}