//! 对用户本机 Factorio 安装跑数据阶段（需 `FA_TEST_INSTALL`）。

use std::path::PathBuf;

#[test]
fn data_stage_loads_base_and_core() {
    let raw = std::env::var("FA_TEST_INSTALL").unwrap_or_default();
    if raw.trim().is_empty() {
        eprintln!("跳过：未设置 FA_TEST_INSTALL");
        return;
    }
    let root = PathBuf::from(raw.trim());
    let registry = fa_core::run_data_stage(&root).expect("data stage");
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
    assert!(
        iron.first_icon().is_some(),
        "iron-plate 应有 icon/icons"
    );

    let assembler = registry
        .get("assembling-machine", "assembling-machine-1")
        .or_else(|| registry.get("entity", "assembling-machine-1"));
    // 2.x 里组装机通常以具体 type 分表；至少应能在全表中找到同名项。
    let found_assembler = assembler.is_some()
        || registry.by_type.values().any(|m| m.contains_key("assembling-machine-1"));
    assert!(
        found_assembler,
        "缺少 assembling-machine-1 原型"
    );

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
