//! Factorio 游戏逻辑库。
//!
//! **禁止** `cargo run` / 独立 `main` 启动。产品入口是 npm CLI：
//!
//! ```text
//! factorio emulate --path <原版 Factorio 安装目录>
//! factorio unpack --path <安装根> --out <目录>
//! factorio extract --path <安装根> --out <目录>
//! ```

mod app;
mod assets;
mod capability;
mod capture;
mod clock;
mod desktop;
mod export;
mod install;
mod render;
mod session;
mod sim;
mod sprite;

use std::path::{Path, PathBuf};

use spark_engine::{FrameLoopConfig, RuntimeHost2d, run_runtime_with, run_window_2d};
use spark_renderer::WindowConfig;

pub use crate::app::{
    HotbarState, InputActions, InputEdgeState, LOGIC_HZ, LOGIC_STEP_SECONDS, MAX_SUBSTEPS,
    PlacementIntent, PlacementQueue, PresentationState, RegistryState, RenderCtx, SimulationState,
    SystemTrace, ViewState, create_runtime, create_runtime_with_probe,
};
pub use crate::capability::{
    CapabilityCatalog, CapabilityCounts, CapabilityRecord, CapabilityState, PlaceableItem,
};
pub use crate::capture::{
    PixelRect, RENDER_PACKET_SCHEMA, RenderPacket, RenderQuad, RenderTexQuad, RenderTexture,
    RenderText, prepare_render_frame,
};
pub use crate::clock::ClockReport;
pub use crate::desktop::{
    DesktopProbe, DesktopReport, FrameViewport, ObservedDesktopHost, PanReport, ViewportChange,
};
pub use crate::export::{extract_content, unpack_content};
pub use crate::install::{
    CODE_DATA_MISSING, CODE_FILE_MISSING, CODE_INFO_INVALID, CODE_NOT_DIRECTORY, CODE_NOT_FOUND,
    CODE_PATH_EMPTY, CODE_PLATFORM_BINARY_MISSING, CODE_VERSION_UNSUPPORTED, InstallCheckError,
    InstallInfo, PATH_FIELD_DOC, SUPPORTED_MAJOR_VERSION, err_out_inside_install, inspect_install,
    validate_original_install,
};
pub use crate::session::{DataStageSummary, SessionState, SessionStatus};
pub use crate::sim::{
    BeltItem, Dir, DrillData, Entity, FactorySim, InserterData, PlacementPlan, PlacementRejection,
    ResourceCell,
};

/// `factorio emulate --path` 的运行参数。
#[derive(Debug, Clone)]
pub struct EmulateOptions {
    /// 正版 Factorio 安装根目录（须含 `data/base` 与 `data/core`）。
    pub original_path: PathBuf,
    /// 可选桌面会话报告（`factorio.desktop.report/v1` JSON）。
    pub report_path: Option<PathBuf>,
}

impl EmulateOptions {
    pub fn new(original_path: impl Into<PathBuf>) -> Self {
        Self {
            original_path: original_path.into(),
            report_path: None,
        }
    }

    pub fn with_report(mut self, path: impl Into<PathBuf>) -> Self {
        self.report_path = Some(path.into());
        self
    }
}

fn write_report(path: &Option<PathBuf>, report: &DesktopReport) -> Result<(), String> {
    let Some(path) = path else {
        return Ok(());
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("DESKTOP_REPORT_WRITE_FAILED: {}: {e}", parent.display()))?;
        }
    }
    let json = serde_json::to_string_pretty(report)
        .map_err(|e| format!("DESKTOP_REPORT_ENCODE_FAILED: {e}"))?;
    std::fs::write(path, format!("{json}\n"))
        .map_err(|e| format!("DESKTOP_REPORT_WRITE_FAILED: {}: {e}", path.display()))
}

fn write_failed_report(path: &Option<PathBuf>, stage: &str, error: &str) {
    if path.is_none() {
        return;
    }
    let _ = write_report(path, &DesktopReport::failed(stage, error));
}

/// 启动模拟窗口（阻塞至关闭）。
pub fn run_emulate(opts: EmulateOptions) -> Result<(), String> {
    run_emulate_observed(opts, |_| {})
}

/// 启动模拟窗口，并在数据阶段完成后回调本次摘要。
///
/// 安装根只以参数形式传递，不写入任何进程全局环境变量。
pub fn run_emulate_observed(
    opts: EmulateOptions,
    mut on_data_stage: impl FnMut(&DataStageSummary),
) -> Result<(), String> {
    if let Err(err) = validate_original_install(&opts.original_path) {
        write_failed_report(&opts.report_path, "validate", &err);
        return Err(err);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init()
        .ok();

    tracing::info!("{}", install::emulate_banner(&opts.original_path));

    let registry = match fa_core::run_data_stage(&opts.original_path) {
        Ok(registry) => registry,
        Err(error) => {
            let message = error.to_string();
            write_failed_report(&opts.report_path, "data_stage", &message);
            return Err(message);
        }
    };
    let summary = DataStageSummary {
        prototypes: registry.total_count(),
        items: registry.count_type("item"),
        recipes: registry.count_type("recipe"),
        tiles: registry.count_type("tile"),
    };
    tracing::info!(
        total = summary.prototypes,
        items = summary.items,
        recipes = summary.recipes,
        tiles = summary.tiles,
        "原型注册表就绪"
    );
    on_data_stage(&summary);

    let probe = opts.report_path.as_ref().map(|_| DesktopProbe::new());
    let (runtime, capability) = create_runtime_with_probe(
        opts.original_path.clone(),
        registry,
        true,
        probe.clone(),
    );
    tracing::info!(
        supported = capability.counts.supported,
        unsupported = capability.counts.unsupported,
        invalid = capability.counts.invalid,
        placeable_candidates = capability.counts.placeable_candidates,
        total_prototypes = capability.counts.total_prototypes,
        "原型能力分级完成（supported 仅表示已通过本运行时预检与表现资源校验）"
    );

    let window = WindowConfig {
        title: "Factorio (Rust rewrite)".into(),
        width: 1280,
        height: 720,
        clear_color: [0.08, 0.09, 0.11, 1.0],
    };
    let loop_config = FrameLoopConfig::fixed_hz(LOGIC_HZ, MAX_SUBSTEPS);
    let run_result = match probe.clone() {
        Some(probe) => {
            let host = RuntimeHost2d::new(runtime.with_loop_config(loop_config.clone()), loop_config);
            run_window_2d(window, ObservedDesktopHost::new(host, probe)).map_err(|e| e.to_string())
        }
        None => run_runtime_with(window, runtime, loop_config).map_err(|e| e.to_string()),
    };

    let mut report = probe.as_ref().map(DesktopProbe::snapshot);
    let outcome = match run_result {
        Ok(()) => match &report {
            Some(report) if report.frames == 0 => {
                Err("DESKTOP_STARTUP_FAILED: 窗口未完成首帧（未创建窗口或 GPU 初始化失败）".into())
            }
            _ => Ok(()),
        },
        Err(error) => Err(error),
    };

    if let Some(report) = report.as_mut() {
        match &outcome {
            Ok(()) => {
                report.status = "completed".into();
                report.stage = "completed".into();
                report.error = None;
            }
            Err(error) => {
                report.status = "failed".into();
                report.stage = "desktop".into();
                report.error = Some(error.clone());
            }
        }
        if let Err(error) = write_report(&opts.report_path, report) {
            return Err(error);
        }
    }
    outcome
}

/// 校验路径是否为 Factorio 安装根。
pub fn validate_path(path: &Path) -> Result<(), String> {
    validate_original_install(path)
}
