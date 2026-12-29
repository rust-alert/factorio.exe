//! 原型能力分级、统一放置候选与能力报告。
//!
//! 能力判定只消费数据阶段注册表、模拟层已登记类型与精灵目录，不维护手写物品清单。

use fa_types::{Prototype, PrototypeRegistry};
use serde_json::{Value, json};

use crate::render::SpriteCatalog;
use crate::sim::FactorySim;

/// 运行时支持模拟的原型类型（用于能力判定与快捷栏顺序，不是物品清单）。
pub const SUPPORTED_PROTOTYPE_TYPES: [&str; 8] = [
    "transport-belt",
    "inserter",
    "furnace",
    "assembling-machine",
    "container",
    "lab",
    "mining-drill",
    "electric-pole",
];

/// 快捷栏槽位数，与数字键 1..=9 对应。
pub const HOTBAR_SLOTS: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityState {
    Discovered,
    Loaded,
    Registered,
    Validated,
    Supported,
    Unsupported,
    Invalid,
}

impl CapabilityState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Discovered => "discovered",
            Self::Loaded => "loaded",
            Self::Registered => "registered",
            Self::Validated => "validated",
            Self::Supported => "supported",
            Self::Unsupported => "unsupported",
            Self::Invalid => "invalid",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityRecord {
    pub item: String,
    pub place_result: String,
    pub prototype_type: Option<String>,
    pub footprint: Option<(i32, i32)>,
    pub state: CapabilityState,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceableItem {
    pub item: String,
    pub entity: String,
    pub prototype_type: String,
    pub footprint: (i32, i32),
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CapabilityCounts {
    pub total_prototypes: usize,
    pub items: usize,
    pub placeable_candidates: usize,
    pub discovered: usize,
    pub loaded: usize,
    pub registered: usize,
    pub validated: usize,
    pub supported: usize,
    pub unsupported: usize,
    pub invalid: usize,
}

#[derive(Debug, Clone)]
pub struct CapabilityCatalog {
    pub records: Vec<CapabilityRecord>,
    pub supported_placeables: Vec<PlaceableItem>,
    pub counts: CapabilityCounts,
}

impl CapabilityCatalog {
    /// 按统一预检与表现资源判定每个 `item.place_result` 的终态能力。
    pub fn assess(registry: &PrototypeRegistry, sim: &FactorySim, catalog: &SpriteCatalog) -> Self {
        let entity_index = build_entity_index(registry);
        let mut records = Vec::new();
        let mut supported_placeables = Vec::new();
        let mut counts = CapabilityCounts {
            total_prototypes: registry.total_count(),
            items: registry.count_type("item"),
            ..CapabilityCounts::default()
        };

        if let Some(items) = registry.by_type.get("item") {
            for (item_name, item) in items {
                let Some(place_result) = item.raw.get("place_result").and_then(Value::as_str) else {
                    continue;
                };
                counts.placeable_candidates += 1;
                // 记录从数据阶段可发现的物品开始，后续状态由实际注册与预检结果推进。
                counts.discovered += 1;
                counts.loaded += 1;
                let mut record = CapabilityRecord {
                    item: item_name.clone(),
                    place_result: place_result.to_string(),
                    prototype_type: None,
                    footprint: None,
                    state: CapabilityState::Loaded,
                    reason: "item loaded from data stage".to_string(),
                };

                let Some((entity_type, entity_proto)) = entity_index.get(place_result) else {
                    record.state = CapabilityState::Invalid;
                    record.reason = format!(
                        "place_result '{place_result}' is not registered in any prototype type"
                    );
                    counts.invalid += 1;
                    records.push(record);
                    continue;
                };
                let _ = entity_proto;
                counts.registered += 1;
                record.prototype_type = Some((*entity_type).to_string());
                record.state = CapabilityState::Registered;
                record.reason = format!("entity registered as {entity_type}");

                let Some(sim_type) = sim.proto_type(place_result) else {
                    record.state = CapabilityState::Unsupported;
                    record.reason = format!(
                        "prototype type '{entity_type}' is outside simulation support"
                    );
                    counts.unsupported += 1;
                    records.push(record);
                    continue;
                };

                let Some(footprint) = sim.footprint_size(place_result) else {
                    record.state = CapabilityState::Invalid;
                    record.reason =
                        "selection_box and collision_box are missing or non-positive".to_string();
                    counts.invalid += 1;
                    records.push(record);
                    continue;
                };
                record.footprint = Some(footprint);
                counts.validated += 1;
                record.state = CapabilityState::Validated;
                record.reason = format!("placement preflight validated as {sim_type}");

                let visual_ok = match sim_type {
                    "transport-belt" => catalog
                        .belt_sheets
                        .get(place_result)
                        .map(|spec| spec.frame_count > 0)
                        .unwrap_or(false),
                    "inserter" => catalog
                        .entries
                        .get(place_result)
                        .map(|entry| !entry.inserter_platform.is_empty())
                        .unwrap_or(false),
                    "mining-drill" => catalog
                        .entries
                        .get(place_result)
                        .map(|entry| {
                            entry.integration_dir.values().any(|layers| !layers.is_empty())
                                || entry.work_dir.values().any(|layers| !layers.is_empty())
                        })
                        .unwrap_or(false),
                    _ => catalog
                        .entries
                        .get(place_result)
                        .map(|entry| {
                            !entry.base_layers.is_empty()
                                || entry.dir_layers.values().any(|layers| !layers.is_empty())
                                || entry.integration_dir.values().any(|layers| !layers.is_empty())
                                || entry.work_dir.values().any(|layers| !layers.is_empty())
                        })
                        .unwrap_or(false),
                };
                let icon_ok = sim.item_icon_path(registry, item_name).is_some();
                if !visual_ok || !icon_ok {
                    record.state = CapabilityState::Unsupported;
                    let missing = match (visual_ok, icon_ok) {
                        (false, false) => "entity sprites and item icon are missing",
                        (false, true) => "entity sprites are missing",
                        (true, false) => "item icon file is missing",
                        (true, true) => unreachable!(),
                    };
                    record.reason = format!("presentation incomplete: {missing}");
                    counts.unsupported += 1;
                    records.push(record);
                    continue;
                }

                record.state = CapabilityState::Supported;
                record.reason = "simulation, placement preflight and real sprites are ready".to_string();
                supported_placeables.push(PlaceableItem {
                    item: item_name.clone(),
                    entity: place_result.to_string(),
                    prototype_type: sim_type.to_string(),
                    footprint,
                });
                counts.supported += 1;
                records.push(record);
            }
        }

        // 快捷栏顺序只由原型类型与名称决定，稳定且不挑固定物品名。
        supported_placeables.sort_by(|a, b| {
            type_rank(&a.prototype_type)
                .cmp(&type_rank(&b.prototype_type))
                .then_with(|| a.item.cmp(&b.item))
                .then_with(|| a.entity.cmp(&b.entity))
        });
        Self {
            records,
            supported_placeables,
            counts,
        }
    }

    pub fn hotbar_items(&self, limit: usize) -> Vec<PlaceableItem> {
        self.supported_placeables.iter().take(limit).cloned().collect()
    }

    pub fn report(&self) -> Value {
        json!({
            "schema": "factorio.capability/v1",
            "counts": {
                "total_prototypes": self.counts.total_prototypes,
                "items": self.counts.items,
                "placeable_candidates": self.counts.placeable_candidates,
                "discovered": self.counts.discovered,
                "loaded": self.counts.loaded,
                "registered": self.counts.registered,
                "validated": self.counts.validated,
                "supported": self.counts.supported,
                "unsupported": self.counts.unsupported,
                "invalid": self.counts.invalid,
            },
            "supported_placeables": self
                .supported_placeables
                .iter()
                .map(|p| json!({
                    "item": p.item,
                    "entity": p.entity,
                    "prototype_type": p.prototype_type,
                    "footprint": [p.footprint.0, p.footprint.1],
                }))
                .collect::<Vec<_>>(),
            "records": self
                .records
                .iter()
                .map(|r| json!({
                    "item": r.item,
                    "place_result": r.place_result,
                    "prototype_type": r.prototype_type,
                    "footprint": r.footprint.map(|(w, h)| json!([w, h])),
                    "state": r.state.label(),
                    "reason": r.reason,
                }))
                .collect::<Vec<_>>(),
        })
    }
}

fn type_rank(proto_type: &str) -> usize {
    SUPPORTED_PROTOTYPE_TYPES
        .iter()
        .position(|t| *t == proto_type)
        .unwrap_or(SUPPORTED_PROTOTYPE_TYPES.len())
}

fn build_entity_index(registry: &PrototypeRegistry) -> std::collections::HashMap<&str, (&str, &Prototype)> {
    let mut out = std::collections::HashMap::new();
    let mut fallback: std::collections::HashMap<&str, (&str, &Prototype)> =
        std::collections::HashMap::new();
    for (type_name, protos) in &registry.by_type {
        let is_supported_type = SUPPORTED_PROTOTYPE_TYPES.contains(&type_name.as_str());
        let is_non_entity = matches!(
            type_name.as_str(),
            "item" | "recipe" | "tile" | "fluid" | "technology" | "virtual-signal"
        );
        for (name, proto) in protos {
            if is_supported_type {
                out.entry(name.as_str()).or_insert((type_name.as_str(), proto));
            } else if !is_non_entity {
                fallback.entry(name.as_str()).or_insert((type_name.as_str(), proto));
            }
        }
    }
    for (name, pair) in fallback {
        out.entry(name).or_insert(pair);
    }
    out
}