//! 群聊记忆与被动上下文共用一套发言格式。消息去重、补发和锁仍由会话持有者负责。
use chrono::{Local, TimeZone};
use std::collections::VecDeque;

pub(super) const passiveGroupContextLimit: usize = 30;

#[derive(Clone, Debug)]
pub(super) struct BufferedChatItem {
    pub(super) messageId: String,
    pub(super) senderName: String,
    pub(super) isSelf: bool,
    pub(super) timeText: String,
    pub(super) text: String,
}

pub(super) fn formatLocalTimeText(tsMs: u64) -> String {
    let secs = (tsMs / 1000) as i64;
    let nanos = ((tsMs % 1000) * 1_000_000) as u32;
    Local
        .timestamp_opt(secs, nanos)
        .single()
        .map(|dt| dt.format("%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "-".to_owned())
}

/// 群聊记录的一行：`[时间] 群成员 "昵称": 正文`（Coda 自己的发言写作「我」）；空消息返回 None。
pub(super) fn bufferedLine(item: &BufferedChatItem) -> Option<String> {
    let clean: String = item.text.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() || clean == "[空消息]" {
        return None;
    }
    let clipped: String = clean.chars().take(500).collect();
    let safeName: String = item
        .senderName
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(64)
        .collect();
    let quotedName = serde_json::to_string(if safeName.is_empty() {
        "QQ 用户"
    } else {
        safeName.as_str()
    })
    .unwrap_or_else(|_| "\"QQ 用户\"".into());
    let speaker = if item.isSelf {
        format!("我（{quotedName}）")
    } else {
        format!("群成员 {quotedName}")
    };
    Some(format!("[{}] {}: {}", item.timeText, speaker, clipped))
}

pub(super) fn collectPassiveGroupContext(
    recentItems: &VecDeque<BufferedChatItem>,
    excludeMessageId: &str,
) -> Vec<String> {
    // 从最近的有效发言开始取满上限，发给模型时再恢复时间顺序。
    let mut lines: Vec<String> = recentItems
        .iter()
        .rev()
        .filter(|item| item.messageId != excludeMessageId)
        .filter_map(bufferedLine)
        .take(passiveGroupContextLimit)
        .collect();
    lines.reverse();
    lines
}
