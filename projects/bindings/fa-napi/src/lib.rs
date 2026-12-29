#![warn(missing_docs)]
//! Factorio **Node-API** 绑定。
//!
//! 产品入口：
//!
//! ```text
//! factorio validate --path <Factorio 安装目录>
//! factorio info
//! factorio emulate --path <Factorio 安装目录> [--report <文件>]
//! factorio unpack --path <安装根> --out <目录>
//! factorio extract --path <安装根> --out <目录>
//! factorio headless --case <FA-H01..FA-H12>
//! factorio render --case <FA-R01..FA-R11> --out <目录>
//! ```

mod host;

#[cfg(feature = "node")]
mod node;

pub use host::{FactorioJsHost, HostInfo, SessionView};

/// npm 元包名。
pub const NPM_PACKAGE_NAME: &str = "@game-gpt/factorio";
