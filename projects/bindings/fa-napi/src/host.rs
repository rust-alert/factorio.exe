//! JS / 测试共用的宿主门面。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use spark_types::Vec2;

use fa_game::{
    EmulateOptions, SessionState, extract_content, run_emulate_observed, unpack_content,
    validate_original_install,
};

#[derive(Debug, Clone, PartialEq, Eq)]
/// 宿主元信息。
pub struct HostInfo {
    /// 显示名。
    pub name: &'static str,
    /// crate 版本。
    pub version: &'static str,
    /// npm 元包名。
    pub npm_package: &'static str,
}

impl Default for HostInfo {
    fn default() -> Self {
        Self {
            name: "Factorio",
            version: env!("CARGO_PKG_VERSION"),
            npm_package: crate::NPM_PACKAGE_NAME,
        }
    }
}

/// 宿主会话状态视图（WAE / TS 侧与 Rust 读同一份状态）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionView {
    /// `idle` / `running` / `completed` / `failed`。
    pub status: &'static str,
    /// 本次（或最近一次）运行的安装根。
    pub install_root: Option<String>,
    /// 最近一次成功数据阶段的原型总数（未运行或失败时为 `None`）。
    pub prototypes: Option<u32>,
    /// `item` 原型数。
    pub items: Option<u32>,
    /// `recipe` 原型数。
    pub recipes: Option<u32>,
    /// `tile` 原型数。
    pub tiles: Option<u32>,
    /// 最近一次失败的错误文本。
    pub error: Option<String>,
}

/// JS 宿主。游戏窗口只能经 [`FactorioJsHost::emulate`] 拉起。
///
/// 每个宿主实例各自持有会话状态：两个宿主互不串值，第二次启动失败不会沿用
/// 上一次成功摘要。
#[derive(Debug, Clone, Default)]
pub struct FactorioJsHost {
    session: Arc<Mutex<SessionState>>,
}

impl FactorioJsHost {
    /// 构造宿主。
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_session(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.session
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 包信息。
    pub fn info(&self) -> HostInfo {
        HostInfo::default()
    }

    /// 烟雾测试：向量长度。
    pub fn vec2_length(&self, x: f64, y: f64) -> f64 {
        let v = Vec2::new(x as f32, y as f32);
        (v.x * v.x + v.y * v.y).sqrt() as f64
    }

    /// 最近一次成功会话的原型总数；未运行或最近一次失败时为 `None`。
    pub fn prototype_count(&self) -> Option<u32> {
        self.lock_session().prototype_count()
    }

    /// 当前会话状态视图。
    pub fn session_view(&self) -> SessionView {
        let s = self.lock_session();
        let summary = s.summary();
        SessionView {
            status: s.status_name(),
            install_root: s.install_root().map(|p| p.display().to_string()),
            prototypes: summary.map(|x| x.prototypes as u32),
            items: summary.map(|x| x.items as u32),
            recipes: summary.map(|x| x.recipes as u32),
            tiles: summary.map(|x| x.tiles as u32),
            error: s.error().map(|e| e.to_string()),
        }
    }

    /// 校验安装根（不启动窗口，不改变会话状态）。
    pub fn validate_path(&self, path: &str) -> Result<(), String> {
        validate_original_install(PathBuf::from(path).as_path())
    }

    /// 唯一启动：阻塞直至窗口关闭。
    ///
    /// 成功返回且窗口干净退出后，`session_view().status == "completed"`，
    /// `prototype_count()` 为本次数据阶段真实原型数；任何失败都会把状态置为
    /// `failed` 并清空计数。
    pub fn emulate(&self, path: &str) -> Result<(), String> {
        self.emulate_with_report(path, None)
    }

    /// 与 [`emulate`](Self::emulate) 相同，可选写出桌面会话报告。
    pub fn emulate_with_report(
        &self,
        path: &str,
        report_path: Option<&str>,
    ) -> Result<(), String> {
        let root = PathBuf::from(path);
        self.lock_session().begin(root.clone());

        let mut options = EmulateOptions::new(root);
        if let Some(report) = report_path {
            options = options.with_report(report);
        }
        let state = Arc::clone(&self.session);
        let outcome = run_emulate_observed(options, move |summary| {
            let mut s = state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            s.record_data_stage(*summary);
        });

        let mut s = self.lock_session();
        match &outcome {
            Ok(()) => {
                s.finish_ok();
            }
            Err(err) => s.fail(err.clone()),
        }
        outcome
    }

    /// 复制 PNG。`out` 必须在仓库和安装目录之外。
    pub fn unpack(&self, path: &str, out: &str, only: &[String]) -> Result<String, String> {
        validate_original_install(PathBuf::from(path).as_path())?;
        unpack_content(
            PathBuf::from(path).as_path(),
            PathBuf::from(out).as_path(),
            only,
        )
    }

    /// 产品级 Headless 用例（FA-H01–FA-H12）：返回 `factorio.headless.report/v1` JSON。
    ///
    /// 不启动窗口、不占用 GPU、不派生子进程；`install_root` 仅 FA-H01 可选提供真实安装根。
    pub fn headless(
        &self,
        case_id: &str,
        seed: u64,
        install_root: Option<&str>,
    ) -> Result<String, String> {
        let report =
            fa_headless::run_case(case_id, seed, install_root.map(PathBuf::from).as_deref());
        serde_json::to_string(&report).map_err(|e| format!("HEADLESS_REPORT_ENCODE: {e}"))
    }

    /// 校验并复制 PNG。解码校验走 `spark-png`。
    pub fn extract(&self, path: &str, out: &str, only: &[String]) -> Result<String, String> {
        validate_original_install(PathBuf::from(path).as_path())?;
        extract_content(
            PathBuf::from(path).as_path(),
            PathBuf::from(out).as_path(),
            only,
        )
    }

    /// 渲染验收用例（FA-R01–FA-R11）：写出基准/当前/差异/放大 PNG 与报告 JSON，返回报告 JSON。
    pub fn render(
        &self,
        case_id: &str,
        install_root: Option<&str>,
        out_dir: &str,
    ) -> Result<String, String> {
        let report = fa_render::run_render_case(
            case_id,
            install_root.map(PathBuf::from).as_deref(),
            PathBuf::from(out_dir).as_path(),
        )
        .map_err(|e| e.to_string())?;
        serde_json::to_string(&report).map_err(|e| format!("RENDER_REPORT_ENCODE: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_host_is_idle_without_count() {
        let host = FactorioJsHost::new();
        assert_eq!(host.prototype_count(), None);
        let view = host.session_view();
        assert_eq!(view.status, "idle");
        assert_eq!(view.prototypes, None);
        assert_eq!(view.install_root, None);
        assert_eq!(view.error, None);
    }

    #[test]
    fn invalid_install_fails_without_touching_other_hosts() {
        let a = FactorioJsHost::new();
        let b = FactorioJsHost::new();
        let err = a
            .emulate("Z:\\definitely-missing-factorio-install")
            .expect_err("不存在的路径必须失败");
        assert!(err.starts_with("INSTALL_"), "应带稳定错误码：{err}");
        let va = a.session_view();
        assert_eq!(va.status, "failed");
        assert_eq!(va.prototypes, None);
        assert!(va.error.unwrap().starts_with("INSTALL_"));

        let vb = b.session_view();
        assert_eq!(vb.status, "idle");
        assert_eq!(vb.prototypes, None);
        assert_eq!(vb.error, None);
    }

    #[test]
    fn validate_path_does_not_change_session() {
        let host = FactorioJsHost::new();
        assert!(host.validate_path("Z:\\nope").is_err());
        assert_eq!(host.session_view().status, "idle");
    }

    #[test]
    fn info_matches_npm_package() {
        let info = FactorioJsHost::new().info();
        assert_eq!(info.npm_package, "@game-gpt/factorio");
    }

    #[test]
    fn headless_runs_fa_h05_and_returns_json_report() {
        let json = FactorioJsHost::new()
            .headless("FA-H05", 105, None)
            .expect("headless report");
        let value: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
        assert_eq!(value["schema"], "factorio.headless.report/v1");
        assert_eq!(value["status"], "passed");
        assert_eq!(value["logical_steps"], 60);
        assert_eq!(value["windows_created"], 0);
    }
}
