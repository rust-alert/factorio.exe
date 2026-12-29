//! Headless 报告、回放录制与首差比较的数据模型。

use std::collections::BTreeMap;

use fa_game::ClockReport;
use serde::{Deserialize, Serialize};

pub const REPORT_SCHEMA: &str = "factorio.headless.report/v1";
pub const RUN_RECORD_SCHEMA: &str = "factorio.headless.recording/v1";
pub const PRODUCT_NAME: &str = "factorio";
/// 锁定升级后的 SparkleEngine 精确修订；与 Cargo.lock 中 git rev 一致。
pub const SPARK_ENGINE_REV: &str = "9f804f21805fcca45ee494f0c3ca503b65e7ef2a";

pub fn product_version() -> String {
    format!("fa-game@{}", env!("CARGO_PKG_VERSION"))
}

pub fn runtime_version() -> String {
    format!("spark-engine@{SPARK_ENGINE_REV}")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Passed,
    Failed,
    Blocked,
    Cancelled,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputOp {
    KeyDown { key: String },
    KeyUp { key: String },
    MouseDown { button: String },
    MouseUp { button: String },
    Cursor { x: i32, y: i32 },
    Wheel { milli: i32 },
}

impl InputOp {
    pub fn key_down(key: &str) -> Self {
        Self::KeyDown {
            key: key.to_string(),
        }
    }

    pub fn key_up(key: &str) -> Self {
        Self::KeyUp {
            key: key.to_string(),
        }
    }

    pub fn mouse_down(button: &str) -> Self {
        Self::MouseDown {
            button: button.to_string(),
        }
    }

    pub fn mouse_up(button: &str) -> Self {
        Self::MouseUp {
            button: button.to_string(),
        }
    }

    pub fn cursor(x: i32, y: i32) -> Self {
        Self::Cursor { x, y }
    }

    pub fn wheel(milli: i32) -> Self {
        Self::Wheel { milli }
    }

    pub fn label(&self) -> String {
        match self {
            Self::KeyDown { key } => format!("key_down:{key}"),
            Self::KeyUp { key } => format!("key_up:{key}"),
            Self::MouseDown { button } => format!("mouse_down:{button}"),
            Self::MouseUp { button } => format!("mouse_up:{button}"),
            Self::Cursor { x, y } => format!("cursor:{x},{y}"),
            Self::Wheel { milli } => format!("wheel:{milli}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameInput {
    pub dt_ns: u64,
    #[serde(default)]
    pub inputs: Vec<InputOp>,
}

impl FrameInput {
    pub fn new(dt_ns: u64, inputs: Vec<InputOp>) -> Self {
        Self { dt_ns, inputs }
    }

    pub fn idle(dt_ns: u64) -> Self {
        Self {
            dt_ns,
            inputs: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrameObservation {
    pub frame_index: usize,
    pub logical_step: u64,
    pub phase: String,
    pub fields: BTreeMap<String, String>,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirstDiff {
    pub frame_index: usize,
    pub logical_step: u64,
    pub expected_logical_step: u64,
    pub actual_logical_step: u64,
    pub phase: String,
    pub field: String,
    pub expected: String,
    pub actual: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputDeliveryRecord {
    pub frame_index: usize,
    pub op: String,
    pub delivered: bool,
    pub frame_committed_delta: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssertionRecord {
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessObservation {
    pub worker_processes_spawned: u64,
    pub leftover_child_processes: u64,
    pub windows_created: u64,
    pub device_slots_used: u64,
    pub render_slots_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckpointReport {
    pub checkpoint_frame: usize,
    pub serialized_bytes: usize,
    pub restored_frame: usize,
    pub continuous_digest: String,
    pub restored_digest: String,
    pub same_final_digest: bool,
    pub same_restored_tail: bool,
}

/// 可独立回放的运行录制（输入 + 逐帧观察）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecording {
    pub schema: String,
    pub case_id: String,
    pub seed: u64,
    pub frames: Vec<FrameInput>,
    pub observations: Vec<FrameObservation>,
    pub final_digest: String,
    pub logical_steps: u64,
    pub tick: u64,
    pub systems: BTreeMap<String, u64>,
    pub consumed_actions: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeSeries {
    pub frame_count: usize,
    pub total_ns: u128,
    pub distinct_dt_ns: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaseReport {
    pub schema: String,
    pub product: String,
    pub product_version: String,
    pub runtime_version: String,
    pub case_id: String,
    pub case_name: String,
    pub seed: u64,
    pub time_series: TimeSeries,
    pub time_series_ns: Vec<u64>,
    /// SparkleEngine 运行时整数纳秒时钟的显式规划累计报告。
    #[serde(default)]
    pub clock: ClockReport,
    pub logical_steps: u64,
    pub tick: u64,
    pub systems: BTreeMap<String, u64>,
    pub consumed_actions: BTreeMap<String, u64>,
    pub inputs: Vec<InputDeliveryRecord>,
    pub required_assertions: usize,
    pub actual_assertions: usize,
    pub assertions: Vec<AssertionRecord>,
    pub status: RunStatus,
    pub abort_reason: Option<String>,
    pub error_chain: Vec<String>,
    pub world_digest: String,
    pub observations: Vec<FrameObservation>,
    pub process: ProcessObservation,
    pub windows_created: u64,
    pub device_slots_used: u64,
    pub first_diff: Option<FirstDiff>,
    pub checkpoint: Option<CheckpointReport>,
    pub rerun_command: String,
}

impl CaseReport {
    pub fn add_assertion(&mut self, name: &str, passed: bool, detail: impl Into<String>) {
        self.assertions.push(AssertionRecord {
            name: name.to_string(),
            passed,
            detail: detail.into(),
        });
    }

    pub fn finish_assertions(&mut self) {
        self.actual_assertions = self.assertions.len();
        if self.status == RunStatus::Passed && self.assertions.iter().any(|item| !item.passed) {
            self.status = RunStatus::Failed;
            if self.abort_reason.is_none() {
                self.abort_reason = Some("assertion_failed".to_string());
            }
        }
    }
}
