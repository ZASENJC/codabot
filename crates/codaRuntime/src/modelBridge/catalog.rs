//! `dsh` 模型目录：与 `GET /api/ai/models` 同一来源（`ModelAuthority::listTextCatalog`），
//! 账号模型归 `coda` 路由，自定义供应商模型（含 Magpie）归 `coda-custom` 路由；只放支持流式与工具调用的文本模型。

use super::inputs::cloudSite;
use crate::model::{ModelAuthority, isEmbedding};
use coda_contracts::RunOptionsThinkingLevel::{self, High, Low, Max, Medium, Minimal, Off, Ultra, Xhigh};
use serde_json::{Value, json};
use std::path::Path;

pub(super) const codaRoute: &str = "coda";
pub(super) const customRoute: &str = "coda-custom";

/// 一次目录计算的结果。
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Computed {
    /// `{ "coda": { "models": [..] }, "coda-custom": { "models": [..] } }`。
    pub routes: Value,
    /// （路由、模型数、模型数为 0 时的原因）。
    pub summary: Vec<(String, usize, Option<String>)>,
    /// 第一个支持图片的模型（路由、模型 ID）。
    pub imageModel: Option<(String, String)>,
}

impl Computed {
    /// 目录取不到时的占位：两条路由都没有模型。
    pub fn unavailable() -> Self {
        Self::build(Vec::new(), Vec::new(), Some("unavailable"), Some("unavailable"))
    }

    fn build(coda: Vec<Value>, custom: Vec<Value>, codaReason: Option<&str>, customReason: Option<&str>) -> Self {
        let imageModel = [(codaRoute, &coda), (customRoute, &custom)].into_iter().find_map(|(route, models)| {
            models
                .iter()
                .find(|model| model["inputModalities"].as_array().is_some_and(|m| m.iter().any(|v| v == "image")))
                .and_then(|model| Some((route.to_owned(), model["id"].as_str()?.to_owned())))
        });
        let summary = vec![
            (codaRoute.to_owned(), coda.len(), coda.is_empty().then(|| codaReason.unwrap_or("unavailable").to_owned())),
            (customRoute.to_owned(), custom.len(), custom.is_empty().then(|| customReason.unwrap_or("noProviders").to_owned())),
        ];
        Self {
            routes: json!({ codaRoute: { "models": coda }, customRoute: { "models": custom } }),
            summary,
            imageModel,
        }
    }

    fn models(&self, route: &str) -> Vec<Value> {
        self.routes[route]["models"].as_array().cloned().unwrap_or_default()
    }
}

/// 中文档位名（与前端 `reasoningLabels` 一致）。
fn levelName(level: RunOptionsThinkingLevel) -> &'static str {
    match level {
        Off => "关闭",
        Minimal => "最小",
        Low => "低",
        Medium => "中",
        High => "高",
        Xhigh => "极高",
        Max => "最大",
        Ultra => "极致",
    }
}

/// 档位 ID 取 Coda 的 `reasoningLevels` 原样；没声明时按通用档位，只有 `off` 表示不能调节。
fn reasoningLevels(item: &Value) -> Vec<Value> {
    let mut levels: Vec<RunOptionsThinkingLevel> = Vec::new();
    for level in item["reasoningLevels"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if let Ok(level) = level.parse()
            && !levels.contains(&level)
        {
            levels.push(level);
        }
    }
    if levels.is_empty() {
        levels = vec![Low, Medium, High];
    }
    if levels == [Off] {
        return Vec::new();
    }
    levels.into_iter().map(|level| json!({ "id": level.to_string(), "name": levelName(level) })).collect()
}

/// 新会话的默认思考档：有 `medium` 用 `medium`，否则取可调档位（不含 `off`）的中间一档。
/// 不声明默认档时 dsh 的默认是「Provider default」（空值），模型桥不带强度，Claude 等模型就完全不思考。
fn defaultReasoning(levels: &[Value]) -> Option<String> {
    let ids: Vec<&str> = levels.iter().filter_map(|level| level["id"].as_str()).filter(|id| *id != "off").collect();
    if ids.contains(&"medium") {
        return Some("medium".to_owned());
    }
    ids.get(ids.len() / 2).map(|id| (*id).to_owned())
}

/// 账号模型的图片能力与 `ModelAuthority::resolve` 一致（恒支持）；自定义模型只认目录里声明的 `vision`（目前只有 Magpie 会声明）。
fn modelJson(item: &Value, id: &str, custom: bool) -> Value {
    let vision = !custom || item["vision"] == true;
    let window = item["contextWindow"].as_u64().unwrap_or(262144);
    let maxTokens = item["maxOutputTokens"].as_u64().unwrap_or(32768).min(window);
    let name = item["label"].as_str().map(str::trim).filter(|s| !s.is_empty()).unwrap_or(id);
    let levels = reasoningLevels(item);
    let mut model = json!({
        "id": id,
        "name": name,
        "inputModalities": if vision { json!(["text", "image"]) } else { json!(["text"]) },
        "contextWindow": window,
        "maxTokens": maxTokens,
        "reasoningLevels": levels,
    });
    if let Some(level) = defaultReasoning(&levels) {
        model["defaultReasoning"] = json!(level);
    }
    if let Some(label) = item["providerLabel"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
        model["description"] = json!(label);
    }
    model
}

/// 重算目录。账号模型表沿用现有 30 秒缓存（不强刷）；取表失败返回 `None`，调用方沿用旧表不清空。
pub(super) async fn compute(model: &ModelAuthority, directory: &Path, previous: Option<&Computed>) -> Option<Computed> {
    let list = match model.listTextCatalog(true, cloudSite(directory), false).await {
        Ok(list) => list,
        Err(error) => {
            tracing::debug!(status = error.status.as_u16(), "dsh 模型目录取表失败，沿用旧表");
            return None;
        }
    };
    let (mut coda, mut custom) = (Vec::new(), Vec::new());
    for item in &list {
        let Some(id) = item["modelId"].as_str() else { continue };
        if item["streaming"] != true || item["toolCalls"] != true {
            continue;
        }
        if item["customProviderId"].is_string() {
            custom.push(modelJson(item, id, true));
        } else if !isEmbedding(id) {
            coda.push(modelJson(item, id, false));
        }
    }
    let mut codaReason = None;
    if coda.is_empty() {
        match model.account().currentAccount().await {
            Ok(view) if !view.signedIn => codaReason = Some("notLoggedIn"),
            // 已登录却没有账号模型：多半是网关暂时取不到（取表失败时 `listTextCatalog` 只在有自定义模型时才吞掉错误），沿用旧表。
            Ok(_) => {
                coda = previous.map(|p| p.models(codaRoute)).unwrap_or_default();
                codaReason = Some("unavailable");
            }
            Err(_) => codaReason = Some("unavailable"),
        }
    }
    Some(Computed::build(coda, custom, codaReason, Some("noProviders")))
}
