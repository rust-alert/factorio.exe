//! Factorio 渲染与画面 Harness：V0 逻辑画面准备、V1 独立 CPU 参照、V2 wgpu 离屏提交/读回。

pub mod cases;
pub mod cpu;
pub mod gpu;
pub mod model;

pub use cases::{
    run_render_case, run_synthetic_cases, Artifacts, AssertionRecord, DiffStats, RenderCaseReport,
    TransformRecord, V0Summary, V1Summary, V2Summary,
};
pub use cpu::rasterize_cpu;
pub use gpu::GpuOffscreenRenderer;
pub use model::{
    DrawItem, FrameImage, GpuFrame, RenderError, RenderLayer, RenderScene, TextureResource,
    RENDER_REPORT_SCHEMA,
};
