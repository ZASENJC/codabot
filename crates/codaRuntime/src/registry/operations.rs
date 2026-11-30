//! N3-D：`listAppOperations` 与 `appOperation`（40 项应用操作）原生注册与执行器。
//!
//! - 40 项元数据、描述、只读标记与 JSON Schema 编自 `apps/desktop/server/src/utils/mcp/operations.ts`；
//! - 已启用的原生路由进程内零 HTTP 直调 `ControlRoutes::handleVerified`；
//! - 依赖未切缺省开关（N4-E1/G3/H1）的路由走受控回环转发（携带每代 256-bit `x-coda-internal-auth`，不经工具桥）；
//! - 保留受限设备、本机客户端、接力禁自定义模型、脱敏与 `PageControl::refreshResources` 广播。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{control::PageControl, tools::broadcastResourceRefresh};
use crate::{
    approval::{ApprovedCall, redactSecrets},
    bridge::UpdateSink,
    desktop::OperationRouter,
    dispatch::RequestSource,
    driver::{ApprovedExecutor, toolResult},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use axum::{
    body::{Body, to_bytes},
    http::{HeaderName, HeaderValue, Method, Request, StatusCode, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_contracts::KernelToolResult;
use coda_core::gateway::GatewayUpstream;
use coda_kernel::embedded::CancellationToken;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, LazyLock},
    time::Duration,
};

const maxAssetBytes: usize = 20 * 1024 * 1024;
const maxResponseBytes: usize = 24 * 1024 * 1024;

#[derive(Clone, Deserialize)]
pub struct RefreshSpec {
    #[serde(rename = "type")]
    pub kind: String,
    pub nameField: Option<String>,
}

#[derive(Clone, Deserialize)]
pub struct AppOperationSpec {
    pub name: String,
    pub description: String,
    pub method: String,
    pub path: String,
    pub readOnly: bool,
    pub refresh: Option<RefreshSpec>,
    pub parameters: Value,
}

pub fn appOperations() -> &'static [AppOperationSpec] {
    static ops: LazyLock<Vec<AppOperationSpec>> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/appOperations.json")))
            .expect("内置应用操作声明无效")
    });
    &ops
}

fn operationValidators() -> &'static HashMap<String, jsonschema::Validator> {
    static validators: LazyLock<HashMap<String, jsonschema::Validator>> = LazyLock::new(|| {
        let mut map = HashMap::new();
        for op in appOperations() {
            if let Ok(validator) = jsonschema::draft7::new(&op.parameters) {
                map.insert(op.name.clone(), validator);
            }
        }
        map
    });
    &validators
}

pub fn listAppOperationsDescriptor() -> Value {
    json!({
        "name": "listAppOperations",
        "label": "查询应用操作",
        "description": "Look up app operations and their parameters for nodes, tools, skills, teams, the asset library, Agent history and daily model usage. Query the schema before calling appOperation.",
        "parameters": {
            "type": "object",
            "properties": {
                "name": { "type": "string" }
            },
            "additionalProperties": false
        }
    })
}

pub fn appOperationDescriptor() -> Value {
    json!({
        "name": "appOperation",
        "label": "执行应用操作",
        "description": "Execute a named app management operation (from listAppOperations) with its parameters.",
        "parameters": {
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "parameters": {
                    "type": "object",
                    "additionalProperties": true
                }
            },
            "required": ["name"],
            "additionalProperties": false
        }
    })
}

pub fn listAppOperationsResult(filterName: Option<&str>) -> Value {
    let items: Vec<Value> = appOperations()
        .iter()
        .filter(|op| filterName.is_none_or(|n| op.name == n))
        .map(|op| {
            let mut schema = op.parameters.clone();
            if op.path.starts_with("/api/agent/")
                && let Some(obj) = schema.as_object_mut()
            {
                if let Some(props) = obj.get_mut("properties").and_then(Value::as_object_mut) {
                    props.remove("directory");
                }
                if let Some(req) = obj.get_mut("required").and_then(Value::as_array_mut) {
                    req.retain(|v| v.as_str() != Some("directory"));
                }
            }
            json!({
                "name": op.name,
                "description": op.description,
                "readOnly": op.readOnly,
                "parameters": schema,
            })
        })
        .collect();
    Value::Array(items)
}

fn containsRedactedPlaceholder(value: &Value) -> bool {
    match value {
        Value::String(s) => s == "[REDACTED]",
        Value::Array(arr) => arr.iter().any(containsRedactedPlaceholder),
        Value::Object(map) => map.values().any(containsRedactedPlaceholder),
        _ => false,
    }
}

fn validateOperationRefinements(op: &AppOperationSpec, params: &Map<String, Value>) -> Result<()> {
    let has = |k: &str| params.get(k).is_some_and(|v| !v.is_null());
    match op.name.as_str() {
        "installNode" => {
            let ok = if has("url") {
                !has("source")
            } else {
                has("fileName") && has("source")
            };
            ensure!(ok, "提供 url 或 fileName/source，不能同时提供 url 和 source");
        }
        "installTool" => {
            let ok = if has("name") {
                !has("url") && !has("fileName") && !has("source")
            } else if has("url") {
                !has("source")
            } else {
                has("fileName") && has("source")
            };
            ensure!(ok, "提供内置可选工具 name、url 或 fileName/source，三者不能混用");
        }
        "installSkill" | "installTeam" => {
            let ok = if has("url") {
                !has("base64")
            } else {
                has("fileName") && has("base64")
            };
            ensure!(ok, "提供 url 或 fileName/base64，不能同时提供 url 和 base64");
        }
        "connectRemoteTeam" => {
            if let Some(cardUrl) = params.get("cardUrl").and_then(Value::as_str) {
                let parsed = url::Url::parse(cardUrl)
                    .context("请填写不含账号密码和锚点的 HTTP/HTTPS 地址")?;
                let ok = matches!(parsed.scheme(), "http" | "https")
                    && parsed.username().is_empty()
                    && parsed.password().is_none()
                    && parsed.fragment().is_none();
                ensure!(ok, "请填写不含账号密码和锚点的 HTTP/HTTPS 地址");
            }
        }
        _ => {}
    }
    Ok(())
}

fn isCustomModelKey(modelId: &str) -> bool {
    modelId
        .trim()
        .strip_prefix("custom:")
        .and_then(|s| s.split_once(':'))
        .is_some_and(|(p, m)| !p.is_empty() && !m.is_empty())
}

fn buildUriWithQuery(path: &str, params: &Map<String, Value>) -> String {
    if params.is_empty() {
        return path.to_owned();
    }
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in params {
        if v.is_null() {
            continue;
        }
        let s = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        ser.append_pair(k, &s);
    }
    let q = ser.finish();
    if q.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{q}")
    }
}

struct DispatchResponse {
    status: StatusCode,
    contentType: Option<String>,
    contentLength: Option<usize>,
    bytes: Vec<u8>,
}

#[allow(clippy::too_many_arguments)]
async fn dispatchNative(
    router: &OperationRouter,
    method: Method,
    uri: &str,
    contentType: Option<&str>,
    body: Vec<u8>,
    source: RequestSource,
    localClient: bool,
    lease: Option<&str>,
) -> Result<DispatchResponse> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("x-coda-workspace", "1")
        .header("x-coda-agent-operation", "1")
        .header("x-coda-local-client", if localClient { "1" } else { "0" })
        .header("x-coda-desktop", "1");
    if let Some(ct) = contentType {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    if let Some(lease) = lease.filter(|s| !s.is_empty())
        && let Ok(hv) = HeaderValue::from_str(lease)
    {
        builder = builder.header(HeaderName::from_static("x-coda-lease"), hv);
    }
    let req = builder
        .body(Body::from(body))
        .context("构造原生应用操作请求失败")?;
    let resp = router.control.handleVerified(req, source, true).await;
    let status = resp.status();
    let contentType = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let contentLength = resp
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    let bytes = to_bytes(resp.into_body(), maxResponseBytes)
        .await
        .map_err(|_| anyhow!("应用操作响应超过大小上限"))?
        .to_vec();
    Ok(DispatchResponse {
        status,
        contentType,
        contentLength,
        bytes,
    })
}

#[allow(clippy::too_many_arguments)]
async fn dispatchLoopback(
    router: &OperationRouter,
    method: Method,
    uri: &str,
    contentType: Option<&str>,
    body: Vec<u8>,
    localClient: bool,
    lease: Option<&str>,
    cancel: &CancellationToken,
) -> Result<DispatchResponse> {
    let (port, token) = router
        .upstream
        .get()
        .and_then(GatewayUpstream::endpoint)
        .context("Coda Bot 服务尚未就绪")?;
    let origin = format!("http://127.0.0.1:{port}");
    let url = format!("{origin}{uri}");
    let client = crate::loopback::clientBuilder()?
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(120))
        .build()?;
    let reqMethod = reqwest::Method::from_bytes(method.as_str().as_bytes())
        .context("无效的请求方法")?;
    let mut req = client
        .request(reqMethod, &url)
        .header("x-coda-workspace", "1")
        .header("x-coda-agent-operation", "1")
        .header("x-coda-local-client", if localClient { "1" } else { "0" })
        .header("origin", &origin)
        .header("referer", format!("{origin}/"));
    if let Some(token) = token {
        req = req.header("x-coda-internal-auth", token);
    }
    if let Some(ct) = contentType {
        req = req.header(header::CONTENT_TYPE, ct);
    }
    if let Some(lease) = lease.filter(|s| !s.is_empty()) {
        req = req.header("x-coda-lease", lease);
    }
    if !body.is_empty() {
        req = req.body(body);
    }
    let resp = tokio::select! {
        biased;
        _ = cancel.cancelled() => bail!("已中断"),
        res = req.send() => res.context("应用操作转发失败")?,
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let contentType = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let contentLength = resp
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if contentLength.is_some_and(|n| n > maxResponseBytes) {
        bail!("应用操作响应超过大小上限");
    }
    let bytes = tokio::select! {
        biased;
        _ = cancel.cancelled() => bail!("已中断"),
        res = resp.bytes() => res.context("读取应用操作响应失败")?,
    };
    if bytes.len() > maxResponseBytes {
        bail!("应用操作响应超过大小上限");
    }
    Ok(DispatchResponse {
        status,
        contentType,
        contentLength,
        bytes: bytes.to_vec(),
    })
}

/// 供 Coda/Work 原生回合与对外 `/mcp` 共用的应用操作执行入口。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn executeAppOperation(
    router: &OperationRouter,
    pageControl: &PageControl,
    name: &str,
    rawParams: Value,
    agentDirectory: Option<String>,
    source: RequestSource,
    localClient: bool,
    restricted: bool,
    lease: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        bail!("已中断");
    }
    let op = appOperations()
        .iter()
        .find(|item| item.name == name)
        .context("应用操作不存在，请查询 listAppOperations")?;
    if restricted && op.path.starts_with("/api/assets/") {
        bail!("共享连接不能访问全局素材库");
    }
    if !localClient && !op.readOnly && !op.path.starts_with("/api/agent/") {
        bail!("请在桌面端或服务器本机执行此应用管理操作");
    }
    let mut params = match rawParams {
        Value::Null => Map::new(),
        Value::Object(map) => map,
        _ => bail!("parameters 必须是对象"),
    };
    if op.path.starts_with("/api/agent/") {
        let dir = agentDirectory.context("缺少当前工作目录")?;
        params.insert("directory".into(), json!(dir));
    }
    let paramsValue = Value::Object(params.clone());
    if let Some(validator) = operationValidators().get(&op.name)
        && let Err(err) = validator.validate(&paramsValue)
    {
        bail!("参数无效：{err}");
    }
    validateOperationRefinements(op, &params)?;
    if op.name == "saveBotModel"
        && matches!(source, RequestSource::Relay(_))
        && params
            .get("modelId")
            .and_then(Value::as_str)
            .is_some_and(isCustomModelKey)
    {
        bail!("接力设备只能选择账号模型");
    }

    let method = Method::from_bytes(op.method.as_bytes()).context("无效的操作方法")?;
    let (uri, contentType, body) = if op.name == "saveAsset" {
        let assetPath = params
            .get("path")
            .and_then(Value::as_str)
            .context("缺少 path")?;
        let b64 = params
            .get("base64")
            .and_then(Value::as_str)
            .context("缺少 base64")?;
        let decoded = STANDARD.decode(b64).context("base64 内容无效")?;
        ensure!(decoded.len() <= maxAssetBytes, "素材文件不能超过 20 MB");
        let mut q = Map::new();
        q.insert("path".into(), json!(assetPath));
        (
            buildUriWithQuery(&op.path, &q),
            Some("application/octet-stream"),
            decoded,
        )
    } else if method == Method::GET {
        (buildUriWithQuery(&op.path, &params), None, Vec::new())
    } else {
        ensure!(
            !containsRedactedPlaceholder(&paramsValue),
            "不能保存脱敏占位符，请填写实际值"
        );
        let bytes = serde_json::to_vec(&paramsValue).context("序列化参数失败")?;
        (op.path.clone(), Some("application/json"), bytes)
    };

    let resp = if router.control.ownsForBun(&method, &op.path) {
        dispatchNative(
            router,
            method,
            &uri,
            contentType,
            body,
            source,
            localClient,
            lease,
        )
        .await?
    } else {
        dispatchLoopback(
            router,
            method,
            &uri,
            contentType,
            body,
            localClient,
            lease,
            cancel,
        )
        .await?
    };

    let rawResult = if op.name == "readAsset" && resp.status.is_success() {
        ensure!(
            resp.contentLength.is_none_or(|n| n <= maxAssetBytes)
                && resp.bytes.len() <= maxAssetBytes,
            "素材文件不能超过 20 MB"
        );
        json!({
            "path": params.get("path").cloned().unwrap_or(Value::Null),
            "mimeType": resp.contentType,
            "base64": STANDARD.encode(&resp.bytes),
        })
    } else {
        let parsed = serde_json::from_slice::<Value>(&resp.bytes).ok();
        let okCode = parsed
            .as_ref()
            .and_then(|v| v.get("code"))
            .and_then(Value::as_i64)
            == Some(200);
        if !resp.status.is_success() || !okCode {
            let msg = parsed
                .as_ref()
                .and_then(|v| v.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("应用操作失败（{}）", resp.status.as_u16()));
            bail!("{msg}");
        }
        parsed
            .and_then(|mut v| v.get_mut("data").map(Value::take))
            .unwrap_or(Value::Null)
    };

    let mut refreshErrors = Vec::new();
    if let Some(refresh) = &op.refresh {
        let resourceName = refresh
            .nameField
            .as_deref()
            .and_then(|f| params.get(f).and_then(Value::as_str).map(str::to_owned))
            .or_else(|| {
                rawResult
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
        refreshErrors =
            broadcastResourceRefresh(pageControl, &refresh.kind, resourceName.as_deref(), cancel)
                .await;
    }

    let mut out = json!({ "result": redactSecrets(&rawResult) });
    if !refreshErrors.is_empty() {
        out["refreshErrors"] = json!(refreshErrors);
    }
    Ok(out)
}

pub(crate) struct AppOperationsExecutor {
    pub router: OperationRouter,
    pub pageControl: Arc<PageControl>,
    pub agentDirectory: String,
    pub source: RequestSource,
    pub localClient: bool,
    pub restricted: bool,
    pub lease: Option<String>,
}

#[async_trait]
impl ApprovedExecutor for AppOperationsExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let details = match approved.name() {
            "listAppOperations" => {
                let obj = approved.params().as_object().context("参数必须是对象")?;
                for k in obj.keys() {
                    ensure!(k == "name", "不支持的参数：{k}");
                }
                let filter = obj.get("name").and_then(Value::as_str);
                listAppOperationsResult(filter)
            }
            "appOperation" => {
                let obj = approved.params().as_object().context("参数必须是对象")?;
                for k in obj.keys() {
                    ensure!(matches!(k.as_str(), "name" | "parameters"), "不支持的参数：{k}");
                }
                let opName = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .context("缺少参数 name")?;
                let opParams = obj
                    .get("parameters")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                executeAppOperation(
                    &self.router,
                    &self.pageControl,
                    opName,
                    opParams,
                    Some(self.agentDirectory.clone()),
                    self.source.clone(),
                    self.localClient,
                    self.restricted,
                    self.lease.as_deref(),
                    &cancel,
                )
                .await?
            }
            other => bail!("未知的应用操作工具：{other}"),
        };
        toolResult(json!({
            "content": [{ "type": "text", "text": details.to_string() }],
            "details": details,
        }))
    }
}
