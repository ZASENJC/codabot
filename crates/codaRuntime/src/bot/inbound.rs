//! 入站消息只投给单个 Coda。接收者与备选模型来源取自同一次登记快照。
use super::registry::BotRegistry;
use crate::botIdentity::storeId;

impl BotRegistry {
    pub(crate) fn inboundTarget(
        &self,
        configuredId: &str,
        resumeFile: Option<&str>,
    ) -> Option<(String, Vec<String>)> {
        let singles = self.bots.iter().filter(|(_, meta)| meta.members.is_none());
        let (file, _) = match resumeFile {
            // 续跑只能回原会话。原 Coda 被删除或变成群聊时终止，不改投。
            Some(file) => self
                .bots
                .get_key_value(file)
                .filter(|(_, meta)| meta.members.is_none())?,
            None => (!configuredId.is_empty())
                .then(|| singles.clone().find(|(file, _)| storeId(file) == configuredId))
                .flatten()
                .or_else(|| singles.clone().find(|(_, meta)| meta.isDefault == Some(true)))
                .or_else(|| singles.clone().next())?,
        };
        let fallbackFiles = singles
            .map(|(other, _)| other)
            .filter(|other| *other != file)
            .cloned()
            .collect();
        Some((file.clone(), fallbackFiles))
    }
}
