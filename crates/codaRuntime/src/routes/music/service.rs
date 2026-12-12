//! 音乐工作区适配。HTTP 和媒体服务共用项目绑定、账号、上传及作品目录逻辑。
//! 仅保留本实例的账号与 FFmpeg 配置，不持有整个控制面。
use super::{
    Fail,
    manifest::{ProjectOrigin, accountFail, conflict, readProject},
    upload, works,
};
use crate::{
    media::{
        MediaTaskEngine, NativeMediaTasks,
        service::{MusicRequest, MusicService, byStatus},
    },
    settings::SettingsStore,
};
use coda_contracts::HostFailure;
use coda_core::{
    desktopAccount::{DesktopAccountAuthority, WorkbenchCloudAction},
    oidc::Tenant,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

type FfmpegTools = (PathBuf, Arc<SettingsStore>);

struct WorkspaceMusic {
    account: Option<Arc<DesktopAccountAuthority>>,
    ffmpeg: Option<FfmpegTools>,
}

impl NativeMediaTasks {
    /// 桌面和 Android 在创建宿主时绑定一次，插件与原生调用共享同一引擎和账号。
    pub fn new(
        engine: Arc<MediaTaskEngine>,
        ffmpeg: Option<(PathBuf, Arc<SettingsStore>)>,
    ) -> Arc<Self> {
        let music = WorkspaceMusic {
            account: engine.account().cloned(),
            ffmpeg,
        };
        Self::bind(engine, music)
    }
}

#[async_trait::async_trait]
impl MusicService for WorkspaceMusic {
    async fn run(
        &self,
        workspace: PathBuf,
        siteId: Option<Tenant>,
        request: MusicRequest,
    ) -> Result<Value, HostFailure> {
        execute(
            workspace,
            siteId,
            self.account.as_ref(),
            self.ffmpeg.as_ref(),
            request,
        )
        .await
        .map_err(|fail| {
            let error = fail.turnError();
            byStatus(i64::from(error.status.as_u16()), error.message.clone())
        })
    }
}

async fn boundProject<'a>(
    dir: &Path,
    site: Option<Tenant>,
    account: Option<&'a Arc<DesktopAccountAuthority>>,
) -> Result<(String, Tenant, &'a DesktopAccountAuthority), Fail> {
    let (manifest, effectiveSite) = readProject(dir, site, account).await?;
    if manifest.origin == ProjectOrigin::Cloud && manifest.siteId.is_none() {
        return Err(conflict("工程尚未绑定，请先联网准备工程"));
    }
    let account = account.ok_or_else(|| {
        super::fsPath::fail(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "客户端 SSO 服务地址不能为空",
        )
    })?;
    Ok((manifest.projectId, effectiveSite, account))
}

/// 请求来源、配对路径与操作参数由各自入口核验，工程和账号仍须在这里核对。
pub(super) async fn execute(
    dir: PathBuf,
    site: Option<Tenant>,
    account: Option<&Arc<DesktopAccountAuthority>>,
    ffmpeg: Option<&FfmpegTools>,
    request: MusicRequest,
) -> Result<Value, Fail> {
    match request {
        MusicRequest::ConnectionStatus => {
            readProject(&dir, site, account).await?;
            Ok(json!({ "configured": false, "connected": false }))
        }
        MusicRequest::Works => {
            let (projectId, tenant, account) = boundProject(&dir, site, account).await?;
            account.me().await.map_err(accountFail)?;
            tokio::task::spawn_blocking(move || works::list(&dir, &projectId, tenant))
                .await
                .map_err(|_| super::super::unavailable())?
        }
        MusicRequest::UploadCreate {
            requestId,
            path,
            op,
        } => {
            upload::createInDirectory(dir, requestId, path, site, account, ffmpeg.cloned(), op)
                .await
        }
        MusicRequest::UploadStatus(requestId) => {
            upload::statusInDirectory(dir, requestId, site, account).await
        }
        MusicRequest::UploadRemove(requestId) => {
            upload::removeInDirectory(dir, requestId, site, account).await
        }
        MusicRequest::BilibiliResolve(link) => {
            let (projectId, tenant, account) = boundProject(&dir, site, account).await?;
            account
                .workbenchCloudJson(
                    tenant,
                    WorkbenchCloudAction::MusicBilibiliResolve,
                    json!({ "input": link, "projectId": projectId }),
                )
                .await
                .map_err(accountFail)
        }
        MusicRequest::BilibiliExtract {
            requestId,
            id,
            page,
        } => {
            let (projectId, tenant, account) = boundProject(&dir, site, account).await?;
            account.workbenchCloudJson(
                tenant,
                WorkbenchCloudAction::MusicBilibiliExtract,
                json!({ "requestId": requestId, "id": id, "page": page, "projectId": projectId }),
            ).await.map_err(accountFail)
        }
    }
}
