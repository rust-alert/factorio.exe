//! 合成原型夹具：只用于本机自包含验收，不冒充真实 Factorio 数据。

use std::fs;
use std::path::{Path, PathBuf};

use fa_types::{Prototype, PrototypeRegistry};
use serde_json::{Value, json};

pub fn fixture_root(name: &str) -> PathBuf {
    let base = option_env!("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("CARGO_TARGET_TMPDIR").map(PathBuf::from))
        .expect("CARGO_TARGET_DIR must be set so test fixtures stay off the C drive");
    let dir = base.join("factorio-test-fixtures").join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create fixture root");
    dir
}

fn touch(root: &Path, rel: &str) {
    let path = root.join("data").join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create fixture asset dir");
    }
    fs::write(path, b"").expect("write fixture asset placeholder");
}

fn proto(type_name: &str, name: &str, raw: Value) -> Prototype {
    Prototype {
        type_name: type_name.to_string(),
        name: name.to_string(),
        raw,
    }
}

/// 建立覆盖 supported / unsupported / invalid 的合成原型集合。
///
/// 物品与实体名均为自定义名称，用来验证类型来自注册表 type 而不是名称猜测。
pub fn synthetic_registry(root: &Path) -> PrototypeRegistry {
    for rel in [
        "base/graphics/icons/custom-belt-item.png",
        "base/graphics/icons/custom-inserter-item.png",
        "base/graphics/icons/unsupported-item.png",
        "base/graphics/icons/broken-item.png",
        "base/graphics/entity/custom-belt.png",
        "base/graphics/entity/custom-inserter-platform.png",
        "base/graphics/entity/custom-inserter-open.png",
        "base/graphics/entity/custom-inserter-closed.png",
        "base/graphics/entity/broken-machine.png",
        "base/graphics/entity/boiler.png",
    ] {
        touch(root, rel);
    }

    let mut reg = PrototypeRegistry::default();
    reg.insert(proto(
        "item",
        "custom-belt-item",
        json!({
            "place_result": "custom-belt",
            "icon": "__base__/graphics/icons/custom-belt-item.png"
        }),
    ));
    reg.insert(proto(
        "item",
        "custom-inserter-item",
        json!({
            "place_result": "custom-inserter",
            "icon": "__base__/graphics/icons/custom-inserter-item.png"
        }),
    ));
    reg.insert(proto(
        "item",
        "unsupported-item",
        json!({
            "place_result": "boiler",
            "icon": "__base__/graphics/icons/unsupported-item.png"
        }),
    ));
    reg.insert(proto(
        "item",
        "broken-item",
        json!({
            "place_result": "broken-machine",
            "icon": "__base__/graphics/icons/broken-item.png"
        }),
    ));
    reg.insert(proto(
        "item",
        "ghost-item",
        json!({
            "place_result": "missing-entity",
            "icon": "__base__/graphics/icons/broken-item.png"
        }),
    ));

    reg.insert(proto(
        "transport-belt",
        "custom-belt",
        json!({
            "selection_box": [[0, 0], [1, 1]],
            "speed": 0.03125,
            "belt_animation_set": {
                "animation_set": {
                    "filename": "__base__/graphics/entity/custom-belt.png",
                    "width": 1,
                    "height": 1,
                    "scale": 1.0,
                    "frame_count": 1,
                    "line_length": 1,
                    "direction_count": 1
                }
            }
        }),
    ));
    reg.insert(proto(
        "inserter",
        "custom-inserter",
        json!({
            "selection_box": [[0, 0], [1, 1]],
            "rotation_speed": 0.014,
            "platform_picture": {
                "filename": "__base__/graphics/entity/custom-inserter-platform.png",
                "width": 1,
                "height": 1
            },
            "hand_open_picture": {
                "filename": "__base__/graphics/entity/custom-inserter-open.png",
                "width": 1,
                "height": 1
            },
            "hand_closed_picture": {
                "filename": "__base__/graphics/entity/custom-inserter-closed.png",
                "width": 1,
                "height": 1
            }
        }),
    ));
    reg.insert(proto(
        "boiler",
        "boiler",
        json!({
            "selection_box": [[0, 0], [1, 1]],
            "collision_box": [[0, 0], [1, 1]]
        }),
    ));
    reg.insert(proto(
        "assembling-machine",
        "broken-machine",
        json!({
            "graphics_set": {
                "animation": {
                    "filename": "__base__/graphics/entity/broken-machine.png",
                    "width": 1,
                    "height": 1
                }
            }
        }),
    ));
    reg
}