//! JS / 测试共用的宿主门面。

use std::path::PathBuf;

use spark_types::Vec2;

use fa_game::{
    EmulateOptions, extract_content, run_emulate, unpack_content, validate_original_install,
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

/// JS 宿主。游戏窗口只能经 [`FactorioJsHost::emulate`] 拉起。
#[derive(Debug, Default)]
pub struct FactorioJsHost;

impl FactorioJsHost {
    /// 构造宿主。
    pub fn new() -> Self {
        Self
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

    /// 数据阶段后的原型总数（未 emulate 前为 0）。
    pub fn prototype_count(&self) -> u32 {
        0
    }

    /// 校验安装根（不启动窗口）。
    pub fn validate_path(&self, path: &str) -> Result<(), String> {
        validate_original_install(PathBuf::from(path).as_path())
    }

    /// 唯一启动：阻塞直至窗口关闭。
    pub fn emulate(&self, path: &str) -> Result<(), String> {
        run_emulate(EmulateOptions::new(path))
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

    /// 校验并复制 PNG。解码校验走 `spark-png`。
    pub fn extract(&self, path: &str, out: &str, only: &[String]) -> Result<String, String> {
        validate_original_install(PathBuf::from(path).as_path())?;
        extract_content(
            PathBuf::from(path).as_path(),
            PathBuf::from(out).as_path(),
            only,
        )
    }
}
