use fa_game::{
    CapabilityState, Dir, PlacementRejection, RegistryState, SimulationState, create_runtime,
};

mod support;

fn record<'a>(
    cap: &'a fa_game::CapabilityCatalog,
    item: &str,
) -> &'a fa_game::CapabilityRecord {
    cap.records
        .iter()
        .find(|r| r.item == item)
        .unwrap_or_else(|| panic!("missing capability record for {item}"))
}

#[test]
fn capability_states_are_derived_from_registry_preflight_and_presentation() {
    let root = support::fixture_root("f3-capability");
    let registry = support::synthetic_registry(&root);
    let (runtime, capability) = create_runtime(root, registry, false);

    assert_eq!(record(&capability, "custom-belt-item").state, CapabilityState::Supported);
    assert_eq!(record(&capability, "custom-inserter-item").state, CapabilityState::Supported);
    assert_eq!(record(&capability, "unsupported-item").state, CapabilityState::Unsupported);
    assert_eq!(
        record(&capability, "unsupported-item").prototype_type.as_deref(),
        Some("boiler")
    );
    assert_eq!(record(&capability, "broken-item").state, CapabilityState::Invalid);
    assert_eq!(record(&capability, "ghost-item").state, CapabilityState::Invalid);
    assert!(record(&capability, "ghost-item").reason.contains("not registered"));

    assert_eq!(capability.counts.supported, 2);
    assert_eq!(capability.counts.unsupported, 1);
    assert_eq!(capability.counts.invalid, 2);
    assert_eq!(capability.counts.placeable_candidates, 5);
    assert_eq!(capability.counts.discovered, 5);
    assert_eq!(capability.counts.loaded, 5);
    assert_eq!(capability.counts.registered, 4);
    assert_eq!(capability.counts.validated, 2);

    let hotbar = runtime
        .world()
        .resources
        .get::<fa_game::HotbarState>()
        .expect("hotbar resource");
    let items: Vec<&str> = hotbar.items.iter().map(|p| p.item.as_str()).collect();
    assert_eq!(items, vec!["custom-belt-item", "custom-inserter-item"]);

    let report = capability.report();
    assert_eq!(report["schema"], "factorio.capability/v1");
    assert_eq!(report["counts"]["supported"], 2);
}

#[test]
fn missing_footprint_is_invalid_and_is_never_defaulted_to_one_by_one() {
    let root = support::fixture_root("f3-preflight");
    let registry = support::synthetic_registry(&root);
    let (mut runtime, _) = create_runtime(root, registry, false);

    let state = runtime
        .world()
        .resources
        .get::<SimulationState>()
        .expect("simulation state");
    assert_eq!(state.sim.footprint_size("broken-machine"), None);
    assert_eq!(state.sim.footprint_size("custom-belt"), Some((1, 1)));
    assert!(!state.sim.can_place("broken-machine", 10, 10));
    assert_eq!(
        state.sim.preflight_place("broken-machine", 10, 10),
        Err(PlacementRejection::MissingFootprint)
    );

    let mut state = runtime
        .world_mut()
        .resources
        .remove::<SimulationState>()
        .expect("simulation state");
    assert!(!state.sim.place_at_tile("broken-machine", 10, 10, Dir::East));
    assert_eq!(
        state.sim.preflight_place("unsupported-item", 10, 10),
        Err(PlacementRejection::UnsupportedPrototype(
            "unsupported-item".to_string()
        ))
    );
    assert_eq!(
        state.sim.preflight_place("boiler", 10, 10),
        Err(PlacementRejection::UnsupportedPrototype("boiler".to_string()))
    );
    assert!(!state.sim.place_at_tile("boiler", 10, 10, Dir::East));
}

#[test]
fn can_place_and_creation_share_the_same_custom_named_prototype_path() {
    let root = support::fixture_root("f3-consistency");
    let registry = support::synthetic_registry(&root);
    let (mut runtime, _) = create_runtime(root, registry, false);

    let mut state = runtime
        .world_mut()
        .resources
        .remove::<SimulationState>()
        .expect("simulation state");
    let plan = state
        .sim
        .preflight_place("custom-belt", 10, 10)
        .expect("custom belt passes preflight");
    assert_eq!(plan.proto_type, "transport-belt");
    assert_eq!((plan.x, plan.y, plan.w, plan.h), (10, 10, 1, 1));
    assert!(state.sim.can_place("custom-belt", 10, 10));

    assert!(state.sim.place_at_tile("custom-belt", 10, 10, Dir::East));
    let idx = *state
        .sim
        .tile_to_ent
        .get(&(10, 10))
        .expect("placed entity occupies tile");
    let ent = state.sim.entities[idx].as_ref().expect("entity exists");
    assert_eq!(ent.name, "custom-belt");
    assert_eq!(ent.proto_type, "transport-belt");

    // 同一判定在失败时也必须一致：占位后 can_place 与 place_at_tile 都拒绝。
    assert!(!state.sim.can_place("custom-belt", 10, 10));
    assert!(!state.sim.place_at_tile("custom-belt", 10, 10, Dir::East));
    assert_eq!(
        state.sim.preflight_place("custom-belt", 10, 10),
        Err(PlacementRejection::Occupied(10, 10))
    );
}

// 保持测试模块能直接访问原始注册表路径类型，避免 fixture 被误换成外部安装。
#[test]
fn registry_resource_is_the_only_capability_source() {
    let root = support::fixture_root("f3-source");
    let registry = support::synthetic_registry(&root);
    let (runtime, _) = create_runtime(root, registry.clone(), false);
    let stored = runtime
        .world()
        .resources
        .get::<RegistryState>()
        .expect("registry resource");
    assert_eq!(stored.registry.count_type("item"), registry.count_type("item"));
    assert_eq!(stored.registry.total_count(), registry.total_count());
}