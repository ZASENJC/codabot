//! 群成员开局的锚定记录、触发提示与附件投影。
use super::{
    host::MemberRequest,
    mention::buildGroupPeerEntries,
    state::{QueuedTrigger, TriggerSource},
    writer::RoomEntryBody,
};
use crate::{history::roomMessage::RoomMsgKind, policy::GroupPeerEntry};
use coda_core::storage::{FileKind, ScopedFiles};
use serde_json::{Value, json};

impl MemberRequest<'_> {
    pub fn peers(&self) -> Vec<GroupPeerEntry> {
        buildGroupPeerEntries(self.roster, &self.member.file)
    }

    pub fn preemptedNotice(&self) -> Option<String> {
        self.trigger.preemptedBy.as_ref().map(|info| {
            format!(
                "注意：这条排队消息早于成员「{}」在第 #{} 条发起的打断（原因：{}）。请先核对最新群聊进展；若该前提已过时或被推翻，直接简短表态或输出 [NO_REPLY]，绝不按过期前提继续干活。",
                info.byName, info.interruptSeq, info.reason
            )
        })
    }
}

pub(super) fn content(
    trigger: &QueuedTrigger,
    transcriptText: &str,
    runtimeContext: &[String],
    files: &ScopedFiles,
    vision: bool,
) -> Vec<Value> {
    let runtimeReminder = if runtimeContext.is_empty() {
        String::new()
    } else {
        format!(
            "<system-reminder>\n{}\n</system-reminder>\n\n",
            runtimeContext.join("\n\n")
        )
    };
    let triggerHeader = match &trigger.source {
        TriggerSource::Owner { .. } => {
            if trigger.addressed {
                format!(
                    "主人刚刚在群里 @ 了你（消息 #{}）：\n{}",
                    trigger.replyTo.seq, trigger.prompt
                )
            } else {
                format!(
                    "主人在群里发了消息（#{}，未显式 @ 任何人，请按你的职责严格自决，非职责范围输出 [NO_REPLY]）：\n{}",
                    trigger.replyTo.seq, trigger.prompt
                )
            }
        }
        TriggerSource::MemberMention { fromName, .. } => {
            format!(
                "群成员「{}」在消息 #{} 中 @ 了你：\n{}",
                fromName, trigger.replyTo.seq, trigger.prompt
            )
        }
        TriggerSource::Timer { title, monitor, .. } => {
            if *monitor {
                format!(
                    "群聊监控例行任务「{}」触发（#{}，仅在有新变化时汇报，无变化请输出 [NO_REPLY]）：\n{}",
                    title, trigger.replyTo.seq, trigger.prompt
                )
            } else {
                format!(
                    "群聊例行任务「{}」触发（#{}）：\n{}",
                    title, trigger.replyTo.seq, trigger.prompt
                )
            }
        }
        TriggerSource::MemberInterrupt { .. } | TriggerSource::TaskCallback { .. } => {
            trigger.prompt.clone()
        }
    };
    // 将主人消息附带的多模态媒体与文件附件透传进 `RunOptions.content`。
    let mut attachmentNotes: Vec<String> = Vec::new();
    let mut mediaBlocks: Vec<Value> = Vec::new();
    if let TriggerSource::Owner { attachments, .. } = &trigger.source
        && !attachments.is_empty()
    {
        for a in attachments {
            let Some(rawPath) = a.get("path").and_then(Value::as_str) else {
                continue;
            };
            let normPath = rawPath
                .split(['/', '\\'])
                .filter(|p| !p.is_empty() && *p != ".")
                .collect::<Vec<_>>()
                .join("/");
            let Ok(stat) = files.stat(&normPath) else {
                continue;
            };
            if stat.kind != FileKind::File || !(1..=100 * 1024 * 1024).contains(&stat.size) {
                continue;
            }
            let name = a.get("name").and_then(Value::as_str).unwrap_or(&normPath);
            if let Some(kind) = crate::context::projection::mediaAttachmentKind(a) {
                if kind == "image" && !vision {
                    attachmentNotes.push(format!(
                        "- [图片附件] {name}（路径：{normPath}，当前模型不支持视觉识别）"
                    ));
                } else {
                    mediaBlocks.push(json!({
                        "type": kind,
                        "path": normPath,
                        "mimeType": a["mimeType"],
                        "bytes": stat.size,
                        "name": name,
                    }));
                }
            } else {
                attachmentNotes.push(format!("- [文件附件] {name}（路径：{normPath}）"));
            }
        }
    }
    let attachmentBlock = if attachmentNotes.is_empty() {
        String::new()
    } else {
        format!("\n\n附带文件：\n{}", attachmentNotes.join("\n"))
    };
    let fullUserPrompt =
        format!("{runtimeReminder}{transcriptText}\n\n---\n{triggerHeader}{attachmentBlock}");
    let mut runContent = vec![json!({ "type": "text", "text": fullUserPrompt })];
    runContent.extend(mediaBlocks);
    runContent
}

pub(super) fn renderAnchoredTranscript(
    summary: Option<&str>,
    entries: &[super::writer::RoomEntry],
    supportsVision: bool,
) -> String {
    let mut sections = Vec::new();
    if let Some(s) = summary
        && !s.trim().is_empty()
    {
        sections.push(format!("<group_summary>\n{}\n</group_summary>", s.trim()));
    }
    let mut lines = Vec::new();
    for entry in entries {
        match &entry.body {
            RoomEntryBody::Owner { content, meta } => {
                let mut text = content.trim().to_owned();
                if let Some(atts) = &meta.attachments
                    && !atts.is_empty()
                    && !supportsVision
                {
                    let imgCount = atts
                        .iter()
                        .filter(|a| {
                            a.get("mimeType")
                                .and_then(Value::as_str)
                                .is_some_and(|m| m.starts_with("image/"))
                        })
                        .count();
                    if imgCount > 0 {
                        text.push_str(&format!(
                            "\n[附件包含 {imgCount} 张图片，当前模型不支持视觉识别]"
                        ));
                    }
                }
                lines.push(format!(
                    "[#{} {}]: {}",
                    entry.seq,
                    meta.senderName.as_deref().unwrap_or("主人"),
                    text
                ));
            }
            RoomEntryBody::Member(msg) => {
                if !msg.kind.isVisibleAssistantContent() && msg.kind != RoomMsgKind::MemberInterrupt
                {
                    continue;
                }
                let tag = match msg.kind {
                    RoomMsgKind::MemberAck => {
                        format!("{}（处理中，回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                    }
                    RoomMsgKind::MemberMidReply => {
                        format!("{}（中途回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                    }
                    RoomMsgKind::MemberReply => {
                        format!("{}（回复 #{}）", msg.speaker.name, msg.replyTo.seq)
                    }
                    RoomMsgKind::MemberInterrupt => {
                        format!("{}（打断）", msg.speaker.name)
                    }
                    _ => msg.speaker.name.clone(),
                };
                lines.push(format!("[#{} {}]: {}", entry.seq, tag, msg.content.trim()));
            }
        }
    }
    if lines.is_empty() {
        sections.push("<group_transcript>\n(暂无更早消息)\n</group_transcript>".into());
    } else {
        sections.push(format!(
            "<group_transcript>\n{}\n</group_transcript>",
            lines.join("\n")
        ));
    }
    sections.join("\n\n")
}
