//! 对外 MCP 的页面定位与工作区绑定。目标来自本次调用，目录只按当前页面快照补全。
use super::{
    control::{ConnectionSnapshot, PageControl, sameDirectory},
    tools::resolveCanonicalDirectory,
};
use coda_core::lease::Leases;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) struct McpTarget<'a> {
    control: &'a PageControl,
    pub directory: Option<&'a str>,
    pub canvasId: Option<&'a str>,
    pub connectionId: Option<&'a str>,
}

pub(crate) struct McpWorkspace {
    pub directory: PathBuf,
    pub connection: Option<ConnectionSnapshot>,
    pub leaseClient: Option<String>,
    pub canvasId: Option<String>,
}

impl McpWorkspace {
    pub fn checkWrite(&self) -> Result<(), String> {
        assertWrite(&self.directory, self.leaseClient.as_deref())
    }
}

pub(crate) fn assertWrite(directory: &Path, lease: Option<&str>) -> Result<(), String> {
    Leases::assertWrite(directory, lease)
        .map_err(|e| format!("工作区已被其他客户端占用（{}）", e.code()))
}

pub(crate) fn requirePage(
    connection: Option<ConnectionSnapshot>,
) -> Result<ConnectionSnapshot, String> {
    connection.ok_or_else(|| "请先打开 Coda Bot 桌面或网页".to_owned())
}

impl<'a> McpTarget<'a> {
    pub fn new(control: &'a PageControl, target: &'a Value) -> Self {
        let field = |name: &str| target.get(name).and_then(Value::as_str);
        Self {
            control,
            connectionId: field("connectionId"),
            directory: field("directory"),
            canvasId: field("canvasId"),
        }
    }

    fn requestedDirectory(&self) -> Result<Option<PathBuf>, String> {
        self.directory
            .map(|dir| resolveCanonicalDirectory(Some(dir)))
            .transpose()
    }

    pub fn connection(&self) -> Result<Option<ConnectionSnapshot>, String> {
        self.connectionAt(self.requestedDirectory()?.as_deref())
    }

    /// 按连接 ID 选择时仍须验证页面没有切换目录或画布。
    pub fn connectionAt(
        &self,
        directory: Option<&Path>,
    ) -> Result<Option<ConnectionSnapshot>, String> {
        let requested = directory.map(Path::to_string_lossy);
        let connection = self
            .control
            .getConnection(self.connectionId, requested.as_deref())?;
        if self.connectionId.is_some()
            && let Some(dir) = requested.as_deref()
            && !sameDirectory(
                connection
                    .as_ref()
                    .and_then(|c| c.state.directory.as_deref()),
                dir,
            )
        {
            return Err("目标页面的工作区已切换，请重新获取 getAppState".into());
        }
        if let Some(expected) = self.canvasId
            && connection
                .as_ref()
                .and_then(|c| c.state.canvasId.as_deref())
                != Some(expected)
        {
            return Err("目标工作台已切换，请重新获取 getAppState".into());
        }
        Ok(connection)
    }

    /// 一般工具必须有工作目录。未显式传入时才跟随当前页面。
    pub fn workspace(&self) -> Result<McpWorkspace, String> {
        let requested = self.requestedDirectory()?;
        let connection = self.connectionAt(requested.as_deref())?;
        let pageDir = connection
            .as_ref()
            .and_then(|c| c.state.directory.as_deref());
        let directory = match requested {
            Some(dir) => dir,
            None => resolveCanonicalDirectory(pageDir)?,
        };
        let leaseClient = connection
            .as_ref()
            .filter(|_| sameDirectory(pageDir, &directory.to_string_lossy()))
            .and_then(|c| c.leaseClient.clone());
        Ok(McpWorkspace {
            directory,
            connection,
            leaseClient,
            canvasId: self.canvasId.map(str::to_owned),
        })
    }

    /// 协作空间不要求打开工程。没有指定目录时沿用本实例的数据根和已选页面身份。
    pub fn collaboration(&self, data: &Path) -> Result<McpWorkspace, String> {
        if self.directory.is_some() {
            return self.workspace();
        }
        let connection = self.connectionAt(None)?;
        let leaseClient = connection.as_ref().and_then(|c| c.leaseClient.clone());
        Ok(McpWorkspace {
            directory: data.to_owned(),
            connection,
            leaseClient,
            canvasId: self.canvasId.map(str::to_owned),
        })
    }
}

#[cfg(feature = "science")]
pub(crate) fn matchedConnectionLease(
    conn: Option<&ConnectionSnapshot>,
    canon: &Path,
) -> Option<String> {
    let conn = conn?;
    let connDir = conn
        .state
        .directory
        .as_deref()
        .and_then(|d| coda_core::path::canonicalizePath(Path::new(d)).ok())?;
    (coda_core::path::isSameOrWithinPath(&connDir, canon)
        && coda_core::path::isSameOrWithinPath(canon, &connDir))
    .then(|| conn.leaseClient.clone())
    .flatten()
}
