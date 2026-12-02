//! N3-D：Coda 协作 13 项工具的原生注册与执行器。
//!
//! 迁移自 `apps/desktop/server/src/utils/bot/{collab,teamControl}.ts`：
//! - 复用 `DesktopHost`、`BotRegistryStore`、`routes/bot/{avatar,crud,registry}` 与 `GroupBus`；
//! - `messageBot` 与 `desktop/direct.rs` 共用原生 `runNativeBotTurn`（经 `NativeDispatch::background` 执行）。
#![allow(non_snake_case, non_upper_case_globals)]

mod descriptors;
mod manage;
pub(crate) mod messaging;

pub(crate) use messaging::{NativeBotTurnOptions, runNativeBotTurn};

use super::groupBus::{GroupBus, GroupMember};
use crate::{
    approval::ApprovedCall,
    desktop::DesktopHost,
    dispatch::NativeDispatch,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    interactions::QuestionChannel,
    plugins::PluginRuntime,
    registry::tools::ResolveDirectory,
};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
};

pub(crate) const maxCollabDepth: u32 = 3;

#[derive(Clone)]
pub(crate) struct GroupRunContext {
    pub file: String,
    pub members: Vec<GroupMember>,
}

#[derive(Clone)]
pub(crate) struct CollabCloudRelay {
    pub tenant: String,
    pub userId: String,
}

#[derive(Clone)]
pub(crate) struct CollabContext {
    pub host: DesktopHost,
    pub data: PathBuf,
    pub home: PathBuf,
    pub selfFile: String,
    pub selfStoreId: String,
    pub isGroupHost: bool,
    pub modelId: String,
    pub localClient: bool,
    pub restricted: bool,
    pub depth: u32,
    pub sessionId: String,
    pub runId: String,
    pub groupRun: Option<GroupRunContext>,
    pub cloudRelay: Option<CollabCloudRelay>,
    pub groupBus: Arc<GroupBus>,
    pub dispatch: Weak<NativeDispatch>,
    pub question: Option<Arc<QuestionChannel>>,
    pub resolveDirectory: ResolveDirectory,
    pub plugins: Option<Arc<PluginRuntime>>,
    pub enableTodoPlan: bool,
}

pub(crate) struct CollabExecutor {
    pub ctx: CollabContext,
}

pub(crate) fn buildCollabDescriptors(ctx: &CollabContext) -> Vec<Value> {
    let mut list = vec![
        descriptors::listBotsDescriptor(),
        descriptors::readBotChatDescriptor(),
        descriptors::messageBotDescriptor(ctx.isGroupHost),
    ];
    if ctx.groupRun.is_some() {
        list.push(descriptors::postToGroupDescriptor());
        list.push(descriptors::waitGroupDescriptor());
    }
    list.push(descriptors::copyBotFileDescriptor());
    list.push(descriptors::routineDescriptor());
    if ctx.groupRun.is_none() {
        list.push(descriptors::botGroupMembersDescriptor());
    }
    if !ctx.isGroupHost {
        list.push(descriptors::botPluginsDescriptor());
        list.push(descriptors::botPersonaDescriptor());
        list.push(descriptors::botAvatarDescriptor());
        list.push(descriptors::botWorkspaceDescriptor());
    }
    if ctx.enableTodoPlan && ctx.groupRun.is_none() {
        list.push(descriptors::todoPlanDescriptor());
    }
    list
}

impl CollabExecutor {
    async fn dispatch(
        &self,
        call: &ApprovedCall,
        cancel: &CancellationToken,
        update: UpdateSink,
    ) -> Result<Value> {
        let params = call.params();
        Ok(match call.name() {
            "listBots" => messaging::execListBots(&self.ctx).await?,
            "readBotChat" => messaging::execReadBotChat(&self.ctx, params, cancel).await?,
            "messageBot" => {
                messaging::execMessageBot(&self.ctx, call.toolCallId(), params, cancel, update)
                    .await?
            }
            "postToGroup" => messaging::execPostToGroup(&self.ctx, params)?,
            "waitGroup" => messaging::execWaitGroup(&self.ctx, params, cancel).await?,
            "copyBotFile" => manage::execCopyBotFile(&self.ctx, params).await?,
            "routine" => manage::execRoutine(&self.ctx, params).await?,
            "botGroupMembers" => manage::execBotGroupMembers(&self.ctx, params).await?,
            "botPlugins" => manage::execBotPlugins(&self.ctx, params).await?,
            "botPersona" => manage::execBotPersona(&self.ctx, params).await?,
            "botAvatar" => manage::execBotAvatar(&self.ctx, params).await?,
            "botWorkspace" => manage::execBotWorkspace(&self.ctx, params).await?,
            "todoPlan" => manage::execTodoPlan(params)?,
            other => bail!("未知的协作工具：{other}"),
        })
    }
}

#[async_trait]
impl ApprovedExecutor for CollabExecutor {
    async fn execute(
        &self,
        call: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        call.checkActive()?;
        let result = match self.dispatch(&call, &cancel, update).await {
            Ok(details) => json!({
                "content": [{ "type": "text", "text": details.to_string() }],
                "details": details,
            }),
            // 业务失败作为工具错误结果交还模型更正：宿主 Err 会被内核丢掉原因，
            // 只记一个裸 TOOL_EXECUTION 并结束整轮。取消或权限已变更仍返回 Err，由内核收尾。
            Err(error) if !cancel.is_cancelled() && call.checkActive().is_ok() => json!({
                "content": [{ "type": "text", "text": format!("{error:#}") }],
                "isError": true,
            }),
            Err(error) => return Err(error),
        };
        toolResult(result)
    }
}

pub(super) fn normalizeBotLookupName(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['@', '＠'])
        .trim()
        .to_lowercase()
}

pub(super) fn extractEmbeddedStoreId(raw: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:^|[^\w-])(cd-[0-9a-f-]{8,})(?:$|[^\w-])").unwrap()
    });
    RE.captures(raw)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_lowercase())
}

pub(super) fn isGroupBot(bot: &Value) -> bool {
    bot.get("members").is_some_and(Value::is_array)
}

pub(super) fn botMembers(bot: &Value) -> Vec<String> {
    bot.get("members")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

pub(super) async fn listAllBots(ctx: &CollabContext) -> Result<Vec<Value>> {
    let host = ctx.host.clone();
    let home = ctx.home.clone();
    tokio::task::spawn_blocking(move || host.listBotSummariesSync(&home, false))
        .await
        .context("读取 Coda 列表失败")?
        .map_err(|e| anyhow::anyhow!(e.message))
}

pub(super) fn findBotInList(all: &[Value], selfFile: &str, rawRef: &str) -> Result<Value> {
    let trimmed = rawRef.trim();
    let cleanId = trimmed
        .trim_start_matches(['@', '＠'])
        .trim()
        .to_lowercase();
    let embedded = extractEmbeddedStoreId(trimmed);
    if let Some(found) = all.iter().find(|item| {
        let file = item["file"].as_str().unwrap_or_default();
        let store = item["storeId"].as_str().unwrap_or_default().to_lowercase();
        file == trimmed
            || store == cleanId
            || embedded.as_deref().is_some_and(|e| store == e)
    }) {
        return Ok(found.clone());
    }
    let cleanName = normalizeBotLookupName(trimmed);
    let byName: Vec<&Value> = all
        .iter()
        .filter(|item| {
            item["name"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_lowercase()
                == cleanName
        })
        .collect();
    if byName.len() == 1 {
        return Ok(byName[0].clone());
    }
    if byName.len() > 1 {
        let files: Vec<&str> = byName
            .iter()
            .filter_map(|item| item["file"].as_str())
            .collect();
        bail!(
            "存在多个名为「{trimmed}」的 Coda，请用 listBots 确认具体 file（{}）",
            files.join("、")
        );
    }
    let existing: Vec<&str> = all
        .iter()
        .filter(|item| item["file"].as_str() != Some(selfFile))
        .filter_map(|item| item["name"].as_str())
        .collect();
    let names = if existing.is_empty() {
        "无".to_owned()
    } else {
        existing.join("、")
    };
    bail!("找不到名为「{trimmed}」的 Coda；当前已有的 Coda：{names}")
}

pub(super) fn ensureStrictKeys(args: &Value, allowed: &[&str]) -> Result<()> {
    let obj = args.as_object().context("参数必须是对象")?;
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            bail!("不支持的参数：{key}");
        }
    }
    Ok(())
}

pub(super) fn reqTrimmedString(args: &Value, key: &str, maxChars: usize) -> Result<String> {
    let raw = args
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("缺少参数 {key}"))?;
    if raw.encode_utf16().count() > maxChars {
        bail!("参数 {key} 超过长度上限");
    }
    Ok(raw.to_owned())
}

pub(super) fn optTrimmedString(args: &Value, key: &str, maxChars: usize) -> Result<Option<String>> {
    let Some(val) = args.get(key) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let raw = val
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .with_context(|| format!("参数 {key} 无效"))?;
    if raw.encode_utf16().count() > maxChars {
        bail!("参数 {key} 超过长度上限");
    }
    Ok(Some(raw.to_owned()))
}

pub(super) fn jsonUpdate(update: &UpdateSink, details: Value) {
    if let Ok(res) = toolResult(json!({
        "content": [{ "type": "text", "text": details.to_string() }],
        "details": details,
    })) {
        update(res);
    }
}
