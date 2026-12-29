use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fa_types::resolve_mod_path;
use spark_renderer::{DrawList, TextureId};

#[derive(Clone)]
pub(crate) struct LoadedTexture {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// 按文件路径缓存已上传 GPU 纹理及其像素尺寸（负缓存避免重复读缺失文件）。
#[derive(Default)]
pub struct TextureCache {
    by_path: HashMap<PathBuf, Option<(TextureId, u32, u32)>>,
    by_id: HashMap<u32, LoadedTexture>,
    failed: BTreeSet<PathBuf>,
}

impl TextureCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// 上传并返回 `(TextureId, width_px, height_px)`；失败返回 `None`。
    pub fn get_or_upload(
        &mut self,
        draw: &mut DrawList,
        path: &Path,
    ) -> Option<(TextureId, u32, u32)> {
        if let Some(cached) = self.by_path.get(path) {
            return *cached;
        }
        let decoded = std::fs::read(path)
            .ok()
            .and_then(|bytes| spark_png::decode_rgba8(&bytes).ok());
        let entry = decoded.and_then(|(w, h, rgba)| {
            let rgba: Arc<[u8]> = rgba.into();
            match draw.create_texture(w, h, rgba.to_vec()) {
                Ok(tex) => {
                    self.by_id.insert(
                        tex.0,
                        LoadedTexture {
                            id: tex.0,
                            width: w,
                            height: h,
                            rgba,
                        },
                    );
                    Some((tex, w, h))
                }
                Err(_) => None,
            }
        });
        if entry.is_none() {
            self.failed.insert(path.to_path_buf());
        }
        self.by_path.insert(path.to_path_buf(), entry);
        entry
    }

    pub(crate) fn loaded(&self) -> Vec<LoadedTexture> {
        let mut out: Vec<_> = self.by_id.values().cloned().collect();
        out.sort_unstable_by_key(|texture| texture.id);
        out
    }

    pub fn failed_paths(&self) -> Vec<String> {
        self.failed
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    }
}

/// 解析物品或原型图标路径（`icon` 或 `icons[0].icon`）。
pub fn resolve_icon(install_root: &Path, icon_ref: &str) -> Option<PathBuf> {
    let path = resolve_mod_path(install_root, icon_ref)?;
    path.is_file().then_some(path)
}

/// 从原版 `locale/<lang>/base.cfg` 读取 `[item-name]` / `[entity-name]` / `[tile-name]` 本地化名称。
pub fn load_locale_names(install_root: &Path, lang: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let candidates = [
        install_root
            .join("data")
            .join("base")
            .join("locale")
            .join(lang)
            .join("base.cfg"),
        install_root
            .join("data")
            .join("core")
            .join("locale")
            .join(lang)
            .join("base.cfg"),
    ];
    for path in candidates {
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let mut in_name_section = false;
        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            if line.starts_with('[') && line.ends_with(']') {
                let sec = &line[1..line.len() - 1];
                in_name_section = matches!(
                    sec,
                    "item-name" | "entity-name" | "tile-name" | "recipe-name"
                );
                continue;
            }
            if !in_name_section {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                out.entry(k.trim().to_string())
                    .or_insert_with(|| v.trim().to_string());
            }
        }
    }
    out
}