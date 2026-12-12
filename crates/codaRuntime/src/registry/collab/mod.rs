//! Coda 协作工具。会话能力在装配时绑定当前身份，消息通过后台分派器投递。
#![allow(non_snake_case, non_upper_case_globals)]

mod descriptors;
mod manage;
mod messaging;

use crate::{
    approval::ApprovedCall,
    bot::registry::BotRegistryStore,
    delegation::background::CloudRelay,
    dispatch::NativeDispatch,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    interactions::QuestionChannel,
    plugins::PluginRuntime,
    profile::Workbench,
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

const maxCollabDepth: u32 = 3;

/// 同步操作在阻塞线程执行。根目录和可改名的会话均由装配层绑定。
pub(crate) trait CollabSessions: Send + Sync {
    fn list(&self) -> Result<Vec<Value>>;
    fn readChat(&self, file: &str) -> Result<Value>;
    fn renameSelf(&self, name: &str) -> Result<String>;
}

pub(crate) struct CollabContext {
    pub sessions: Arc<dyn CollabSessions>,
    pub botRegistry: Arc<BotRegistryStore>,
    pub checkWorkbench: Arc<dyn Fn() -> Result<Workbench> + Send + Sync>,
    pub data: PathBuf,
    pub home: PathBuf,
    pub selfFile: String,
    pub selfStoreId: String,
    pub modelId: String,
    pub localClient: bool,
    pub restricted: bool,
    pub depth: u32,
    pub cloudRelay: Option<CloudRelay>,
    pub dispatch: Weak<NativeDispatch>,
    pub question: Option<Arc<QuestionChannel>>,
    pub resolveDirectory: ResolveDirectory,
    pub plugins: Option<Arc<PluginRuntime>>,
}

pub(crate) struct CollabExecutor {
    pub ctx: CollabContext,
}

pub(crate) fn buildCollabDescriptors() -> Vec<Value> {
    vec![
        descriptors::listBotsDescriptor(),
        descriptors::readBotChatDescriptor(),
        descriptors::messageBotDescriptor(),
        descriptors::copyBotFileDescriptor(),
        descriptors::routineDescriptor(),
        descriptors::botGroupMembersDescriptor(),
        descriptors::botPluginsDescriptor(),
        descriptors::botPersonaDescriptor(),
        descriptors::botAvatarDescriptor(),
        descriptors::botWorkspaceDescriptor(),
        descriptors::todoPlanDescriptor(),
    ]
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
    fn effect(&self, name: &str) -> crate::driver::ToolEffect {
        use crate::driver::ToolEffect;
        match name {
            "todoPlan" => ToolEffect::Session,
            _ => ToolEffect::External,
        }
    }

    fn changesBinding(&self, call: &crate::approval::ToolCall) -> bool {
        matches!(
            (
                call.name.as_str(),
                call.params["action"].as_str().map(str::trim)
            ),
            ("botWorkspace", Some("set" | "reset"))
                | ("botPlugins", Some("set" | "reset" | "bind" | "unbind"))
        )
    }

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

fn normalizeBotLookupName(raw: &str) -> String {
    raw.trim()
        .trim_start_matches(['@', '＠'])
        .trim()
        .to_lowercase()
}

fn extractEmbeddedStoreId(raw: &str) -> Option<String> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)(?:^|[^\w-])(cd-[0-9a-f-]{8,})(?:$|[^\w-])").unwrap()
    });
    RE.captures(raw)
        .and_then(|caps| caps.get(1))
        .map(|m| m.as_str().to_lowercase())
}

fn isGroupBot(bot: &Value) -> bool {
    bot.get("members").is_some_and(Value::is_array)
}

fn botMembers(bot: &Value) -> Vec<String> {
    bot.get("members")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}

async fn listAllBots(ctx: &CollabContext) -> Result<Vec<Value>> {
    let sessions = ctx.sessions.clone();
    tokio::task::spawn_blocking(move || sessions.list())
        .await
        .context("读取 Coda 列表失败")?
}

fn findBotInList(all: &[Value], selfFile: &str, rawRef: &str) -> Result<Value> {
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

fn ensureStrictKeys(args: &Value, allowed: &[&str]) -> Result<()> {
    let obj = args.as_object().context("参数必须是对象")?;
    for key in obj.keys() {
        if !allowed.contains(&key.as_str()) {
            bail!("不支持的参数：{key}");
        }
    }
    Ok(())
}

fn reqTrimmedString(args: &Value, key: &str, maxChars: usize) -> Result<String> {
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

fn optTrimmedString(args: &Value, key: &str, maxChars: usize) -> Result<Option<String>> {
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

fn jsonUpdate(update: &UpdateSink, details: Value) {
    if let Ok(res) = toolResult(json!({
        "content": [{ "type": "text", "text": details.to_string() }],
        "details": details,
    })) {
        update(res);
    }
}
