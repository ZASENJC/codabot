//! N2-B2 / N4-H / N2-E：受限独立模块原生路由（`GET /api/modules/list`、`POST /api/modules/run`、`GET /api/modules/view`，桌面缺省启用）。
//!
//! 受限来源与旧实现 `utils/modules/index.ts` 的 `guard(request, view)` 完全一致：
//! 仅允许本机桌面客户端（拒绝配对与接力），`list`/`run` 要求本机工作区页面，`view` 要求同源本机页面；
//! 绝不加载未迁移的旧 unrestricted 模块。
use super::{Caller, Control, ControlRoutes, Fail, Out, invalidField, strictObject, unavailable};
use crate::{
    dispatch::RequestSource,
    plugins::modules::validModuleName,
    turn::TurnError,
};
use axum::{
    body::{Body, to_bytes},
    http::{HeaderValue, Method, StatusCode, header, request::Parts},
    response::Response,
};
use serde_json::Value;

const maxRunBodyBytes: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy)]
pub(super) enum Op {
    List,
    Run,
    View,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        match path {
            "/api/modules/list" if get => Some(Self::List),
            "/api/modules/run" if post => Some(Self::Run),
            "/api/modules/view" if get => Some(Self::View),
            _ => None,
        }
    }

    pub(super) fn noStore(self) -> bool {
        true
    }
}

fn guard(caller: &Caller, view: bool) -> Result<(), Fail> {
    if caller.source != RequestSource::Local || !caller.localClient {
        return Err(TurnError::new(
            StatusCode::FORBIDDEN,
            "此功能仅在本机桌面客户端可用",
        )
        .into());
    }
    if !view {
        if !caller.localOwner {
            return Err(TurnError::new(
                StatusCode::FORBIDDEN,
                "仅允许本机页面管理模块",
            )
            .into());
        }
    } else if !caller.appPage {
        return Err(TurnError::new(
            StatusCode::FORBIDDEN,
            "仅允许本机页面访问模块",
        )
        .into());
    }
    Ok(())
}

fn queryName(parts: &Parts) -> Result<String, Fail> {
    let query = parts.uri.query().unwrap_or("");
    let mut name: Option<String> = None;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        if k == "name" {
            if name.is_some() {
                return Err(invalidField("name"));
            }
            name = Some(v.into_owned());
        }
    }
    let Some(name) = name.filter(|n| validModuleName(n)) else {
        return Err(invalidField("name"));
    };
    Ok(name)
}

impl ControlRoutes {
    pub(super) async fn modulesRoute(
        &self,
        op: Op,
        parts: &Parts,
        body: Body,
        caller: &Caller,
    ) -> Result<Out, Fail> {
        match op {
            Op::List => {
                guard(caller, false)?;
                let mut entries: Vec<Value> = Vec::new();
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                let hasNativeDsh = if let Some(dsh) = self.control.dshHarness() {
                    if let Ok(Some(entry)) = dsh.listEntry() {
                        entries.push(entry);
                    }
                    true
                } else {
                    false
                };
                #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
                let hasNativeDsh = false;

                if let Some(runtime) = self.control.modules() {
                    let list = runtime.list().await?;
                    if let Some(arr) = list.as_array() {
                        for item in arr {
                            let isDsh = item.get("id").and_then(Value::as_str)
                                == Some("deepseekHarness");
                            if hasNativeDsh && isDsh {
                                continue;
                            }
                            entries.push(item.clone());
                        }
                    }
                } else if !hasNativeDsh {
                    return Err(unavailable());
                }
                Ok(Out::Data(Value::Array(entries)))
            }
            Op::Run => {
                guard(caller, false)?;
                let bytes = to_bytes(body, maxRunBodyBytes)
                    .await
                    .map_err(|_| TurnError::bad("请求体无效或过大"))?;
                let parsed: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| TurnError::bad("请求体必须是有效的 JSON 对象"))?;
                let Some(mut map) = parsed.as_object().cloned() else {
                    return Err(TurnError::bad("请求体必须是有效的 JSON 对象").into());
                };
                strictObject(&map, &["name", "action", "input"])?;
                let Some(name) = map
                    .remove("name")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .filter(|s| validModuleName(s))
                else {
                    return Err(invalidField("name"));
                };
                let Some(action) = map
                    .remove("action")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .filter(|s| validModuleName(s))
                else {
                    return Err(invalidField("action"));
                };
                let input = map.remove("input");
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                if name == crate::dshHarness::moduleName
                    && let Some(dsh) = self.control.dshHarness()
                {
                    let result = dsh.run(&action, input).await?;
                    return Ok(Out::Data(result));
                }
                let runtime = self.control.modules().ok_or_else(unavailable)?;
                let result = runtime.run(&name, &action, input).await?;
                Ok(Out::Data(result))
            }
            Op::View => {
                guard(caller, true)?;
                let name = queryName(parts)?;
                #[cfg(any(target_os = "linux", target_os = "macos", windows))]
                let html = if name == crate::dshHarness::moduleName
                    && let Some(dsh) = self.control.dshHarness()
                {
                    dsh.view().await?
                } else {
                    let runtime = self.control.modules().ok_or_else(unavailable)?;
                    runtime.view(&name).await?
                };
                #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
                let html = {
                    let runtime = self.control.modules().ok_or_else(unavailable)?;
                    runtime.view(&name).await?
                };
                let mut resp = Response::new(Body::from(html));
                *resp.status_mut() = StatusCode::OK;
                let headers = resp.headers_mut();
                headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("text/html; charset=utf-8"),
                );
                headers.insert(
                    header::CACHE_CONTROL,
                    HeaderValue::from_static("no-store"),
                );
                headers.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("frame-ancestors 'self'"),
                );
                headers.insert(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("same-origin"),
                );
                Ok(Out::Raw(resp))
            }
        }
    }
}

impl Control {
    pub(crate) fn modules(&self) -> Option<&std::sync::Arc<crate::plugins::ModuleRuntime>> {
        self.modules.get()
    }
}
