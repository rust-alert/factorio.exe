//! unpack / extract：把安装树中的 PNG（等）复制到仓库外目录。

use std::fs;
use std::path::{Path, PathBuf};

use crate::install::err_out_inside_install;

fn ensure_out_allowed(install: &Path, out: &Path) -> Result<(), String> {
    let install = fs::canonicalize(install).unwrap_or_else(|_| install.to_path_buf());
    let out_canon = if out.exists() {
        fs::canonicalize(out).unwrap_or_else(|_| out.to_path_buf())
    } else if let Some(parent) = out.parent() {
        let parent = fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());
        parent.join(out.file_name().unwrap_or_default())
    } else {
        out.to_path_buf()
    };

    let cwd = std::env::current_dir().unwrap_or_default();
    let repo = fs::canonicalize(&cwd).unwrap_or(cwd);

    let out_s = out_canon.to_string_lossy().to_lowercase();
    let install_s = install.to_string_lossy().to_lowercase();
    let repo_s = repo.to_string_lossy().to_lowercase();
    if out_s.starts_with(&install_s) || out_s.starts_with(&repo_s) {
        return Err(err_out_inside_install());
    }
    Ok(())
}

fn walk_pngs(dir: &Path, only: &[String], out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_pngs(&path, only, out);
            continue;
        }
        let Some(ext) = path.extension() else {
            continue;
        };
        if !ext.eq_ignore_ascii_case("png") {
            continue;
        }
        let name = path.to_string_lossy();
        if !only.is_empty() && !only.iter().any(|s| name.contains(s)) {
            continue;
        }
        out.push(path);
    }
}

/// 复制匹配的 PNG 到 `--out`（保持相对 `data/` 的子路径）。
pub fn unpack_content(install: &Path, out: &Path, only: &[String]) -> Result<String, String> {
    ensure_out_allowed(install, out)?;
    let data = install.join("data");
    let mut files = Vec::new();
    walk_pngs(&data, only, &mut files);
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut n = 0usize;
    for src in &files {
        let rel = src.strip_prefix(&data).unwrap_or(src.as_path());
        let dst = out.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(src, &dst).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(format!("unpack：已复制 {n} 个 PNG → {}", out.display()))
}

/// 与 unpack 相同：Factorio 贴图已是 PNG，extract 再校验可读后写出。
pub fn extract_content(install: &Path, out: &Path, only: &[String]) -> Result<String, String> {
    ensure_out_allowed(install, out)?;
    let data = install.join("data");
    let mut files = Vec::new();
    walk_pngs(&data, only, &mut files);
    fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let mut n = 0usize;
    for src in &files {
        // 验证可解码
        let bytes = fs::read(src).map_err(|e| format!("读取失败 {}：{e}", src.display()))?;
        spark_png::decode_rgba8(&bytes)
            .map_err(|e| format!("解码失败 {}：{e}", src.display()))?;
        let rel = src.strip_prefix(&data).unwrap_or(src.as_path());
        let dst = out.join(rel);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(src, &dst).map_err(|e| e.to_string())?;
        n += 1;
    }
    Ok(format!("extract：已写出 {n} 个 PNG → {}", out.display()))
}
