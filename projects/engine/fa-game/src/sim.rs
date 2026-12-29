//! Factorio 世界状态与 tick 模拟。
//!
//! 分层思想参考开源实现 Jactorio（MIT）的 `game/logic`：
//! - 传送带按左右两条 lane 推进物品并做下游优先移动；
//! - 机械臂先统一推进旋转，再在 tick 末统一执行放置队列与抓取队列；
//! - 配方、速度、占地与矿脉参数全部来自 `data.raw`（`PrototypeRegistry`）。

use std::collections::{BTreeMap, HashMap};
use std::f32::consts::{PI, TAU};
use std::path::PathBuf;

use fa_types::{resolve_mod_path, Prototype, PrototypeRegistry};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::assets::{load_locale_names, resolve_icon};

pub const TILE: f32 = 32.0;
pub const TPS: f32 = 60.0;
pub const MIN_ITEM_GAP: f32 = 0.26;
const BELT_REACH_TILES: f32 = 1.0;
const DT_SEC: f32 = 1.0 / TPS;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dir {
    North,
    East,
    South,
    West,
}

impl Dir {
    pub fn cw(self) -> Self {
        match self {
            Dir::North => Dir::East,
            Dir::East => Dir::South,
            Dir::South => Dir::West,
            Dir::West => Dir::North,
        }
    }

    pub fn opposite(self) -> Self {
        self.cw().cw()
    }

    pub fn dx(self) -> i32 {
        match self {
            Dir::East => 1,
            Dir::West => -1,
            _ => 0,
        }
    }

    pub fn dy(self) -> i32 {
        match self {
            Dir::South => 1,
            Dir::North => -1,
            _ => 0,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Dir::North => "north",
            Dir::East => "east",
            Dir::South => "south",
            Dir::West => "west",
        }
    }

    /// 直带图集行（已目检原版 `transport-belt.png` 箭头确认）。
    pub fn straight_belt_row(self) -> usize {
        match self {
            Dir::East => 0,
            Dir::West => 1,
            Dir::North => 2,
            Dir::South => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Dir::North => "北",
            Dir::East => "东",
            Dir::South => "南",
            Dir::West => "西",
        }
    }
}

/// 原版 `transport-belts.lua` 弯带行（0-based 行号，已对照图集放大图确认）。
pub fn belt_curve_row(in_from: Dir, out: Dir) -> Option<usize> {
    match (in_from, out) {
        (Dir::East, Dir::North) => Some(4),
        (Dir::North, Dir::East) => Some(5),
        (Dir::West, Dir::North) => Some(6),
        (Dir::North, Dir::West) => Some(7),
        (Dir::South, Dir::East) => Some(8),
        (Dir::East, Dir::South) => Some(9),
        (Dir::South, Dir::West) => Some(10),
        (Dir::West, Dir::South) => Some(11),
        _ => None,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BeltItem {
    pub item: String,
    /// 0 = 左车道，1 = 右车道。
    pub lane: u8,
    /// 格内位置 0..1。
    pub pos: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InserterData {
    /// 摆角弧度：0 = 抓取方向，PI = 放置方向。
    pub angle: f32,
    /// 每 tick 旋转弧度（`rotation_speed` 为圈/秒/tick 换算前的圈/tick 值乘 TAU）。
    pub rot_speed: f32,
    pub swing_sign: f32,
    pub holding: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DrillData {
    pub resource: String,
    pub mining_time: f32,
    pub speed: f32,
    pub progress: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entity {
    pub proto_type: String,
    pub name: String,
    /// 占地左上角 tile 坐标。
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// 传送带移动方向 / 机械臂放置方向 / 矿机出料方向。
    pub dir: Dir,
    pub belt_items: Vec<BeltItem>,
    pub belt_speed: f32,
    pub inv: BTreeMap<String, u32>,
    pub out_inv: BTreeMap<String, u32>,
    pub recipe: Option<String>,
    pub progress: f32,
    pub crafting: bool,
    pub crafting_speed: f32,
    pub craft_categories: Vec<String>,
    pub anim_phase: f32,
    pub inserter: Option<InserterData>,
    pub drill: Option<DrillData>,
}

impl Entity {
    pub fn is_belt(&self) -> bool {
        self.proto_type == "transport-belt"
    }

    pub fn center_tiles(&self) -> (f32, f32) {
        (
            self.x as f32 + self.w as f32 * 0.5,
            self.y as f32 + self.h as f32 * 0.5,
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecipeInfo {
    pub name: String,
    pub categories: Vec<String>,
    pub energy: f32,
    pub ingredients: Vec<(String, u32)>,
    pub results: Vec<(String, u32)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TerrainVariant {
    pub path: PathBuf,
    pub y_off: usize,
    pub cell_px: usize,
    pub line_length: usize,
    pub count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResourceCell {
    pub name: String,
    pub amount: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TreeInst {
    pub x: f32,
    pub y: f32,
    pub variant: usize,
}

fn parse_amount_list(v: Option<&Value>) -> Vec<(String, u32)> {
    let mut out = Vec::new();
    let Some(arr) = v.and_then(Value::as_array) else {
        return out;
    };
    for entry in arr {
        if entry.get("type").and_then(Value::as_str) == Some("fluid") {
            continue;
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| entry.get("1").and_then(Value::as_str))
            .or_else(|| entry.get(0).and_then(Value::as_str))
            .or_else(|| entry.as_str());
        let amount = entry
            .get("amount")
            .and_then(Value::as_u64)
            .or_else(|| entry.get("2").and_then(Value::as_u64))
            .or_else(|| entry.get(1).and_then(Value::as_u64))
            .unwrap_or(1) as u32;
        if let Some(n) = name {
            out.push((n.to_string(), amount.max(1)));
        }
    }
    out
}

fn box_size_tiles(raw: &Value) -> Option<(i32, i32)> {
    let parse = |key: &str| -> Option<(i32, i32)> {
        let b = raw.get(key)?.as_array()?;
        let tl = b.first()?.as_array()?;
        let br = b.get(1)?.as_array()?;
        let x0 = tl.first()?.as_f64()?;
        let y0 = tl.get(1)?.as_f64()?;
        let x1 = br.first()?.as_f64()?;
        let y1 = br.get(1)?.as_f64()?;
        let w = (x1 - x0).round() as i32;
        let h = (y1 - y0).round() as i32;
        (w > 0 && h > 0).then_some((w, h))
    };
    parse("selection_box").or_else(|| parse("collision_box"))
}

pub fn hash2(x: i32, y: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    h
}

fn hash_unit(x: i32, y: i32, seed: u32) -> f32 {
    (hash2(x, y, seed) & 0x00ff_ffff) as f32 / 16_777_216.0
}

fn value_noise(x: f32, y: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iy = y.floor() as i32;
    let fx = x - ix as f32;
    let fy = y - iy as f32;
    let sx = fx * fx * (3.0 - 2.0 * fx);
    let sy = fy * fy * (3.0 - 2.0 * fy);
    let a = hash_unit(ix, iy, seed);
    let b = hash_unit(ix + 1, iy, seed);
    let c = hash_unit(ix, iy + 1, seed);
    let d = hash_unit(ix + 1, iy + 1, seed);
    (a + (b - a) * sx) * (1.0 - sy) + (c + (d - c) * sx) * sy
}

/// 放置预检通过后的唯一创建计划；`can_place` 与 `place_at_tile` 共用同一判定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementPlan {
    pub name: String,
    pub proto_type: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// 放置拒绝原因：不静默补默认尺寸或用名称猜测原型类型。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementRejection {
    UnsupportedPrototype(String),
    MissingFootprint,
    Occupied(i32, i32),
    Water(i32, i32),
    MissingResource,
}

mod tile_keyed_usize {
    use std::collections::HashMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(
        map: &HashMap<(i32, i32), usize>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut entries: Vec<((i32, i32), usize)> =
            map.iter().map(|(key, value)| (*key, *value)).collect();
        entries.sort_unstable_by_key(|entry| entry.0);
        entries.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashMap<(i32, i32), usize>, D::Error> {
        let entries = Vec::<((i32, i32), usize)>::deserialize(deserializer)?;
        Ok(entries.into_iter().collect())
    }
}

mod tile_keyed_resource {
    use std::collections::HashMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::ResourceCell;

    pub fn serialize<S: Serializer>(
        map: &HashMap<(i32, i32), ResourceCell>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut entries: Vec<((i32, i32), ResourceCell)> =
            map.iter().map(|(key, value)| (*key, value.clone())).collect();
        entries.sort_unstable_by_key(|entry| entry.0);
        entries.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<HashMap<(i32, i32), ResourceCell>, D::Error> {
        let entries = Vec::<((i32, i32), ResourceCell)>::deserialize(deserializer)?;
        Ok(entries.into_iter().collect())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FactorySim {
    pub install_root: PathBuf,
    pub entities: Vec<Option<Entity>>,
    #[serde(with = "tile_keyed_usize")]
    pub tile_to_ent: HashMap<(i32, i32), usize>,
    #[serde(with = "tile_keyed_resource")]
    pub resource_tiles: HashMap<(i32, i32), ResourceCell>,
    pub trees: Vec<TreeInst>,
    pub terrain_variants: HashMap<String, Vec<TerrainVariant>>,
    pub recipes: BTreeMap<String, RecipeInfo>,
    pub smelting_by_input: HashMap<String, String>,
    pub locale: HashMap<String, String>,
    pub tick: u64,
    footprint: HashMap<String, (i32, i32)>,
    proto_types: HashMap<String, String>,
    belt_speeds: HashMap<String, f32>,
    inserter_rot: HashMap<String, f32>,
    crafting_speeds: HashMap<String, f32>,
    craft_cats: HashMap<String, Vec<String>>,
    drill_speeds: HashMap<String, f32>,
    resource_times: HashMap<String, f32>,
    tree_variants_count: usize,
    pub character_pos: (f32, f32),
}

impl FactorySim {
    pub fn new(install_root: PathBuf, registry: &PrototypeRegistry) -> Self {
        let mut sim = Self {
            install_root,
            entities: Vec::new(),
            tile_to_ent: HashMap::new(),
            resource_tiles: HashMap::new(),
            trees: Vec::new(),
            terrain_variants: HashMap::new(),
            recipes: BTreeMap::new(),
            smelting_by_input: HashMap::new(),
            locale: HashMap::new(),
            tick: 0,
            footprint: HashMap::new(),
            proto_types: HashMap::new(),
            belt_speeds: HashMap::new(),
            inserter_rot: HashMap::new(),
            crafting_speeds: HashMap::new(),
            craft_cats: HashMap::new(),
            drill_speeds: HashMap::new(),
            resource_times: HashMap::new(),
            tree_variants_count: 1,
            character_pos: (-2.5, 2.8),
        };

        let mut en_loc = load_locale_names(&sim.install_root, "en");
        let zh_loc = load_locale_names(&sim.install_root, "zh-CN");
        en_loc.extend(zh_loc);
        sim.locale = en_loc;

        for (ty, protos) in &registry.by_type {
            for (name, proto) in protos {
                let raw = &proto.raw;
                match ty.as_str() {
                    "transport-belt" => {
                        sim.proto_types.insert(name.clone(), ty.clone());
                        if let Some(fp) = box_size_tiles(raw) {
                            sim.footprint.insert(name.clone(), fp);
                        }
                        sim.belt_speeds.insert(
                            name.clone(),
                            raw.get("speed").and_then(Value::as_f64).unwrap_or(0.03125) as f32,
                        );
                    }
                    "inserter" => {
                        sim.proto_types.insert(name.clone(), ty.clone());
                        if let Some(fp) = box_size_tiles(raw) {
                            sim.footprint.insert(name.clone(), fp);
                        }
                        let rs = raw
                            .get("rotation_speed")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.014) as f32;
                        sim.inserter_rot.insert(name.clone(), rs * TAU);
                    }
                    "furnace" | "assembling-machine" | "lab" | "container"
                    | "mining-drill" | "electric-pole" => {
                        sim.proto_types.insert(name.clone(), ty.clone());
                        if let Some(fp) = box_size_tiles(raw) {
                            sim.footprint.insert(name.clone(), fp);
                        }
                        sim.crafting_speeds.insert(
                            name.clone(),
                            raw.get("crafting_speed").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                        );
                        if let Some(arr) = raw.get("crafting_categories").and_then(Value::as_array) {
                            sim.craft_cats.insert(
                                name.clone(),
                                arr.iter()
                                    .filter_map(|v| v.as_str())
                                    .map(str::to_string)
                                    .collect(),
                            );
                        }
                        if ty == "mining-drill" {
                            sim.drill_speeds.insert(
                                name.clone(),
                                raw.get("mining_speed").and_then(Value::as_f64).unwrap_or(0.5) as f32,
                            );
                        }
                    }
                    "resource" => {
                        let mt = raw
                            .get("minable")
                            .and_then(|m| m.get("mining_time"))
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0) as f32;
                        sim.resource_times.insert(name.clone(), mt.max(0.1));
                    }
                    "tile" => {
                        let mut variants = Vec::new();
                        if let Some(main) = raw
                            .get("variants")
                            .and_then(|v| v.get("main"))
                            .and_then(Value::as_array)
                        {
                            for v in main {
                                let size = v.get("size").and_then(Value::as_u64).unwrap_or(1);
                                if size != 1 {
                                    continue;
                                }
                                let Some(pic) = v.get("picture").and_then(Value::as_str) else {
                                    continue;
                                };
                                let Some(path) = resolve_mod_path(&sim.install_root, pic) else {
                                    continue;
                                };
                                if !path.is_file() {
                                    continue;
                                }
                                let scale = v.get("scale").and_then(Value::as_f64).unwrap_or(0.5) as f32;
                                let count = v.get("count").and_then(Value::as_u64).unwrap_or(16).max(1) as usize;
                                let line_length = v
                                    .get("line_length")
                                    .and_then(Value::as_u64)
                                    .map(|l| l.max(1) as usize)
                                    .unwrap_or(count);
                                let y_off = v.get("y").and_then(Value::as_u64).unwrap_or(0) as usize;
                                let cell_px = (TILE / scale).round() as usize;
                                variants.push(TerrainVariant {
                                    path,
                                    y_off,
                                    cell_px,
                                    line_length,
                                    count,
                                });
                            }
                        }
                        if !variants.is_empty() {
                            sim.terrain_variants.insert(name.clone(), variants);
                        }
                    }
                    _ => {}
                }
            }
        }

        if let Some(tree_proto) = registry.get("tree", "tree-01") {
            if let Some(vars) = tree_proto.raw.get("variations").and_then(Value::as_array) {
                sim.tree_variants_count = vars.len().max(1);
            }
        }

        if let Some(recipe_map) = registry.by_type.get("recipe") {
            for (name, proto) in recipe_map {
                let raw = &proto.raw;
                if raw.get("enabled").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                let categories: Vec<String> = raw
                    .get("categories")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str())
                            .map(str::to_string)
                            .collect()
                    })
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| vec!["crafting".to_string()]);
                let ingredients = parse_amount_list(raw.get("ingredients"));
                let mut results = parse_amount_list(raw.get("results"));
                if results.is_empty() {
                    if let Some(r) = raw.get("result").and_then(Value::as_str) {
                        let cnt = raw
                            .get("result_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(1)
                            .max(1) as u32;
                        results.push((r.to_string(), cnt));
                    }
                }
                if ingredients.is_empty() || results.is_empty() {
                    continue;
                }
                let energy = raw
                    .get("energy_required")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32;
                sim.recipes.insert(
                    name.clone(),
                    RecipeInfo {
                        name: name.clone(),
                        categories,
                        energy: energy.max(0.05),
                        ingredients,
                        results,
                    },
                );
            }
        }
        for (name, r) in &sim.recipes {
            if r.categories.iter().any(|c| c == "smelting") {
                if let Some((ing, _)) = r.ingredients.first() {
                    sim.smelting_by_input.entry(ing.clone()).or_insert_with(|| name.clone());
                }
            }
        }

        sim
    }

    pub fn footprint_size(&self, name: &str) -> Option<(i32, i32)> {
        self.footprint.get(name).copied()
    }

    /// 由原型注册表 type 决定的玩法类型；缺失表示该实体类型不在本运行时模拟范围内。
    pub fn proto_type(&self, name: &str) -> Option<&str> {
        self.proto_types.get(name).map(String::as_str)
    }

    pub fn belt_speed_for(&self, name: &str) -> f32 {
        self.belt_speeds.get(name).copied().unwrap_or(0.0)
    }

    pub fn display_name<'a>(&'a self, name: &'a str) -> &'a str {
        self.locale.get(name).map(String::as_str).unwrap_or(name)
    }

    pub fn item_icon_path(&self, registry: &PrototypeRegistry, item_name: &str) -> Option<PathBuf> {
        registry
            .get("item", item_name)
            .and_then(Prototype::first_icon)
            .and_then(|p| resolve_icon(&self.install_root, &p))
    }

    pub fn terrain_tile_name(&self, tx: i32, ty: i32) -> &'static str {
        let inside_land = tx > -44 && tx < 50 && ty > -36 && ty < 40;
        let n1 = value_noise(tx as f32 * 0.055, ty as f32 * 0.055, 11);
        let n2 = value_noise(tx as f32 * 0.11 + 31.7, ty as f32 * 0.11 + 17.3, 29);
        let n3 = value_noise(tx as f32 * 0.23, ty as f32 * 0.23, 47);
        if !inside_land && n1 < 0.28 {
            return "water";
        }
        if !inside_land && n1 < 0.33 {
            return "sand-1";
        }
        if n2 > 0.76 {
            return "dirt-1";
        }
        if n3 > 0.82 {
            return "grass-3";
        }
        "grass-1"
    }

    fn can_receive_belt(&self, target_idx: usize, from_dir: Dir) -> bool {
        self.entities[target_idx]
            .as_ref()
            .filter(|e| e.is_belt())
            .map(|b| b.dir != from_dir.opposite())
            .unwrap_or(false)
    }

    fn belt_has_space(items: &[BeltItem], lane: u8, pos: f32) -> bool {
        !items
            .iter()
            .any(|it| it.lane == lane && (it.pos - pos).abs() < MIN_ITEM_GAP * 0.85)
    }

    fn belt_insert(&mut self, idx: usize, item: BeltItem) -> bool {
        let Some(Some(ent)) = self.entities.get_mut(idx) else {
            return false;
        };
        if Self::belt_has_space(&ent.belt_items, item.lane, item.pos) {
            ent.belt_items.push(item);
            true
        } else {
            false
        }
    }

    fn belt_row_for(&self, idx: usize) -> usize {
        let Some(Some(ent)) = self.entities.get(idx) else {
            return 0;
        };
        let (x, y, dir) = (ent.x, ent.y, ent.dir);
        for (ox, oy) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
            if let Some(other_idx) = self.tile_to_ent.get(&(x + ox, y + oy)) {
                if let Some(Some(nb)) = self.entities.get(*other_idx) {
                    if nb.is_belt() && nb.dir.dx() == -ox && nb.dir.dy() == -oy {
                        // nb 向 (x,y) 推入物品，物品运动方向为 nb.dir（此处轴正交）。
                        if let Some(r) = belt_curve_row(nb.dir, dir) {
                            return r;
                        }
                    }
                }
            }
        }
        dir.straight_belt_row()
    }

    pub fn belt_row(&self, idx: usize) -> usize {
        self.belt_row_for(idx)
    }

    fn tick_belts(&mut self) {
        let mut belt_indices: Vec<usize> = self
            .entities
            .iter()
            .enumerate()
            .filter_map(|(i, e)| e.as_ref().filter(|e| e.is_belt()).map(|_| i))
            .collect();
        // 下游优先：沿自身行进方向投影越大越先更新。
        belt_indices.sort_by(|&a, &b| {
            let ea = self.entities[a].as_ref().unwrap();
            let eb = self.entities[b].as_ref().unwrap();
            let pa = (ea.x as f32 + 0.5) * ea.dir.dx() as f32 + (ea.y as f32 + 0.5) * ea.dir.dy() as f32;
            let pb = (eb.x as f32 + 0.5) * eb.dir.dx() as f32 + (eb.y as f32 + 0.5) * eb.dir.dy() as f32;
            pb.partial_cmp(&pa).unwrap_or(std::cmp::Ordering::Equal)
        });

        // 待迁移表：(from_idx, item_pos_idx, to_idx, lane)
        let mut transfers: Vec<(usize, usize, usize, u8)> = Vec::new();

        for idx in belt_indices {
            let Some(ent) = self.entities[idx].as_ref() else {
                continue;
            };
            let (ex, ey, dir, speed) = (ent.x, ent.y, ent.dir, ent.belt_speed);
            let mut items = std::mem::take(&mut self.entities[idx].as_mut().unwrap().belt_items);
            items.sort_by(|a, b| {
                b.pos
                    .partial_cmp(&a.pos)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.lane.cmp(&b.lane))
            });
            let mut ahead_pos: [Option<f32>; 2] = [None, None];
            for (i, it) in items.iter_mut().enumerate() {
                let mut desired = (it.pos + speed).min(0.999);
                if let Some(ap) = ahead_pos[it.lane as usize] {
                    desired = desired.min(ap - MIN_ITEM_GAP).max(0.0);
                }
                if it.pos + speed >= 1.0 && it.pos >= ahead_pos[it.lane as usize].unwrap_or(1.0) - MIN_ITEM_GAP - 0.001 {
                    // 尝试跨格推进：仅允许排在该车道最前方的物品跨格。
                    let ntx = ex + dir.dx();
                    let nty = ey + dir.dy();
                    let target_idx = self.tile_to_ent.get(&(ntx, nty)).copied();
                    if let Some(ti) = target_idx.filter(|&t| self.can_receive_belt(t, dir)) {
                        transfers.push((idx, i, ti, it.lane));
                    }
                }
                it.pos = desired.max(0.0);
                ahead_pos[it.lane as usize] = Some(it.pos);
            }
            self.entities[idx].as_mut().unwrap().belt_items = items;
        }

        // 按 (from, item_idx 降序) 执行迁移，保证删除索引稳定。
        transfers.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        for (from, item_idx, to, lane) in transfers {
            let removed = {
                let items = &mut self.entities[from].as_mut().unwrap().belt_items;
                if item_idx < items.len() {
                    Some(items.remove(item_idx))
                } else {
                    None
                }
            };
            if let Some(it) = removed {
                let moved = self.belt_insert(to, BeltItem {
                    item: it.item.clone(),
                    lane,
                    pos: 0.02,
                });
                if !moved {
                    self.entities[from]
                        .as_mut()
                        .unwrap()
                        .belt_items
                        .insert(item_idx, BeltItem { pos: 0.95, ..it });
                }
            }
        }
    }

    fn inv_total(inv: &BTreeMap<String, u32>) -> u32 {
        inv.values().sum()
    }

    fn drop_to_target(&mut self, ttx: i32, tty: i32, tip_wx: f32, tip_wy: f32, item_name: &str) -> bool {
        let Some(&idx) = self.tile_to_ent.get(&(ttx, tty)) else {
            return false;
        };
        let is_belt = self.entities[idx]
            .as_ref()
            .map(|e| e.is_belt())
            .unwrap_or(false);
        if is_belt {
            let (bdir, lane_pos) = {
                let b = self.entities[idx].as_ref().unwrap();
                let ox = tip_wx - (b.x as f32 + 0.5);
                let oy = tip_wy - (b.y as f32 + 0.5);
                let fx = b.dir.dx() as f32;
                let fy = b.dir.dy() as f32;
                let lx = b.dir.dy() as f32;
                let ly = -b.dir.dx() as f32;
                let left_off = ox * lx + oy * ly;
                let long = ox * fx + oy * fy;
                let lane = if left_off >= 0.0 { 0u8 } else { 1u8 };
                (b.dir, (lane, (long + 0.5).clamp(0.08, 0.92)))
            };
            let _ = bdir;
            let (lane, pos) = lane_pos;
            if self.belt_insert(idx, BeltItem { item: item_name.to_string(), lane, pos }) {
                return true;
            }
            return self.belt_insert(idx, BeltItem {
                item: item_name.to_string(),
                lane: 1 - lane,
                pos,
            });
        }

        let proto_type = self.entities[idx].as_ref().unwrap().proto_type.clone();
        match proto_type.as_str() {
            "container" => {
                let inv = &mut self.entities[idx].as_mut().unwrap().inv;
                if Self::inv_total(inv) >= 200 || inv.get(item_name).copied().unwrap_or(0) >= 100 {
                    return false;
                }
                *inv.entry(item_name.to_string()).or_insert(0) += 1;
                true
            }
            "furnace" | "assembling-machine" => {
                let accept = if proto_type == "furnace" {
                    self.smelting_by_input.contains_key(item_name)
                } else {
                    let rname = self.entities[idx].as_ref().and_then(|e| e.recipe.clone());
                    rname
                        .and_then(|n| self.recipes.get(&n))
                        .map(|r| r.ingredients.iter().any(|(n, _)| n == item_name))
                        .unwrap_or(false)
                };
                if !accept {
                    return false;
                }
                let inv = &mut self.entities[idx].as_mut().unwrap().inv;
                if inv.get(item_name).copied().unwrap_or(0) >= 30 {
                    return false;
                }
                *inv.entry(item_name.to_string()).or_insert(0) += 1;
                true
            }
            _ => false,
        }
    }

    fn pick_from_target(&mut self, ttx: i32, tty: i32, tip_wx: f32, tip_wy: f32) -> Option<String> {
        let &idx = self.tile_to_ent.get(&(ttx, tty))?;
        let ent = self.entities[idx].as_ref()?;
        if ent.is_belt() {
            let items = &ent.belt_items;
            let mut best: Option<(usize, f32)> = None;
            for (i, it) in items.iter().enumerate() {
                let fx = ent.dir.dx() as f32;
                let fy = ent.dir.dy() as f32;
                let lx = ent.dir.dy() as f32;
                let ly = -ent.dir.dx() as f32;
                let lane_off = if it.lane == 0 { 0.22 } else { -0.22 };
                let wx = ent.x as f32 + 0.5 + fx * (it.pos - 0.5) + lx * lane_off;
                let wy = ent.y as f32 + 0.5 + fy * (it.pos - 0.5) + ly * lane_off;
                let d = ((wx - tip_wx).powi(2) + (wy - tip_wy).powi(2)).sqrt();
                if d <= 0.48 && best.map(|(_, bd)| d < bd).unwrap_or(true) {
                    best = Some((i, d));
                }
            }
            let (i, _) = best?;
            return Some(self.entities[idx].as_mut().unwrap().belt_items.remove(i).item);
        }
        let proto_type = ent.proto_type.as_str();
        let use_out = matches!(proto_type, "furnace" | "assembling-machine" | "mining-drill");
        let inv = if use_out {
            &ent.out_inv
        } else {
            &ent.inv
        };
        let key = inv.iter().find(|(_, cnt)| **cnt > 0).map(|(k, _)| k.clone())?;
        let target_map = if use_out {
            &mut self.entities[idx].as_mut().unwrap().out_inv
        } else {
            &mut self.entities[idx].as_mut().unwrap().inv
        };
        if let Some(c) = target_map.get_mut(&key) {
            *c -= 1;
            if *c == 0 {
                target_map.remove(&key);
            }
        }
        Some(key)
    }

    fn tick_inserters(&mut self) {
        let mut pickups: Vec<(usize, i32, i32, f32, f32)> = Vec::new();
        let mut drops: Vec<(usize, i32, i32, f32, f32)> = Vec::new();

        for idx in 0..self.entities.len() {
            let Some(ent) = self.entities[idx].as_mut() else {
                continue;
            };
            let (sx, sy) = ent.center_tiles();
            let dir = ent.dir;
            let Some(ins) = &mut ent.inserter else {
                continue;
            };
            let target = if ins.holding.is_some() { PI } else { 0.0 };
            let diff = target - ins.angle;
            if diff.abs() > 0.0001 {
                let step = ins.rot_speed.min(diff.abs()) * diff.signum();
                ins.angle = (ins.angle + step).clamp(0.0, PI);
            }
            if (ins.angle - target).abs() <= 0.001 {
                let pickup_angle = (-(dir.dy() as f32)).atan2(-(dir.dx() as f32));
                let cur_a = pickup_angle + ins.swing_sign * ins.angle;
                let tip_wx = sx + cur_a.cos() * BELT_REACH_TILES;
                let tip_wy = sy + cur_a.sin() * BELT_REACH_TILES;
                let ttx = tip_wx.floor() as i32;
                let tty = tip_wy.floor() as i32;
                if ins.holding.is_some() {
                    drops.push((idx, ttx, tty, tip_wx, tip_wy));
                } else {
                    pickups.push((idx, ttx, tty, tip_wx, tip_wy));
                }
            }
        }

        // Jactorio 式阶段末队列：先统一放置，再统一抓取。
        for (idx, ttx, tty, tip_wx, tip_wy) in drops {
            let item = self.entities[idx]
                .as_ref()
                .and_then(|e| e.inserter.as_ref())
                .and_then(|ins| ins.holding.clone());
            if let Some(item) = item {
                if self.drop_to_target(ttx, tty, tip_wx, tip_wy, &item) {
                    if let Some(ins) = self.entities[idx].as_mut().and_then(|e| e.inserter.as_mut()) {
                        ins.holding = None;
                    }
                }
            }
        }
        for (idx, ttx, tty, tip_wx, tip_wy) in pickups {
            let item = self.pick_from_target(ttx, tty, tip_wx, tip_wy);
            if let Some(item) = item {
                if let Some(ins) = self.entities[idx].as_mut().and_then(|e| e.inserter.as_mut()) {
                    ins.holding = Some(item);
                }
            }
        }
    }

    fn tick_machines(&mut self) {
        let mut drill_outputs: Vec<(usize, String)> = Vec::new();

        for idx in 0..self.entities.len() {
            if self.entities[idx].is_none() {
                continue;
            }
            // 矿机（扣减占地内矿脉真实储量，储量耗尽则矿格消失、矿机停工）
            let (ex, ey, fw, fh) = {
                let e = self.entities[idx].as_ref().unwrap();
                (e.x, e.y, e.w, e.h)
            };
            if let Some(d) = self.entities[idx].as_mut().and_then(|e| e.drill.as_mut()) {
                if d.speed > 0.0 {
                    d.progress += DT_SEC * d.speed;
                    if d.progress >= d.mining_time {
                        let mut found_tile = None;
                        for ty in ey..ey + fh {
                            for tx in ex..ex + fw {
                                if let Some(cell) = self.resource_tiles.get(&(tx, ty)) {
                                    if cell.name == d.resource && cell.amount > 0 {
                                        found_tile = Some((tx, ty));
                                        break;
                                    }
                                }
                            }
                            if found_tile.is_some() {
                                break;
                            }
                        }
                        d.progress = 0.0;
                        if let Some(pos) = found_tile {
                            if let Some(cell) = self.resource_tiles.get_mut(&pos) {
                                cell.amount = cell.amount.saturating_sub(1);
                                if cell.amount == 0 {
                                    self.resource_tiles.remove(&pos);
                                }
                            }
                            drill_outputs.push((idx, d.resource.clone()));
                        }
                    }
                }
            }

            let proto_type = self.entities[idx].as_ref().unwrap().proto_type.clone();
            if proto_type != "furnace" && proto_type != "assembling-machine" {
                continue;
            }

            let recipe_name: Option<String> = {
                let ent = self.entities[idx].as_ref().unwrap();
                if proto_type == "furnace" {
                    if ent.crafting {
                        ent.recipe.clone()
                    } else {
                        ent.inv
                            .iter()
                            .filter(|(_, cnt)| **cnt > 0)
                            .find_map(|(item, _)| self.smelting_by_input.get(item).cloned())
                    }
                } else {
                    ent.recipe.clone()
                }
            };
            let Some(rname) = recipe_name else {
                continue;
            };
            let Some(recipe) = self.recipes.get(&rname).cloned() else {
                continue;
            };

            let ent = self.entities[idx].as_mut().unwrap();
            if ent.crafting {
                ent.progress += DT_SEC * ent.crafting_speed;
                ent.anim_phase += 1.0;
                if ent.progress >= recipe.energy {
                    for (r_item, r_amt) in &recipe.results {
                        let total_out = Self::inv_total(&ent.out_inv);
                        if total_out + *r_amt <= 200 {
                            *ent.out_inv.entry(r_item.clone()).or_insert(0) += *r_amt;
                        }
                    }
                    ent.crafting = false;
                    ent.progress = 0.0;
                }
                continue;
            }

            if proto_type == "assembling-machine"
                && !ent.craft_categories.is_empty()
                && !recipe
                    .categories
                    .iter()
                    .any(|c| ent.craft_categories.contains(c))
            {
                continue;
            }

            let total_out = Self::inv_total(&ent.out_inv);
            let out_room = total_out < 40;
            let has_all = recipe
                .ingredients
                .iter()
                .all(|(n, a)| ent.inv.get(n).copied().unwrap_or(0) >= *a);
            if has_all && out_room {
                for (n, a) in &recipe.ingredients {
                    if let Some(c) = ent.inv.get_mut(n) {
                        *c = c.saturating_sub(*a);
                        if *c == 0 {
                            ent.inv.remove(n);
                        }
                    }
                }
                ent.crafting = true;
                ent.progress = 0.0;
                if proto_type == "furnace" {
                    ent.recipe = Some(recipe.name.clone());
                }
            }
        }

        for (idx, ore) in drill_outputs {
            let Some(ent) = self.entities[idx].as_ref() else {
                continue;
            };
            let (x, y, w, h, dir, name) = (ent.x, ent.y, ent.w, ent.h, ent.dir, ent.name.clone());
            let _ = name;
            let (otx, oty) = match dir {
                Dir::South => (x + w / 2, y + h),
                Dir::North => (x + w / 2, y - 1),
                Dir::East => (x + w, y + h / 2),
                Dir::West => (x - 1, y + h / 2),
            };
            // 先尝试放到出料格传送带中心车道，放不进则进矿机内部输出缓存供机械臂抓。
            let mut dropped = false;
            if let Some(&bidx) = self.tile_to_ent.get(&(otx, oty)) {
                if self.entities[bidx].as_ref().map(|e| e.is_belt()).unwrap_or(false) {
                    for lane in 0u8..2 {
                        for try_pos in [0.5f32, 0.2, 0.8] {
                            if self.belt_insert(bidx, BeltItem {
                                item: ore.clone(),
                                lane,
                                pos: try_pos,
                            }) {
                                dropped = true;
                                break;
                            }
                        }
                        if dropped {
                            break;
                        }
                    }
                }
            }
            if !dropped {
                if let Some(ent) = self.entities[idx].as_mut() {
                    if Self::inv_total(&ent.out_inv) < 30 {
                        *ent.out_inv.entry(ore).or_insert(0) += 1;
                    }
                }
            }
        }
    }

    pub fn tick(&mut self) {
        self.tick += 1;
        self.tick_belts();
        self.tick_machines();
        self.tick_inserters();
    }

    fn make_entity(&self, plan: &PlacementPlan, dir: Dir) -> Option<Entity> {
        let proto_type = plan.proto_type.clone();
        let (x, y, w, h) = (plan.x, plan.y, plan.w, plan.h);

        let inserter = if proto_type == "inserter" {
            Some(InserterData {
                angle: 0.0,
                rot_speed: self.inserter_rot.get(&plan.name).copied().unwrap_or(0.088),
                swing_sign: 1.0,
                holding: None,
            })
        } else {
            None
        };
        let drill = if proto_type == "mining-drill" {
            // 取 footprint 内第一块矿脉决定开采资源类型。
            let mut found = None;
            for ty in y..y + h {
                for tx in x..x + w {
                    if let Some(rc) = self.resource_tiles.get(&(tx, ty)) {
                        found = Some(rc.name.clone());
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            let res = found?;
            let mt = self.resource_times.get(&res).copied().unwrap_or(1.0);
            Some(DrillData {
                resource: res,
                mining_time: mt,
                speed: self.drill_speeds.get(&plan.name).copied().unwrap_or(0.5),
                progress: 0.0,
            })
        } else {
            None
        };
        let belt_speed = if proto_type == "transport-belt" {
            self.belt_speeds.get(&plan.name).copied().unwrap_or(0.03125)
        } else {
            0.0
        };
        let craft_categories = self.craft_cats.get(&plan.name).cloned().unwrap_or_else(|| {
            if proto_type == "furnace" {
                vec!["smelting".to_string()]
            } else {
                vec!["crafting".to_string()]
            }
        });
        Some(Entity {
            proto_type,
            name: plan.name.clone(),
            x,
            y,
            w,
            h,
            dir,
            belt_items: Vec::new(),
            belt_speed,
            inv: BTreeMap::new(),
            out_inv: BTreeMap::new(),
            recipe: None,
            progress: 0.0,
            crafting: false,
            crafting_speed: self.crafting_speeds.get(&plan.name).copied().unwrap_or(1.0),
            craft_categories,
            anim_phase: 0.0,
            inserter,
            drill,
        })
    }

    fn insert_slot(&mut self, ent: Entity) -> usize {
        let idx = self.entities.len();
        for ty in ent.y..ent.y + ent.h {
            for tx in ent.x..ent.x + ent.w {
                self.tile_to_ent.insert((tx, ty), idx);
            }
        }
        self.entities.push(Some(ent));
        idx
    }

    /// 统一放置预检：类型、尺寸、占位、地形与矿机资源全部在此判定。
    pub fn preflight_place(
        &self,
        name: &str,
        center_tx: i32,
        center_ty: i32,
    ) -> Result<PlacementPlan, PlacementRejection> {
        let Some(proto_type) = self.proto_types.get(name).cloned() else {
            return Err(PlacementRejection::UnsupportedPrototype(name.to_string()));
        };
        let Some(&(w, h)) = self.footprint.get(name) else {
            return Err(PlacementRejection::MissingFootprint);
        };
        if w <= 0 || h <= 0 {
            return Err(PlacementRejection::MissingFootprint);
        }
        let x = center_tx - w / 2;
        let y = center_ty - h / 2;
        let mut has_resource = false;
        for ty in y..y + h {
            for tx in x..x + w {
                if self.tile_to_ent.contains_key(&(tx, ty)) {
                    return Err(PlacementRejection::Occupied(tx, ty));
                }
                if self.terrain_tile_name(tx, ty) == "water" {
                    return Err(PlacementRejection::Water(tx, ty));
                }
                if self.resource_tiles.contains_key(&(tx, ty)) {
                    has_resource = true;
                }
            }
        }
        if proto_type == "mining-drill" && !has_resource {
            return Err(PlacementRejection::MissingResource);
        }
        Ok(PlacementPlan {
            name: name.to_string(),
            proto_type,
            x,
            y,
            w,
            h,
        })
    }

    pub fn can_place(&self, name: &str, center_tx: i32, center_ty: i32) -> bool {
        self.preflight_place(name, center_tx, center_ty).is_ok()
    }

    pub fn place_at_tile(&mut self, name: &str, center_tx: i32, center_ty: i32, dir: Dir) -> bool {
        let Ok(plan) = self.preflight_place(name, center_tx, center_ty) else {
            return false;
        };
        let Some(mut ent) = self.make_entity(&plan, dir) else {
            return false;
        };
        if ent.proto_type == "assembling-machine" {
            ent.recipe = self.default_assembler_recipe(&ent.craft_categories);
        }
        self.insert_slot(ent);
        true
    }

    pub fn remove_at_tile(&mut self, tx: i32, ty: i32) -> bool {
        let Some(&idx) = self.tile_to_ent.get(&(tx, ty)) else {
            return false;
        };
        if let Some(ent) = self.entities[idx].take() {
            for ty in ent.y..ent.y + ent.h {
                for tx in ent.x..ent.x + ent.w {
                    self.tile_to_ent.remove(&(tx, ty));
                }
            }
            true
        } else {
            false
        }
    }

    pub fn default_assembler_recipe(&self, cats: &[String]) -> Option<String> {
        if let Some(r) = self.recipes.get("iron-gear-wheel") {
            if r.categories.iter().any(|c| cats.contains(c)) {
                return Some(r.name.clone());
            }
        }
        self.recipes
            .values()
            .find(|r| {
                r.energy <= 2.0
                    && r.ingredients.len() == 1
                    && r.categories.iter().any(|c| cats.contains(c))
            })
            .map(|r| r.name.clone())
    }

    pub fn place_starter_top_left(&mut self, name: &str, tx: i32, ty: i32, dir: Dir) -> Option<usize> {
        let (w, h) = self.footprint.get(name).copied()?;
        let center_tx = tx + (w / 2);
        let center_ty = ty + (h / 2);
        let plan = self.preflight_place(name, center_tx, center_ty).ok()?;
        let mut ent = self.make_entity(&plan, dir)?;
        if ent.proto_type == "assembling-machine" {
            ent.recipe = self.default_assembler_recipe(&ent.craft_categories);
        }
        Some(self.insert_slot(ent))
    }

    pub fn seed_belt(&mut self, tx: i32, ty: i32, item: &str, lane_mask: u8) {
        let Some(&idx) = self.tile_to_ent.get(&(tx, ty)) else {
            return;
        };
        if !self.entities[idx].as_ref().map(|e| e.is_belt()).unwrap_or(false) {
            return;
        }
        for lane in 0u8..2 {
            if (lane_mask & (1 << lane)) == 0 {
                continue;
            }
            let mut pos = 0.12;
            while pos < 0.96 {
                self.belt_insert(idx, BeltItem {
                    item: item.to_string(),
                    lane,
                    pos,
                });
                pos += 0.3;
            }
        }
    }

    /// 初始化一片有真实地形、矿脉、开采-冶炼-组装产线的工厂场景。
    pub fn build_starter_world(&mut self) {
        // 铁矿脉（西北）与铜矿脉（东侧偏北）及煤脉（西侧远处）。
        self.fill_resource_patch("iron-ore", -7.5, -8.5, 8.5, 101);
        self.fill_resource_patch("copper-ore", 21.0, -7.0, 7.0, 202);
        self.fill_resource_patch("coal", -24.0, 6.0, 6.5, 303);

        // 1) 铁矿电钻 -> 原料带（y = -5 向东）。
        for tx in -12..=15 {
            self.place_starter_top_left("transport-belt", tx, -5, Dir::East);
        }
        for &dx in &[-12, -7, -2] {
            if let Some(di) = self.place_starter_top_left("electric-mining-drill", dx, -8, Dir::South) {
                let _ = di;
            }
        }

        // 2) 原料带 -> 机械臂 -> 5 座石炉（2x2，y = -3..-2） -> 铁 plate 带（y = 0）。
        let furnace_xs = [-10, -7, -4, -1, 2];
        for &fx in &furnace_xs {
            self.place_starter_top_left("stone-furnace", fx, -3, Dir::South);
            self.place_starter_top_left("inserter", fx, -4, Dir::South);
            self.place_starter_top_left("inserter", fx, -1, Dir::South);
        }
        for tx in -14..=20 {
            self.place_starter_top_left("transport-belt", tx, 0, Dir::East);
        }
        // 预填部分炉料与初始带上物料（等价于读档时刻的现场状态），产线立即处于工作状态。
        for (i, e) in self.entities.iter_mut().enumerate() {
            let _ = i;
            if let Some(ent) = e {
                if ent.proto_type == "furnace" && ent.y == -3 {
                    ent.inv.insert("iron-ore".to_string(), 16);
                }
            }
        }
        for tx in -13..=19 {
            self.seed_belt(tx, -5, "iron-ore", 0b11);
            if tx % 2 == 0 {
                self.seed_belt(tx, 0, "iron-plate", 0b01);
            }
        }

        // 3) 铁 plate 组装齿轮（3x3 组装机，y = 2..4）与输出齿轮红带（y = 6 向东）。
        for &ax in &[3, 8] {
            if let Some(ai) = self.place_starter_top_left("assembling-machine-1", ax, 2, Dir::South) {
                if let Some(Some(e)) = self.entities.get_mut(ai) {
                    e.inv.insert("iron-plate".to_string(), 30);
                }
                self.place_starter_top_left("inserter", ax + 1, 1, Dir::South);
                self.place_starter_top_left("inserter", ax + 1, 5, Dir::South);
            }
        }
        for tx in -6..=18 {
            self.place_starter_top_left("fast-transport-belt", tx, 6, Dir::East);
        }
        // 右端弯带向南再向东（验证弯带贴图行与转向）。
        self.place_starter_top_left("transport-belt", 19, 6, Dir::South);
        for ty in 7..=11 {
            self.place_starter_top_left("transport-belt", 19, ty, Dir::South);
        }
        self.place_starter_top_left("transport-belt", 19, 12, Dir::East);
        for tx in 20..=27 {
            self.place_starter_top_left("transport-belt", tx, 12, Dir::East);
        }
        for tx in -5..=17 {
            self.seed_belt(tx, 6, "iron-gear-wheel", 0b01);
        }
        self.place_starter_top_left("iron-chest", 24, 14, Dir::South);
        self.place_starter_top_left("inserter", 24, 13, Dir::South);

        // 4) 铜矿电钻 -> 铜炉 -> 铜板带（下方支线）。
        for &dx in &[-13, -9] {
            self.place_starter_top_left("electric-mining-drill", dx, 7, Dir::South);
        }
        for tx in -14..=-2 {
            self.place_starter_top_left("transport-belt", tx, 10, Dir::East);
        }
        // 铜钻放在 (dx,7) 时 3x3 占地为 y=7..9，南出料格 y=10 正好接上铜矿带。
        for &fx in &[-12, -9, -6] {
            self.place_starter_top_left("stone-furnace", fx, 12, Dir::South);
            self.place_starter_top_left("inserter", fx, 11, Dir::South);
            self.place_starter_top_left("inserter", fx, 14, Dir::South);
        }
        for ent_opt in &mut self.entities {
            if let Some(ent) = ent_opt {
                if ent.proto_type == "furnace" && ent.y == 12 {
                    ent.inv.insert("copper-ore".to_string(), 16);
                }
            }
        }
        for tx in -13..=-3 {
            self.seed_belt(tx, 10, "copper-ore", 0b10);
        }
        for tx in -14..=6 {
            self.place_starter_top_left("transport-belt", tx, 15, Dir::East);
            self.seed_belt(tx, 15, "copper-plate", 0b01);
        }

        // 5) 实验室与电线杆装饰（真实原型精灵）。
        self.place_starter_top_left("lab", 8, 11, Dir::South);
        for &(px, py) in &[(-2, -2), (6, -2), (-4, 8), (14, 9)] {
            self.place_starter_top_left("small-electric-pole", px, py, Dir::South);
        }

        // 6) 外围树林（跳过矿脉、占地与水面）。
        for ty in -40..=36 {
            for tx in -46..=52 {
                if (tx > -18 && tx < 30 && ty > -14 && ty < 19)
                    || self.tile_to_ent.contains_key(&(tx, ty))
                    || self.resource_tiles.contains_key(&(tx, ty))
                    || self.terrain_tile_name(tx, ty) == "water"
                {
                    continue;
                }
                let h = hash2(tx, ty, 777);
                if h % 97 < 2 {
                    let jx = (hash_unit(tx, ty, 778) - 0.5) * 0.6;
                    let jy = (hash_unit(tx, ty, 779) - 0.5) * 0.6;
                    self.trees.push(TreeInst {
                        x: tx as f32 + 0.5 + jx,
                        y: ty as f32 + 0.5 + jy,
                        variant: (hash2(tx, ty, 780) % 6) as usize,
                    });
                }
            }
        }
    }

    fn fill_resource_patch(&mut self, name: &str, cx: f32, cy: f32, radius: f32, seed: u32) {
        let r = radius.ceil() as i32 + 3;
        for ty in (cy as i32) - r..=(cy as i32) + r {
            for tx in (cx as i32) - r..=(cx as i32) + r {
                let wx = tx as f32 + 0.5;
                let wy = ty as f32 + 0.5;
                let dist = ((wx - cx).powi(2) + (wy - cy).powi(2)).sqrt();
                let edge = value_noise(wx * 0.45, wy * 0.45, seed) * 2.6;
                if dist < radius * 0.85 + edge {
                    self.resource_tiles.insert((tx, ty), ResourceCell {
                        name: name.to_string(),
                        amount: 400 + (hash2(tx, ty, seed + 1) % 600),
                    });
                }
            }
        }
    }
}
