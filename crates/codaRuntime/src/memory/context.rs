use super::archive::ArchiveTarget;
use super::ephemeral::EphemeralEntry;
use super::{MemoryEntry, MemoryError, MemoryResult, MemoryWrite};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// QQ 会话独立记忆库里唯一的作用域键（每个会话一个库，键可以相同）。
pub const qqChatScope: &str = "qq:chat";
/// QQ 会话记忆档案的元数据标识与整理目标键。
pub const qqChatDigestKey: &str = "__qqchat__";

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MemoryScope {
    Owner,
    #[serde(rename = "self")]
    Agent,
    Room,
}
impl MemoryScope {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Agent => "self",
            Self::Room => "room",
        }
    }
}

/// 宿主根据 QQ/群聊场景确定房间（当前群或本人所属的群）；文件标识、称呼与来源来自宿主。
pub struct BotMemoryBinding<'a> {
    pub botFile: &'a str,
    pub botName: &'a str,
    pub speaker: &'a str,
    pub isGroup: bool,
    pub rooms: &'a [(&'a str, &'a str)],
    pub externalConnector: bool,
    pub allowPinned: bool,
}

#[derive(Clone)]
pub struct MemoryContext {
    pub(super) writer: String,
    pub(super) speaker: String,
    pub(super) source: Option<String>,
    pub(super) allowPinned: bool,
    pub(super) isolated: bool,
    pub(super) archiveTarget: Option<ArchiveTarget>,
    pub(super) sharedArchiveTarget: Option<ArchiveTarget>,
    read: Vec<(MemoryScope, Vec<String>)>,
    pub(super) write: Vec<(MemoryScope, String)>,
    labels: Vec<(String, String)>,
    pub(super) noEphemeral: bool,
    restrictExtraction: bool,
}

impl MemoryContext {
    pub fn work() -> Self {
        Self {
            writer: "Work".into(),
            speaker: "主人".into(),
            source: None,
            allowPinned: true,
            isolated: false,
            archiveTarget: None,
            sharedArchiveTarget: None,
            read: vec![(MemoryScope::Owner, vec!["owner".into()])],
            write: vec![(MemoryScope::Owner, "owner".into())],
            labels: vec![("owner".into(), "主人".into())],
            noEphemeral: false,
            restrictExtraction: false,
        }
    }

    /// Coda Harness / Work 工程工作区记忆上下文：同时支持工程专属 `self`（`workspace:<wsId>`，落盘 `<workspace>/.memory/MEMORY.md`）与全局 `owner`，并可跨工作区及跨 Coda Bot 会话检索。
    pub fn forWorkspace(
        wsId: &str,
        wsName: &str,
        workspaceDir: &Path,
        botHome: Option<&Path>,
    ) -> Self {
        let wsScope = format!("workspace:{wsId}");
        let cleanName = if wsName.is_empty() { "工作区" } else { wsName };
        Self {
            writer: cleanName.to_owned(),
            speaker: "主人".into(),
            source: Some(wsScope.clone()),
            allowPinned: true,
            isolated: false,
            archiveTarget: Some(ArchiveTarget::harnessWorkspace(
                workspaceDir,
                wsId,
                cleanName,
            )),
            sharedArchiveTarget: botHome.map(ArchiveTarget::sharedOwner),
            read: vec![
                (MemoryScope::Owner, vec!["owner".into()]),
                (MemoryScope::Agent, vec![wsScope.clone()]),
            ],
            write: vec![
                (MemoryScope::Owner, "owner".into()),
                (MemoryScope::Agent, wsScope.clone()),
            ],
            labels: vec![
                ("owner".into(), "主人".into()),
                (wsScope, format!("自己（工程「{cleanName}」）")),
            ],
            noEphemeral: false,
            restrictExtraction: false,
        }
    }

    /// Coda for Science 论文工作区垂直隔离上下文：绑定该论文工作区独立记忆库，不读取也不写入个人全局库或其他论文工作区。
    pub fn forScienceWorkspace(wsName: &str, workspaceDir: &Path) -> Self {
        let cleanName = if wsName.is_empty() {
            "论文工作区"
        } else {
            wsName
        };
        Self {
            writer: cleanName.to_owned(),
            speaker: "研究者".into(),
            source: Some("__science__".into()),
            allowPinned: true,
            isolated: true,
            archiveTarget: Some(ArchiveTarget::scienceWorkspace(workspaceDir, cleanName)),
            sharedArchiveTarget: None,
            read: vec![(MemoryScope::Agent, vec!["science:workspace".into()])],
            write: vec![(MemoryScope::Agent, "science:workspace".into())],
            labels: vec![(
                "science:workspace".into(),
                format!("本论文工作区「{cleanName}」"),
            )],
            noEphemeral: false,
            restrictExtraction: false,
        }
    }

    /// QQ 会话垂直隔离上下文（docs/imConnectorDesign.md §7）：绑定该群聊或私聊独立的记忆库，不读写主记忆库与其他 QQ 会话。
    /// `writable` 只在主人回合且开了「记忆工具」时为真；群友回合只能读，记忆靠后台提炼。
    pub fn forQqChat(
        chatDir: &Path,
        displayName: &str,
        isGroup: bool,
        speaker: &str,
        writable: bool,
        allowPinned: bool,
        skills: bool,
    ) -> Self {
        let cleanName = if displayName.is_empty() {
            if isGroup { "QQ 群" } else { "QQ 私聊" }
        } else {
            displayName
        };
        let label = if isGroup {
            format!("本群「{cleanName}」")
        } else {
            format!("本私聊「{cleanName}」")
        };
        Self {
            writer: label.clone(),
            speaker: speaker.to_owned(),
            source: Some(qqChatScope.to_owned()),
            allowPinned: writable && allowPinned,
            isolated: true,
            archiveTarget: Some(ArchiveTarget::qqChat(chatDir, cleanName, skills)),
            sharedArchiveTarget: None,
            read: vec![(MemoryScope::Agent, vec![qqChatScope.into()])],
            write: if writable {
                vec![(MemoryScope::Agent, qqChatScope.into())]
            } else {
                vec![]
            },
            labels: vec![(qqChatScope.into(), label)],
            noEphemeral: false,
            restrictExtraction: false,
        }
    }

    /// 关掉「临时记忆」的 QQ 会话：工具与自动提取都不写低熵临时记忆。
    pub fn withoutEphemeral(mut self, off: bool) -> Self {
        self.noEphemeral = off;
        self
    }

    /// 只允许降级提取（不产生 S 级），用于 QQ 非主人会话与群聊记录。
    pub fn withRestrictedExtraction(mut self, on: bool) -> Self {
        self.restrictExtraction = on;
        self
    }

    pub fn restrictedExtraction(&self) -> bool {
        self.restrictExtraction
    }

    /// 仅接受受信宿主传来的身份和 QJS 返回的作用域分类；工具参数不能传入存储键。
    pub fn forBot(
        binding: BotMemoryBinding<'_>,
        read: &[MemoryScope],
        write: &[MemoryScope],
    ) -> Self {
        let agent = format!("agent:{}", binding.botFile);
        let roomKeys: Vec<_> = binding
            .rooms
            .iter()
            .map(|(id, _)| format!("room:{id}"))
            .collect();
        let keys = |scope| match scope {
            MemoryScope::Owner => vec!["owner".to_owned()],
            MemoryScope::Agent if !binding.isGroup => vec![agent.clone()],
            MemoryScope::Agent => vec![],
            MemoryScope::Room => roomKeys.clone(),
        };
        let mut labels = vec![
            ("owner".into(), "主人".into()),
            (agent.clone(), format!("自己（{}）", binding.botName)),
        ];
        labels.extend(
            binding
                .rooms
                .iter()
                .map(|(id, name)| (format!("room:{id}"), format!("群聊「{name}」"))),
        );
        Self {
            writer: binding.botName.into(),
            speaker: binding.speaker.into(),
            source: Some(binding.botFile.into()),
            allowPinned: binding.allowPinned,
            isolated: false,
            archiveTarget: None,
            sharedArchiveTarget: None,
            read: read.iter().map(|&scope| (scope, keys(scope))).collect(),
            write: write
                .iter()
                .filter(|_| !binding.externalConnector)
                .filter_map(|&scope| match keys(scope).as_slice() {
                    [key] => Some((scope, key.clone())),
                    _ => None,
                })
                .collect(),
            labels,
            noEphemeral: false,
            restrictExtraction: false,
        }
    }

    /// 为绑定的工作区记忆档案附加当前请求租约，确保对话内 `memory` 工具写入同步校验 `Leases::assertWrite`。
    pub fn withLease(mut self, leaseClient: Option<String>) -> Self {
        if let Some(ref mut target) = self.archiveTarget {
            target.leaseClient = leaseClient;
        }
        self
    }

    pub fn leaseClient(&self) -> Option<&str> {
        self.archiveTarget
            .as_ref()
            .and_then(|target| target.leaseClient.as_deref())
    }

    pub fn withBotHome(mut self, botHome: &Path, botFile: &str, botName: &str, isGroup: bool) -> Self {
        self.sharedArchiveTarget = Some(ArchiveTarget::sharedOwner(botHome));
        if !isGroup {
            self.archiveTarget = Some(ArchiveTarget::botSession(botHome, botFile, botName));
        }
        self
    }

    /// 仅主人单聊的宿主入口调用。群成员使用同一 agent 作用域，不能据作用域反推来源。
    pub(crate) fn markSoloSource(&mut self) {
        if let Some(file) = &self.source {
            self.source = Some(format!("solo:{file}"));
        }
    }

    pub(super) fn sessionSource(&self) -> Option<&str> {
        self.source.as_deref().map(|s| s.strip_prefix("solo:").unwrap_or(s))
    }

    pub(super) fn readable(&self, scope: Option<MemoryScope>) -> Vec<String> {
        if self.isolated {
            // 垂直隔离库（论文工作区、QQ 会话）只有一个作用域，与工具参数无关。
            return self.read.first().map(|(_, keys)| keys.clone()).unwrap_or_default();
        }
        self.read
            .iter()
            .filter(|(s, _)| scope.is_none_or(|k| k == *s))
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect()
    }

    pub(super) fn canReadCrossSession(&self, scope: Option<MemoryScope>) -> bool {
        !self.isolated
            && scope.is_none()
            && self
                .read
                .iter()
                .any(|(s, keys)| *s == MemoryScope::Owner && keys.iter().any(|k| k == "owner"))
    }

    pub(super) fn writable(&self) -> Vec<String> {
        self.write.iter().map(|(_, k)| k.clone()).collect()
    }

    pub(super) fn key(&self, scope: Option<MemoryScope>) -> MemoryResult<&str> {
        if self.isolated {
            return self.write.first().map(|(_, key)| key.as_str()).ok_or_else(|| {
                MemoryError::new(403, "这一轮不能写本会话记忆")
            });
        }
        let targetScope = scope.or_else(|| {
            if self.write.iter().any(|(s, _)| *s == MemoryScope::Agent) {
                Some(MemoryScope::Agent)
            } else {
                self.write.first().map(|(s, _)| *s)
            }
        });
        self.write
            .iter()
            .find(|(s, _)| Some(*s) == targetScope)
            .map(|(_, k)| k.as_str())
            .ok_or_else(|| {
                let names: Vec<_> = self.write.iter().map(|(s, _)| s.name()).collect();
                MemoryError::new(
                    403,
                    format!(
                        "这一轮只能写这些作用域：{}",
                        if names.is_empty() {
                            "无".to_owned()
                        } else {
                            names.join("、")
                        }
                    ),
                )
            })
    }

    pub(super) fn bind<'a>(&'a self, content: &'a str) -> MemoryWrite<'a> {
        MemoryWrite {
            content,
            writer: &self.writer,
            speaker: Some(&self.speaker),
            source: self.source.as_deref(),
        }
    }

    fn labelFor<'a>(&'a self, scopeKey: &'a str, writer: &'a str) -> String {
        if let Some((_, label)) = self.labels.iter().find(|(k, _)| k == scopeKey) {
            return label.clone();
        }
        let cleanWriter = writer.split("（").next().unwrap_or(writer).trim();
        if scopeKey.starts_with("agent:") {
            if !cleanWriter.is_empty() {
                return format!("跨会话「{cleanWriter}」");
            }
            return "跨会话".to_owned();
        }
        if scopeKey.starts_with("workspace:") {
            if !cleanWriter.is_empty() {
                return format!("跨工作区「{cleanWriter}」");
            }
            return "跨工作区".to_owned();
        }
        scopeKey.to_owned()
    }

    pub(super) fn show(&self, row: &MemoryEntry) -> Value {
        let name = self.labelFor(&row.scope, &row.writer);
        let tierName = if row.tier == "S" {
            "explicit"
        } else {
            "durable"
        };
        let mut value = json!({
            "id": row.id,
            "scope": name,
            "tier": tierName,
            "kind": row.kind,
            "content": row.content,
            "writer": row.writer,
            "updatedAt": row.updatedAt,
        });
        if row.pinned {
            value["pinned"] = json!(true);
        }
        if let Some(why) = &row.why
            && !why.is_empty()
        {
            value["why"] = json!(why);
        }
        if let Some(speaker) = &row.speaker {
            value["speaker"] = json!(speaker);
        }
        value
    }

    pub(super) fn showEphemeral(&self, row: &EphemeralEntry) -> Value {
        let name = self.labelFor(&row.scope, &row.writer);
        let roundedRetention = (row.retention * 100.0).round() / 100.0;
        let mut value = json!({
            "id": row.id,
            "scope": name,
            "tier": "ephemeral",
            "kind": row.kind,
            "content": row.content,
            "writer": row.writer,
            "retention": roundedRetention,
            "updatedAt": row.updatedAt,
        });
        if let Some(speaker) = &row.speaker {
            value["speaker"] = json!(speaker);
        }
        value
    }
}
