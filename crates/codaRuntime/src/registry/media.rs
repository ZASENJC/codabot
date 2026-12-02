//! N3-D：媒体生成 17 项工具的原生注册与执行器。
//!
//! 硬约束：仅在桌面原生媒体引擎（`defaultNativeMedia().is_some()`）已持有 `.coda/tasks.json` 唯一写权，
//! 且 `mediaGeneration` 未由 N2 `PluginRuntime` 装配为 v2 插件时启用，
//! 避免制造 `.coda/tasks.json` 双写者或同名工具重复注册。
//! Coda、Work 与对外 `/mcp` 共用本模块的描述符与执行函数。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, UpdateSink, toolResult},
    media::NativeMediaTasks,
};
use anyhow::{Context, Result, bail, ensure};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
};

#[derive(Clone, Copy, Debug)]
pub struct MediaPermissions {
    pub allowImage: bool,
    pub allowVideo: bool,
    pub allowAudio: bool,
}

impl MediaPermissions {
    pub fn fromConf(conf: &Value) -> Self {
        let cfg = conf.pointer("/toolConfigs/mediaGeneration");
        Self {
            allowImage: cfg
                .and_then(|c| c.get("allowImage"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
            allowVideo: cfg
                .and_then(|c| c.get("allowVideo"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
            allowAudio: cfg
                .and_then(|c| c.get("allowAudio"))
                .and_then(Value::as_bool)
                .unwrap_or(true),
        }
    }

    pub fn anyEnabled(self) -> bool {
        self.allowImage || self.allowVideo || self.allowAudio
    }

    fn allowedMediaType(self, mediaType: &str) -> bool {
        match mediaType {
            "image" => self.allowImage,
            "video" => self.allowVideo,
            "audio" => self.allowAudio,
            _ => false,
        }
    }
}

fn mediaSchemas() -> &'static Value {
    static schemas: LazyLock<Value> = LazyLock::new(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/mediaSchemas.json")))
            .expect("内置媒体工具声明无效")
    });
    &schemas
}

pub fn isMediaToolName(name: &str) -> bool {
    matches!(
        name,
        "listMediaModels"
            | "getMediaStatus"
            | "generateImage"
            | "generateVideo"
            | "generateAudio"
            | "generateMusic"
            | "getMusicStatus"
            | "recoverMusic"
            | "stopMusic"
            | "getMusicConnection"
            | "listMusicWorks"
            | "createMusicUpload"
            | "sendMusicUpload"
            | "getMusicUpload"
            | "removeMusicUpload"
            | "resolveMusicBilibili"
            | "extractMusicBilibili"
    )
}

pub fn mediaDescriptors(perms: MediaPermissions) -> Vec<Value> {
    if !perms.anyEnabled() {
        return Vec::new();
    }
    let schemas = mediaSchemas();
    let mut out = Vec::new();
    out.push(json!({
        "name": "listMediaModels",
        "label": "查询媒体模型",
        "description": "List media models allowed for generation, with modelId, type, modes, and supported aspect ratios, durations, resolutions, or voices. Call before generating; never guess model IDs.",
        "parameters": schemas["listModels"],
    }));
    out.push(json!({
        "name": "getMediaStatus",
        "label": "查询媒体任务",
        "description": "Query an image, video, or audio task by its original requestId. Does not resubmit generation.",
        "parameters": schemas["musicTask"],
    }));
    if perms.allowAudio {
        out.push(json!({
            "name": "generateMusic",
            "label": "生成音乐",
            "description": "Submit a music generation task. User-facing categories: 音乐与音频创作 (generate 歌曲创作, sounds 音效采样, speech 自然语音), 词曲辅助 (lyrics 自动写歌词, boost_style 优化风格), 改编与续写 (cover 翻唱改编, extend 音乐续写, add_vocals 添加人声, add_instrumental 添加伴奏, mashup 双曲混搭, replace_section 片段替换, inspire 参考创作), 人声与分轨 (vocal_separation 人声分离, stem_separation 全部分轨, stem_extract 提取指定乐器). Call listMediaModels first and fill input according to the model's music capabilities: op must be one of its operations, and only fields in its supportedParams are allowed. For op \"generate\", mode is required: on SunoAPI (-3) models, \"custom\" takes at least one of style/lyrics/negativeTags (title optional, duration 10-360, no sources or prompt), and \"simple\" takes optional prompt plus at least one of style, lyrics, or uploaded sources (1-5); on other models, \"simple\" takes prompt and \"custom\" takes title plus style/lyrics (lyrics required unless instrumental). For op \"speech\", mode defaults to \"custom\" (script in prompt up to 5000 chars, optional style/variety/vocalGender/backgroundMusic/title); models with simpleMode=true (such as music-speech-3) also support mode \"simple\" (prompt up to 3000 chars only, without style/variety/vocalGender/backgroundMusic). requestId is a UUID that must stay the same in later queries.",
            "parameters": schemas["musicGenerate"],
        }));
        for (name, label) in [
            ("getMusicStatus", "查询音乐任务"),
            ("recoverMusic", "恢复音乐任务"),
            ("stopMusic", "停止跟踪音乐任务"),
        ] {
            out.push(json!({
                "name": name,
                "label": label,
                "description": "Operate on a music task by its original requestId. Does not resubmit.",
                "parameters": schemas["musicTask"],
            }));
        }
        for (name, label, schemaKey) in [
            ("getMusicConnection", "查询音乐连接", "musicConnection"),
            ("listMusicWorks", "查询音乐作品来源", "listModels"),
            ("createMusicUpload", "创建音乐来源上传", "musicSourceCreate"),
            ("sendMusicUpload", "上传音乐来源内容", "musicTask"),
            ("getMusicUpload", "查询音乐来源上传", "musicTask"),
            ("removeMusicUpload", "删除音乐来源上传", "musicTask"),
            ("resolveMusicBilibili", "识别 B 站来源", "musicBilibiliResolve"),
            ("extractMusicBilibili", "提取 B 站来源", "musicBilibiliExtract"),
        ] {
            let mut parameters = schemas[schemaKey].clone();
            if name == "createMusicUpload"
                && let Some(props) = parameters.get_mut("properties").and_then(Value::as_object_mut)
            {
                props.entry("op").or_insert_with(|| {
                    json!({
                        "type": "string",
                        "enum": [
                            "generate", "lyrics", "boost_style", "sounds", "inspire", "speech",
                            "cover", "extend", "replace_section", "add_vocals", "add_instrumental",
                            "mashup", "vocal_separation", "stem_separation", "stem_extract"
                        ],
                        "description": "Operation this upload is intended for. Uploads are preprocessed for recreation (M/S anti-phase); vocal_separation/stem_separation/stem_extract analyze the audio itself and are exempt, so pass the op when the upload is meant for stem separation."
                    })
                });
            }
            out.push(json!({
                "name": name,
                "label": label,
                "description": "Operate on a music source only when the user explicitly asks. Keep the requestId; if the outcome is unknown, only query the original request.",
                "parameters": parameters,
            }));
        }
    }
    let suffix = " modelId must come from listMediaModels. Reference path values are workspace-relative. An optional requestId identifies the task; if the result is unconfirmed, query with the same requestId instead of resubmitting. Waits for completion and returns file paths in the project's generated-assets folder, not Base64.";
    for (enabled, name, label, desc, schemaKey) in [
        (
            perms.allowImage,
            "generateImage",
            "生成图片",
            "Generate images from a prompt and optional workspace reference images.",
            "image",
        ),
        (
            perms.allowVideo,
            "generateVideo",
            "生成视频",
            "Generate a video from a prompt and optional workspace images, videos, audio, and first/last frames. Set mode, duration, resolution, and audio within the model's capabilities.",
            "video",
        ),
        (
            perms.allowAudio,
            "generateAudio",
            "生成音频",
            "Generate audio from text or a prompt and optional workspace reference images and audio. Set voice, speed, volume, language, sample rate, and format within the model's capabilities.",
            "audio",
        ),
    ] {
        if enabled {
            out.push(json!({
                "name": name,
                "label": label,
                "description": format!("{desc}{suffix}"),
                "parameters": schemas[schemaKey],
                "executionMode": "sequential",
            }));
        }
    }
    out
}

fn percentEncodeSegment(segment: &str) -> String {
    let mut out = String::with_capacity(segment.len());
    for byte in segment.bytes() {
        let keep = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')');
        if keep {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn formatGeneratedAssets(assets: &Value) -> String {
    let Some(list) = assets.as_array() else {
        return assets.to_string();
    };
    list.iter()
        .map(|asset| {
            let path = asset["path"].as_str().unwrap_or_default();
            let mediaType = asset["mediaType"].as_str().unwrap_or_default();
            let url = path
                .replace('\\', "/")
                .split('/')
                .map(percentEncodeSegment)
                .collect::<Vec<_>>()
                .join("/");
            let preview = if mediaType == "image" {
                format!("![生成图片](<{url}>)")
            } else if mediaType == "audio" {
                format!("[播放生成音频](<{url}>)")
            } else {
                format!("[查看生成视频](<{url}>)")
            };
            // Coda 资料库按“工作区文件：”这一行登记产物（botLibrary.ts），保持完全一致。
            format!("{preview}\n工作区文件：{path}")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// 供 Coda/Work 原生回合与对外 `/mcp` 共用的媒体工具执行入口。
#[allow(clippy::too_many_arguments)]
pub async fn executeMediaTool(
    tasks: &NativeMediaTasks,
    workspace: &Path,
    restricted: bool,
    isOwner: bool,
    perms: MediaPermissions,
    name: &str,
    params: &Value,
    cancel: &CancellationToken,
) -> Result<KernelToolResult> {
    let obj = params.as_object().cloned().context("媒体工具参数必须是对象")?;
    let action = match name {
        "listMediaModels" => "listModels",
        "getMediaStatus" => "getStatus",
        "generateImage" => {
            ensure!(perms.allowImage, "已禁用图片生成");
            "generateImage"
        }
        "generateVideo" => {
            ensure!(perms.allowVideo, "已禁用视频生成");
            "generateVideo"
        }
        "generateAudio" => {
            ensure!(perms.allowAudio, "已禁用音频生成");
            "generateAudio"
        }
        "generateMusic" => {
            ensure!(perms.allowAudio, "已禁用音频与音乐生成");
            "generateMusic"
        }
        "getMusicStatus" => "getMusicStatus",
        "recoverMusic" => "recoverMusic",
        "stopMusic" => "stopMusic",
        "getMusicConnection" => "musicConnectionStatus",
        "listMusicWorks" => "musicWorks",
        "createMusicUpload" => "musicUploadCreate",
        "sendMusicUpload" => "musicUploadContent",
        "getMusicUpload" => "musicUploadStatus",
        "removeMusicUpload" => "musicUploadRemove",
        "resolveMusicBilibili" => "musicBilibiliResolve",
        "extractMusicBilibili" => "musicBilibiliExtract",
        other => bail!("未知的媒体工具：{other}"),
    };
    let requestId = obj
        .get("requestId")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let isGeneration = matches!(name, "generateImage" | "generateVideo" | "generateAudio");
    let raw = match tasks
        .callNativeTool(workspace, restricted, isOwner, action, obj, cancel)
        .await
    {
        Ok(val) => val,
        Err(err) => {
            if isGeneration
                && !cancel.is_cancelled()
                && let Some(rid) = requestId.as_deref()
            {
                if err.code.as_str() == "MEDIA_TASK_NOT_CREATED" {
                    bail!(
                        "{}；任务未创建。按模型能力调整参数后，用新的 requestId 重新提交。",
                        err.message
                    );
                }
                bail!(
                    "{}；原请求标识：{rid}，请使用同一标识查询，不要重复提交。",
                    err.message
                );
            }
            bail!("{}", err.message);
        }
    };
    let details = if name == "listMediaModels" {
        let filtered: Vec<Value> = raw
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| {
                m["type"]
                    .as_str()
                    .is_some_and(|t| perms.allowedMediaType(t))
            })
            .cloned()
            .collect();
        Value::Array(filtered)
    } else {
        raw
    };
    let text = if isGeneration {
        formatGeneratedAssets(&details)
    } else {
        details.to_string()
    };
    toolResult(json!({
        "content": [{ "type": "text", "text": text }],
        "details": details,
    }))
}

pub struct NativeMediaExecutor {
    pub tasks: Arc<NativeMediaTasks>,
    pub workspace: PathBuf,
    pub restricted: bool,
    pub isOwner: bool,
    pub perms: MediaPermissions,
}

#[async_trait]
impl ApprovedExecutor for NativeMediaExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        executeMediaTool(
            &self.tasks,
            &self.workspace,
            self.restricted,
            self.isOwner,
            self.perms,
            approved.name(),
            approved.params(),
            &cancel,
        )
        .await
    }
}

pub(crate) fn isMediaPluginEnabled(
    data: &Path,
    bundleTools: Option<&Path>,
    conf: &Value,
) -> bool {
    let disabled = conf
        .get("disabledTools")
        .and_then(Value::as_array)
        .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("mediaGeneration")));
    if disabled {
        return false;
    }
    crate::plugins::installedTool(data, bundleTools, "mediaGeneration")
        .ok()
        .flatten()
        .is_some()
}
