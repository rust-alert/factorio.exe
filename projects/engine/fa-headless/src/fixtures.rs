//! 合成最小数据安装夹具：自包含、不读取商业素材、不冒充真实 Factorio 数据。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FIXTURE_ID: AtomicU64 = AtomicU64::new(0);

const FIXTURE_DATALOADER: &str = r#"
data = data or { raw = {} }

function data:extend(list)
    for _, proto in ipairs(list) do
        local ty = proto.type
        data.raw[ty] = data.raw[ty] or {}
        data.raw[ty][proto.name] = proto
    end
end
"#;

const FULL_BASE_DATA: &str = r#"
data:extend({
    {
        type = "item",
        name = "custom-belt-item",
        icon = "__base__/graphics/icons/custom-belt-item.png",
        place_result = "custom-belt",
    },
    {
        type = "item",
        name = "custom-inserter-item",
        icon = "__base__/graphics/icons/custom-inserter-item.png",
        place_result = "custom-inserter",
    },
    {
        type = "item",
        name = "unsupported-item",
        icon = "__base__/graphics/icons/unsupported-item.png",
        place_result = "boiler",
    },
    {
        type = "item",
        name = "broken-item",
        icon = "__base__/graphics/icons/broken-item.png",
        place_result = "broken-machine",
    },
    {
        type = "item",
        name = "ghost-item",
        icon = "__base__/graphics/icons/broken-item.png",
        place_result = "missing-entity",
    },
    {
        type = "transport-belt",
        name = "custom-belt",
        selection_box = {{0, 0}, {1, 1}},
        speed = 0.03125,
        belt_animation_set = {
            animation_set = {
                filename = "__base__/graphics/entity/custom-belt.png",
                width = 1,
                height = 1,
                scale = 1.0,
                frame_count = 1,
                line_length = 1,
                direction_count = 1,
            },
        },
    },
    {
        type = "inserter",
        name = "custom-inserter",
        selection_box = {{0, 0}, {1, 1}},
        rotation_speed = 0.014,
        platform_picture = {
            filename = "__base__/graphics/entity/custom-inserter-platform.png",
            width = 1,
            height = 1,
        },
        hand_open_picture = {
            filename = "__base__/graphics/entity/custom-inserter-open.png",
            width = 1,
            height = 1,
        },
        hand_closed_picture = {
            filename = "__base__/graphics/entity/custom-inserter-closed.png",
            width = 1,
            height = 1,
        },
    },
    {
        type = "boiler",
        name = "boiler",
        selection_box = {{0, 0}, {1, 1}},
        collision_box = {{0, 0}, {1, 1}},
    },
    {
        type = "assembling-machine",
        name = "broken-machine",
        graphics_set = {
            animation = {
                filename = "__base__/graphics/entity/broken-machine.png",
                width = 1,
                height = 1,
            },
        },
    },
})
"#;

const ALTERNATE_BASE_DATA: &str = r#"
data:extend({
    {
        type = "item",
        name = "custom-inserter-item",
        icon = "__base__/graphics/icons/custom-inserter-item.png",
        place_result = "custom-inserter",
    },
    {
        type = "inserter",
        name = "custom-inserter",
        selection_box = {{0, 0}, {1, 1}},
        rotation_speed = 0.014,
        platform_picture = {
            filename = "__base__/graphics/entity/custom-inserter-platform.png",
            width = 1,
            height = 1,
        },
        hand_open_picture = {
            filename = "__base__/graphics/entity/custom-inserter-open.png",
            width = 1,
            height = 1,
        },
        hand_closed_picture = {
            filename = "__base__/graphics/entity/custom-inserter-closed.png",
            width = 1,
            height = 1,
        },
    },
})
"#;

const FULL_ASSETS: [&str; 10] = [
    "data/base/graphics/icons/custom-belt-item.png",
    "data/base/graphics/icons/custom-inserter-item.png",
    "data/base/graphics/icons/unsupported-item.png",
    "data/base/graphics/icons/broken-item.png",
    "data/base/graphics/entity/custom-belt.png",
    "data/base/graphics/entity/custom-inserter-platform.png",
    "data/base/graphics/entity/custom-inserter-open.png",
    "data/base/graphics/entity/custom-inserter-closed.png",
    "data/base/graphics/entity/broken-machine.png",
    "data/base/graphics/entity/boiler.png",
];

/// 合成夹具安装根；Drop 时清理，避免临时目录残留。
pub struct SyntheticFixture {
    root: PathBuf,
}

impl SyntheticFixture {
    pub fn full(tag: &str) -> Self {
        let fx = Self::allocate(tag);
        fx.write_standard_files();
        fx.write("data/base/data.lua", FULL_BASE_DATA);
        fx
    }

    pub fn alternate(tag: &str) -> Self {
        let fx = Self::allocate(tag);
        fx.write(
            "data/core/info.json",
            r#"{"name":"core","version":"2.0.99"}"#,
        );
        fx.write(
            "data/base/info.json",
            r#"{"name":"base","version":"2.0.99"}"#,
        );
        fx.write("data/core/lualib/dataloader.lua", FIXTURE_DATALOADER);
        fx.write("data/core/data.lua", "");
        fx.write("data/base/data.lua", ALTERNATE_BASE_DATA);
        for rel in [
            "data/base/graphics/icons/custom-inserter-item.png",
            "data/base/graphics/entity/custom-inserter-platform.png",
            "data/base/graphics/entity/custom-inserter-open.png",
            "data/base/graphics/entity/custom-inserter-closed.png",
        ] {
            fx.touch(rel);
        }
        fx
    }

    pub fn missing_base_data_lua(tag: &str) -> Self {
        let fx = Self::full(tag);
        fs::remove_file(fx.path("data/base/data.lua")).expect("remove base data.lua");
        fx
    }

    pub fn script_error(tag: &str) -> Self {
        let fx = Self::full(tag);
        fx.write("data/base/data.lua", r#"error("boom-fixture")"#);
        fx
    }

    pub fn repair_base_data(&self) {
        self.write("data/base/data.lua", FULL_BASE_DATA);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn allocate(tag: &str) -> Self {
        let seq = NEXT_FIXTURE_ID.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "fa-headless-fixture-{}-{}-{seq}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data").join("core").join("lualib"))
            .expect("create fixture core dir");
        fs::create_dir_all(root.join("data").join("base")).expect("create fixture base dir");
        Self { root }
    }

    fn write_standard_files(&self) {
        self.write(
            "data/core/info.json",
            r#"{"name":"core","version":"2.0.99"}"#,
        );
        self.write(
            "data/base/info.json",
            r#"{"name":"base","version":"2.0.99"}"#,
        );
        self.write("data/core/lualib/dataloader.lua", FIXTURE_DATALOADER);
        self.write("data/core/data.lua", "data:extend({})\n");
        for rel in FULL_ASSETS {
            self.touch(rel);
        }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture parent dir");
        }
        fs::write(path, text).expect("write fixture file");
    }

    fn touch(&self, rel: &str) {
        let path = self.path(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create fixture asset dir");
        }
        fs::write(path, b"").expect("write fixture asset placeholder");
    }
}

impl Drop for SyntheticFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
