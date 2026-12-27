//! Factorio 游戏核心：Lua 数据阶段与原型注册表。

mod data_stage;
mod serpent_lua;

pub use data_stage::{DataStageError, run_data_stage};
pub use fa_types::{Prototype, PrototypeRegistry, resolve_mod_path};
