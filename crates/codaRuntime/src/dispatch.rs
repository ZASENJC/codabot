//! 对话端点按方法和路径接管。只有入口认证器能提供来源，正文只包含业务参数。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::management::{self, ManagementHost, WorkAction};
pub use crate::request::{LocaleService, RequestContext, RequestSource};
use crate::turn::{Entry, TurnError, Turns, single::SingleSessions};
use axum::{
    body::to_bytes,
    extract::Request,
    http::{HeaderValue, Method, StatusCode, Uri, header},
    response::Response,
};
use coda_core::gateway::{NativeRoutes, PageOrigin};
use serde_json::Value;
use std::{future::Future, pin::Pin, sync::Arc};

const maxJsonBytes: usize = 100 * 1024 * 1024;

impl RequestContext {
    pub(crate) fn error(&self, mut err: TurnError) -> Response {
        err.message = self.translate(&err.message);
        err.response()
    }
}

// 路径识别与来源校验在分派器内完成，具体读操作和后台资源由宿主装配。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadRoute {
    #[cfg(feature = "bot")]
    State,
    #[cfg(feature = "bot")]
    List,
    Settings,
    Models,
}
impl ReadRoute {
    fn lookup(method: &Method, path: &str) -> Option<Self> {
        if method != Method::GET {
            return None;
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        [
            #[cfg(feature = "bot")]
            ("/api/bot/state", Self::State),
            #[cfg(feature = "bot")]
            ("/api/bot/list", Self::List),
            ("/api/settings/get", Self::Settings),
            ("/api/ai/models", Self::Models),
        ]
        .into_iter()
        .find_map(|(p, r)| p.eq_ignore_ascii_case(path).then_some(r))
    }
}

#[async_trait::async_trait]
pub(crate) trait DispatchHost: Send + Sync {
    async fn read(
        &self,
        action: ReadRoute,
        context: &RequestContext,
        uri: &Uri,
    ) -> Result<Response, TurnError>;

    async fn stopRooms(&self) -> Result<(), TurnError>;
    fn releaseRooms(&self);
}

enum Route {
    Read(ReadRoute),
    Management(WorkAction),
    Persistent(Entry),
    Single(&'static str),
}
impl Route {
    fn lookup(method: &Method, path: &str, management: bool, reads: bool) -> Option<Self> {
        if reads && let Some(route) = ReadRoute::lookup(method, path) {
            return Some(Self::Read(route));
        }
        let path = path.strip_suffix('/').unwrap_or(path);
        if management && let Some(action) = WorkAction::lookup(method, path) {
            return Some(Self::Management(action));
        }
        if method != Method::POST {
            return None;
        }
        #[cfg(feature = "bot")]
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

#[cfg(feature = "harness")]
pub(crate) type CheckHandoff = Box<dyn Fn(&RequestSource, &Value, bool) -> Result<(), TurnError> + Send + Sync>;

pub struct NativeDispatch {
    #[cfg(feature = "harness")]
    pub(crate) handoff: std::sync::OnceLock<CheckHandoff>,
    turns: Turns,
    single: SingleSessions,
    management: Option<Arc<dyn ManagementHost>>,
    host: Option<Box<dyn DispatchHost>>,
    locale: Arc<dyn LocaleService>,
}
impl NativeDispatch {
    pub fn new(turns: Turns, mut single: SingleSessions, locale: Arc<dyn LocaleService>) -> Self {
        single.shutdown = turns.shutdown.clone();
        Self {
            turns,
            single,
            management: None,
            #[cfg(feature = "harness")]
            handoff: std::sync::OnceLock::new(),
            host: None,
            locale,
        }
    }

    /// 先撤销新请求和后台任务的准入，等服务各自开始停止后再排空存量守卫。
    pub fn closeAdmission(&self) {
        self.turns.shutdown.closeAdmission();
    }

    pub async fn shutdown(&self) -> Result<(), TurnError> {
        self.closeAdmission();
        let groups = match &self.host {
            Some(host) => host.stopRooms().await,
            None => Ok(()),
        };
        self.turns.shutdown.drain().await;
        if let Some(host) = &self.host {
            host.releaseRooms();
        }
        let (history, single) =
            tokio::join!(self.turns.settleRepairs(), self.single.shutdownSessions());
        history
            .and(single.map_err(|e| TurnError::new(e.status, e.message)))
            .and(groups)
    }
    pub(crate) fn withHost(mut self, host: impl DispatchHost + 'static) -> Self {
        self.host = Some(Box::new(host));
        self
    }

    pub fn withManagement(mut self, host: Arc<dyn ManagementHost>) -> Self {
        self.management = Some(host);
        self
    }

    pub fn singleSessions(&self) -> &SingleSessions {
        &self.single
    }

    pub fn turns(&self) -> &Turns {
        &self.turns
    }

    /// 仅供已认证设备适配器调用；此方法不读取 HTTP 中的身份、设备或转发来源标记。
    pub async fn handleVerified(
        &self,
        request: Request,
        source: RequestSource,
        appPage: bool,
    ) -> Response {
        let _entry = match self.turns.shutdown.enter() {
            Ok(guard) => guard,
            Err(err) => return err.response(),
        };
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
        let mut context = RequestContext::withSource(
            source,
            localOwner,
            read("x-coda-lease").map(str::to_owned),
            self.locale.clone(),
        );
        context.localDesktopPage = matches!(context.source, RequestSource::Local)
            && localOwner
            && read("x-coda-desktop") == Some("1")
            && !headers.contains_key("x-coda-agent-operation");
        context.language = Some(language.clone());
        let route = Route::lookup(
            request.method(),
            request.uri().path(),
            self.management.is_some(),
            self.host.is_some(),
        );
        let mut response = if matches!(context.source, RequestSource::Local)
            && !(appPage && workspacePage)
        {
            context.error(TurnError::forbidden("只允许 Coda Bot 页面访问控制连接"))
        } else if matches!(route, Some(Route::Read(ReadRoute::Models)))
            && matches!(context.source, RequestSource::Local)
            && (!context.localOwner || read("x-coda-desktop") != Some("1"))
        {
            context.error(TurnError::forbidden("仅允许本机客户端管理账号"))
        } else if let Some(Route::Read(action)) = route {
            let host = self.host.as_deref().expect("只读端点已装配");
            match host.read(action, &context, request.uri()).await {
                Ok(view) => view,
                Err(error) => context.error(error),
            }
        } else if matches!(route, Some(Route::Single(_)))
            && matches!(context.source, RequestSource::Paired(_))
        {
            context.error(TurnError::forbidden("共享连接不能访问本机管理接口"))
        } else if let Some(route) = route {
            let input = if request.method() == Method::GET {
                queryInput(request.uri().query())
            } else {
                tokio::select! {biased; _=self.turns.shutdown.stopped.cancelled()=>Err(crate::turn::shutdown::Shutdown::error()), result=jsonInput(request)=>result}
            };
            #[cfg(feature = "harness")]
            let input = input.and_then(|body| {
                if let Some(check) = self.handoff.get()
                    && matches!(route, Route::Persistent(Entry::Work) | Route::Management(WorkAction::Answer)) {
                    check(&context.source, &body, matches!(route, Route::Management(WorkAction::Answer)))?;
                }
                Ok(body)
            });
            match input {
                Ok(body) => match route {
                    Route::Read(_) => unreachable!(),
                    Route::Management(action) => match management::handle(
                        self.management.as_ref().expect("管理面已装配").clone(),
                        action,
                        &context,
                        body,
                    )
                    .await
                    {
                        Ok(data) => axum::response::IntoResponse::into_response(axum::Json(
                            serde_json::json!({"code":200,"data":data,"message":context.translate("成功")}),
                        )),
                        Err(error) => context.error(error),
                    },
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
        Route::lookup(
            method,
            path,
            self.management.is_some(),
            self.host.is_some(),
        )
        .is_some()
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

fn queryInput(query: Option<&str>) -> Result<Value, TurnError> {
    let mut values = serde_json::Map::new();
    for (key, value) in url::form_urlencoded::parse(query.unwrap_or_default().as_bytes()) {
        if values
            .insert(key.into_owned(), Value::String(value.into_owned()))
            .is_some()
        {
            return Err(TurnError::bad("参数错误"));
        }
    }
    Ok(Value::Object(values))
}

impl NativeDispatch {
    /// 只由当前代已认证的 vault 路由调用，不接收页面请求。
    pub async fn background(
        &self,
        request: crate::delegation::background::BackgroundRequest,
    ) -> Response {
        let _entry = match self.turns.shutdown.enter() {
            Ok(guard) => guard,
            Err(err) => return err.response(),
        };
        let context = RequestContext::withSource(RequestSource::Local, false, None, self.locale.clone());
        self.turns.background(context, request).await
    }
}
