use super::ephemeral::EphemeralEntry;
use super::{MemoryEntry, MemoryError, MemoryResult, MemoryWrite};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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
    read: Vec<(MemoryScope, Vec<String>)>,
    pub(super) write: Vec<(MemoryScope, String)>,
    labels: Vec<(String, String)>,
}

impl MemoryContext {
    pub fn work() -> Self {
        Self {
            writer: "Work".into(),
            speaker: "主人".into(),
            source: None,
            allowPinned: true,
            read: vec![(MemoryScope::Owner, vec!["owner".into()])],
            write: vec![(MemoryScope::Owner, "owner".into())],
            labels: vec![("owner".into(), "主人".into())],
        }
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
        }
    }

    pub(super) fn readable(&self, scope: Option<MemoryScope>) -> Vec<String> {
        self.read
            .iter()
            .filter(|(s, _)| scope.is_none_or(|k| k == *s))
            .flat_map(|(_, keys)| keys.iter().cloned())
            .collect()
    }

    pub(super) fn canReadCrossSession(&self, scope: Option<MemoryScope>) -> bool {
        scope.is_none()
            && self
                .read
                .iter()
                .any(|(s, keys)| *s == MemoryScope::Owner && keys.iter().any(|k| k == "owner"))
    }

    pub(super) fn writable(&self) -> Vec<String> {
        self.write.iter().map(|(_, k)| k.clone()).collect()
    }

    pub(super) fn key(&self, scope: Option<MemoryScope>) -> MemoryResult<&str> {
        self.write
            .iter()
            .find(|(s, _)| Some(*s) == scope)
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
        if scopeKey.starts_with("agent:") {
            let cleanWriter = writer.split("（").next().unwrap_or(writer).trim();
            if !cleanWriter.is_empty() {
                return format!("跨会话「{cleanWriter}」");
            }
            return "跨会话".to_owned();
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
