//! `harnessRemote` 工具的调用方抽象（设计 harnessRemoteToolkitDesign §3）：执行器只认 [`RemoteCaller`]，
//! 不直接读回合上下文。租约键、结束令牌、授权通道与外传闸门都从调用方取，Coda 回合与外部来源共用同一套执行器。
//! 外部来源（ACP 会话、对外 MCP 授权）经 [`RemoteCaller::external`] 构造：授权卡走外部授权收件箱（[`RemoteCaller::askOwner`]），
//! 外传闸门改为密钥特征扫描，本机路径限定在授权的工程目录内，主机与工具受授权范围约束（§3.1、§7）。
//! 另含各工具模块共用的参数解析、结果拼装与错误映射。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolSpec, badRequest, cancelledFailure,
    forbidden, hostFailure, makeSpec, valueOutput,
};
use crate::{
    approval::{Asker, TurnGuard},
    harnessToolkit::{Grant, secretHits},
};
use coda_contracts::{HostFailure, HostId};
use coda_harness::remote::{RemoteError, RemoteHub, toolkit::ApprovalAsk};
use coda_kernel::embedded::CancellationToken;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

/// 一次工具调用的执行 future（各工具模块的 `dispatch` 返回它）。
pub(super) type ToolCall<'a> = std::pin::Pin<Box<dyn Future<Output = Result<BuiltinToolOutput, HostFailure>> + Send + 'a>>;

/// 已挂交还观察者的租约键，保证每个回合（或外部会话）只交还一次。
static watchedLeases: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

/// 一次 `vps*` 调用的发起方。
pub(crate) struct RemoteCaller {
    pub hub: Arc<RemoteHub>,
    /// 控制权与借用许可的归属：Coda 回合为 `runId`；后台与管理调用为空串（控制类工具拒绝）。
    leaseKey: String,
    /// 租约结束（回合结束）时取消，届时交还全部接管与借用许可。
    ended: CancellationToken,
    pub cancel: CancellationToken,
    pub toolCallId: String,
    /// Coda 回合的页面提问通道；外部来源不用它，授权卡直接进外部授权收件箱。
    asker: Option<Arc<dyn Asker>>,
    turnGuard: Option<TurnGuard>,
    /// 调用方所在的本机工程目录（没有则为 `None`）；归档等工具据此拒绝动到自己脚下的工程。
    workspace: Option<PathBuf>,
    /// 外部来源的授权；Coda 回合为 `None`。
    external: Option<Arc<Grant>>,
    /// 远端联调来信回合的来源主机：回合里的工具只能作用于它（harnessRemoteLinkDesign §9.2）。
    linkHost: Option<String>,
}

impl RemoteCaller {
    /// 本机桌面主人的页面对话回合：校验来源与模块状态，取得与侧边栏同一个中枢。
    pub fn fromTurn(ctx: &BuiltinCallContext<'_>) -> Result<Self, HostFailure> {
        let trusted = ctx.trusted;
        if trusted.sessionId.starts_with("mcp:")
            || !trusted.isOwner
            || !trusted.isLocalDevice
            || trusted.restricted
            || trusted.mobile
        {
            return Err(forbidden("远程 VPS 工具仅允许电脑本机主人的页面对话调用"));
        }
        let Some(host) = ctx.host else {
            return Err(hostFailure(503, "SERVICE_UNAVAILABLE", "当前运行环境未装配 Harness 宿主服务"));
        };
        if !crate::routes::workbench::isHarnessEnabled(&ctx.runtime.config().dataRoot) {
            return Err(hostFailure(409, "CONFLICT", "Harness 模块已在设置中关闭，请在「设置 → 模块」开启后使用"));
        }
        let Some(router) = host.operationRouter() else {
            return Err(hostFailure(503, "SERVICE_UNAVAILABLE", "Harness 中枢尚未就绪"));
        };
        let asker: Option<Arc<dyn Asker>> = ctx.pages.and_then(|pages| {
            pages
                .singleQuestion
                .clone()
                .or_else(|| pages.question.clone().map(|channel| channel as Arc<dyn Asker>))
        });
        let hub = router.control().control().harnessHub();
        let linkHost = hub.linkRunHost(ctx.runId);
        Ok(Self {
            hub,
            linkHost,
            leaseKey: ctx.runId.to_owned(),
            ended: ctx.runEnd.clone(),
            cancel: ctx.cancel.clone(),
            toolCallId: ctx.toolCallId.to_owned(),
            asker,
            turnGuard: ctx.turnGuard.clone(),
            workspace: trusted.workspace.clone(),
            external: None,
        })
    }

    /// 外部来源：授权卡走外部授权收件箱（只在 Coda 桌面弹），租约随 `ended`（会话关闭或授权吊销）结束。
    pub(crate) fn external(
        hub: Arc<RemoteHub>,
        grant: Arc<Grant>,
        leaseKey: String,
        ended: CancellationToken,
        cancel: CancellationToken,
        toolCallId: String,
    ) -> Self {
        Self {
            hub,
            leaseKey,
            ended,
            cancel,
            toolCallId,
            asker: None,
            turnGuard: None,
            workspace: Some(grant.localRoot.clone()),
            external: Some(grant),
            linkHost: None,
        }
    }

    pub fn grant(&self) -> Option<&Arc<Grant>> {
        self.external.as_ref()
    }

    /// 是否远端联调来信回合（工具只能作用于来信所在的主机）。
    pub fn isLinkTurn(&self) -> bool {
        self.linkHost.is_some()
    }

    /// 是否外部来源（ACP 会话、对外 MCP 授权）：Coda 回合的开新终端、申请接管与远端命令由 `reviewToolCall` 先审，
    /// 外部来源不经那一层，这几类卡片由执行器补弹。
    pub fn isExternal(&self) -> bool {
        self.external.is_some()
    }

    /// 经调用方的授权通道询问主人，返回旧 QuestionAnswer（`{answer, skipped?}`）。
    /// 外部来源走 Coda 桌面的外部授权收件箱，收件箱的拒绝（`OWNER_UNAVAILABLE`、`TOO_MANY_APPROVALS`）原样带回错误码；
    /// Coda 回合走本回合页面提问通道，没有通道时返回 403。
    pub async fn askOwner(&self, title: &str, question: String, options: &[&str], toolArgs: Value) -> Result<Value, HostFailure> {
        if let Some(grant) = &self.external {
            let ask = ApprovalAsk {
                source: grant.sourceLabel(),
                title: title.to_owned(),
                question,
                options: options.iter().map(|o| (*o).to_owned()).collect(),
                toolArgs,
            };
            return tokio::select! {
                biased;
                _ = self.cancel.cancelled() => Err(cancelledFailure()),
                result = self.hub.toolkitApprovals().ask(ask) => result.map(|choice| json!({ "answer": choice })).map_err(remoteFailure),
            };
        }
        let Some(asker) = &self.asker else {
            return Err(forbidden("当前调用没有可用的主人授权通道，无法取得主人授权"));
        };
        let request = json!({
            "title": title,
            "question": question,
            "options": options,
            "toolArgs": toolArgs,
            "permission": true,
        });
        asker.ask(&self.toolCallId, request, &self.cancel).await.map_err(|msg| {
            if self.cancel.is_cancelled() {
                cancelledFailure()
            } else {
                hostFailure(502, "UPSTREAM_ERROR", msg)
            }
        })
    }

    /// 主机是否在调用方的范围内（Coda 回合为全部主机）。
    pub fn hostVisible(&self, hostId: &str) -> bool {
        self.external.as_ref().is_none_or(|g| g.hostAllowed(hostId)) && self.linkHost.as_deref().is_none_or(|h| h == hostId)
    }

    pub fn checkHost(&self, hostId: &str) -> Result<(), HostFailure> {
        if self.hostVisible(hostId) {
            Ok(())
        } else if self.linkHost.is_some() {
            Err(forbidden("远端联调来信的回合只能操作来信所在的主机"))
        } else {
            Err(forbidden("这台主机不在本次授权的主机范围内"))
        }
    }

    /// 远端联调来信回合不向正在等这条 `ask` 回复的终端发送：回复在回合结束时经联调通道回传。
    pub fn checkNotAwaiting(&self, terminalId: &str) -> Result<(), HostFailure> {
        if self.hub.linkTerminalAwaiting(&self.leaseKey, terminalId) {
            return Err(forbidden("这个终端正在等这条来信的回复：回复会在本回合结束时经联调通道回传，不要向它发送输入"));
        }
        Ok(())
    }

    /// 外部来源的本机路径（上传、附加文件、下载落点）须在授权的工程目录内；比较前解析符号链接。
    pub fn checkLocalPath(&self, path: &str) -> Result<(), HostFailure> {
        let Some(grant) = &self.external else {
            return Ok(());
        };
        let root = std::fs::canonicalize(&grant.localRoot).map_err(|_| forbidden("授权的本机工程目录已不存在"))?;
        let target = Path::new(path);
        if !target.is_absolute() {
            return Err(badRequest("本机路径必须是绝对路径"));
        }
        let resolved = std::fs::canonicalize(target).map_err(|_| badRequest(format!("本机路径不存在：{path}")))?;
        if resolved.starts_with(&root) {
            Ok(())
        } else {
            Err(forbidden(format!("本机路径不在本次授权的工程目录内：{path}")))
        }
    }

    /// 外传闸门卡上的说明（Coda 回合按读取账本，外部来源按密钥特征）。
    pub fn exfilReason(&self) -> &'static str {
        if self.external.is_some() {
            "其中疑似包含密钥或凭据（按特征识别；外部 Agent 在本机读过什么 Coda 看不到）。\n命中特征："
        } else {
            "其中疑似包含本回合从本机读取的内容（可能被远端输出诱导外传）。\n疑似来源："
        }
    }

    /// 控制类工具（接管、开新会话、发送、等待收回）要求调用方持有租约键。
    pub fn lease(&self) -> Result<&str, HostFailure> {
        if self.leaseKey.is_empty() {
            return Err(forbidden("远程 VPS 控制类工具只能在对话回合内调用"));
        }
        Ok(&self.leaseKey)
    }

    /// 等待时用的租约键（可为空：没有回合时不随收回中止）。
    pub fn leaseOrEmpty(&self) -> &str {
        &self.leaseKey
    }

    /// 授权卡上「本轮都允许」的说法（外部来源随会话）。
    pub fn allowAllLabel(&self) -> &'static str {
        if self.external.is_some() { "本会话都允许" } else { "本轮都允许" }
    }

    /// 外传闸门：Coda 回合返回疑似来自本回合读到的本机内容（去重后的疑似来源）；外部来源返回命中的密钥特征。
    pub fn exfilHits<'t>(&self, texts: impl IntoIterator<Item = &'t str>) -> Vec<String> {
        if self.external.is_some() {
            return secretHits(texts);
        }
        let Some(guard) = &self.turnGuard else {
            return Vec::new();
        };
        let mut hits: Vec<String> = Vec::new();
        for text in texts {
            for hit in guard.localContentHits(text) {
                if !hits.contains(&hit) {
                    hits.push(hit);
                }
            }
        }
        hits
    }

    /// 租约结束（完成、出错或主人点停止）时交还该租约的全部控制权与借用许可；每个租约只挂一个观察者。
    pub fn watchRelease(&self) {
        if self.leaseKey.is_empty() {
            return;
        }
        let key = self.leaseKey.clone();
        if !watchedLeases.lock().map(|mut set| set.insert(key.clone())).unwrap_or(false) {
            return;
        }
        let hub = self.hub.clone();
        let ended = self.ended.clone();
        tokio::spawn(async move {
            ended.cancelled().await;
            hub.releaseRun(&key);
            if let Ok(mut set) = watchedLeases.lock() {
                set.remove(&key);
            }
        });
    }

    /// 让中枢调用与本次工具取消竞速；取消即放弃该调用。
    pub async fn raced<T>(&self, call: impl Future<Output = Result<T, RemoteError>>) -> Result<T, HostFailure> {
        tokio::select! {
            biased;
            _ = self.cancel.cancelled() => Err(cancelledFailure()),
            result = call => result.map_err(remoteFailure),
        }
    }

    /// 调用方所在的工程是否就在 `directory` 里（含同一目录）；比较前尽量解析符号链接。
    pub fn worksInside(&self, directory: &str) -> bool {
        let Some(workspace) = &self.workspace else {
            return false;
        };
        let resolve = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        resolve(workspace).starts_with(resolve(Path::new(directory)))
    }

    /// 主机别名（执行域标注用），没有这台主机返回 404；不在授权主机范围内返回 403。
    pub async fn aliasOfHost(&self, hostId: &str) -> Result<String, HostFailure> {
        self.checkHost(hostId)?;
        let overview = self.raced(self.hub.sessionsOverview()).await?;
        overview
            .hosts
            .iter()
            .find(|h| h.hostId == hostId)
            .map(|h| h.alias.clone())
            .ok_or_else(|| hostFailure(404, "HOST_NOT_FOUND", "没有这台主机"))
    }
}

// ---------------------------------------------------------------- 共用：声明、参数与结果

pub(super) fn jsonSpec(
    name: &str,
    label: &str,
    description: &str,
    properties: Value,
    required: &[&str],
    guidelines: &[&str],
    sequential: bool,
) -> BuiltinToolSpec {
    makeSpec(
        name,
        Some(label),
        description,
        json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }),
        guidelines.iter().map(|g| (*g).to_owned()).collect(),
        sequential.then_some("sequential"),
    )
}

pub(super) fn hostIdSchema() -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": 64, "description": "Host ID." })
}

pub(super) fn bindingSelectorSchema() -> (Value, Value) {
    (
        json!({ "type": "string", "minLength": 1, "maxLength": 64, "description": "Binding ID." }),
        json!({ "type": "string", "minLength": 1, "maxLength": 4096, "description": "Local path in binding." }),
    )
}

pub(super) fn remoteFailure(error: RemoteError) -> HostFailure {
    let fallback = match error.status {
        400 | 422 => "INVALID_INPUT",
        401 | 403 => "FORBIDDEN",
        404 => "NOT_FOUND",
        409 => "CONFLICT",
        _ => "UPSTREAM_ERROR",
    };
    let code = error
        .code
        .filter(|code| HostId::try_from(*code).is_ok())
        .unwrap_or(fallback);
    hostFailure(i64::from(error.status), code, error.message)
}

pub(super) fn parseArgs<T: DeserializeOwned>(args: Map<String, Value>) -> Result<T, HostFailure> {
    serde_json::from_value(Value::Object(args)).map_err(|e| badRequest(format!("参数无效：{e}")))
}

/// 取出必填字符串字段，余下的字段交给具体请求类型反序列化。
pub(super) fn takeString(args: &mut Map<String, Value>, key: &str) -> Result<String, HostFailure> {
    match args.remove(key) {
        Some(Value::String(text)) if !text.trim().is_empty() => Ok(text),
        _ => Err(badRequest(format!("缺少参数 {key}"))),
    }
}

pub(super) fn output(header: String, body: String, details: Value) -> Result<BuiltinToolOutput, HostFailure> {
    valueOutput(json!({
        "content": [{ "type": "text", "text": format!("{header}\n{body}") }],
        "details": details,
    }))
}

pub(super) fn errorOutput(code: &str, status: i64, message: &str, mut details: Value) -> Result<BuiltinToolOutput, HostFailure> {
    if let Some(map) = details.as_object_mut() {
        map.insert("status".into(), json!(status));
        map.insert("code".into(), json!(code));
    }
    valueOutput(json!({
        "content": [{ "type": "text", "text": format!("{message} ({code})") }],
        "details": details,
        "isError": true,
    }))
}

pub(super) fn ownerDenied(what: &str) -> Result<BuiltinToolOutput, HostFailure> {
    errorOutput(
        "OWNER_DENIED",
        403,
        &format!("主人没有允许{what}，已取消。不要换别的方式绕过，先问主人想怎么做。"),
        json!({}),
    )
}

pub(super) fn jsonText<T: serde::Serialize>(value: &T) -> Result<(String, Value), HostFailure> {
    let details = serde_json::to_value(value).map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
    let text = serde_json::to_string(&details).map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
    Ok((text, details))
}

/// 结果详情标记为不可信（含远端可控文字），回合护栏据此计污点。
pub(super) fn markUntrusted(details: &mut Value, untrusted: bool) {
    if let Some(map) = details.as_object_mut() {
        map.insert("untrusted".into(), json!(untrusted));
    }
}

/// 执行域标注：结果统一写明动作发生在哪台远端主机。
pub(super) fn domain(alias: &str, extra: &str) -> String {
    if extra.is_empty() {
        format!("[执行域：远端 {alias}]")
    } else {
        format!("[执行域：远端 {alias} · {extra}]")
    }
}

/// 可选字符串：去掉首尾空白，空串视为未填。
pub(super) fn filled(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}
