//! 只交换可见消息，不导入其他设备的内核行、系统指令、工具许可、技能、路径或模型绑定。
use super::*;
use crate::{
    bot::registry::{self, BotMeta, BotRegistry},
    botIdentity::storeId,
    history::{History, WorkHistory, roomMessage::*},
};
use chrono::DateTime;
use coda_kernel::KernelError;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct File {
    pub path: String,
    pub name: String,
    pub mimeType: String,
    #[serde(default)]
    pub digest: String,
}

pub(crate) fn uploadPath(path: &str) -> bool {
    let Some(name) = path.strip_prefix("assets/chat/") else {
        return false;
    };
    let (id, ext) = name.split_once('.').unwrap_or((name, ""));
    Uuid::parse_str(id).is_ok_and(|v| v.hyphenated().to_string() == id)
        && ext.len() <= 16
        && ext.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Line {
    pub id: String,
    pub at: String,
    pub user: bool,
    pub offline: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kernel: Option<String>,
    pub source: Option<String>,
    pub interrupted: bool,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speaker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speakerName: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<RoomMsgKind>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(super) struct Document {
    pub key: String,
    pub name: String,
    pub seedPersona: Option<String>,
    pub seedAvatar: Option<String>,
    pub avatarData: Option<String>,
    pub members: Option<Vec<String>>,
    pub lines: Vec<Line>,
}

pub(super) const primary: &str = "default";
pub(super) fn key(reg: &BotRegistry, file: &str) -> String {
    if reg
        .bots
        .get(file)
        .is_some_and(|m| m.isDefault == Some(true))
    {
        primary.into()
    } else {
        storeId(file)
    }
}
pub(super) fn fileFor(reg: &BotRegistry, id: &str) -> Option<String> {
    reg.bots.keys().find(|f| key(reg, f) == id).cloned()
}
pub(super) fn validKey(id: &str) -> bool {
    id == primary
        || id
            .strip_prefix("cd-")
            .is_some_and(|v| Uuid::parse_str(v).is_ok_and(|u| u.hyphenated().to_string() == v))
}
pub(super) fn hash(value: &impl Serialize) -> String {
    let mut hasher = Sha256::new();
    serde_json::to_writer(&mut hasher, value).expect("可序列化的对话投影");
    format!("{:x}", hasher.finalize())
}

/// 仅用于确认双方当前前缀已逐条相等、过去与现在仅附件可用性改变的情况。
/// 仍保留路径、名称和类型。增量接收、删除和写入校验始终使用含原件摘要的完整修订。
pub(super) fn referenceHash(lines: &[Line]) -> Option<String> {
    use std::borrow::Cow;
    if lines.iter().all(|line| line.files.is_empty()) {
        return None;
    }
    let rows = lines
        .iter()
        .map(|line| {
            if line.files.is_empty() {
                return Cow::Borrowed(line);
            }
            let mut copy = line.clone();
            for file in &mut copy.files {
                file.digest.clear();
            }
            Cow::Owned(copy)
        })
        .collect::<Vec<_>>();
    Some(hash(&rows))
}

fn originMap(
    work: &WorkHistory,
    leaf: Option<&str>,
) -> crate::history::Result<HashMap<String, String>> {
    let mut map = HashMap::new();
    for row in work.branch(leaf)? {
        if row["customType"] == "codaSyncOrigin"
            && let (Some(local), Some(origin)) = (
                row["data"]["messageId"].as_str(),
                row["data"]["origin"].as_str(),
            )
        {
            map.insert(local.into(), origin.into());
        }
    }
    Ok(map)
}

impl Document {
    pub fn project(
        reg: &BotRegistry,
        file: &str,
        meta: &BotMeta,
        work: &WorkHistory,
        leaf: Option<&str>,
    ) -> crate::history::Result<Self> {
        let detail = work.detail(file, leaf)?;
        let id = key(reg, file);
        let members = meta
            .members
            .as_ref()
            .map(|list| list.iter().map(|f| key(reg, f)).collect());
        let origins = originMap(work, leaf)?;
        let origin = |entry: &str| {
            origins
                .get(entry)
                .cloned()
                .unwrap_or_else(|| hash(&(&id, entry)))
        };
        let mut offline = HashSet::new();
        let mut custom = false;
        for row in work.branch(leaf)? {
            if row["type"] == "model_change" {
                custom = row["modelId"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("custom:"));
            }
            if (custom
                || row["message"]["model"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("custom:")))
                && let Some(id) = row["id"].as_str()
            {
                offline.insert(id);
            }
            if row["customType"] == "codaSyncOrigin"
                && let Some(id) = row["data"]["messageId"].as_str()
            {
                if row["data"]["offline"] == true {
                    offline.insert(id);
                } else {
                    offline.remove(id);
                }
            }
        }
        let mut lines = Vec::new();
        let mut inRelay = false;
        for item in detail["messages"].as_array().into_iter().flatten() {
            let Some(entry) = item["entryId"].as_str() else {
                continue;
            };
            let user = item["role"] == "user";
            if !user && item["role"] != "assistant" {
                continue;
            }
            let text = item["content"].as_str().unwrap_or_default().to_owned();
            let files: Vec<File> = item["attachments"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| serde_json::from_value::<File>(v.clone()).ok())
                .filter(|a| uploadPath(&a.path))
                .collect();
            if text.is_empty() && files.is_empty() {
                continue;
            }
            let group = meta.members.is_some();
            if user {
                inRelay = item["relay"].is_object()
                    || item["directTo"].is_object()
                    || item["goalRound"].is_object()
                    || item["link"].is_object()
                    || item["syncSource"] == "relay";
            }
            let source = if group {
                None
            } else if let Some(kind) = item["syncSource"].as_str() {
                Some(kind.to_owned())
            } else if item["report"].is_object() || item["statusReply"] == true {
                Some("report".into())
            } else if inRelay {
                Some("relay".into())
            } else if item["error"].is_string() {
                Some("error".into())
            } else {
                None
            };
            let speaker = group
                .then(|| item["memberSpeaker"]["file"].as_str().map(|f| key(reg, f)))
                .flatten();
            let kind = if group && !user {
                Some(
                    serde_json::from_value(item["groupMessage"]["kind"].clone())
                        .unwrap_or(RoomMsgKind::MemberReply),
                )
            } else {
                None
            };
            let at = item["at"]
                .as_str()
                .filter(|s| DateTime::parse_from_rfc3339(s).is_ok())
                .unwrap_or("1970-01-01T00:00:00.000Z")
                .to_owned();
            lines.push(Line {
                id: origin(entry),
                at,
                user,
                offline: offline.contains(entry),
                kernel: if group || user || source.is_some() {
                    None
                } else {
                    item["kernel"].as_str().map(str::to_owned)
                },
                source,
                interrupted: item["cancelled"] == true,
                text,
                files,
                speaker,
                kind,
                run: if group && !user {
                    item["groupMessage"]["runId"]
                        .as_str()
                        .filter(|r| !r.is_empty())
                        .map(|r| {
                            if r.len() == 64 && r.bytes().all(|b| b.is_ascii_hexdigit()) {
                                r.to_owned()
                            } else {
                                hash(&("roomRun", &id, r))
                            }
                        })
                } else {
                    None
                },
                speakerName: if group && !user {
                    item["memberSpeaker"]["name"].as_str().map(str::to_owned)
                } else {
                    None
                },
                reply: if group && !user {
                    item["replyTo"].as_str().map(origin)
                } else {
                    None
                },
            });
        }
        // 已删除的被引用消息不携带旧预览。两端统一把悬空引用折叠为无目标。
        let mut prior = HashSet::new();
        for line in &mut lines {
            if line.reply.as_ref().is_some_and(|id| !prior.contains(id)) {
                line.reply = None;
            }
            prior.insert(line.id.clone());
        }
        Ok(Self {
            key: id,
            seedPersona: meta.persona.clone(),
            seedAvatar: meta.avatar.clone(),
            avatarData: None,
            name: detail["name"]
                .as_str()
                .unwrap_or("Coda")
                .chars()
                .take(80)
                .collect(),
            members,
            lines,
        })
    }

    // 初次建角色时才使用人设与头像，后续同步不覆盖设备自己的设置。
    pub fn revision(&self) -> String {
        hash(&(&self.key, &self.name, &self.members, &self.lines))
    }
    pub fn validate(&self) -> Result<(), TurnError> {
        let bad = || TurnError::bad("无法合并不完整的对话");
        if self.seedPersona.as_deref().is_some_and(|p| {
            p.trim().is_empty() || p.encode_utf16().count() > registry::maxPersonaLength
        }) || self
            .seedAvatar
            .as_deref()
            .is_some_and(|a| !registry::isValidBotAvatarValue(a))
            || !validKey(&self.key)
            || self.name.trim().is_empty()
            || self.name.encode_utf16().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err(bad());
        }
        if let Some(members) = &self.members
            && (self.key == primary
                || !(2..=registry::maxGroupMembers).contains(&members.len())
                || members.iter().any(|m| !validKey(m) || m == &self.key)
                || members.iter().collect::<HashSet<_>>().len() != members.len())
        {
            return Err(bad());
        }
        let validId = |id: &str| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit());
        let mut ids = HashSet::new();
        for line in &self.lines {
            if line
                .source
                .as_deref()
                .is_some_and(|k| !matches!(k, "report" | "relay" | "error"))
                || line.kernel.as_deref().is_some_and(|k| {
                    line.user
                        || line.source.is_some()
                        || self.members.is_some()
                        || !matches!(k, "codex" | "codexCoda" | "agy")
                })
                || !validId(&line.id)
                || !ids.insert(&line.id)
                || line.at.len() > 64
                || DateTime::parse_from_rfc3339(&line.at).is_err()
                || line.files.len() > 20
                || (!line.user && !line.files.is_empty())
                || line.speaker.as_deref().is_some_and(|s| !validKey(s))
                || line.speakerName.as_ref().is_some_and(|s| s.len() > 512)
                || line.reply.as_deref().is_some_and(|s| !validId(s))
                || line
                    .run
                    .as_deref()
                    .is_some_and(|s| !validId(s) || self.members.is_none() || line.user)
                || line.files.iter().any(|a| {
                    !uploadPath(&a.path)
                        || !a.digest.is_empty() && !validId(&a.digest)
                        || a.name.is_empty()
                        || a.name.encode_utf16().count() > 255
                        || a.name.contains(['\\', '/', '\0'])
                        || a.mimeType.len() > 128
                        || a.mimeType.chars().any(char::is_control)
                })
                || line.text.is_empty() && line.files.is_empty()
            {
                return Err(bad());
            }
        }
        Ok(())
    }

    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.lines
            .iter()
            .flat_map(|l| l.files.iter().map(|f| f.path.as_str()))
    }

    pub fn apply(
        &self,
        reg: &BotRegistry,
        history: &mut History,
        current: Option<&Self>,
    ) -> crate::history::Result<()> {
        // 普通追加保留内核原始记录；回退、撤回和冲突保留原分支，另起一条本机可继续的选中分支。
        let append = current.filter(|doc| self.lines.starts_with(&doc.lines));
        let mut skip = append.map_or(0, |d| d.lines.len());
        if let Some(old) = current.filter(|_| append.is_none()) {
            // 只从最早受影响的用户回合分支。保留共同前缀中的本机工具回执、压缩和原消息标识。
            let common = self
                .lines
                .iter()
                .zip(&old.lines)
                .take_while(|(a, b)| a == b)
                .count();
            let first = old.lines[..=common]
                .iter()
                .rposition(|l| l.user)
                .unwrap_or(0);
            let anchor = if first > 0 {
                let view = history.work()?;
                let origins = originMap(&view, history.leaf())?;
                view.branch(history.leaf())?
                    .iter()
                    .filter_map(|r| r["id"].as_str())
                    .find(|id| {
                        origins
                            .get(*id)
                            .cloned()
                            .unwrap_or_else(|| hash(&(&self.key, id)))
                            == old.lines[first].id
                    })
                    .map(str::to_owned)
            } else {
                None
            };
            if let Some(id) = &anchor {
                skip = first;
                history.beginSyncBranch(Some(id))?;
            } else {
                history.beginSyncBranch(None)?;
            }
        }
        if append.is_none_or(|old| old.name != self.name) {
            history.appendHostDeferred(json!({"type":"session_info","name":self.name}))?;
        }
        let mut local = HashMap::new();
        let visible = self
            .lines
            .iter()
            .map(|l| (l.id.as_str(), l))
            .collect::<HashMap<_, _>>();
        let mut seq = 0;
        if skip > 0 && self.members.is_some() {
            let work = history.work()?;
            let origins = originMap(&work, history.leaf())?;
            let view = work.detail("", history.leaf())?;
            for msg in view["messages"].as_array().into_iter().flatten() {
                if let Some(id) = msg["entryId"].as_str() {
                    let num = msg["groupMessage"]["seq"].as_u64().unwrap_or_default();
                    seq = seq.max(num);
                    local.insert(
                        origins
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| hash(&(&self.key, id))),
                        (id.to_owned(), num),
                    );
                }
            }
        }
        // 纯展示行不改变原生回复合并边界。若原问题已删除，不能把两次回答合并成同一条。
        let mut afterReply = self.lines[..skip]
            .iter()
            .rev()
            .find(|line| line.source.is_none())
            .is_some_and(|line| !line.user);
        for line in self.lines.iter().skip(skip) {
            seq += 1;
            let files = line
                .files
                .iter()
                .map(|file| json!({"path":file.path,"name":file.name,"mimeType":file.mimeType}))
                .collect::<Vec<_>>();
            if self.members.is_none() && line.source.is_none() {
                if afterReply && !line.user {
                    history.appendHostDeferred(
                        json!({"type":"custom","customType":"codaDeletedUser","data":{}}),
                    )?;
                }
                afterReply = !line.user;
            }
            let id = if self.members.is_none() && line.source.is_some() {
                // 转达、群报告与失败结果只作可见历史，不冒充当前主人的输入。
                history.appendSyncRow(json!({"type":"custom","customType":"codaSyncDisplay","data":{
                    "source":line.source,"content":line.text,"user":line.user,"attachments":files,"cancelled":line.interrupted
                }}),&line.at)?
            } else if line.user {
                let id = history.appendSyncRow(encodeUserMessageRow(&line.text), &line.at)?;
                if self.members.is_some() {
                    history.appendHostDeferred(encodeGroupUserRow(&RoomUserMeta {
                        messageId: id.clone(),
                        seq,
                        clientRequestId: None,
                        senderName: None,
                        timer: None,
                        attachments: (!files.is_empty()).then_some(files),
                        mentions: None,
                    }))?;
                } else if !files.is_empty() {
                    history.appendHostDeferred(json!({"type":"custom","customType":"codaUserMessage","data":{"messageId":id,"content":line.text,"attachments":files,"mentions":[]}}))?;
                }
                id
            } else if let Some(members) = &self.members {
                let speaker = line.speaker.as_ref().unwrap_or(&members[0]);
                let file = fileFor(reg, speaker).unwrap_or_else(|| {
                    format!("removed_{}.jsonl", speaker.trim_start_matches("cd-"))
                });
                let (replyId, replySeq) = line
                    .reply
                    .as_ref()
                    .and_then(|k| local.get(k))
                    .cloned()
                    .unwrap_or_default();
                let name = line.speakerName.clone().unwrap_or_else(|| "Coda".into());
                let quoted = line.reply.as_deref().and_then(|id| visible.get(id));
                let msg = RoomMsgValue {
                    seq,
                    kind: line.kind.unwrap_or(RoomMsgKind::MemberReply),
                    runId: line.run.clone().unwrap_or_else(|| line.id.clone()),
                    segmentId: line.id.clone(),
                    speaker: RoomSpeaker {
                        file,
                        name,
                        storeId: None,
                    },
                    target: None,
                    interruptedBy: None,
                    replyTo: RoomReplyTo {
                        id: replyId,
                        seq: replySeq,
                        speakerName: quoted
                            .map(|l| l.speakerName.as_deref().unwrap_or("主人").to_owned())
                            .unwrap_or_default(),
                        preview: quoted
                            .map(|l| truncatePreview(&l.text, 100))
                            .unwrap_or_default(),
                        batchSeqs: None,
                    },
                    mentions: vec![],
                    content: line.text.clone(),
                    tainted: true,
                    cascadeRootId: line.id.clone(),
                    cascadeDepth: 0,
                    modelFallback: None,
                    at: Some(line.at.clone()),
                    tools: None,
                };
                history.appendSyncRow(encodeGroupMsgRow(&msg), &line.at)?
            } else {
                let timestamp = DateTime::parse_from_rfc3339(&line.at)
                    .map_err(|_| KernelError("INVALID_TIMESTAMP"))?
                    .timestamp_millis();
                history.appendSyncRow(json!({"type":"message","message":{
                    "role":"assistant","api":"botLocalKernel","provider":line.kernel.as_deref().unwrap_or("sync"),"model":"sync","stopReason":if line.interrupted{"aborted"}else{"stop"},"timestamp":timestamp,
                    "content":[{"type":"text","text":line.text}],
                    "usage":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"totalTokens":0,"cost":{"input":0,"output":0,"cacheRead":0,"cacheWrite":0,"total":0}}
                }}),&line.at)?
            };
            history.appendHostDeferred(json!({"type":"custom","customType":"codaSyncOrigin","data":{"messageId":id,"origin":line.id,"offline":line.offline}}))?;
            local.insert(line.id.clone(), (id, seq));
        }
        Ok(())
    }
}
