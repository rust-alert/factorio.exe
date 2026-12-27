//! 安装根校验。

use std::path::Path;

/// `--path` 字段说明（短）。
pub const PATH_FIELD_DOC: &str = "Factorio 安装根目录（须含 data/base 与 data/core）";

/// 校验 `--path` 是否指向完整 Factorio 安装根。
pub fn validate_original_install(path: &Path) -> Result<(), String> {
    if !path.is_dir() {
        return Err(format!(
            "路径不是目录：{}。请传入 Factorio 安装根（含 data/base、data/core）。",
            path.display()
        ));
    }
    let data = path.join("data");
    if !data.is_dir() {
        return Err(format!(
            "未找到 data/：{}。须指向 Factorio 安装根。",
            path.display()
        ));
    }
    for mod_name in ["core", "base"] {
        let root = data.join(mod_name);
        if !root.is_dir() {
            return Err(format!(
                "未找到 data/{mod_name}/：{}。请确认安装完整。",
                path.display()
            ));
        }
        let data_lua = root.join("data.lua");
        if !data_lua.is_file() {
            return Err(format!(
                "未找到 data/{mod_name}/data.lua：{}。",
                path.display()
            ));
        }
        let info = root.join("info.json");
        if !info.is_file() {
            return Err(format!(
                "未找到 data/{mod_name}/info.json：{}。",
                path.display()
            ));
        }
    }
    // Windows 安装通常带 bin/x64/factorio.exe；缺省不硬失败，但给出提示路径检查。
    let win_exe = path.join("bin").join("x64").join("factorio.exe");
    if cfg!(windows) && !path.join(&win_exe).is_file() {
        tracing::warn!(
            missing = %path.join(&win_exe).display(),
            "未找到 bin/x64/factorio.exe，仍继续（data 已齐全）"
        );
    }
    Ok(())
}

/// `emulate` 启动日志。
pub fn emulate_banner(path: &Path) -> String {
    format!("factorio emulate：安装根已确认 {}", path.display())
}

/// `--out` 落在仓库或安装根内时的错误。
pub fn err_out_inside_install() -> String {
    "导出目录不能位于本仓库或 Factorio 安装目录内。".into()
}

pub fn err_missing(kind: &str) -> String {
    format!("缺少 {kind}。无法确认安装 data 可读。")
}
