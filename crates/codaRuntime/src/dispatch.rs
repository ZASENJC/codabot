//! 对话端点按方法和路径接管。只有入口认证器能提供来源，正文只包含业务参数。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::turn::{Entry, TurnError, Turns, single::SingleSessions};
use axum::{
    body::to_bytes,
    extract::Request,
    http::{HeaderValue, Method, StatusCode, header},
    response::Response,
};
use coda_core::gateway::{NativeRoutes, PageOrigin};
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Arc};

const maxJsonBytes: usize = 100 * 1024 * 1024;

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
    pub fn translate(&self, text: &str) -> String {
        self.locale
            .translate(self.language.as_deref().unwrap_or_default(), text)
    }
    pub(crate) fn error(&self, mut err: TurnError) -> Response {
        err.message = self.translate(&err.message);
        err.response()
    }
}

enum Route {
    Persistent(Entry),
    Single(&'static str),
}
impl Route {
    fn lookup(method: &Method, path: &str) -> Option<Self> {
        if method != Method::POST {
            return None;
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        if path.eq_ignore_ascii_case("/api/bot") {
            return Some(Self::Persistent(Entry::Bot));
        }
        if path.eq_ignore_ascii_case("/api/agent") {
            return Some(Self::Persistent(Entry::Work));
        }
        let (parent, action) = path.rsplit_once('/')?;
        if !parent.eq_ignore_ascii_case("/api/singleAgent") {
            return None;
        }
        ["create", "run", "control", "answer", "toolResult"]
            .into_iter()
            .find(|name| name.eq_ignore_ascii_case(action))
            .map(Self::Single)
    }
}

pub struct NativeDispatch {
    turns: Turns,
    single: SingleSessions,
    locale: Arc<dyn LocaleService>,
}
impl NativeDispatch {
    pub fn new(turns: Turns, single: SingleSessions, locale: Arc<dyn LocaleService>) -> Self {
        Self {
            turns,
            single,
            locale,
        }
    }

    /// 仅供已认证设备适配器调用；此方法不读取 HTTP 中的身份、设备或转发来源标记。
    pub async fn handleVerified(
        &self,
        request: Request,
        source: RequestSource,
        appPage: bool,
    ) -> Response {
        let headers = request.headers();
        let read = |key| headers.get(key).and_then(|v| v.to_str().ok());
        let language = self.locale.resolve(read("accept-language"));
        let workspacePage = read("x-coda-workspace") == Some("1");
        let localOwner = workspacePage
            && match &source {
                RequestSource::Local => appPage && read("x-coda-local-client") != Some("0"),
                RequestSource::Relay(_) => true,
                RequestSource::Paired(_) => false,
            };
        let context = RequestContext {
            source,
            localOwner,
            lease: read("x-coda-lease").map(str::to_owned),
            language: Some(language.clone()),
            locale: self.locale.clone(),
        };
        let route = Route::lookup(request.method(), request.uri().path());
        let mut response =
            if matches!(context.source, RequestSource::Local) && !(appPage && workspacePage) {
                context.error(TurnError::forbidden("只允许 Coda Bot 页面访问控制连接"))
            } else if matches!(route, Some(Route::Single(_)))
                && matches!(context.source, RequestSource::Paired(_))
            {
                context.error(TurnError::forbidden("共享连接不能访问本机管理接口"))
            } else if let Some(route) = route {
                match jsonInput(request).await {
                    Ok(body) => match route {
                        Route::Persistent(entry) => self.turns.handle(entry, context, body).await,
                        Route::Single(action) => self.single.handle(action, &context, body).await,
                    },
                    Err(err) => context.error(err),
                }
            } else {
                context.error(TurnError::new(StatusCode::NOT_FOUND, "接口不存在"))
            };
        let headers = response.headers_mut();
        headers
            .entry(header::CACHE_CONTROL)
            .or_insert(HeaderValue::from_static("no-store"));
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_ORIGIN,
            HeaderValue::from_static("*"),
        );
        languageResponse(response, &language)
    }
}

fn languageResponse(mut response: Response, language: &str) -> Response {
    response
        .headers_mut()
        .append(header::VARY, HeaderValue::from_static("Accept-Language"));
    if let Ok(value) = HeaderValue::from_str(language) {
        response
            .headers_mut()
            .insert(header::CONTENT_LANGUAGE, value);
    }
    response
}

impl NativeRoutes for NativeDispatch {
    fn switching(&self, acceptLanguage: Option<&str>) -> Response {
        use axum::response::IntoResponse;
        let language = self.locale.resolve(acceptLanguage);
        let message = self.locale.translate(&language, "正在切换设备连接，请稍候");
        languageResponse(
            (
                StatusCode::CONFLICT,
                axum::Json(serde_json::json!({"message":message})),
            )
                .into_response(),
            &language,
        )
    }
    fn owns(&self, method: &Method, path: &str) -> bool {
        Route::lookup(method, path).is_some()
    }
    fn handle(
        &self,
        request: Request,
        origin: PageOrigin,
    ) -> Pin<Box<dyn Future<Output = Response> + Send + '_>> {
        Box::pin(self.handleVerified(request, RequestSource::Local, origin.fromApp))
    }
}

async fn jsonInput(request: Request) -> Result<Value, TurnError> {
    let headers = request.headers();
    let tooLarge = || TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大");
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok())
        .is_some_and(|n| n > maxJsonBytes as u64)
    {
        return Err(tooLarge());
    }
    if headers
        .get(header::CONTENT_ENCODING)
        .is_some_and(|v| v != "identity")
    {
        return Err(TurnError::new(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "请求正文编码不受支持",
        ));
    }
    let contentType = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !contentType
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(TurnError::bad("参数错误"));
    }
    let bytes = to_bytes(request.into_body(), maxJsonBytes)
        .await
        .map_err(|error| {
            if std::error::Error::source(&error)
                .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
            {
                tooLarge()
            } else {
                TurnError::bad("读取请求正文失败")
            }
        })?;
    serde_json::from_slice(&bytes).map_err(|_| TurnError::bad("参数错误"))
}
