//! 安装根校验。
//!
//! JS 启动器（`scripts/install-check.mjs`）与本模块共用同一套判定条件与错误码：
//!
//! - 路径非空、存在且为目录；
//! - `data/core`、`data/base` 均存在，且各有 `data.lua` 与合法 `info.json`；
//! - `data/base/info.json` 的主版本为 2（当前支持的 Factorio 系列）；
//! - Windows 上还必须有 `bin/x64/factorio.exe`。
//!
//! 两端测试用同一组夹具场景核对错误码，避免再出现“JS 拒绝、Rust 放行”。

use std::path::{Path, PathBuf};

/// `--path` 字段说明（短）。
pub const PATH_FIELD_DOC: &str = "Factorio 安装根目录（须含 data/base 与 data/core）";

/// 当前支持的 Factorio 主版本。
pub const SUPPORTED_MAJOR_VERSION: u32 = 2;

/// 稳定错误码。JS 侧 `install-check.mjs` 必须与这里逐项一致。
pub const CODE_PATH_EMPTY: &str = "INSTALL_PATH_EMPTY";
pub const CODE_NOT_FOUND: &str = "INSTALL_NOT_FOUND";
pub const CODE_NOT_DIRECTORY: &str = "INSTALL_NOT_DIRECTORY";
pub const CODE_DATA_MISSING: &str = "INSTALL_DATA_MISSING";
pub const CODE_FILE_MISSING: &str = "INSTALL_FILE_MISSING";
pub const CODE_INFO_INVALID: &str = "INSTALL_INFO_INVALID";
pub const CODE_VERSION_UNSUPPORTED: &str = "INSTALL_VERSION_UNSUPPORTED";
pub const CODE_PLATFORM_BINARY_MISSING: &str = "INSTALL_PLATFORM_BINARY_MISSING";

/// 安装校验失败：带稳定错误码、目标路径与可读说明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallCheckError {
    /// 稳定错误码（`INSTALL_*`）。
    pub code: &'static str,
    /// 被检查的路径（已规范为绝对路径文本）。
    pub path: String,
    /// 人类可读说明。
    pub detail: String,
}

impl InstallCheckError {
    fn new(code: &'static str, path: &Path, detail: impl Into<String>) -> Self {
        Self {
            code,
            path: path.display().to_string(),
            detail: detail.into(),
        }
    }
}

impl std::fmt::Display for InstallCheckError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}：{}（{}）", self.code, self.detail, self.path)
    }
}

impl std::error::Error for InstallCheckError {}

/// 通过校验的安装信息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallInfo {
    /// 规范化后的安装根。
    pub root: PathBuf,
    /// `data/base/info.json` 的版本（如 `2.1.28`）。
    pub version: String,
}

/// 判定路径是否完整、受支持的 Factorio 安装根。
pub fn inspect_install(path: &Path) -> Result<InstallInfo, InstallCheckError> {
    let shown = path.display().to_string();
    if shown.trim().is_empty() {
        return Err(InstallCheckError::new(
            CODE_PATH_EMPTY,
            path,
            "安装路径为空",
        ));
    }
    if !path.exists() {
        return Err(InstallCheckError::new(
            CODE_NOT_FOUND,
            path,
            "路径不存在",
        ));
    }
    if !path.is_dir() {
        return Err(InstallCheckError::new(
            CODE_NOT_DIRECTORY,
            path,
            "路径不是目录，须指向 Factorio 安装根",
        ));
    }
    let data = path.join("data");
    if !data.is_dir() {
        return Err(InstallCheckError::new(
            CODE_DATA_MISSING,
            path,
            "未找到 data/，须指向含 data/base 与 data/core 的安装根",
        ));
    }
    for mod_name in ["core", "base"] {
        let mod_root = data.join(mod_name);
        if !mod_root.is_dir() {
            return Err(InstallCheckError::new(
                CODE_DATA_MISSING,
                path,
                format!("未找到 data/{mod_name}/，安装不完整"),
            ));
        }
        for file in ["data.lua", "info.json"] {
            if !mod_root.join(file).is_file() {
                return Err(InstallCheckError::new(
                    CODE_FILE_MISSING,
                    path,
                    format!("未找到 data/{mod_name}/{file}"),
                ));
            }
        }
    }

    let version = read_base_version(&data.join("base").join("info.json")).map_err(|detail| {
        InstallCheckError::new(CODE_INFO_INVALID, path, detail)
    })?;
    let major = version
        .split('.')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    if major != SUPPORTED_MAJOR_VERSION {
        return Err(InstallCheckError::new(
            CODE_VERSION_UNSUPPORTED,
            path,
            format!(
                "不支持的 Factorio 版本 {version}（仅支持 {SUPPORTED_MAJOR_VERSION}.x）"
            ),
        ));
    }

    if cfg!(windows) {
        let exe = path.join("bin").join("x64").join("factorio.exe");
        if !exe.is_file() {
            return Err(InstallCheckError::new(
                CODE_PLATFORM_BINARY_MISSING,
                path,
                "未找到 bin/x64/factorio.exe",
            ));
        }
    }

    let root = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    Ok(InstallInfo { root, version })
}

fn read_base_version(info_path: &Path) -> Result<String, String> {
    let text = std::fs::read_to_string(info_path)
        .map_err(|e| format!("读取 data/base/info.json 失败：{e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("解析 data/base/info.json 失败：{e}"))?;
    value
        .get("version")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .ok_or_else(|| "data/base/info.json 缺少字符串字段 version".to_string())
}

/// 校验 `--path` 是否指向完整、受支持的 Factorio 安装根。
///
/// 失败文本以稳定错误码开头，便于宿主与 CLI 统一呈现。
pub fn validate_original_install(path: &Path) -> Result<(), String> {
    inspect_install(path).map(|_| ()).map_err(|e| e.to_string())
}

/// `emulate` 启动日志。
pub fn emulate_banner(path: &Path) -> String {
    format!("factorio emulate：安装根已确认 {}", path.display())
}

/// `--out` 落在仓库或安装根内时的错误。
pub fn err_out_inside_install() -> String {
    "导出目录不能位于本仓库或 Factorio 安装目录内。".into()
}

/// 缺少必需文件时的通用提示文本（保留给调用方拼接）。
#[allow(dead_code)]
pub fn err_missing(kind: &str) -> String {
    format!("缺少 {kind}。无法确认安装 data 可读。")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    struct TempInstall {
        root: PathBuf,
    }

    impl TempInstall {
        fn new(tag: &str) -> Self {
            let seq = SEQ.fetch_add(1, Ordering::SeqCst);
            let root = std::env::temp_dir().join(format!(
                "fa-install-check-{}-{}-{seq}",
                std::process::id(),
                tag
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
        fn valid(tag: &str, version: &str) -> Self {
            let t = Self::new(tag);
            t.write("data/core/info.json", r#"{"name":"core","version":"2.0.0"}"#);
            t.write("data/core/data.lua", "");
            t.write("data/base/data.lua", "");
            t.write(
                "data/base/info.json",
                &format!(r#"{{"name":"base","version":"{version}"}}"#),
            );
            if cfg!(windows) {
                t.write("bin/x64/factorio.exe", "stub");
            }
            t
        }
    }

    impl Drop for TempInstall {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn code_of(path: &Path) -> &'static str {
        inspect_install(path).expect_err("应校验失败").code
    }

    #[test]
    fn valid_install_passes() {
        let t = TempInstall::valid("ok", "2.1.28");
        let info = inspect_install(&t.root).expect("合法夹具应通过");
        assert_eq!(info.version, "2.1.28");
    }

    #[test]
    fn empty_path_is_rejected() {
        assert_eq!(code_of(Path::new("   ")), CODE_PATH_EMPTY);
        assert_eq!(code_of(Path::new("")), CODE_PATH_EMPTY);
    }

    #[test]
    fn missing_path_is_rejected() {
        let t = TempInstall::new("missing");
        assert_eq!(code_of(&t.root.join("nope")), CODE_NOT_FOUND);
    }

    #[test]
    fn file_path_is_rejected() {
        let t = TempInstall::new("file");
        let f = t.root.join("a-file");
        fs::write(&f, "x").unwrap();
        assert_eq!(code_of(&f), CODE_NOT_DIRECTORY);
    }

    #[test]
    fn missing_data_is_rejected() {
        let t = TempInstall::new("no-data");
        assert_eq!(code_of(&t.root), CODE_DATA_MISSING);
    }

    #[test]
    fn missing_base_dir_is_rejected() {
        let t = TempInstall::valid("no-base", "2.1.28");
        fs::remove_dir_all(t.root.join("data/base")).unwrap();
        assert_eq!(code_of(&t.root), CODE_DATA_MISSING);
    }

    #[test]
    fn missing_data_lua_is_rejected() {
        let t = TempInstall::valid("no-lua", "2.1.28");
        fs::remove_file(t.root.join("data/base/data.lua")).unwrap();
        assert_eq!(code_of(&t.root), CODE_FILE_MISSING);
    }

    #[test]
    fn missing_info_json_is_rejected() {
        let t = TempInstall::valid("no-info", "2.1.28");
        fs::remove_file(t.root.join("data/core/info.json")).unwrap();
        assert_eq!(code_of(&t.root), CODE_FILE_MISSING);
    }

    #[test]
    fn invalid_info_json_is_rejected() {
        let t = TempInstall::valid("bad-info", "2.1.28");
        t.write("data/base/info.json", "{ not json");
        assert_eq!(code_of(&t.root), CODE_INFO_INVALID);
    }

    #[test]
    fn unsupported_version_is_rejected() {
        let t = TempInstall::valid("old-version", "1.1.110");
        assert_eq!(code_of(&t.root), CODE_VERSION_UNSUPPORTED);
    }

    #[cfg(windows)]
    #[test]
    fn missing_exe_is_rejected() {
        let t = TempInstall::valid("no-exe", "2.1.28");
        fs::remove_file(t.root.join("bin/x64/factorio.exe")).unwrap();
        assert_eq!(code_of(&t.root), CODE_PLATFORM_BINARY_MISSING);
    }

    #[test]
    fn error_text_starts_with_code() {
        let t = TempInstall::new("text");
        let msg = validate_original_install(&t.root).unwrap_err();
        assert!(msg.starts_with(CODE_DATA_MISSING), "实际：{msg}");
    }
}