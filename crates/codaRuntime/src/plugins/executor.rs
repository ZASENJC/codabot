//! 授权后的插件工具执行器：构造受信 `Invocation`，驱动 QuickJS 实例，回收旧代结果。
//! 原生 `files` 工具与工作区文件逻辑直接共用 N1 原生 `files/` 后端，
//! 保留完整路径授权、打开文档保护、图片缩放与 SHA-256 CAS，不另写一套文件逻辑。
use super::services::{CallScope, WorkspaceAccess, outbound};
use super::{CallKind, PluginRuntime, ReadyPlugin, TrustedContext};
use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    files::{FilePolicy, ImageOptions, WorkspaceMode},
    interactions::PageInteractions,
};
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use coda_plugin_host::{Cancellation, ExecuteRequest, PluginError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use url::Url;

const maxDownloadedImageBytes: usize = 20 * 1024 * 1024;
const downloadImageTimeout: Duration = Duration::from_secs(30);
const imageFormats: &[(&str, &str)] = &[
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("image/avif", "avif"),
    ("image/bmp", "bmp"),
];

pub struct PluginExecutor {
    runtime: Arc<PluginRuntime>,
    plugin: ReadyPlugin,
    context: Arc<TrustedContext>,
    pages: Arc<PageInteractions>,
    workspaceAccess: Option<WorkspaceAccess>,
}

impl PluginExecutor {
    pub(super) fn new(
        runtime: Arc<PluginRuntime>,
        plugin: ReadyPlugin,
        context: Arc<TrustedContext>,
        pages: Arc<PageInteractions>,
        workspaceAccess: Option<WorkspaceAccess>,
    ) -> Self {
        Self {
            runtime,
            plugin,
            context,
            pages,
            workspaceAccess,
        }
    }
}

/// 插件抛出的业务错误是工具错误（下一轮推理可见），不是宿主故障。
fn failure(error: &PluginError) -> Result<KernelToolResult> {
    toolResult(json!({
        "content": [{"type": "text", "text": format!("{} ({})", error.message, error.code)}],
        "details": {"status": error.status, "code": error.code},
        "isError": true,
    }))
}

fn toolError(message: impl std::fmt::Display) -> Result<KernelToolResult> {
    toolResult(json!({
        "content": [{"type": "text", "text": message.to_string()}],
        "isError": true,
    }))
}

fn detectImageFormat(bytes: &[u8]) -> std::result::Result<(&'static str, &'static str), String> {
    let at = |start: usize, tag: &[u8]| bytes.get(start..start + tag.len()) == Some(tag);
    let found = if bytes.len() >= 24 && at(0, b"\x89PNG\r\n\x1a\n") && at(12, b"IHDR") {
        Some(0)
    } else if bytes.len() >= 4 && at(0, &[255, 216, 255]) {
        Some(1)
    } else if bytes.len() >= 13 && (at(0, b"GIF87a") || at(0, b"GIF89a")) {
        Some(3)
    } else if bytes.len() >= 16
        && at(0, b"RIFF")
        && at(8, b"WEBP")
        && (at(12, b"VP8 ") || at(12, b"VP8L") || at(12, b"VP8X"))
    {
        Some(2)
    } else if bytes.len() >= 26 && at(0, b"BM") {
        Some(5)
    } else if bytes.len() >= 16 && at(4, b"ftyp") {
        let end = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
        (end >= 16
            && end <= bytes.len()
            && (8..end.saturating_sub(3))
                .step_by(4)
                .any(|offset| at(offset, b"avif") || at(offset, b"avis")))
        .then_some(4)
    } else {
        None
    };
    if let Some(index) = found {
        return Ok(imageFormats[index]);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
    let svg = head
        .match_indices("<svg")
        .any(|(i, _)| head[i + 4..].starts_with(|c: char| c.is_whitespace() || c == '>'));
    Err(if svg {
        "暂不支持网络 SVG 图片，请使用 PNG、JPEG、WebP、GIF、AVIF 或 BMP".into()
    } else {
        "下载内容不是支持的图片，可能返回了网页或登录页面".into()
    })
}

pub(crate) async fn executeDownloadImage(
    access: &WorkspaceAccess,
    params: &Value,
    cancel: &CancellationToken,
) -> std::result::Result<Value, String> {
    let Some(obj) = params.as_object() else {
        return Err("工具参数必须是对象".into());
    };
    if obj.keys().any(|k| k != "url") {
        return Err("downloadImage 仅接受 url 参数".into());
    }
    let Some(raw) = obj.get("url").and_then(Value::as_str).map(str::trim) else {
        return Err("图片地址无效".into());
    };
    if raw.is_empty() || raw.len() > 8192 {
        return Err("图片地址无效".into());
    }
    let url = Url::parse(raw).map_err(|_| "图片地址格式无效".to_owned())?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("图片地址须为不含凭据与锚点的公开 HTTP(S) 链接".into());
    }
    let Some(host) = url.host_str().map(str::to_owned) else {
        return Err("图片地址缺少主机名".into());
    };
    let port = url
        .port_or_known_default()
        .ok_or_else(|| "图片地址端口无效".to_owned())?;
    let current = (access.policy)().map_err(|e| e.to_string())?;
    if current.mode != WorkspaceMode::ReadWrite {
        return Err("当前工作区文件工具为只读模式".into());
    }
    let hash = format!("{:x}", Sha256::digest(url.as_str().as_bytes()));
    let files = access.files.clone();
    let checkHash = hash.clone();
    let existing = tokio::task::spawn_blocking(move || {
        for (mimeType, ext) in imageFormats {
            let rel = format!("assets/chatImages/{checkHash}.{ext}");
            if let Ok(bytes) = files.readWorkspaceFile(&rel, maxDownloadedImageBytes)
                && !bytes.is_empty()
            {
                return Some((rel, *mimeType));
            }
        }
        None
    })
    .await
    .map_err(|_| "文件任务中断".to_owned())?;
    if let Some((path, mimeType)) = existing {
        return Ok(json!({
            "content": [{"type": "text", "text": format!("图片已保存到工作区：{path}\nMIME 类型：{mimeType}\n![下载图片](<{path}>)")}],
            "details": {"path": path, "mimeType": mimeType},
        }));
    }
    if cancel.is_cancelled() {
        return Err("Operation aborted".into());
    }
    let client = outbound::checked(&host, port)
        .await
        .map_err(|e| e.message)?;
    let request = client
        .get(url.as_str())
        .header(
            "accept",
            "image/avif,image/webp,image/png,image/jpeg,image/gif,image/bmp",
        )
        .send();
    let response = tokio::select! {
        _ = cancel.cancelled() => return Err("Operation aborted".into()),
        res = tokio::time::timeout(downloadImageTimeout, request) => match res {
            Err(_) => return Err("图片下载超时（30 秒），请检查网络后重试".into()),
            Ok(Err(_)) => return Err("图片下载连接失败，请检查图片地址、网络或 HTTPS 证书".into()),
            Ok(Ok(resp)) => resp,
        }
    };
    if !response.status().is_success() {
        return Err(format!("下载图片失败（HTTP {}）", response.status().as_u16()));
    }
    let bytes = tokio::select! {
        _ = cancel.cancelled() => return Err("Operation aborted".into()),
        res = tokio::time::timeout(downloadImageTimeout, outbound::body(response, maxDownloadedImageBytes)) => match res {
            Err(_) => return Err("图片下载超时（30 秒），请检查网络后重试".into()),
            Ok(Err(err)) => return Err(err.message),
            Ok(Ok(bytes)) => bytes,
        }
    };
    if bytes.is_empty() {
        return Err("图片内容为空".into());
    }
    let (mimeType, ext) = detectImageFormat(&bytes)?;
    let dest = format!("assets/chatImages/{hash}.{ext}");
    let files = access.files.clone();
    let policyFn = access.policy.clone();
    let token = cancel.clone();
    let saved = tokio::task::spawn_blocking(move || {
        let current = policyFn().map_err(|e| e.to_string())?;
        let policy = FilePolicy {
            mode: current.mode,
            protectedPaths: &current.protectedPaths,
            openDocuments: &current.openDocuments,
            builtinSkills: &current.builtinSkills,
        };
        match files.createExclusive(&dest, &bytes, &policy, &token) {
            Ok(rel) => Ok(rel),
            Err(err) if err.contains("EEXIST") => Ok(dest),
            Err(err) => Err(err),
        }
    })
    .await
    .map_err(|_| "文件任务中断".to_owned())??;
    Ok(json!({
        "content": [{"type": "text", "text": format!("图片已保存到工作区：{saved}\nMIME 类型：{mimeType}\n![下载图片](<{saved}>)")}],
        "details": {"path": saved, "mimeType": mimeType},
    }))
}

impl PluginExecutor {
    // 保留旧方法名以承接 v2 插件内触发的工作区文件动作，底层已统一由 `files` 后端处理。
    async fn executeWorkspace(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
    ) -> Result<KernelToolResult> {
        let Some(access) = self.workspaceAccess.as_ref() else {
            return Ok(approved.finish(
                toolError("此对话未提供工作目录，无法使用文件或媒体操作")?,
                false,
            ));
        };
        match approved.name() {
            "read" | "write" | "edit" | "ls" | "glob" | "grep" => {
                let files = access.files.clone();
                let policyFn = access.policy.clone();
                let image = ImageOptions {
                    vision: access.vision,
                    ..Default::default()
                };
                let name = approved.name().to_owned();
                let params = approved.params().clone();
                let runCancel = cancel.clone();
                let current = tokio::task::spawn_blocking(move || policyFn().map_err(|e| e.to_string()))
                    .await?;
                let outcome = match current {
                    Ok(current) => {
                        files
                            .executeAsync(
                                name,
                                params,
                                crate::files::OwnedFilePolicy {
                                    mode: current.mode,
                                    protectedPaths: current.protectedPaths,
                                    openDocuments: current.openDocuments,
                                    builtinSkills: current.builtinSkills,
                                },
                                image,
                                runCancel,
                            )
                            .await
                    }
                    Err(err) => Err(err),
                };
                if cancel.is_cancelled() || approved.checkActive().is_err() {
                    bail!("工具调用已取消");
                }
                match outcome {
                    Ok(value) => Ok(approved.finish(toolResult(value)?, false)),
                    Err(message) => Ok(approved.finish(toolError(message)?, false)),
                }
            }
            "downloadImage" => {
                let outcome = executeDownloadImage(access, approved.params(), &cancel).await;
                if cancel.is_cancelled() || approved.checkActive().is_err() {
                    bail!("工具调用已取消");
                }
                match outcome {
                    Ok(value) => Ok(approved.finish(toolResult(value)?, false)),
                    Err(message) => Ok(approved.finish(toolError(message)?, false)),
                }
            }
            _ => Ok(approved.finish(toolError("未知的工作区工具")?, false)),
        }
    }
}

#[async_trait]
impl ApprovedExecutor for PluginExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        self.runtime
            .verify(&self.plugin.instanceId, self.plugin.generation)
            .map_err(|message| anyhow!(message))?;
        if self.plugin.builtin && self.plugin.id == "files" {
            return self.executeWorkspace(approved, cancel).await;
        }
        let Value::Object(args) = approved.params().clone() else {
            bail!("工具参数必须是对象");
        };
        let serviceCancel = CancellationToken::new();
        let proofs = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let invocation = self
            .runtime
            .invocation(
                &self.plugin,
                &self.context,
                approved.toolCallId(),
                CallKind::Tool,
                Some(CallScope {
                    toolCallId: approved.toolCallId().to_owned(),
                    toolName: approved.name().to_owned(),
                    params: approved.params().clone(),
                    pages: self.pages.clone(),
                    workspace: self.context.workspace.clone(),
                    leaseClient: self.context.leaseClient.clone(),
                    workspaceAccess: self.workspaceAccess.clone(),
                    isOwner: self.context.isOwner,
                    restricted: self.context.restricted,
                    capabilityConfirmer: approved.capabilityConfirmer(),
                    runtime: self.runtime.clone(),
                    cancel: serviceCancel.clone(),
                    ownerAsk: self.plugin.builtin
                        && self.plugin.id == "askUser"
                        && approved.name() == "askUser",
                    proofs: proofs.clone(),
                }),
            )
            .map_err(|e| anyhow!("{} ({})", e.message, e.code.as_str()))?;
        // 调用结束或被取消后不再向当前 toolCallId 转发进度。
        let live = Arc::new(AtomicBool::new(true));
        let onUpdate: coda_plugin_host::UpdateCallback = {
            let live = live.clone();
            Arc::new(move |part| {
                if live.load(Ordering::Acquire) {
                    update(part);
                }
            })
        };
        // ACT: 长任务具名执行期限（仅放宽外层挂钟，保留 1.5s JS CPU 预算与取消信号）：
        // - question（askUser）等待主人回答最长 1800s；
        // - ffmpeg / asr / media 覆过 600s 长转码、转写与轮询给 660s；
        // - 其余工具沿用默认 120s。
        let caps = &self.plugin.loaded.manifest.capabilities;
        let timeout = if caps
            .services
            .contains(&coda_contracts::HostCapabilitiesServicesItem::Question)
        {
            Some(Duration::from_secs(1800))
        } else if caps.ffmpeg == Some(true)
            || caps.asr == Some(true)
            || caps
                .services
                .contains(&coda_contracts::HostCapabilitiesServicesItem::Media)
        {
            Some(Duration::from_secs(660))
        } else {
            None
        };
        let stop = Cancellation::new();
        let run = self.plugin.loaded.handle.execute(ExecuteRequest {
            invocation: Arc::new(invocation),
            config: (*self.plugin.config).clone(),
            toolName: approved.name().to_owned(),
            args,
            callId: approved.toolCallId().to_owned(),
            cancel: stop.clone(),
            onUpdate: Some(onUpdate),
            timeout,
        });
        tokio::pin!(run);
        let mut stopped = false;
        let outcome = loop {
            tokio::select! {
                result = &mut run => break result,
                _ = cancel.cancelled(), if !stopped => { stop.cancel(); serviceCancel.cancel(); stopped = true; }
                _ = approved.cancelled(), if !stopped => { stop.cancel(); serviceCancel.cancel(); stopped = true; }
            }
        };
        live.store(false, Ordering::Release);
        match outcome {
            Ok(result) => {
                // 内置 askUser 收到的主人回答记作本轮原话，其他插件拿不到凭据。
                let answers: Vec<_> = proofs.lock().drain(..).collect();
                for answer in answers {
                    approved
                        .recordAnswer(answer)
                        .map_err(|error| anyhow!("{error}"))?;
                }
                Ok(approved.finish(result, false))
            }
            Err(_) if stopped => bail!("工具调用已取消"),
            Err(error) if error.code == "CANCELLED" => bail!("工具调用已取消"),
            Err(error) => {
                approved.uncertain();
                Ok(approved.finish(failure(&error)?, false))
            }
        }
    }
}
