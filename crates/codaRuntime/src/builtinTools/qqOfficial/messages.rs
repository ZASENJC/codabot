//! 消息筛选、已读标记和白名单会话记忆的读取。
use super::{
    BuiltinCallContext, Fields, HostFailure, background, boolField, fail, invalid,
    normalizeChatType, stored, textField, validTargetId,
};
use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{Value, json};

fn parseTimeBoundaryMs(raw: &Value, label: &str, endOfDay: bool) -> Result<i64, HostFailure> {
    let Some(s) = raw.as_str() else {
        return Err(fail(
            400,
            "INVALID_INPUT",
            format!("{label} 时间格式无效，请使用 ISO-8601 或 YYYY-MM-DD HH:mm:ss"),
        ));
    };
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(fail(
            400,
            "INVALID_INPUT",
            format!("{label} 时间格式无效，请使用 ISO-8601 或 YYYY-MM-DD HH:mm:ss"),
        ));
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        let naive = if endOfDay {
            date.and_hms_milli_opt(23, 59, 59, 999)
        } else {
            date.and_hms_milli_opt(0, 0, 0, 0)
        }
        .ok_or_else(|| fail(400, "INVALID_INPUT", format!("{label} 日期无效：{trimmed}")))?;
        let dt = Local
            .from_local_datetime(&naive)
            .single()
            .or_else(|| Local.from_local_datetime(&naive).earliest())
            .ok_or_else(|| fail(400, "INVALID_INPUT", format!("{label} 日期无效：{trimmed}")))?;
        return Ok(dt.timestamp_millis());
    }
    if let Ok(dt) = DateTime::<FixedOffset>::parse_from_rfc3339(trimmed) {
        return Ok(dt.timestamp_millis());
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M",
        "%Y-%m-%dT%H:%M",
    ] {
        if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            let dt = Local
                .from_local_datetime(&naive)
                .single()
                .or_else(|| Local.from_local_datetime(&naive).earliest())
                .ok_or_else(|| {
                    fail(400, "INVALID_INPUT", format!("{label} 时间无效：{trimmed}"))
                })?;
            return Ok(dt.timestamp_millis());
        }
    }
    Err(fail(
        400,
        "INVALID_INPUT",
        format!("{label} 时间格式无效，请使用 ISO-8601 或 YYYY-MM-DD HH:mm:ss"),
    ))
}

fn extractTimestampMs(item: &Value) -> Option<i64> {
    match item.get("timestamp") {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Some(Value::String(s)) => DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|dt| dt.timestamp_millis()),
        _ => None,
    }
}

fn optionalTarget<'a>(args: &'a Fields, action: &str) -> Result<Option<&'a str>, HostFailure> {
    args.get("targetId")
        .map(|raw| validTargetId(Some(raw), action))
        .transpose()
}

fn positiveInteger(args: &Fields, key: &str, max: u64) -> Result<Option<u64>, HostFailure> {
    args.get(key)
        .map(|value| {
            value
                .as_u64()
                .filter(|n| (1..=max).contains(n))
                .ok_or_else(|| invalid(format!("{key} 必须是 1 到 {max} 的整数")))
        })
        .transpose()
}

struct MessageQuery<'a> {
    chatType: Option<&'static str>,
    targetId: Option<&'a str>,
    unreadOnly: bool,
    markRead: bool,
    sender: String,
    keyword: String,
    sinceMs: Option<i64>,
    untilMs: Option<i64>,
    limit: usize,
}

impl<'a> MessageQuery<'a> {
    fn parse(args: &'a Fields) -> Result<Self, HostFailure> {
        let chatType = args
            .get("chatType")
            .map(|v| {
                v.as_str()
                    .and_then(normalizeChatType)
                    .ok_or_else(|| invalid("readMessages 的 chatType 无效"))
            })
            .transpose()?;
        let unreadOnly = boolField(args, "unreadOnly", false).map_err(invalid)?;
        let markRead = boolField(args, "markRead", true).map_err(invalid)?;
        let sender = textField(args, "senderQuery", 128)
            .map_err(invalid)?
            .to_lowercase();
        let keyword = textField(args, "keyword", 128)
            .map_err(invalid)?
            .to_lowercase();
        let mut sinceMs = positiveInteger(args, "sinceMinutes", 10080)?
            .map(|minutes| Utc::now().timestamp_millis() - minutes as i64 * 60_000);
        if let Some(rawSince) = args.get("since") {
            let parsed = parseTimeBoundaryMs(rawSince, "since", false)?;
            sinceMs = Some(sinceMs.map_or(parsed, |cur| cur.max(parsed)));
        }
        let untilMs = args
            .get("until")
            .map(|raw| parseTimeBoundaryMs(raw, "until", true))
            .transpose()?;
        if let (Some(s), Some(u)) = (sinceMs, untilMs)
            && s > u
        {
            return Err(fail(
                400,
                "INVALID_INPUT",
                "读取时间范围无效：since 不能晚于 until",
            ));
        }
        let targetId = optionalTarget(args, "readMessages")?;
        let hasFilter = unreadOnly
            || sinceMs.is_some()
            || untilMs.is_some()
            || !sender.is_empty()
            || !keyword.is_empty();
        let limit = positiveInteger(args, "limit", 200)?.unwrap_or(if hasFilter { 100 } else { 30 })
            as usize;
        Ok(Self {
            chatType,
            targetId,
            unreadOnly,
            markRead,
            sender,
            keyword,
            sinceMs,
            untilMs,
            limit,
        })
    }

    fn matches(&self, item: &Value) -> bool {
        if !item.is_object() {
            return false;
        }
        if self
            .chatType
            .is_some_and(|kind| item["chatType"].as_str().and_then(normalizeChatType) != Some(kind))
            || self
                .targetId
                .is_some_and(|id| item["targetId"].as_str() != Some(id))
            || (self.unreadOnly && item["read"] == true)
        {
            return false;
        }
        if self.sinceMs.is_some() || self.untilMs.is_some() {
            let Some(ts) = extractTimestampMs(item) else {
                return false;
            };
            if self.sinceMs.is_some_and(|min| ts < min) || self.untilMs.is_some_and(|max| ts > max)
            {
                return false;
            }
        }
        let contains = |field: &str, needle: &str| {
            item[field]
                .as_str()
                .is_some_and(|text| text.to_lowercase().contains(needle))
        };
        (self.sender.is_empty()
            || contains("senderName", &self.sender)
            || contains("senderId", &self.sender))
            && (self.keyword.is_empty() || contains("text", &self.keyword))
    }
}

pub(super) async fn readMessages(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<Value, HostFailure> {
    let query = MessageQuery::parse(args)?;
    let kv = ctx.openKv()?;
    let mut store = stored(&kv, "qqOfficial.messages").await;
    let mut selected = Vec::with_capacity(query.limit);
    let mut totalMatched = 0usize;
    let mut changed = false;
    // 逆序取最近的命中项。只复制本次返回的消息，返回原有已读状态，再更新存储。
    if let Some(items) = store.get_mut("items").and_then(Value::as_array_mut) {
        for item in items.iter_mut().rev().filter(|item| query.matches(item)) {
            totalMatched += 1;
            if selected.len() >= query.limit {
                continue;
            }
            selected.push(item.clone());
            if query.markRead && item["read"] != true {
                item["read"] = Value::Bool(true);
                changed = true;
            }
        }
    }
    if changed {
        let _ = kv.setValue("qqOfficial.messages", store).await;
    }
    selected.reverse();
    let mut result = json!({
        "messages":null,
        "total":selected.len(),
        "totalMatched":totalMatched,
        "truncated":totalMatched > selected.len(),
        "appliedLimit":query.limit,
    });
    result["messages"] = Value::Array(selected);
    Ok(result)
}

pub(super) async fn readGroupMemory(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<Value, HostFailure> {
    let targetId = optionalTarget(args, "readGroupMemory")?
        .unwrap_or_default()
        .to_owned();
    let groupQuery = args
        .get("groupQuery")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_owned();
    let Some(bg) = background::forDataRoot(ctx.dataRoot) else {
        return Err(fail(503, "UNAVAILABLE", "QQ 官方机器人后台还没就绪"));
    };
    let qq = bg.qqOfficial().clone();
    // QQ 会话记忆只读白名单里的会话（docs/imConnectorDesign.md §7.1、§7.3）。
    tokio::task::spawn_blocking(move || qq.readChatMemory(&targetId, &groupQuery))
        .await
        .map_err(|_| fail(503, "UNAVAILABLE", "读取 QQ 会话记忆失败"))?
        .map_err(|err| fail(500, "MEMORY_UNAVAILABLE", format!("{err:#}")))
}
