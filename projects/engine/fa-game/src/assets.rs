//! 从安装根解析并惰性加载 PNG。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use fa_types::resolve_mod_path;
use spark_image::PixelImage;
use spark_renderer::{DrawList, TextureId};

/// 已解析的图标条目。
#[derive(Debug, Clone)]
pub struct IconEntry {
    pub type_name: String,
    pub name: String,
    pub path: PathBuf,
}

/// 运行时贴图缓存。
#[derive(Debug, Default)]
pub struct TextureCache {
    by_path: HashMap<PathBuf, TextureId>,
}

impl TextureCache {
    pub fn get_or_upload(&mut self, draw: &mut DrawList, path: &Path) -> Option<TextureId> {
        if let Some(id) = self.by_path.get(path) {
            return Some(*id);
        }
        let img = PixelImage::load(path).ok()?;
        let id = draw
            .create_texture(img.width(), img.height(), img.into_rgba())
            .ok()?;
        self.by_path.insert(path.to_path_buf(), id);
        Some(id)
    }
}

/// 把原型图标字段解析为磁盘路径（文件必须存在）。
pub fn resolve_icon(install_root: &Path, mod_path: &str) -> Option<PathBuf> {
    let p = resolve_mod_path(install_root, mod_path)?;
    if p.is_file() {
        Some(p)
    } else {
        None
    }
}

/// 从注册表采样可加载的图标。
pub fn collect_proof_icons(
    install_root: &Path,
    registry: &fa_types::PrototypeRegistry,
    limit: usize,
) -> Vec<IconEntry> {
    let samples = registry.sample_icons(
        &[
            "item",
            "fluid",
            "recipe",
            "assembling-machine",
            "transport-belt",
            "inserter",
            "container",
            "furnace",
            "lab",
            "technology",
        ],
        limit * 4,
    );
    let mut out = Vec::new();
    for (type_name, name, icon) in samples {
        if let Some(path) = resolve_icon(install_root, &icon) {
            out.push(IconEntry {
                type_name,
                name,
                path,
            });
            if out.len() >= limit {
                break;
            }
        }
    }
    out
}
