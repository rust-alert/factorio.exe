//! 数据阶段测试。
//!
//! 常规测试用测试自有的最小夹具安装根（临时目录），不依赖用户的本机 Factorio 安装，
//! 也不读取任何商业素材。真实安装专项用 `#[ignore]` 标出：未提供 `FA_TEST_INSTALL`
//! 时运行 `-- --ignored` 会失败，不会伪装成通过。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// 测试自有夹具里的最小 `dataloader`：只提供 `data.raw` 与 `data:extend`。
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

const FIXTURE_CORE_DATA: &str = r#"
data:extend({
    {
        type = "item",
        name = "fixture-ore",
        icon = "__base__/graphics/icons/fixture-ore.png",
        stack_size = 50,
    },
})
"#;

const FIXTURE_BASE_DATA: &str = r#"
data:extend({
    {
        type = "recipe",
        name = "fixture-plate",
        category = "smelting",
        energy_required = 3.2,
        ingredients = { { "fixture-ore", 1 } },
        results = { { "fixture-plate", 1 } },
    },
    {
        type = "tile",
        name = "fixture-grass",
        collision_mask = { layers = {} },
    },
})
"#;

static NEXT_ID: AtomicU32 = AtomicU32::new(0);

/// 测试夹具安装根；Drop 时清理。
struct FixtureInstall {
    root: PathBuf,
}

impl FixtureInstall {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "fa-data-stage-fixture-{}-{}-{seq}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("data").join("core").join("lualib")).unwrap();
        fs::create_dir_all(root.join("data").join("base")).unwrap();
        Self { root }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.root.join(rel)
    }

    fn write(&self, rel: &str, text: &str) {
        let p = self.path(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, text).unwrap();
    }

    /// 写一套完整、可成功运行的最小夹具。
    /// 只建一个空目录（没有 data/）。
    fn empty(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!(
            "fa-data-stage-fixture-{}-{}-{seq}",
            std::process::id(),
            tag
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self { root }
    }

    fn standard(tag: &str) -> Self {
        let fx = Self::new(tag);
        fx.write(
            "data/core/info.json",
            r#"{"name":"core","version":"2.0.99"}"#,
        );
        fx.write(
            "data/base/info.json",
            r#"{"name":"base","version":"2.0.99"}"#,
        );
        fx.write("data/core/lualib/dataloader.lua", FIXTURE_DATALOADER);
        fx.write("data/core/data.lua", FIXTURE_CORE_DATA);
        fx.write("data/base/data.lua", FIXTURE_BASE_DATA);
        fx
    }
}

impl Drop for FixtureInstall {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn error_text(err: fa_core::DataStageError) -> String {
    err.to_string()
}

#[test]
fn fixture_runs_core_then_base_and_exports_registry() {
    let fx = FixtureInstall::standard("ok");
    let registry = fa_core::run_data_stage(&fx.root).expect("夹具数据阶段应成功");

    assert_eq!(registry.total_count(), 3, "1 item + 1 recipe + 1 tile");
    assert_eq!(registry.count_type("item"), 1);
    assert_eq!(registry.count_type("recipe"), 1);
    assert_eq!(registry.count_type("tile"), 1);

    let ore = registry
        .get("item", "fixture-ore")
        .expect("缺 item/fixture-ore");
    assert_eq!(
        ore.first_icon(),
        Some("__base__/graphics/icons/fixture-ore.png")
    );
    let recipe = registry
        .get("recipe", "fixture-plate")
        .expect("缺 recipe/fixture-plate");
    assert_eq!(
        recipe.raw.get("energy_required").and_then(|v| v.as_f64()),
        Some(3.2)
    );

    assert_eq!(
        registry.mods.get("core").map(String::as_str),
        Some("2.0.99")
    );
    assert_eq!(
        registry.mods.get("base").map(String::as_str),
        Some("2.0.99")
    );
}

#[test]
fn fixture_runs_data_updates_after_data_lua() {
    let fx = FixtureInstall::standard("updates");
    fx.write(
        "data/base/data-updates.lua",
        r#"
assert(data.raw["item"]["fixture-ore"], "data-updates 应在 data.lua 之后执行")
data:extend({
    { type = "item", name = "fixture-updated", stack_size = 1 },
})
"#,
    );
    let registry = fa_core::run_data_stage(&fx.root).expect("data-updates 应执行");
    assert!(registry.get("item", "fixture-updated").is_some());
    assert_eq!(registry.total_count(), 4);
}

#[test]
fn missing_data_directory_is_reported() {
    let fx = FixtureInstall::empty("no-data");
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("缺 data/ 必须失败"),
    );
    assert!(err.contains("未找到 data/"), "实际错误：{err}");
}

#[test]
fn missing_base_directory_is_reported() {
    let fx = FixtureInstall::standard("no-base");
    fs::remove_dir_all(fx.path("data/base")).unwrap();
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("缺 data/base 必须失败"),
    );
    assert!(err.contains("模组目录不存在") || err.contains("data/base"), "实际错误：{err}");
    assert!(err.contains("base"), "错误应指出缺失的 base：{err}");
}

#[test]
fn missing_data_lua_is_reported() {
    let fx = FixtureInstall::standard("no-base-lua");
    fs::remove_file(fx.path("data/base/data.lua")).unwrap();
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("缺 data/base/data.lua 必须失败"),
    );
    assert!(err.contains("data.lua"), "实际错误：{err}");
}

#[test]
fn invalid_info_json_is_reported() {
    let fx = FixtureInstall::standard("bad-info");
    fx.write("data/base/info.json", "{ not json");
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("info.json 非法必须失败"),
    );
    assert!(err.contains("info.json"), "实际错误：{err}");
}

#[test]
fn script_error_is_reported_with_stage_name() {
    let fx = FixtureInstall::standard("bad-lua");
    fx.write("data/base/data.lua", "error(\"fixture boom\")");
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("脚本报错必须失败"),
    );
    assert!(err.contains("base/data.lua"), "错误应指出阶段脚本：{err}");
    assert!(err.contains("fixture boom"), "错误应保留脚本原始信息：{err}");
}

#[test]
fn missing_required_module_is_reported() {
    let fx = FixtureInstall::standard("bad-require");
    fx.write("data/base/data.lua", "require(\"__base__/does-not-exist\")");
    let err = error_text(
        fa_core::run_data_stage(&fx.root).expect_err("缺模块必须失败"),
    );
    assert!(err.contains("找不到模块"), "实际错误：{err}");
}

/// 真实安装专项：需要 `FA_TEST_INSTALL` 指向合法 Factorio 安装根。
///
/// 常规 `cargo test` 只报告 ignored（不计通过）；显式运行
/// `cargo test -p fa-core --test data_stage -- --ignored` 时若缺输入则直接失败。
#[test]
#[ignore = "需要 FA_TEST_INSTALL 指向合法 Factorio 安装根（真实安装专项）"]
fn real_install_data_stage_loads_base_and_core() {
    let raw = std::env::var("FA_TEST_INSTALL").unwrap_or_default();
    assert!(
        !raw.trim().is_empty(),
        "未设置 FA_TEST_INSTALL：真实安装专项必须显式提供安装根，不能记作通过"
    );
    let root = PathBuf::from(raw.trim());
    assert!(
        Path::new(&root).is_dir(),
        "FA_TEST_INSTALL 不是目录：{}",
        root.display()
    );

    let registry = fa_core::run_data_stage(&root).expect("真实安装数据阶段");
    assert!(registry.mods.contains_key("core"), "缺少 core 模组信息");
    assert!(registry.mods.contains_key("base"), "缺少 base 模组信息");
    assert!(
        registry.total_count() > 100,
        "预期大量原型，实际 {}",
        registry.total_count()
    );
    assert!(registry.count_type("item") > 0, "缺少 item");
    assert!(registry.count_type("recipe") > 0, "缺少 recipe");
    assert!(registry.count_type("tile") > 0, "缺少 tile");

    let iron = registry
        .get("item", "iron-plate")
        .expect("缺少 item/iron-plate");
    assert!(iron.first_icon().is_some(), "iron-plate 应有 icon/icons");

    let assembler = registry
        .get("assembling-machine", "assembling-machine-1")
        .or_else(|| registry.get("entity", "assembling-machine-1"));
    let found_assembler = assembler.is_some()
        || registry
            .by_type
            .values()
            .any(|m| m.contains_key("assembling-machine-1"));
    assert!(found_assembler, "缺少 assembling-machine-1 原型");

    eprintln!(
        "data stage ok: total={} item={} recipe={} tile={} fluid={} technology={}",
        registry.total_count(),
        registry.count_type("item"),
        registry.count_type("recipe"),
        registry.count_type("tile"),
        registry.count_type("fluid"),
        registry.count_type("technology"),
    );
}