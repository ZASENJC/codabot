//! 手机的联网搜索设置（3 条）：`GET /api/desktop/webSearch`、`POST /api/desktop/webSearch/{save,test}`。
//!
//! 手机不开放整组插件管理路由，只在这里读写 `toolConfigs.webSearch`。校验、默认值与连通性测试复用内置插件。
//! 读取只返回是否已存密钥，不返回明文。保存时未提交的字段沿用已存值。
//! 读取时带 `coda=1` 会另向网关查询当前账号能否使用 Coda 搜索及每次所需积分，不计费。
use super::{
    super::{Control, Fail, files::fsPath::fail, strictObject},
    badRequest, tools,
};
use crate::plugins::{TrustedContext, installer, services::search};
use axum::http::StatusCode;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use uuid::Uuid;

const name: &str = "webSearch";
const secrets: [(&str, &str); 2] = [("apiKey", "hasApiKey"), ("tavilyApiKey", "hasTavilyApiKey")];
const fields: [&str; 8] = [
    "provider",
    "apiKey",
    "tavilyBaseUrl",
    "tavilyApiKey",
    "defaultDepth",
    "defaultExcludeDomains",
    "maxResults",
    "timeoutMs",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::routes) enum Op {
    Get,
    Save,
    Test,
}

fn status(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

fn view(mut config: Map<String, Value>) -> Value {
    for (key, flag) in secrets {
        let saved = config
            .remove(key)
            .and_then(|v| v.as_str().map(|s| !s.is_empty()))
            .unwrap_or(false);
        config.insert(flag.into(), Value::Bool(saved));
    }
    Value::Object(config)
}

pub(in crate::routes) async fn handle(
    op: Op,
    control: &Control,
    input: &Map<String, Value>,
) -> Result<(Value, &'static str), Fail> {
    strictObject(input, if op == Op::Get { &["coda"] } else { &fields })?;
    let runtime = tools::pluginRuntime(control)?;
    // 查询要等网络，放在取锁之前，不挡住保存。
    let coda = if op == Op::Get && input.get("coda").and_then(Value::as_str) == Some("1") {
        Some(search::codaStatus(runtime.services().native.as_ref().and_then(|n| n.account())).await)
    } else {
        None
    };
    let _lock = installer::lockTool(name).await;
    let settings = Value::Object(
        control
            .settings
            .read()
            .map_err(|e| fail(status(e.status), e.message))?,
    );
    let saved = settings
        .pointer("/toolConfigs/webSearch")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match op {
        Op::Get => {
            // 已存配置失效时显示默认值，让用户能重新填写。
            let config = match runtime.validateToolConfig(name, saved).await {
                Ok(config) => config,
                Err(_) => runtime
                    .validateToolConfig(name, Map::new())
                    .await
                    .map_err(|(code, message)| fail(status(code), message))?,
            };
            let mut data = view(config);
            if let Some(coda) = coda {
                data["coda"] = coda;
            }
            Ok((data, "成功"))
        }
        Op::Save => {
            let mut merged = saved;
            merged.retain(|key, _| fields.contains(&key.as_str()));
            merged.extend(input.clone());
            if installer::containsRedactedPlaceholder(&Value::Object(merged.clone())) {
                return Err(badRequest("请填写实际的 API Key"));
            }
            let config = runtime
                .validateToolConfig(name, merged)
                .await
                .map_err(|(code, message)| fail(status(code), message))?;
            runtime.unload(name).await;
            tools::storeToolConfig(control, name, &config)?;
            Ok((view(config), "已保存"))
        }
        Op::Test => {
            drop(_lock);
            let context = TrustedContext {
                sessionId: format!("manage:{name}:{}", Uuid::new_v4()),
                workspace: None,
                workspaceId: None,
                codaId: None,
                leaseClient: None,
                isOwner: true,
                isLocalDevice: true,
                restricted: false,
                mobile: true,
                accountScope: None,
            };
            let mut draft = Map::new();
            draft.insert("config".into(), Value::Object(input.clone()));
            // 离开页面时请求被丢弃，测试随之取消。
            let cancel = CancellationToken::new();
            let _guard = cancel.clone().drop_guard();
            let result = runtime
                .manage(
                    name,
                    &settings,
                    format!("test:{}", Uuid::new_v4()),
                    "testConnection",
                    draft,
                    context,
                    cancel,
                )
                .await
                .map_err(|(code, message)| fail(status(code), message))?;
            Ok((
                json!({ "elapsedMs": result["elapsedMs"], "resultCount": result["resultCount"] }),
                "成功",
            ))
        }
    }
}
