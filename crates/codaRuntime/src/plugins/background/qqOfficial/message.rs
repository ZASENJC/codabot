//! QQ 消息的地址、提及对象、正文和附件投影。只接收网关载荷与已取得的机器人身份。
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MentionClassification {
    Mention,
    NonMention,
    UnknownMention,
}

pub(super) struct MessageEvent<'a> {
    pub(super) chatType: &'static str,
    pub(super) targetId: &'a str,
    pub(super) senderId: &'a str,
    pub(super) messageId: &'a str,
    eventType: &'a str,
    data: &'a Value,
    rawContent: &'a str,
}

pub(super) struct ParsedMessage {
    pub(super) classification: MentionClassification,
    pub(super) text: String,
    pub(super) senderName: String,
    pub(super) isSelf: bool,
    pub(super) timestampMs: Option<u64>,
}

impl<'a> MessageEvent<'a> {
    /// 先识别会话与消息编号，按会话加锁并补齐机器人身份后再解析内容。
    pub(super) fn parse(eventType: &'a str, d: &'a Value) -> Option<Self> {
        let (chatType, targetId, senderId) = match eventType {
            "GROUP_AT_MESSAGE_CREATE" | "GROUP_MESSAGE_CREATE" => (
                "group",
                d["group_openid"].as_str().unwrap_or_default().trim(),
                d["author"]["member_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default()
                    .trim(),
            ),
            "C2C_MESSAGE_CREATE" => {
                let uid = d["author"]["user_openid"]
                    .as_str()
                    .or_else(|| d["author"]["id"].as_str())
                    .unwrap_or_default()
                    .trim();
                ("c2c", uid, uid)
            }
            "AT_MESSAGE_CREATE" | "MESSAGE_CREATE" => (
                "channel",
                d["channel_id"].as_str().unwrap_or_default().trim(),
                d["author"]["id"].as_str().unwrap_or_default().trim(),
            ),
            "DIRECT_MESSAGE_CREATE" => (
                "dms",
                d["guild_id"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| d["channel_id"].as_str())
                    .unwrap_or_default()
                    .trim(),
                d["author"]["id"].as_str().unwrap_or_default().trim(),
            ),
            _ => return None,
        };
        let messageId = d["id"].as_str().unwrap_or_default().trim();
        if targetId.is_empty() || messageId.is_empty() {
            return None;
        }
        Some(Self {
            chatType,
            targetId,
            senderId,
            messageId,
            eventType,
            data: d,
            rawContent: d["content"].as_str().unwrap_or_default(),
        })
    }

    pub(super) fn hasMentions(&self) -> bool {
        self.rawContent.contains("<@")
            || self
                .data
                .get("mentions")
                .and_then(Value::as_array)
                .is_some_and(|arr| !arr.is_empty())
    }

    pub(super) fn content(
        &self,
        selfId: Option<&str>,
        selfUnionOpenid: Option<&str>,
        groupBotMemberId: Option<&str>,
        selfNickname: Option<&str>,
    ) -> Option<ParsedMessage> {
        let Self {
            eventType,
            chatType,
            senderId,
            rawContent,
            data: d,
            ..
        } = *self;
        let mut knownSelfIds = HashSet::new();
        for candidate in [selfId, selfUnionOpenid, groupBotMemberId]
            .into_iter()
            .flatten()
        {
            let trimmed = candidate.trim();
            if !trimmed.is_empty() {
                knownSelfIds.insert(trimmed.to_owned());
            }
        }
        let (classification, mentionedBot, cleanedContent) = parseMentionsAndContent(
            eventType,
            chatType,
            rawContent,
            d.get("mentions"),
            &knownSelfIds,
            selfNickname,
            groupBotMemberId.is_some(),
        );
        let attachmentNotes = extractAttachmentNotes(d);
        let mut parts = Vec::new();
        if !cleanedContent.is_empty() {
            parts.push(cleanedContent);
        }
        parts.extend(attachmentNotes);
        let text = if !parts.is_empty() {
            parts.join(" ")
        } else if mentionedBot && matches!(chatType, "group" | "channel") {
            format!("@{}", selfNickname.unwrap_or("Coda"))
        } else {
            return None;
        };
        let senderName = d["author"]["username"]
            .as_str()
            .or_else(|| d["author"]["nick"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if senderId.is_empty() {
                    "QQ 用户".to_owned()
                } else {
                    let prefix: String = senderId.chars().take(8).collect();
                    format!("用户({prefix})")
                }
            });
        let isSelf = !senderId.is_empty() && knownSelfIds.contains(senderId);
        let timestampMs = d["timestamp"]
            .as_str()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.timestamp_millis().max(0) as u64);
        Some(ParsedMessage {
            classification,
            text,
            senderName,
            isSelf,
            timestampMs,
        })
    }
}

fn replaceAtEveryoneTags(input: &str) -> String {
    let mut out = input.to_owned();
    loop {
        let lower = out.to_ascii_lowercase();
        let Some(start) = lower.find("<qqbot-at-everyone") else {
            break;
        };
        let Some(endRel) = lower[start..].find('>') else {
            break;
        };
        out.replace_range(start..start + endRel + 1, "@全体成员");
    }
    out
}

fn parseMentionsAndContent(
    eventType: &str,
    chatType: &str,
    rawContent: &str,
    rawMentions: Option<&Value>,
    knownSelfIds: &HashSet<String>,
    selfNickname: Option<&str>,
    hasGroupBotMemberId: bool,
) -> (MentionClassification, bool, String) {
    let mut nameById: HashMap<String, String> = HashMap::new();
    let mut confirmedHumanIds: HashSet<String> = HashSet::new();
    let mut mentionHitSelf = false;
    let mut hasBotMention = false;
    let selfNickTrimmed = selfNickname.map(str::trim).filter(|s| !s.is_empty());

    if let Some(list) = rawMentions.and_then(Value::as_array) {
        for entry in list {
            let Some(user) = entry.as_object() else {
                continue;
            };
            let isBot = user.get("bot").and_then(Value::as_bool);
            if isBot == Some(true) {
                hasBotMention = true;
            }
            let displayName = user
                .get("username")
                .or_else(|| user.get("nick"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if isBot == Some(true)
                && !hasGroupBotMemberId
                && let (Some(nick), Some(expected)) = (displayName, selfNickTrimmed)
                && nick == expected
            {
                mentionHitSelf = true;
            }
            for field in ["id", "member_openid", "user_openid", "union_openid"] {
                if let Some(id) = user
                    .get(field)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    if knownSelfIds.contains(id) {
                        mentionHitSelf = true;
                    }
                    if isBot == Some(false) {
                        confirmedHumanIds.insert(id.to_owned());
                    }
                    if let Some(name) = displayName {
                        nameById
                            .entry(id.to_owned())
                            .or_insert_with(|| name.to_owned());
                    }
                }
            }
        }
    }

    let withEveryone = replaceAtEveryoneTags(rawContent);
    let mut contentHitSelf = false;
    let mut hasUnconfirmedContentMention = false;
    let mut cleaned = String::with_capacity(withEveryone.len());
    let mut cursor = 0usize;
    let bytes = withEveryone.as_bytes();
    while cursor < bytes.len() {
        if bytes[cursor] == b'<' && cursor + 2 < bytes.len() && bytes[cursor + 1] == b'@' {
            let mut tokenStart = cursor + 2;
            if tokenStart < bytes.len() && bytes[tokenStart] == b'!' {
                tokenStart += 1;
            }
            if let Some(relEnd) = withEveryone[tokenStart..].find('>') {
                let token = &withEveryone[tokenStart..tokenStart + relEnd];
                if !token.is_empty()
                    && !token.contains('<')
                    && !token.chars().any(char::is_whitespace)
                {
                    let fullEnd = tokenStart + relEnd + 1;
                    if token.eq_ignore_ascii_case("all") || token.eq_ignore_ascii_case("everyone") {
                        cleaned.push_str("@全体成员");
                    } else if knownSelfIds.contains(token) {
                        contentHitSelf = true;
                    } else {
                        if !confirmedHumanIds.contains(token) {
                            hasUnconfirmedContentMention = true;
                        }
                        if let Some(name) = nameById.get(token) {
                            cleaned.push('@');
                            cleaned.push_str(name);
                        } else {
                            cleaned.push_str(&withEveryone[cursor..fullEnd]);
                        }
                    }
                    cursor = fullEnd;
                    continue;
                }
            }
        }
        let ch = withEveryone[cursor..].chars().next().unwrap();
        cleaned.push(ch);
        cursor += ch.len_utf8();
    }

    let explicitAtEvent = matches!(eventType, "GROUP_AT_MESSAGE_CREATE" | "AT_MESSAGE_CREATE")
        || matches!(chatType, "c2c" | "dms");
    let confirmedMention = explicitAtEvent || mentionHitSelf || contentHitSelf;
    let unknownMention = !confirmedMention
        && eventType == "GROUP_MESSAGE_CREATE"
        && !hasGroupBotMemberId
        && (hasBotMention || hasUnconfirmedContentMention);
    let classification = if confirmedMention {
        MentionClassification::Mention
    } else if unknownMention {
        MentionClassification::UnknownMention
    } else {
        MentionClassification::NonMention
    };

    (classification, confirmedMention, cleaned.trim().to_owned())
}

fn extractAttachmentNotes(d: &Value) -> Vec<String> {
    let mut notes = Vec::new();
    let Some(list) = d.get("attachments").and_then(Value::as_array) else {
        return notes;
    };
    for item in list {
        let Some(att) = item.as_object() else {
            continue;
        };
        let Some(rawUrl) = att
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let fullUrl = if rawUrl.starts_with("//") {
            format!("https:{rawUrl}")
        } else if rawUrl.starts_with("http://") || rawUrl.starts_with("https://") {
            rawUrl.to_owned()
        } else {
            format!("https://{rawUrl}")
        };
        let contentType = att
            .get("content_type")
            .and_then(Value::as_str)
            .unwrap_or("application/octet-stream");
        let filename = att
            .get("filename")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("attachment");
        if contentType.starts_with("image/") {
            notes.push(format!("[图片:{filename} url={fullUrl}]"));
        } else {
            notes.push(format!("[附件:{filename} url={fullUrl}]"));
        }
    }
    notes
}
