//! 在桌面会话注册表内选择主 Coda，持有会话写锁后交给邮箱投递逻辑。
use super::DesktopHost;
use crate::{
    history::{History, Selection},
    plugins::{hostFailure, services::mailbox::MailboxDelivery},
};
use coda_contracts::HostFailure;

impl MailboxDelivery for DesktopHost {
    fn takeMainSession(&self, expectedFile: Option<&str>) -> Result<History, HostFailure> {
        let home = self
            .ensureBotHome()
            .map_err(|e| hostFailure(503, "SERVICE_UNAVAILABLE", &e.message))?;
        let registry = self
            .botRegistry()
            .read()
            .map_err(|e| hostFailure(503, "SERVICE_UNAVAILABLE", &e.message))?;
        let defaultEntry = registry
            .bots
            .iter()
            .find(|(_, meta)| meta.isDefault == Some(true) && meta.members.is_none());
        let Some((file, _)) = defaultEntry else {
            return Err(hostFailure(404, "NOT_FOUND", "主 Coda 会话不存在"));
        };
        if let Some(want) = expectedFile
            && want != file
        {
            return Err(hostFailure(
                403,
                "FORBIDDEN",
                "邮箱仅供本机主 Coda 私聊使用",
            ));
        }
        if self.isSessionActive(&home, file) {
            return Err(hostFailure(409, "EBUSY", "主 Coda 会话正在回复"));
        }
        let dir = self.openSessionsDirectorySync(&home).map_err(|e| {
            hostFailure(
                i64::from(e.status.as_u16()),
                "STORAGE_UNAVAILABLE",
                &e.message,
            )
        })?;
        dir.take(file, Selection::Last).map_err(|e| {
            if e.0 == "EBUSY" || e.0 == "SESSION_BUSY" {
                hostFailure(409, "EBUSY", "主 Coda 会话正在回复")
            } else {
                hostFailure(404, "NOT_FOUND", "主 Coda 会话不存在")
            }
        })
    }
}
