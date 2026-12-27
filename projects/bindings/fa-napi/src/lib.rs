#![warn(missing_docs)]
//! Factorio **Node-API** 绑定。
//!
//! 产品入口：
//!
//! ```text
//! factorio emulate --path <Factorio 安装目录>
//! factorio unpack --path <安装根> --out <目录>
//! factorio extract --path <安装根> --out <目录>
//! ```

mod host;

#[cfg(feature = "node")]
mod node;

pub use host::{FactorioJsHost, HostInfo};

/// npm 元包名。
pub const NPM_PACKAGE_NAME: &str = "@game-gpt/factorio";
