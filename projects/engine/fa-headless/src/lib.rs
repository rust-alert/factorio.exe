//! Factorio 产品级 Headless 驱动、可回放录制与首差定位。
//!
//! 只经 `fa-game` 的正式无窗口运行时入口驱动；不另造模拟器、不创建窗口/GPU/子进程。

pub mod fixtures;
pub mod model;
pub mod runner;

pub use model::{
    product_version, runtime_version, AssertionRecord, CaseReport, CheckpointReport, FirstDiff,
    FrameInput, FrameObservation, InputOp, RunRecording, RunStatus, TimeSeries, PRODUCT_NAME,
    REPORT_SCHEMA, RUN_RECORD_SCHEMA,
};
pub use runner::{
    first_divergence, run_case, run_plan, run_plan_with_checkpoint_restore, HeadlessOptions,
    HeadlessSession, RunOutcome,
};
