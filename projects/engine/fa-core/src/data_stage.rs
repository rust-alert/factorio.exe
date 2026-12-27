//! Factorio 数据阶段：在用户安装树上执行 `core` / `base` 的 Lua 原型脚本。
//!
//! 脚本与素材不进仓库。本模块只提供运行时与 `data.raw` 导出。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fa_types::{Prototype, PrototypeRegistry};
use mlua::{Lua, LuaSerdeExt, Table, Value as LuaValue};
use serde_json::Value as JsonValue;
use tracing::info;

use crate::serpent_lua::SERPENT_LUA;

/// 数据阶段失败。
#[derive(Debug)]
pub struct DataStageError(pub String);

impl std::fmt::Display for DataStageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for DataStageError {}

impl From<mlua::Error> for DataStageError {
    fn from(e: mlua::Error) -> Self {
        Self(e.to_string())
    }
}

impl From<String> for DataStageError {
    fn from(s: String) -> Self {
        Self(s)
    }
}

#[derive(Debug, Clone)]
struct ModInfo {
    name: String,
    version: String,
    root: PathBuf,
}

/// 对安装根运行 `core` → `base` 数据阶段，导出 [`PrototypeRegistry`]。
pub fn run_data_stage(install_root: &Path) -> Result<PrototypeRegistry, DataStageError> {
    let data_root = install_root.join("data");
    if !data_root.is_dir() {
        return Err(DataStageError(format!(
            "未找到 data/：{}",
            data_root.display()
        )));
    }

    let core = load_mod_info(&data_root.join("core"))?;
    let base = load_mod_info(&data_root.join("base"))?;
    let mods = vec![core, base];
    for m in &mods {
        let entry = m.root.join("data.lua");
        if !entry.is_file() {
            return Err(DataStageError(format!(
                "缺少 {}：每个模组必须有 data.lua",
                entry.display()
            )));
        }
    }

    let lua = Lua::new();
    // Factorio 数据阶段禁用 io/os 的随意访问。保留基础库。
    let mod_map: BTreeMap<String, String> = mods
        .iter()
        .map(|m| (m.name.clone(), m.version.clone()))
        .collect();

    inject_globals(&lua, &mod_map)?;
    install_require(&lua, install_root, &mods)?;

    // dataloader 定义全局 `data`
    {
        let core_lualib = mods[0].root.join("lualib");
        set_active_paths(&lua, &mods[0].root, &core_lualib)?;
        lua.load(r#"require("dataloader")"#)
            .set_name("bootstrap/dataloader")
            .exec()?;
    }

    let stages = ["data.lua", "data-updates.lua", "data-final-fixes.lua"];
    for stage in stages {
        // data-updates 依赖 defines.prototypes.*（由原版引擎注入）。我们按 data.raw 回填。
        if stage != "data.lua" {
            sync_defines_prototypes(&lua)?;
        }
        for m in &mods {
            let file = m.root.join(stage);
            if !file.is_file() {
                continue;
            }
            let core_lualib = mods[0].root.join("lualib");
            set_active_paths(&lua, &m.root, &core_lualib)?;
            let src = fs::read_to_string(&file).map_err(|e| {
                DataStageError(format!("读取 {} 失败：{e}", file.display()))
            })?;
            let name = format!("{}/{}", m.name, stage);
            info!(mod_name = %m.name, stage, "执行数据阶段脚本");
            lua.load(&src).set_name(name).exec().map_err(|e| {
                DataStageError(format!(
                    "执行 {}/{} 失败：{e}",
                    m.name,
                    stage
                ))
            })?;
        }
        if stage == "data.lua" {
            sync_defines_prototypes(&lua)?;
        }
    }

    let registry = export_registry(&lua, &mod_map)?;
    info!(
        total = registry.total_count(),
        items = registry.count_type("item"),
        recipes = registry.count_type("recipe"),
        entities = registry.count_type("assembling-machine")
            + registry.count_type("transport-belt")
            + registry.count_type("container")
            + registry.count_type("furnace")
            + registry.count_type("mining-drill")
            + registry.count_type("inserter")
            + registry.count_type("electric-pole")
            + registry.count_type("lab")
            + registry.count_type("radar")
            + registry.count_type("roboport")
            + registry.count_type("ammo-turret")
            + registry.count_type("fluid-turret")
            + registry.count_type("electric-turret")
            + registry.count_type("resource")
            + registry.count_type("tree")
            + registry.count_type("simple-entity")
            + registry.count_type("cliff")
            + registry.count_type("unit")
            + registry.count_type("unit-spawner")
            + registry.count_type("turret")
            + registry.count_type("car")
            + registry.count_type("locomotive")
            + registry.count_type("cargo-wagon")
            + registry.count_type("fluid-wagon")
            + registry.count_type("artillery-wagon")
            + registry.count_type("spider-vehicle")
            + registry.count_type("character")
            + registry.count_type("fish")
            + registry.count_type("market")
            + registry.count_type("reactor")
            + registry.count_type("boiler")
            + registry.count_type("generator")
            + registry.count_type("solar-panel")
            + registry.count_type("accumulator")
            + registry.count_type("lamp")
            + registry.count_type("pipe")
            + registry.count_type("pipe-to-ground")
            + registry.count_type("pump")
            + registry.count_type("storage-tank")
            + registry.count_type("offshore-pump")
            + registry.count_type("wall")
            + registry.count_type("gate")
            + registry.count_type("land-mine")
            + registry.count_type("rocket-silo")
            + registry.count_type("cargo-landing-pad")
            + registry.count_type("infinity-container")
            + registry.count_type("linked-container"),
        tiles = registry.count_type("tile"),
        fluids = registry.count_type("fluid"),
        technologies = registry.count_type("technology"),
        "数据阶段完成"
    );
    // 再打一条按 type 计数的摘要
    let mut type_counts: Vec<(String, usize)> = registry
        .by_type
        .iter()
        .map(|(k, v)| (k.clone(), v.len()))
        .collect();
    type_counts.sort_by(|a, b| b.1.cmp(&a.1));
    for (ty, n) in type_counts.iter().take(12) {
        info!(prototype_type = %ty, count = n, "原型类型计数");
    }

    Ok(registry)
}

fn load_mod_info(root: &Path) -> Result<ModInfo, DataStageError> {
    if !root.is_dir() {
        return Err(DataStageError(format!(
            "模组目录不存在：{}",
            root.display()
        )));
    }
    let info_path = root.join("info.json");
    let text = fs::read_to_string(&info_path).map_err(|e| {
        DataStageError(format!("读取 {} 失败：{e}", info_path.display()))
    })?;
    let v: JsonValue = serde_json::from_str(&text)
        .map_err(|e| DataStageError(format!("解析 {} 失败：{e}", info_path.display())))?;
    let name = v
        .get("name")
        .and_then(|x| x.as_str())
        .unwrap_or("unknown")
        .to_string();
    let version = v
        .get("version")
        .and_then(|x| x.as_str())
        .unwrap_or("0.0.0")
        .to_string();
    Ok(ModInfo {
        name,
        version,
        root: root.to_path_buf(),
    })
}

fn inject_globals(lua: &Lua, mods: &BTreeMap<String, String>) -> Result<(), DataStageError> {
    lua.load(SERPENT_LUA).set_name("serpent").exec()?;

    let mods_tbl = lua.create_table()?;
    for (k, v) in mods {
        mods_tbl.set(k.as_str(), v.as_str())?;
    }
    lua.globals().set("mods", mods_tbl)?;

    let log_fn = lua.create_function(|_, msg: String| {
        tracing::debug!(target: "factorio_lua", "{msg}");
        Ok(())
    })?;
    lua.globals().set("log", log_fn)?;

    let localised_print = lua.create_function(|_, msg: String| {
        println!("{msg}");
        Ok(())
    })?;
    lua.globals().set("localised_print", localised_print)?;

    let table_size = lua.create_function(|_, t: Table| {
        let mut n = 0usize;
        for _ in t.pairs::<LuaValue, LuaValue>() {
            n += 1;
        }
        Ok(n as u32)
    })?;
    lua.globals().set("table_size", table_size)?;

    // 数据阶段常用 defines（公开 API 数值；随脚本报错再补全）。
    lua.load(
        r#"
defines = {
  direction = {
    north = 0,
    northnortheast = 1,
    northeast = 2,
    eastnortheast = 3,
    east = 4,
    eastsoutheast = 5,
    southeast = 6,
    southsoutheast = 7,
    south = 8,
    southsouthwest = 9,
    southwest = 10,
    westsouthwest = 11,
    west = 12,
    westnorthwest = 13,
    northwest = 14,
    northnorthwest = 15,
  },
  inventory = {
    fuel = 1,
    burnt_result = 2,
    chest = 3,
    furnace_source = 4,
    furnace_result = 5,
    furnace_modules = 6,
    character_main = 7,
    character_guns = 8,
    character_ammo = 9,
    character_armor = 10,
    character_vehicle = 11,
    character_trash = 12,
    assembling_machine_input = 13,
    assembling_machine_output = 14,
    assembling_machine_modules = 15,
    lab_input = 16,
    lab_modules = 17,
    mining_drill_modules = 18,
    item_main = 19,
    rocket_silo_rocket = 20,
    rocket_silo_result = 21,
    rocket_silo_input = 22,
    rocket_silo_output = 23,
    rocket_silo_modules = 24,
    roboport_robot = 25,
    roboport_material = 26,
    robot_cargo = 27,
    robot_repair = 28,
    turret_ammo = 29,
    beacon_modules = 30,
    car_trunk = 31,
    car_ammo = 32,
    cargo_wagon = 33,
    artillery_wagon_ammo = 34,
  },
  rail_connection_direction = { left = 0, straight = 1, right = 2 },
  rail_direction = { front = 0, back = 1 },
  relative_direction = { front = 0, right = 1, back = 2, left = 3 },
  wire_connector_id = {
    circuit_red = 0,
    circuit_green = 1,
    combinator_input_red = 2,
    combinator_input_green = 3,
    combinator_output_red = 4,
    combinator_output_green = 5,
    pole_copper = 6,
    power_switch_left_copper = 7,
    power_switch_right_copper = 8,
  },
  prototypes = {},
  constant = { default_icon_size = 64 },
  default_icon_size = 64,
}
"#,
    )
    .set_name("defines")
    .exec()?;

    // 公开 API 的完整 defines.prototypes 继承表（原版由引擎注入）。
    lua.load(include_str!("defines_prototypes.lua"))
        .set_name("defines_prototypes")
        .exec()?;

    // settings / feature_flags：原版 data 阶段若未引用可为空壳
    lua.load(
        r#"
settings = { startup = {}, runtime_global = {}, runtime_per_user = {} }
feature_flags = {
  quality = true,
  rail_bridges = true,
  space_travel = true,
  spoiling = true,
  freezing = true,
  segmented_units = true,
  expansion_shaders = true,
}
helpers = {}
"#,
    )
    .set_name("settings_feature_flags")
    .exec()?;

    // table.compare / deepcopy 由 util.lua 提供。预置空壳以免 util 加载前误用。
    lua.load(
        r#"
if not table.deepcopy then
  function table.deepcopy(object)
    local lookup = {}
    local function _copy(o)
      if type(o) ~= "table" then return o end
      if lookup[o] then return lookup[o] end
      local n = {}
      lookup[o] = n
      for k, v in pairs(o) do n[_copy(k)] = _copy(v) end
      return setmetatable(n, getmetatable(o))
    end
    return _copy(object)
  end
end
if not table.compare then
  function table.compare(a, b)
    if a == b then return true end
    if type(a) ~= "table" or type(b) ~= "table" then return false end
    for k, v in pairs(a) do
      if type(v) == "table" and type(b[k]) == "table" then
        if not table.compare(v, b[k]) then return false end
      elseif v ~= b[k] then
        return false
      end
    end
    for k, _ in pairs(b) do
      if a[k] == nil then return false end
    end
    return true
  end
end
"#,
    )
    .set_name("table_helpers")
    .exec()?;

    Ok(())
}

struct RequireState {
    install_root: PathBuf,
    mods: Vec<ModInfo>,
    active_mod_root: PathBuf,
    core_lualib: PathBuf,
}

fn install_require(
    lua: &Lua,
    install_root: &Path,
    mods: &[ModInfo],
) -> Result<(), DataStageError> {
    let state = Arc::new(Mutex::new(RequireState {
        install_root: install_root.to_path_buf(),
        mods: mods.to_vec(),
        active_mod_root: mods[0].root.clone(),
        core_lualib: mods[0].root.join("lualib"),
    }));

    // 把 state 挂到 registry，供 set_active_paths 更新
    lua.set_app_data(Arc::clone(&state));

    let searcher = {
        let state = Arc::clone(&state);
        lua.create_function(move |lua, module: String| {
            if module.contains("..") {
                return Err(mlua::Error::runtime(format!(
                    "禁止 require 路径穿越：{module}"
                )));
            }
            let st = state.lock().map_err(|e| {
                mlua::Error::runtime(format!("require state lock：{e}"))
            })?;
            let path = resolve_module_path(&st, &module).ok_or_else(|| {
                mlua::Error::runtime(format!("找不到模块：{module}"))
            })?;
            drop(st);
            let src = fs::read_to_string(&path).map_err(|e| {
                mlua::Error::runtime(format!("读取 {} 失败：{e}", path.display()))
            })?;
            let chunk_name = path.to_string_lossy().into_owned();
            let func = lua
                .load(&src)
                .set_name(chunk_name)
                .into_function()?;
            Ok(func)
        })?
    };

    // 替换 package.searchers。Lua 的 `#` 遇洞会截断，搜索器必须从 1 连续编号。
    let package: Table = lua.globals().get("package")?;
    let searchers = lua.create_table()?;
    searchers.set(1, searcher)?;
    package.set("searchers", searchers)?;
    // 清空 path，强制走自定义搜索器
    package.set("path", "")?;
    package.set("cpath", "")?;

    Ok(())
}

fn set_active_paths(lua: &Lua, mod_root: &Path, core_lualib: &Path) -> Result<(), DataStageError> {
    let state = lua
        .app_data_ref::<Arc<Mutex<RequireState>>>()
        .ok_or_else(|| DataStageError("require state 未初始化".into()))?;
    let mut st = state
        .lock()
        .map_err(|e| DataStageError(format!("require state lock：{e}")))?;
    st.active_mod_root = mod_root.to_path_buf();
    st.core_lualib = core_lualib.to_path_buf();
    Ok(())
}

fn resolve_module_path(st: &RequireState, module: &str) -> Option<PathBuf> {
    // `__modname__/a/b` 或 `__modname__.a.b` → data/modname/a/b.lua
    if let Some(rest) = module.strip_prefix("__") {
        if let Some(end) = rest.find("__") {
            let mod_name = &rest[..end];
            let after = rest[end + 2..]
                .trim_start_matches(['/', '\\', '.']);
            let mod_root = st
                .mods
                .iter()
                .find(|m| m.name == mod_name)
                .map(|m| m.root.clone())
                .or_else(|| Some(st.install_root.join("data").join(mod_name)))?;
            return module_file(&mod_root, after);
        }
    }

    // 相对当前模组
    if let Some(p) = module_file(&st.active_mod_root, module) {
        return Some(p);
    }
    // core lualib（util、dataloader 等）
    module_file(&st.core_lualib, module)
}

fn module_file(root: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    // Factorio 同时使用点分（`prototypes.item`）与斜杠（`__base__/prototypes/item`）。
    let rel = if name.contains('/') || name.contains('\\') {
        name.replace('\\', "/")
    } else {
        name.replace('.', "/")
    };
    let rel = rel.trim_start_matches('/');
    let candidates = [
        root.join(format!("{rel}.lua")),
        root.join(rel).join("init.lua"),
    ];
    candidates.into_iter().find(|p| p.is_file())
}

fn sync_defines_prototypes(lua: &Lua) -> Result<(), DataStageError> {
    // 在公开 API 表之上，把 data.raw 里新出现的 type 名并入对应组（模组扩展）。
    lua.load(
        r#"
defines.prototypes = defines.prototypes or {}
defines.prototypes.item = defines.prototypes.item or {}
defines.prototypes.entity = defines.prototypes.entity or {}
defines.prototypes.fluid = defines.prototypes.fluid or {}
defines.prototypes.tile = defines.prototypes.tile or {}
defines.prototypes.technology = defines.prototypes.technology or {}
defines.prototypes.recipe = defines.prototypes.recipe or {}
defines.prototypes.equipment = defines.prototypes.equipment or {}

if data and data.raw then
  for type_name, list in pairs(data.raw) do
    local _, proto = next(list)
    if type(proto) == "table" then
      if proto.stack_size ~= nil then
        defines.prototypes.item[type_name] = 0
      end
      if proto.collision_box ~= nil or proto.selection_box ~= nil then
        defines.prototypes.entity[type_name] = 0
      end
      if type_name == "fluid" then defines.prototypes.fluid[type_name] = 0 end
      if type_name == "tile" then defines.prototypes.tile[type_name] = 0 end
      if type_name == "technology" then defines.prototypes.technology[type_name] = 0 end
      if type_name == "recipe" then defines.prototypes.recipe[type_name] = 0 end
    end
  end
end
"#,
    )
    .set_name("sync_defines_prototypes")
    .exec()?;
    Ok(())
}

fn export_registry(
    lua: &Lua,
    mods: &BTreeMap<String, String>,
) -> Result<PrototypeRegistry, DataStageError> {
    let data: Table = lua.globals().get("data")?;
    let raw: Table = data.get("raw")?;
    let mut registry = PrototypeRegistry::default();
    registry.mods = mods.clone();

    for pair in raw.pairs::<String, Table>() {
        let (type_name, by_name) = pair?;
        for pair in by_name.pairs::<String, LuaValue>() {
            let (name, value) = pair?;
            let json: JsonValue = match lua.from_value(value) {
                Ok(v) => v,
                Err(e) => {
                    tracing::warn!(%type_name, %name, error = %e, "原型序列化失败，跳过");
                    continue;
                }
            };
            registry.insert(Prototype {
                type_name: type_name.clone(),
                name,
                raw: json,
            });
        }
    }
    Ok(registry)
}
