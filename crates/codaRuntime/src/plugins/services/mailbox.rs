//! `mailboxDelivery` 服务动作（`deliver`）：将新邮件提醒以 `codaNotice` 去重写入主 Coda 私聊会话。
//!
//! 仅本机主人、非受限上下文的内置 `mailbox` 插件可调用；主 Coda 会话正忙时返回 409 `EBUSY`，
//! 由上层轮询器重试，不在同一会话重复写入相同 `mailId`（`dedupeKey`）。
use super::{
    common::{badRequest, failure, forbidden},
    schema::{optional, parse, required, trimmed},
};
use crate::{
    desktop::DesktopHost,
    history::Selection,
};
use coda_contracts::HostFailure;
use coda_host::ServiceContext;
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// 截取不超过 `maxUnits` 个 UTF-16 码元的合法 UTF-8 前缀（对齐 `history/work/messages.rs` 校验）。
fn truncateUtf16(input: &str, maxUnits: usize) -> String {
    let mut units = 0usize;
    let mut end = 0usize;
    for (idx, ch) in input.char_indices() {
        let len = ch.len_utf16();
        if units + len > maxUnits {
            break;
        }
        units += len;
        end = idx + ch.len_utf8();
    }
    input[..end].to_owned()
}

fn isHexSha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) struct DeliveryRequest {
    pub dedupeKey: String,
    pub label: String,
    pub subject: String,
}

pub(crate) fn parseDeliveryArgs(args: Map<String, Value>) -> Result<DeliveryRequest, HostFailure> {
    let parsed = parse(
        vec![
            required("dedupeKey", trimmed(64, 64)),
            required("label", trimmed(1, 200)),
            required("subject", trimmed(1, 300)),
            optional("sender", trimmed(0, 320)),
            optional("receivedAt", trimmed(0, 64)),
        ],
        args,
    )
    .map_err(badRequest)?;
    let rawKey = parsed["dedupeKey"].as_str().unwrap_or_default();
    if !isHexSha256(rawKey) {
        return Err(badRequest("dedupeKey 必须是 64 位 SHA-256 十六进制摘要"));
    }
    Ok(DeliveryRequest {
        dedupeKey: rawKey.to_ascii_lowercase(),
        label: parsed["label"].as_str().unwrap_or_default().to_owned(),
        subject: parsed["subject"].as_str().unwrap_or_default().to_owned(),
    })
}

fn hasMailNotice(jsonl: &[u8], mailId: &str) -> bool {
    let Ok(text) = std::str::from_utf8(jsonl) else {
        return false;
    };
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.contains(mailId) {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let isCustom = row["type"].as_str() == Some("custom")
            || (row["type"].as_str() == Some("record") && row["kind"].as_str() == Some("custom"));
        if !isCustom {
            continue;
        }
        let customType = row["customType"]
            .as_str()
            .or_else(|| row["body"]["customType"].as_str());
        if customType != Some("codaNotice") {
            continue;
        }
        let existingId = row["data"]["mailId"]
            .as_str()
            .or_else(|| row["body"]["data"]["mailId"].as_str());
        if existingId == Some(mailId) {
            return true;
        }
    }
    false
}

/// 将新邮件提醒直接投递进主 Coda 会话（带去重与会话忙碌保护）。
pub(crate) async fn deliverToMainCoda(
    host: &Arc<DesktopHost>,
    expectedFile: Option<&str>,
    request: DeliveryRequest,
) -> Result<Value, HostFailure> {
    let host = host.clone();
    let expected = expectedFile.map(str::to_owned);
    tokio::task::spawn_blocking(move || {
        let home = host
            .ensureBotHome()
            .map_err(|e| failure(503, "SERVICE_UNAVAILABLE", e.message))?;
        let registry = host
            .botRegistry()
            .read()
            .map_err(|e| failure(503, "SERVICE_UNAVAILABLE", e.message))?;
        let defaultEntry = registry
            .bots
            .iter()
            .find(|(_, meta)| meta.isDefault == Some(true) && meta.members.is_none());
        let Some((file, _)) = defaultEntry else {
            return Err(failure(404, "NOT_FOUND", "主 Coda 会话不存在"));
        };
        if let Some(ref want) = expected
            && want != file
        {
            return Err(forbidden("邮箱仅供本机主 Coda 私聊使用"));
        }
        if host.isSessionActive(&home, file) {
            return Err(failure(409, "EBUSY", "主 Coda 会话正在回复"));
        }
        let dir = host
            .openSessionsDirectorySync(&home)
            .map_err(|e| failure(i64::from(e.status.as_u16()), "STORAGE_UNAVAILABLE", e.message))?;
        let mut history = dir.take(file, Selection::Last).map_err(|e| {
            if e.0 == "EBUSY" || e.0 == "SESSION_BUSY" {
                failure(409, "EBUSY", "主 Coda 会话正在回复")
            } else {
                failure(404, "NOT_FOUND", "主 Coda 会话不存在")
            }
        })?;
        let bytes = history
            .bytes()
            .map_err(|_| failure(503, "STORAGE_UNAVAILABLE", "无法读取主 Coda 会话历史"))?;
        if hasMailNotice(bytes, &request.dedupeKey) {
            return Ok(json!({ "delivered": false, "duplicate": true }));
        }
        let label = truncateUtf16(&request.label, 120);
        let suffix = truncateUtf16(&request.subject, 120);
        history
            .appendHost(json!({
                "type": "custom",
                "customType": "codaNotice",
                "data": {
                    "mailId": request.dedupeKey,
                    "label": label,
                    "suffix": suffix,
                },
            }))
            .map_err(|_| failure(503, "STORAGE_UNAVAILABLE", "写入主 Coda 邮件提醒失败"))?;
        Ok(json!({ "delivered": true, "duplicate": false }))
    })
    .await
    .map_err(|_| failure(503, "SERVICE_UNAVAILABLE", "邮件提醒投递任务中断"))?
}

/// 供 `NativeServices::dispatch` 处理 `HostServiceInputService::MailboxDelivery`。
pub(crate) async fn handleServiceCall(
    host: Option<&Arc<DesktopHost>>,
    context: &ServiceContext,
    action: &str,
    args: Map<String, Value>,
) -> Result<Value, HostFailure> {
    if action != "deliver" {
        return Err(badRequest("无效的服务动作"));
    }
    if context.restricted || !context.isOwner || context.pluginId != "mailbox" {
        return Err(forbidden("邮箱仅供本机主 Coda 私聊使用"));
    }
    let Some(host) = host else {
        return Err(failure(
            503,
            "SERVICE_UNAVAILABLE",
            "主 Coda 会话宿主尚未就绪",
        ));
    };
    let request = parseDeliveryArgs(args)?;
    deliverToMainCoda(host, context.codaId.as_deref(), request).await
}
