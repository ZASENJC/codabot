//! 原生内置工具 `mediaGeneration`：与后备执行器共用 `NativeMediaTasks`（`.coda/tasks.json` 单一写者）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    BuiltinCallContext, BuiltinToolOutput, BuiltinToolPlugin, BuiltinToolSpec, badRequest,
    cancelledFailure, forbidden, hostFailure, makeSpec,
};
pub(crate) mod bilibili;
mod operations;
pub use operations::{MediaPermissions, executeMediaTool, isMediaToolName, mediaDescriptors};
use coda_contracts::HostFailure;
use coda_host::BoxFuture;
use serde_json::{Map, Value, json};
use uuid::Uuid;

pub struct MediaGenerationPlugin;
pub(super) static mediaGenerationPlugin: MediaGenerationPlugin = MediaGenerationPlugin;

const mediaPrompt: &str = "\
生成前使用可用的 listMediaModels 查询模型，modelId、模式、画幅、分辨率、时长和音频能力以返回值为准，不根据模型名称猜测。带 sourceAccount 的模型由主人关联的站点账号付费，主人点名要用那个账号或模型时才选。
参考图片、视频、音频及首尾帧使用已存在的工作区相对路径，并确认所选模型支持相应输入。附件消息只提供文件信息，不表示模型已经看过图片或播放过视频。
本轮具备工作台节点工具且用户要求在节点内制作时，优先使用该节点已经注册的生成函数，让结果保留在对应节点；独立素材制作使用本轮可用的媒体生成工具。
只生成用户要求的数量与范围，优先复用已有结果；失败后先处理原因，避免重复消耗算力。等待工具返回已保存的文件路径后再交付，不编造文件或用 Base64 代替产物链接。注意除非用户明确要求让Agent生成，否则统一在工作台中处理";

const mediaReadme: &str = "\
# 媒体生成（`mediaGeneration`）

## 功能职责

查询当前已配置且允许使用的媒体模型，生成图片、视频、音频或提交与查询音乐任务，并将生成产物保存到工作区 `assets/generated/`。

## 接口与能力

- 模型与通用任务：`listMediaModels`、`getMediaStatus`。列表含主人关联的站点账号的模型，带 `sourceAccount`，费用由那个账号支付。
- 媒体生成（受权限开关控制，顺序执行）：`generateImage`、`generateVideo`、`generateAudio`。
- 音乐任务与来源（受 `allowAudio` 控制）：`generateMusic`、`getMusicStatus`、`recoverMusic`、`stopMusic`、`getMusicConnection`、`listMusicWorks`、`createMusicUpload`、`sendMusicUpload`、`getMusicUpload`、`removeMusicUpload`、`resolveMusicBilibili`、`extractMusicBilibili`。

- B 站来源先用 resolveMusicBilibili 解析公开分 P，再按主人要求用 extractMusicBilibili 提取有使用权的音频并提交音乐来源。上限 600 秒、20 MiB。结果不确定时用原 requestId 查询。

## 配置规则

- `allowImage`（布尔值，默认 `true`）：允许 AI 生成图片。
- `allowVideo`（布尔值，默认 `true`）：允许 AI 生成视频。
- `allowAudio`（布尔值，默认 `true`）：允许 AI 生成音频与音乐。";

fn permissionsFromConfig(config: &Map<String, Value>) -> MediaPermissions {
    MediaPermissions {
        allowImage: config
            .get("allowImage")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        allowVideo: config
            .get("allowVideo")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        allowAudio: config
            .get("allowAudio")
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

fn validateAllowedKeys(
    args: &Map<String, Value>,
    parameters: &Value,
    toolName: &str,
) -> Result<(), HostFailure> {
    let Some(props) = parameters.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for key in args.keys() {
        if !props.contains_key(key) {
            return Err(badRequest(format!("{toolName} 不接受字段 {key}")));
        }
    }
    Ok(())
}

impl BuiltinToolPlugin for MediaGenerationPlugin {
    fn id(&self) -> &'static str {
        "mediaGeneration"
    }

    fn displayName(&self) -> &'static str {
        "媒体生成"
    }

    fn description(&self) -> &'static str {
        "查询已配置的媒体模型，生成图片、视频或音频并保存到工作区。"
    }

    fn readme(&self) -> &'static str {
        mediaReadme
    }

    fn prompt(&self) -> &'static str {
        mediaPrompt
    }

    fn configRules(&self) -> Vec<Value> {
        vec![
            json!({
                "type": "switch",
                "field": "allowImage",
                "title": "允许 AI 生成图片",
                "value": true,
                "props": { "aria-label": "允许 AI 生成图片" }
            }),
            json!({
                "type": "switch",
                "field": "allowVideo",
                "title": "允许 AI 生成视频",
                "value": true,
                "props": { "aria-label": "允许 AI 生成视频" }
            }),
            json!({
                "type": "switch",
                "field": "allowAudio",
                "title": "允许 AI 生成音频",
                "value": true,
                "props": { "aria-label": "允许 AI 生成音频" }
            }),
        ]
    }

    fn validateConfig(&self, merged: Map<String, Value>) -> Result<Map<String, Value>, String> {
        for key in merged.keys() {
            if !matches!(key.as_str(), "allowImage" | "allowVideo" | "allowAudio") {
                return Err("媒体生成配置包含未知字段".into());
            }
        }
        let readBool = |key: &str| -> Result<bool, String> {
            match merged.get(key) {
                None => Ok(true),
                Some(Value::Bool(val)) => Ok(*val),
                Some(_) => Err("媒体生成权限开关必须是布尔值".into()),
            }
        };
        let mut out = Map::new();
        out.insert("allowImage".into(), Value::Bool(readBool("allowImage")?));
        out.insert("allowVideo".into(), Value::Bool(readBool("allowVideo")?));
        out.insert("allowAudio".into(), Value::Bool(readBool("allowAudio")?));
        Ok(out)
    }

    fn describeTools(&self, config: &Map<String, Value>) -> Vec<BuiltinToolSpec> {
        let perms = permissionsFromConfig(config);
        mediaDescriptors(perms)
            .into_iter()
            .filter_map(|raw| {
                let name = raw.get("name")?.as_str()?;
                let description = raw.get("description")?.as_str()?;
                let parameters = raw.get("parameters")?.clone();
                let label = raw.get("label").and_then(Value::as_str);
                let executionMode = raw.get("executionMode").and_then(Value::as_str);
                Some(makeSpec(
                    name,
                    label,
                    description,
                    parameters,
                    Vec::new(),
                    executionMode,
                ))
            })
            .collect()
    }

    fn execute<'a>(
        &'a self,
        ctx: BuiltinCallContext<'a>,
        toolName: &'a str,
        args: Map<String, Value>,
    ) -> BoxFuture<'a, Result<BuiltinToolOutput, HostFailure>> {
        Box::pin(async move {
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            let Some(workspace) = ctx.trusted.workspace.as_deref() else {
                return Err(forbidden("当前宿主回合未开放媒体服务"));
            };
            let perms = permissionsFromConfig(ctx.config);
            let specs = self.describeTools(ctx.config);
            let Some(spec) = specs.iter().find(|item| item.descriptor.name.as_str() == toolName)
            else {
                return Err(forbidden(format!("媒体工具 {toolName} 当前未启用")));
            };
            let schema = serde_json::to_value(&spec.descriptor.parameters)
                .map_err(|e| hostFailure(500, "INTERNAL_ERROR", e.to_string()))?;
            validateAllowedKeys(&args, &schema, toolName)?;
            if let Some(reqIdVal) = args.get("requestId") {
                let valid = reqIdVal
                    .as_str()
                    .is_some_and(|s| Uuid::parse_str(s).is_ok());
                if !valid {
                    return Err(badRequest("requestId 必须是有效的 UUID"));
                }
            }
            if toolName == "generateMusic"
                && !args
                    .get("input")
                    .is_some_and(|v| v.is_object())
            {
                return Err(badRequest("音乐生成参数 input 无效"));
            }

            let tasks = ctx.services.nativeMedia()
                .ok_or_else(|| hostFailure(503, "SERVICE_UNAVAILABLE", "媒体生成服务暂不可用"))?;
            let result = executeMediaTool(
                tasks,
                workspace,
                ctx.trusted.leaseClient.as_deref(),
                ctx.trusted.restricted,
                ctx.trusted.isOwner,
                perms,
                toolName,
                &Value::Object(args),
                &ctx.cancel,
            )
            .await;
            if ctx.cancel.is_cancelled() {
                return Err(cancelledFailure());
            }
            match result {
                Ok(toolRes) => Ok(BuiltinToolOutput::fromResult(toolRes)),
                Err(err) => Err(badRequest(err.to_string())),
            }
        })
    }
}
