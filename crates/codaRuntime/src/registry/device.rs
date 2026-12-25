//! 由发起回合的手机执行的只读查询。电脑会话经接力回传，手机本机会话在进程内回传，两者共用一条通道。
use super::tools::{jsonErrResult, jsonOkResult};
use crate::{
    approval::ApprovedCall,
    driver::{ApprovedExecutor, UpdateSink},
    interactions::{PageChannel, PageFailure},
    tools::deviceTool,
};
use anyhow::{Result, ensure};
use async_trait::async_trait;
use coda_contracts::KernelToolResult;
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};

/// 含用户首次看到系统授权弹窗时的考虑时间。
const timeout: Duration = Duration::from_secs(75);
const maxResult: usize = 64 * 1024;

pub(crate) fn descriptors() -> [Value; 3] {
    [
        json!({
            "name": "currentLocation",
            "label": "读取当前位置",
            "description": "Read where the user's phone is right now. Use it only when the answer depends on the user's current position and they have not named a place. If it fails, ask the user where they are; never guess a location.",
            "parameters": {
                "type": "object",
                "properties": {
                    "precision": {
                        "type": "string",
                        "enum": ["city", "precise"],
                        "description": "city returns only province, city and district. precise adds the street and coordinates; use it only for routes or when another tool needs coordinates. Coordinates are longitude,latitude in the stated system; mainland China uses gcj02, which map tools such as Amap accept directly."
                    }
                },
                "required": ["precision"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "nearbyPlaces",
            "label": "查找附近地点",
            "description": "Search the phone's system map for places around the user's current position, or around a named place. No need to call currentLocation first. Results have no ratings, prices or opening hours; do not make them up. When a map search tool with richer data is available, prefer that for restaurants and shops.",
            "parameters": {
                "type": "object",
                "properties": {
                    "keyword": { "type": "string", "minLength": 1, "maxLength": 80, "description": "What to look for, in the local language, e.g. 火锅, 地铁站, pharmacy" },
                    "near": { "type": "string", "minLength": 1, "maxLength": 120, "description": "Place or address to search around, with its city. Omit for the user's current position." },
                    "radius": { "type": "integer", "minimum": 200, "maximum": 50000, "description": "Search radius in metres, default 3000" }
                },
                "required": ["keyword"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "localWeather",
            "label": "查询天气",
            "description": "Current conditions, the next 24 hours and up to 7 days of forecast at the user's current position, or at a named place. No need to call currentLocation first.",
            "parameters": {
                "type": "object",
                "properties": {
                    "place": { "type": "string", "minLength": 1, "maxLength": 120, "description": "City or district. Chinese names with province or city for mainland China; English names elsewhere, e.g. Tokyo or Paris, Texas. Omit for the user's current position." }
                },
                "additionalProperties": false
            }
        }),
    ]
}

pub(crate) struct DeviceExecutor {
    pub channel: Arc<PageChannel>,
}

#[async_trait]
impl ApprovedExecutor for DeviceExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        ensure!(deviceTool(approved.name()), "TOOL_NOT_ACTIVE");
        let mut fields = Map::new();
        fields.insert("name".into(), json!(approved.name()));
        fields.insert("args".into(), approved.params().clone());
        match self.channel.call(fields, Some(timeout), &cancel).await {
            Ok(value) if value.to_string().len() <= maxResult => jsonOkResult(&approved, value),
            Ok(_) => jsonErrResult(&approved, "手机返回的内容过大"),
            // 只读查询没有副作用，中断也不必标记为结果不明。
            Err(PageFailure::Rejected(message) | PageFailure::Interrupted(message)) => {
                jsonErrResult(&approved, message)
            }
        }
    }
}
