//! 已核验的请求来源、租约与语言上下文。设备身份和页面权限由入口适配器判定。
#![allow(non_snake_case)]
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestSource {
    Local,
    /// 由完成认证的连接适配器传入稳定的会话归属标识。
    Relay(String),
    Paired(String),
}

/// 由宿主连接已有语言资源，沿用设备默认语言和既有翻译字典。
pub trait LocaleService: Send + Sync {
    fn resolve(&self, acceptLanguage: Option<&str>) -> String;
    fn translate(&self, locale: &str, text: &str) -> String;
}

#[derive(Clone)]
pub struct RequestContext {
    pub source: RequestSource,
    pub localOwner: bool,
    pub lease: Option<String>,
    pub language: Option<String>,
    locale: Arc<dyn LocaleService>,
}
impl RequestContext {
    pub(crate) fn local(lease: Option<String>, locale: Arc<dyn LocaleService>) -> Self {
        Self {
            source: RequestSource::Local,
            localOwner: true,
            lease,
            language: None,
            locale,
        }
    }
    pub(crate) fn withSource(
        source: RequestSource,
        localOwner: bool,
        lease: Option<String>,
        locale: Arc<dyn LocaleService>,
    ) -> Self {
        Self {
            source,
            localOwner,
            lease,
            language: None,
            locale,
        }
    }
    pub fn translate(&self, text: &str) -> String {
        self.locale
            .translate(self.language.as_deref().unwrap_or_default(), text)
    }
}
