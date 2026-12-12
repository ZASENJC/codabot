//! QQ 发送按工作区图片、文字的顺序执行。群聊和单聊共享回复序号规则。
use super::{
    BuiltinCallContext, Fields, HostFailure, QqOfficialBackground, fail, images, invalid,
    normalizeChatType, nowMs, requireBackground, validTargetId,
};
use crate::plugins::WorkspaceAccess;
use coda_core::credentials::PluginHttpMethod;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    sync::OnceLock,
};

const duplicateWindowMs: u64 = 45_000;
const maxTrackedSignatures: usize = 12;

struct OutboundSigEntry {
    signature: String,
    sentAtMs: u64,
}

static recentOutboundSignatures: OnceLock<Mutex<HashMap<String, VecDeque<OutboundSigEntry>>>> =
    OnceLock::new();

fn encodeUriComponent(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(*byte as char),
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn maskSecretToken(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 10 {
        return "***".to_owned();
    }
    let head: String = chars.iter().take(6).collect();
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("{head}…{tail}（已隐藏 {} 字符）", chars.len())
}

fn redactOutboundText(input: &str, enabled: bool) -> (String, usize) {
    if !enabled || input.is_empty() {
        return (input.to_owned(), 0);
    }
    static pemRe: OnceLock<Regex> = OnceLock::new();
    static bearerRe: OnceLock<Regex> = OnceLock::new();
    static tokenRe: OnceLock<Regex> = OnceLock::new();

    let pem = pemRe.get_or_init(|| {
        Regex::new(
            r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
        )
        .expect("valid pem regex")
    });
    let bearer = bearerRe.get_or_init(|| {
        Regex::new(r"(?i)\b(Bearer\s+)([A-Za-z0-9._~+/=-]{16,})").expect("valid bearer regex")
    });
    let token = tokenRe.get_or_init(|| {
        Regex::new(r"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-[A-Za-z0-9-]{16,}|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9._-]{10,}\.[A-Za-z0-9._-]{10,})\b")
            .expect("valid token regex")
    });

    let mut count = 0usize;
    let out1 = pem.replace_all(input, |_: &regex::Captures| {
        count += 1;
        "[私钥内容已隐藏]"
    });
    let out2 = bearer.replace_all(&out1, |caps: &regex::Captures| {
        count += 1;
        format!("{}{}", &caps[1], maskSecretToken(&caps[2]))
    });
    let out3 = token.replace_all(&out2, |caps: &regex::Captures| {
        count += 1;
        maskSecretToken(&caps[0])
    });
    (out3.into_owned(), count)
}

fn normalizeSignature(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn checkDuplicateOutbound(chatKey: &str, text: &str) -> Option<u64> {
    let norm = normalizeSignature(text);
    if norm.is_empty() {
        return None;
    }
    let now = nowMs();
    let map = recentOutboundSignatures.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock();
    let queue = guard.entry(chatKey.to_owned()).or_default();
    queue.retain(|entry| now.saturating_sub(entry.sentAtMs) <= duplicateWindowMs);
    queue
        .iter()
        .find(|entry| entry.signature == norm)
        .map(|entry| (now.saturating_sub(entry.sentAtMs) / 1000).max(1))
}

fn recordOutboundSignature(chatKey: &str, text: &str) {
    let norm = normalizeSignature(text);
    if norm.is_empty() {
        return;
    }
    let now = nowMs();
    let map = recentOutboundSignatures.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock();
    if !guard.contains_key(chatKey)
        && guard.len() >= 500
        && let Some(firstKey) = guard.keys().next().cloned()
    {
        guard.remove(&firstKey);
    }
    let queue = guard.entry(chatKey.to_owned()).or_default();
    queue.retain(|entry| now.saturating_sub(entry.sentAtMs) <= duplicateWindowMs);
    queue.push_back(OutboundSigEntry {
        signature: norm,
        sentAtMs: now,
    });
    while queue.len() > maxTrackedSignatures {
        queue.pop_front();
    }
}

fn messageText(args: &Fields) -> Result<(&str, bool), HostFailure> {
    let textArg = args
        .get("text")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (useMarkdown, mdContent) = match args.get("markdown") {
        Some(Value::String(s)) if !s.trim().is_empty() => (true, Some(s.trim())),
        Some(Value::Bool(true)) => (true, None),
        _ => (false, None),
    };
    if textArg.is_some() && mdContent.is_some() {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "sendMessage 不能同时提供 text 和 markdown 字符串",
        ));
    }
    let rawText = mdContent.or(textArg).unwrap_or("");
    Ok((rawText, useMarkdown))
}

struct Destination<'a> {
    bot: &'a QqOfficialBackground,
    accountScope: Option<&'a str>,
    chatKey: &'a str,
    replyId: Option<&'a str>,
    messages: String,
    uploads: Option<String>,
}

impl Destination<'_> {
    async fn post(&self, mut message: Value, image: bool) -> Result<Value, HostFailure> {
        if let Some(replyId) = self.replyId {
            message["msg_id"] = json!(replyId);
            if self.uploads.is_some() {
                let seq = self.bot.nextReplyMsgSeq(self.chatKey, replyId).await;
                message["msg_seq"] = json!(seq);
            }
        }
        let (encodingFailure, sendFailure) = if image {
            ("构造富媒体消息失败", "发送 QQ 图片消息失败")
        } else {
            ("无法构造 QQ 消息请求", "发送 QQ 消息失败")
        };
        let body =
            serde_json::to_vec(&message).map_err(|_| fail(500, "INTERNAL", encodingFailure))?;
        let (status, result) = self
            .bot
            .apiRequest(
                self.accountScope,
                PluginHttpMethod::Post,
                &self.messages,
                Some(&body),
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(fail(
                502,
                "UPSTREAM_ERROR",
                format!("{sendFailure}（HTTP {status}）"),
            ));
        }
        Ok(result)
    }

    async fn sendImages(
        &self,
        access: Option<&WorkspaceAccess>,
        paths: Vec<String>,
        ids: &mut Vec<String>,
    ) -> Result<(), HostFailure> {
        let Some(endpoint) = &self.uploads else {
            return Err(invalid(
                "当前仅群聊（group）与单聊（c2c）支持直接上传工作区图片文件",
            ));
        };
        let Some(access) = access else {
            return Err(fail(
                403,
                "FORBIDDEN",
                "此对话未提供工作区目录，无法读取待发送的图片文件",
            ));
        };
        for imgPath in paths {
            let body = images::uploadBody(access.files.clone(), &imgPath).await?;
            let (status, upload) = self
                .bot
                .apiRequest(
                    self.accountScope,
                    PluginHttpMethod::Post,
                    endpoint,
                    Some(&body),
                )
                .await?;
            let fileInfo = upload["file_info"]
                .as_str()
                .filter(|s| !s.is_empty() && (200..300).contains(&status))
                .ok_or_else(|| {
                    fail(
                        502,
                        "UPSTREAM_ERROR",
                        format!("上传图片失败（HTTP {status}）：{imgPath}"),
                    )
                })?;
            let payload = json!({"msg_type":7,"media":{"file_info":fileInfo},"content":" "});
            let result = self.post(payload, true).await?;
            if let Some(id) = result["id"].as_str() {
                ids.push(id.to_owned());
            }
        }
        Ok(())
    }
}

pub(super) async fn sendMessage(
    ctx: &BuiltinCallContext<'_>,
    args: &Fields,
) -> Result<Value, HostFailure> {
    if ctx
        .config
        .get("readOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Err(fail(
            403,
            "FORBIDDEN",
            "QQ 官方机器人处于只读潜水模式，禁止发送消息",
        ));
    }
    if ctx.trusted.restricted {
        return Err(fail(403, "FORBIDDEN", "受限回合禁止向 QQ 发送消息"));
    }
    let chatType = args
        .get("chatType")
        .and_then(Value::as_str)
        .and_then(normalizeChatType)
        .ok_or_else(|| invalid("sendMessage 必须提供有效的 chatType"))?;
    let targetId = validTargetId(args.get("targetId"), "sendMessage")?;
    let chatKey = format!("{chatType}:{targetId}");
    let (rawText, useMarkdown) = messageText(args)?;
    let imagePaths = images::paths(args)?;
    let redactSecrets = ctx
        .config
        .get("redactSecrets")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let (cleanText, redactedCount) = redactOutboundText(rawText, redactSecrets);
    if cleanText.is_empty() && imagePaths.is_empty() {
        return Err(fail(
            400,
            "INVALID_INPUT",
            "sendMessage 必须提供 text、markdown 或 imageWorkspacePaths",
        ));
    }
    if !cleanText.is_empty()
        && let Some(secsAgo) = checkDuplicateOutbound(&chatKey, &cleanText)
    {
        return Err(fail(
            409,
            "CONFLICT",
            format!("防复读拦截：相同内容已在 {secsAgo} 秒前发送到 {chatKey}，请勿重复刷屏"),
        ));
    }

    let bg = requireBackground(ctx)?;
    let replyId = args
        .get("replyToMessageId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let encodedTarget = encodeUriComponent(targetId);
    let route = match chatType {
        "group" => format!("/v2/groups/{encodedTarget}"),
        "c2c" => format!("/v2/users/{encodedTarget}"),
        "dms" => format!("/dms/{encodedTarget}"),
        _ => format!("/channels/{encodedTarget}"),
    };
    let v2 = matches!(chatType, "group" | "c2c");
    let destination = Destination {
        bot: &bg,
        accountScope: ctx.trusted.accountScope.as_deref(),
        chatKey: &chatKey,
        replyId,
        messages: format!("{route}/messages"),
        uploads: v2.then(|| format!("{route}/files")),
    };
    let mut messageIds = Vec::new();
    if !imagePaths.is_empty() {
        destination
            .sendImages(ctx.workspaceAccess, imagePaths, &mut messageIds)
            .await?;
    }
    let mut lastResp = Value::Null;
    if !cleanText.is_empty() {
        let payload = if !v2 {
            json!({"content":cleanText})
        } else if useMarkdown {
            json!({"msg_type":2,"markdown":{"content":cleanText}})
        } else {
            json!({"msg_type":0,"content":cleanText})
        };
        lastResp = destination.post(payload, false).await?;
        if let Some(id) = lastResp["id"].as_str() {
            messageIds.push(id.to_owned());
        }
        recordOutboundSignature(&chatKey, &cleanText);
    }
    bg.markToolSentToChat(chatType, targetId);
    Ok(json!({
        "ok": true,
        "sent": true,
        "chatKey": chatKey,
        "chatType": chatType,
        "targetId": targetId,
        "messageId": messageIds.last(),
        "messageIds": messageIds,
        "redactedSecretsCount": redactedCount,
        "response": lastResp,
    }))
}
