use super::{Entry, PreparedTurn, TurnError, TurnRequest};
use std::path::{Component, Path, PathBuf};

/// 从已认证连接的共享配置取值，不接受正文中的共享根。路径由宿主预检规范化。
#[derive(Clone)]
pub struct PairedRoots {
    pub botHome: PathBuf,
    pub shared: Vec<PathBuf>,
}

impl PairedRoots {
    pub(super) fn authorize(
        &self,
        request: &TurnRequest,
        prepared: &PreparedTurn,
    ) -> Result<(), TurnError> {
        let cwd = &prepared.workspace;
        if !canonicalRoot(&self.botHome) || !canonicalRoot(cwd) {
            return Err(TurnError::forbidden("共享工作目录无效"));
        }
        match request.entry {
            Entry::Work => {
                if coda_core::path::isSameOrWithinPath(&self.botHome, cwd) {
                    return Err(TurnError::forbidden(
                        "共享连接不能在 Coda 内部目录运行 Agent",
                    ));
                }
                if !self
                    .shared
                    .iter()
                    .any(|root| canonicalRoot(root) && coda_core::path::isSameOrWithinPath(root, cwd))
                {
                    return Err(TurnError::forbidden("共享连接只能访问已共享的工作目录"));
                }
            }
            Entry::Bot => {
                if !coda_core::path::isSameOrWithinPath(&self.botHome, cwd)
                    || !coda_core::path::isSameOrWithinPath(cwd, &self.botHome)
                    || request.botThread.as_deref() != Some(&prepared.file)
                {
                    return Err(TurnError::forbidden("共享连接只能使用设备线程"));
                }
                // 真实路径、软链接和文件大小由 preflight/文件能力校验，入口另限制可见顶层和内部名称。
                let attachments = request
                    .input
                    .attachments
                    .iter()
                    .flatten()
                    .map(|item| item["path"].as_str());
                let mentions = request
                    .input
                    .mentions
                    .iter()
                    .flatten()
                    .filter_map(|item| item["value"].get("url"))
                    .map(|url| url.as_str());
                for path in attachments.chain(mentions) {
                    if !path.is_some_and(publicBotFile) {
                        return Err(TurnError::forbidden(
                            "共享连接不能访问 Coda 内部文件或未共享目录",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn canonicalRoot(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
}

fn publicBotFile(path: &str) -> bool {
    let mut parts = path.split(['/', '\\']);
    let top = parts.next().unwrap_or_default().to_ascii_lowercase();
    let botFolder = top
        .strip_prefix("cd-")
        .is_some_and(|id| id.len() == 36 && uuid::Uuid::try_parse(id).is_ok());
    (top == "shared" || top == "assets" || botFolder)
        && parts.all(|part| {
            !matches!(
                part.to_ascii_lowercase().as_str(),
                ".." | ".agent" | ".coda.json" | "bots.json" | "skill"
            )
        })
}
