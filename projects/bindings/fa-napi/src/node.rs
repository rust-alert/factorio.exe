//! WAE N-API 导出（feature = `node`）。

use wae_napi::{Error, Result, class, object, register_module};

use crate::host::FactorioJsHost;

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

/// JS 侧 Factorio 宿主类。
pub struct JsFactorioHost {
    inner: FactorioJsHost,
}

#[class]
impl JsFactorioHost {
    /// 创建宿主实例。
    #[constructor]
    fn new() -> Result<Self> {
        Ok(Self { inner: FactorioJsHost::new() })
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

    /// 原型总数（未 emulate 前为 0）。
    #[method]
    fn prototype_count(&self) -> Result<u32> {
        Ok(self.inner.prototype_count())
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

    /// 复制 PNG。
    #[method]
    fn unpack(&self, path: String, out: String, only: Vec<String>) -> Result<String> {
        self.inner.unpack(&path, &out, &only).map_err(Error::new)
    }

    /// 校验并写出 PNG。
    #[method]
    fn extract(&self, path: String, out: String, only: Vec<String>) -> Result<String> {
        self.inner.extract(&path, &out, &only).map_err(Error::new)
    }
}

register_module![; JsFactorioHost];
