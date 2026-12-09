//! QQ 会话独立记忆库（docs/imConnectorDesign.md §7）：每个群聊或私聊一个库，落在会话目录的 `.memory/`，
//! 库里只有一个作用域 `qq:chat`，与主记忆库、其他 QQ 会话互不可见。

use super::{
    HighTierMeta, MemoryConfig, MemoryResult, MemoryStore, MemoryWrite,
    context::{qqChatDigestKey, qqChatScope},
    store,
};
use rusqlite::{TransactionBehavior, params};
use std::path::Path;

/// 注入提示词与设置列表用的会话记忆概览。
#[derive(Debug, Default, Clone)]
pub struct QqChatOverview {
    pub pinned: Vec<String>,
    pub rules: Vec<String>,
    pub facts: Vec<String>,
    pub digest: Option<String>,
    pub count: usize,
    pub updatedAt: Option<String>,
}

impl MemoryStore {
    /// 打开 QQ 会话独立库：`<chatDir>/.memory/memory.db` 与 `ephemeral.db`，档案 `MEMORY.md` 也在同一目录。
    pub fn openQqChat(chatDir: &Path) -> MemoryResult<Self> {
        Ok(Self::fromOpened(store::openIn(chatDir, ".memory")?, None))
    }

    /// 按会话开关调整全局记忆设置：关掉「向量检索」时不建也不用向量。
    pub fn configureQqChat(&self, mut config: MemoryConfig, vector: bool) -> MemoryResult<()> {
        if !vector {
            config.embeddingModel = None;
        }
        self.configureFull(config)
    }

    /// 置顶、群约定、最近的长期记忆与会话摘要；记忆关闭时报错，由调用方当作没有记忆。
    pub fn qqChatOverview(&self, factLimit: usize) -> MemoryResult<QqChatOverview> {
        let state = self.lock()?;
        state.settings.requireEnabled()?;
        let db = state.db()?;
        let rows = Self::listScopeActive(db, qqChatScope)?;
        let mut out = QqChatOverview {
            count: rows.len(),
            digest: Self::readDigestRow(db, qqChatDigestKey)?
                .map(|d| d.l0Abstract)
                .filter(|s| !s.trim().is_empty()),
            updatedAt: rows.iter().map(|r| r.updatedAt.clone()).max(),
            ..Default::default()
        };
        let mut facts: Vec<_> = Vec::new();
        for row in rows {
            if row.pinned {
                out.pinned.push(row.content);
            } else if row.kind == "rule" {
                out.rules.push(row.content);
            } else {
                facts.push((row.updatedAt, row.content));
            }
        }
        facts.sort_by(|a, b| b.0.cmp(&a.0));
        out.facts = facts.into_iter().take(factLimit).map(|(_, c)| c).collect();
        Ok(out)
    }

    /// 迁入旧版 `.agent/qqMemories/<群>.json`：群约定记为 `rule`、群记忆记为 `fact`（都是 A 级），最近摘要写入会话摘要。
    /// 同正文的条目由 `addWithMeta` 去重，重复迁移不会堆积。
    pub fn importQqChatLegacy(
        &self,
        rules: &[String],
        facts: &[String],
        summary: &str,
        displayName: &str,
    ) -> MemoryResult<usize> {
        let mut state = self.lock()?;
        let db = state.db.as_mut().ok_or_else(super::closed)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut added = 0;
        for (kind, items) in [("rule", rules), ("fact", facts)] {
            for content in items {
                let clipped: String = content.trim().chars().take(500).collect();
                if clipped.is_empty() {
                    continue;
                }
                store::addWithMeta(
                    &tx,
                    qqChatScope,
                    false,
                    HighTierMeta {
                        tier: "A",
                        kind,
                        why: None,
                    },
                    MemoryWrite {
                        writer: "旧版群记忆迁移",
                        speaker: None,
                        source: Some(qqChatDigestKey),
                        content: &clipped,
                    },
                    None,
                )?;
                added += 1;
            }
        }
        let abstractText: String = summary.trim().chars().take(300).collect();
        if !abstractText.is_empty() {
            tx.execute(
                "insert into sessionDigests (botFile, botName, l0Abstract) values (?, ?, ?)
                 on conflict(botFile) do update set l0Abstract = excluded.l0Abstract
                 where sessionDigests.l0Abstract = ''",
                params![qqChatDigestKey, displayName, abstractText],
            )?;
        }
        if added > 0 {
            store::markDirtyForScope(&tx, qqChatScope)?;
        }
        tx.commit()?;
        Ok(added)
    }
}
