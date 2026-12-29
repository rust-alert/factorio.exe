//! WAE N-API 导出（feature = `node`）。

use wae_napi::{Error, Result, class, object, register_module};

use crate::host::{FactorioJsHost, SessionView};

/// JS 侧宿主信息。
#[object]
pub struct JsHostInfo {
    /// 显示名。
    pub name: String,
    /// crate 版本。
    pub version: String,
    /// npm 包名。
    pub npm_package: String,
}

/// JS 侧会话状态（与 Rust `SessionView` 逐字段一致）。
#[object]
pub struct JsSessionState {
    /// `idle` / `running` / `completed` / `failed`。
    pub status: String,
    /// 本次或最近一次运行的安装根。
    pub install_root: Option<String>,
    /// 最近一次成功数据阶段的原型总数；未运行或失败时省略。
    pub prototypes: Option<u32>,
    /// `item` 原型数。
    pub items: Option<u32>,
    /// `recipe` 原型数。
    pub recipes: Option<u32>,
    /// `tile` 原型数。
    pub tiles: Option<u32>,
    /// 最近一次失败的错误文本。
    pub error: Option<String>,
}

impl From<SessionView> for JsSessionState {
    fn from(v: SessionView) -> Self {
        Self {
            status: v.status.to_owned(),
            install_root: v.install_root,
            prototypes: v.prototypes,
            items: v.items,
            recipes: v.recipes,
            tiles: v.tiles,
            error: v.error,
        }
    }
}

/// JS 侧 Factorio 宿主类。
pub struct JsFactorioHost {
    inner: FactorioJsHost,
}

#[class]
impl JsFactorioHost {
    /// 创建宿主实例（会话状态从 `idle` 开始，实例之间互不共享）。
    #[constructor]
    fn new() -> Result<Self> {
        Ok(Self {
            inner: FactorioJsHost::new(),
        })
    }

    /// 返回宿主元信息。
    #[method]
    fn info(&self) -> Result<JsHostInfo> {
        let i = self.inner.info();
        Ok(JsHostInfo {
            name: i.name.to_owned(),
            version: i.version.to_owned(),
            npm_package: i.npm_package.to_owned(),
        })
    }

    /// 向量长度。
    #[method]
    fn vec2_length(&self, x: f64, y: f64) -> Result<f64> {
        Ok(self.inner.vec2_length(x, y))
    }

    /// 最近一次成功会话的原型总数；未运行或最近一次失败时为 `undefined`。
    #[method]
    fn prototype_count(&self) -> Result<Option<u32>> {
        Ok(self.inner.prototype_count())
    }

    /// 当前会话状态（与 Rust `session_view()` 同一份数据）。
    #[method]
    fn session_state(&self) -> Result<JsSessionState> {
        Ok(self.inner.session_view().into())
    }

    /// 校验安装根（不启动窗口）。
    #[method]
    fn validate_path(&self, path: String) -> Result<()> {
        self.inner.validate_path(&path).map_err(Error::new)
    }

    /// `emulate`：阻塞运行至窗口关闭。
    #[method]
    fn emulate(&self, path: String) -> Result<()> {
        self.inner.emulate(&path).map_err(Error::new)
    }

    /// `emulate` 并写出可选桌面会话报告。
    #[method]
    fn emulate_with_report(&self, path: String, report_path: Option<String>) -> Result<()> {
        self.inner
            .emulate_with_report(&path, report_path.as_deref())
            .map_err(Error::new)
    }

    /// 复制 PNG。
    #[method]
    fn unpack(&self, path: String, out: String, only: Vec<String>) -> Result<String> {
        self.inner.unpack(&path, &out, &only).map_err(Error::new)
    }

    /// 产品级 Headless 用例（FA-H01–FA-H12）：返回 `factorio.headless.report/v1` JSON 字符串。
    #[method]
    fn headless(&self, case_id: String, seed: f64, install_root: Option<String>) -> Result<String> {
        let seed = seed as u64;
        self.inner
            .headless(&case_id, seed, install_root.as_deref())
            .map_err(Error::new)
    }

    /// 校验并写出 PNG。
    #[method]
    fn extract(&self, path: String, out: String, only: Vec<String>) -> Result<String> {
        self.inner.extract(&path, &out, &only).map_err(Error::new)
    }

    /// 渲染验收用例（FA-R01–FA-R11）：返回 `factorio.render.report/v1` JSON 字符串。
    #[method]
    fn render(
        &self,
        case_id: String,
        install_root: Option<String>,
        out_dir: String,
    ) -> Result<String> {
        self.inner
            .render(&case_id, install_root.as_deref(), &out_dir)
            .map_err(Error::new)
    }
}

register_module![; JsFactorioHost];
