//! 已核验的请求来源、租约与语言上下文。设备身份和页面权限由入口适配器判定。
#![allow(non_snake_case)]
mod connector;
pub use connector::ConnectorTurn;
mod locale;
pub(crate) use locale::Language;
use std::{path::Path, sync::Arc};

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
pub(crate) struct BotPermit {
    pub(crate) peer: String,
    pub(crate) revoked: tokio_util::sync::CancellationToken,
}

#[derive(Clone)]
pub struct RequestContext {
    pub source: RequestSource,
    pub localOwner: bool,
    /// 仅用于筛选本机桌面优化，不能授予页面或工具权限。
    #[cfg_attr(not(feature = "harness"), allow(dead_code))]
    pub(crate) localDesktopPage: bool,
    // 只能由验签并持有当前会话控制权的入口写入，绝不从页面、接力头或请求体读取。
    // 仅限签名入口为已批准的同账号设备签发。普通接力不具有这个标记。
    pub(crate) botPermit: Option<BotPermit>,
    pub(crate) harnessEpoch: Option<uuid::Uuid>,
    pub lease: Option<String>,
    pub language: Option<String>,
    locale: Arc<dyn LocaleService>,
}
impl RequestContext {
    pub(crate) fn botKernelOwner(&self) -> bool {
        self.localOwner && match &self.source {
            RequestSource::Local => self.localDesktopPage,
            RequestSource::Relay(_) => self.botPermit.as_ref().is_some_and(|p| !p.revoked.is_cancelled()),
            RequestSource::Paired(_) => false,
        }
    }

    pub(crate) fn questionOrigin(&self) -> RequestSource {
        match &self.botPermit {
            Some(p) => RequestSource::Relay(format!("botDevice:{}", p.peer)),
            None => self.source.clone(),
        }
    }

    pub(crate) fn local(lease: Option<String>, locale: Arc<dyn LocaleService>) -> Self {
        Self {
            source: RequestSource::Local,
            localOwner: true,
            localDesktopPage: false,
            lease,
            botPermit: None,
            harnessEpoch: None,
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
            localDesktopPage: false,
            lease,
            botPermit: None,
            harnessEpoch: None,
            language: None,
            locale,
        }
    }
    pub fn translate(&self, text: &str) -> String {
        self.locale
            .translate(self.language.as_deref().unwrap_or_default(), text)
    }
}

/// 核对控制连接与本次调用所在目录，包括经宿主规范化后指向同一位置的路径。
pub(crate) fn sameDirectory(actual: Option<&str>, expected: &str) -> bool {
    let Some(actual) = actual else {
        return false;
    };
    let cleanActual = coda_core::path::normalizeDirectoryInput(actual);
    let cleanExpected = coda_core::path::normalizeDirectoryInput(expected);
    if cleanActual == cleanExpected {
        return true;
    }
    match (
        coda_core::path::canonicalizePath(Path::new(&cleanActual)),
        coda_core::path::canonicalizePath(Path::new(&cleanExpected)),
    ) {
        (Ok(a), Ok(b)) => {
            coda_core::path::isSameOrWithinPath(&a, &b)
                && coda_core::path::isSameOrWithinPath(&b, &a)
        }
        _ => false,
    }
}

/// 宿主按当前请求的工作区授权规则解析并规范化目录。
pub type ResolveDirectory = Arc<dyn Fn(&str) -> Result<std::path::PathBuf, String> + Send + Sync>;
