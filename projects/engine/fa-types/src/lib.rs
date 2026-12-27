//! Factorio 原型与安装路径类型。
//!
//! 玩法权威来自数据阶段产出的 `data.raw`，不另建手写 ID 夹具空间。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 单个原型（保留完整 JSON 以便后续按 type 逐步强类型化）。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Prototype {
    pub type_name: String,
    pub name: String,
    pub raw: Value,
}

impl Prototype {
    /// 读取字符串字段（如 `icon`）。
    pub fn str_field(&self, key: &str) -> Option<&str> {
        self.raw.get(key).and_then(|v| v.as_str())
    }

    /// 读取 `icons` 数组中第一个条目的 `icon`。
    pub fn first_icon(&self) -> Option<&str> {
        if let Some(s) = self.str_field("icon") {
            return Some(s);
        }
        self.raw
            .get("icons")
            .and_then(|v| v.as_array())
            .and_then(|arr| arr.first())
            .and_then(|entry| entry.get("icon"))
            .and_then(|v| v.as_str())
    }
}

/// `data.raw` 导出后的注册表：`type → name → Prototype`。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PrototypeRegistry {
    pub by_type: BTreeMap<String, BTreeMap<String, Prototype>>,
    /// 模组名 → 版本（来自各 `info.json`）。
    pub mods: BTreeMap<String, String>,
}

impl PrototypeRegistry {
    pub fn insert(&mut self, proto: Prototype) {
        self.by_type
            .entry(proto.type_name.clone())
            .or_default()
            .insert(proto.name.clone(), proto);
    }

    pub fn get(&self, type_name: &str, name: &str) -> Option<&Prototype> {
        self.by_type.get(type_name)?.get(name)
    }

    pub fn count_type(&self, type_name: &str) -> usize {
        self.by_type.get(type_name).map(|m| m.len()).unwrap_or(0)
    }

    pub fn total_count(&self) -> usize {
        self.by_type.values().map(|m| m.len()).sum()
    }

    /// 收集若干 type 下带图标路径的原型（用于证明场景）。
    pub fn sample_icons(&self, types: &[&str], limit: usize) -> Vec<(String, String, String)> {
        let mut out = Vec::new();
        for ty in types {
            if let Some(map) = self.by_type.get(*ty) {
                for (name, proto) in map {
                    if let Some(icon) = proto.first_icon() {
                        out.push((ty.to_string(), name.clone(), icon.to_string()));
                        if out.len() >= limit {
                            return out;
                        }
                    }
                }
            }
        }
        out
    }
}

/// 把 `__base__/graphics/...` 解析为安装根下的绝对路径。
pub fn resolve_mod_path(install_root: &Path, mod_path: &str) -> Option<PathBuf> {
    let trimmed = mod_path.trim();
    if !trimmed.starts_with("__") {
        return Some(install_root.join("data").join(trimmed));
    }
    let rest = &trimmed[2..];
    let end = rest.find("__")?;
    let mod_name = &rest[..end];
    let after = rest[end + 2..].trim_start_matches('/');
    Some(
        install_root
            .join("data")
            .join(mod_name)
            .join(after.replace('/', std::path::MAIN_SEPARATOR_STR)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_base_icon() {
        let root = Path::new("C:/Factorio");
        let p = resolve_mod_path(root, "__base__/graphics/icons/iron-plate.png").unwrap();
        assert!(p.to_string_lossy().contains("base"));
        assert!(p.to_string_lossy().ends_with("iron-plate.png"));
    }
}
