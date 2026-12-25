//! 日常页面使用的只读接口，来源只取已认证的入口。
#[cfg(feature = "bot")]
use crate::desktop::model;
use crate::desktop::{DesktopHost, canonicalDirectory, optional, turnError};
use crate::{
    approval::redactSecrets,
    dispatch::{DispatchHost, NativeDispatch, ReadRoute},
    groupRoom::GroupRoomHub,
    request::{RequestContext, RequestSource},
    turn::TurnError,
};
use axum::{
    Json,
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use coda_core::storage::{ScopedFiles, WriteMode};
use coda_core::oidc::Tenant;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;
#[cfg_attr(not(feature = "bot"), allow(dead_code))]
mod bots;
mod models;
mod settings;
#[cfg(feature = "harness")]
pub(crate) use bots::list as botList;
pub(crate) use bots::{candidateFiles, listBotSummaries, readBotSummary};
pub(crate) use crate::botIdentity::storeId;
pub(super) use bots::summary;

pub(super) type RoomSlot = parking_lot::Mutex<Option<Arc<GroupRoomHub>>>;

pub(super) struct DesktopEndpoints {
    pub(super) host: Arc<DesktopHost>,
    pub(super) rooms: Option<Arc<RoomSlot>>,
}

impl NativeDispatch {
    /// 只给另一个分派器接入读接口，不能取得原宿主的房间关闭权。
    pub fn withReads(self, host: Arc<DesktopHost>) -> Self {
        self.withHost(DesktopEndpoints { host, rooms: None })
    }
}

#[async_trait::async_trait]
impl DispatchHost for DesktopEndpoints {
    async fn read(
        &self,
        action: ReadRoute,
        context: &RequestContext,
        uri: &Uri,
    ) -> Result<Response, TurnError> {
        action.handle(&self.host, context, uri).await
    }

    async fn stopRooms(&self) -> Result<(), TurnError> {
        let existing = self.rooms.as_ref().and_then(|rooms| rooms.lock().clone());
        match existing {
            Some(hub) => hub.shutdown().await,
            None => Ok(()),
        }
    }

    fn releaseRooms(&self) {
        if let Some(rooms) = &self.rooms {
            rooms.lock().take();
        }
    }
}

impl ReadRoute {
    async fn handle(
        self,
        host: &DesktopHost,
        context: &RequestContext,
        uri: &Uri,
    ) -> Result<Response, TurnError> {
        let local = matches!(context.source, RequestSource::Local);
        if self == Self::Models {
            let (site, probe) = modelQuery(uri)?;
            let authority = host.model.as_ref().ok_or_else(|| {
                TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模型目录暂时不可用")
            })?;
            return authority
                .listForPage(
                    local && context.localOwner,
                    if local { site } else { None },
                    probe,
                    context,
                )
                .await;
        }
        let data = match self {
            #[cfg(feature = "bot")]
            Self::State => {
                let host = host.clone();
                tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
                    let dir = host.ensureBotHome()?;
                    let files = ScopedFiles::openUnleased(&dir).map_err(turnError)?;
                    let binding = model::project(&files).map_err(|_| {
                        TurnError::new(StatusCode::CONFLICT, "项目清单无效，不能进行生产")
                    })?;
                    // 手机据此判断这台电脑能否在回合中向它查询位置等信息。
                    Ok(json!({"directory":dir,"projectId":binding.projectId,"deviceTools":true}))
                })
                .await
                .map_err(turnError)??
            }
            #[cfg(feature = "bot")]
            Self::List => {
                let host = host.clone();
                let context = context.clone();
                tokio::task::spawn_blocking(move || bots::list(&host, &context))
                    .await
                    .map_err(turnError)??
            }
            Self::Settings => {
                let host = host.clone();
                let keepSecrets = local && context.localOwner;
                tokio::task::spawn_blocking(move || -> Result<Value, TurnError> {
                    let conf = host.settings().map_err(turnError)?;
                    let mut view = conf.get("settings").cloned().unwrap_or_else(|| json!({}));
                    if !view.is_object() {
                        return Err(TurnError::new(StatusCode::CONFLICT, "设置文件无效"));
                    }
                    // Bun 启动时清理的废弃配置可能仍存在于尚未启动过 sidecar 的数据目录。
                    if let Some(settings) = view.as_object_mut() {
                        for key in [
                            "developerConfirmed",
                            "customProviders",
                            "mediaProviderConfigs",
                            "tide",
                        ] {
                            settings.remove(key);
                        }
                    }
                    for (section, key) in
                        [("general", "systemPrompt"), ("stores", "coda.developer")]
                    {
                        if let Some(obj) = view.get_mut(section).and_then(Value::as_object_mut) {
                            obj.remove(key);
                        }
                    }
                    settings::cleanMenu(&mut view, &host.data).map_err(turnError)?;
                    if !keepSecrets {
                        view = redactSecrets(&view);
                    }
                    if view["botLastModel"]["modelId"]
                        .as_str()
                        .and_then(|v| v.trim().strip_prefix("custom:magpie:"))
                        .is_some_and(|id| {
                            !id.is_empty()
                                && !id.contains(',')
                                && !id.chars().any(char::is_whitespace)
                        })
                    {
                        view.as_object_mut().unwrap().remove("botLastModel");
                    }
                    Ok(view)
                })
                .await
                .map_err(turnError)??
            }
            Self::Models => unreachable!(),
        };
        Ok(
            Json(json!({"code":200,"data":data,"message":context.translate("成功")}))
                .into_response(),
        )
    }
}
fn modelQuery(uri: &Uri) -> Result<(Option<Tenant>, bool), TurnError> {
    let mut site = None;
    let mut probe = false;
    for (key, value) in url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()) {
        match key.as_ref() {
            "siteId" if site.is_none() => {
                site = Some(
                    serde_json::from_value(json!(value)).map_err(|_| TurnError::bad("参数错误"))?,
                )
            }
            "magpieOnly" if !probe && value == "1" => probe = true,
            _ => return Err(TurnError::bad("参数错误")),
        }
    }
    Ok((site, probe))
}
impl DesktopHost {
    pub(crate) fn ensureBotHome(&self) -> Result<PathBuf, TurnError> {
        if std::env::var_os("CODA_BOT_HOME").is_none()
            && let Some(user) = std::env::home_dir()
            && self.bots == user.join(".coda")
            && !self.bots.try_exists().map_err(turnError)?
        {
            let root = ScopedFiles::openUnleased(&user).map_err(turnError)?;
            let mut legacy = false;
            for marker in ["Coda/bots.json", "Coda/.agent"] {
                match root.stat(marker) {
                    Ok(_) => {
                        legacy = true;
                        break;
                    }
                    Err(e) if e.code() == "ENOENT" => (),
                    Err(e) => return Err(turnError(e)),
                }
            }
            if legacy
                && let Err(e) = root.moveEntry("Coda", ".coda", true)
                && e.code() != "EEXIST"
                && !(e.code() == "ENOENT" && self.bots.try_exists().map_err(turnError)?)
            {
                return Err(turnError(e));
            }
        }
        std::fs::create_dir_all(&self.bots).map_err(turnError)?;
        let home = canonicalDirectory(&self.bots)?;
        let files = ScopedFiles::openUnleased(&home).map_err(turnError)?;
        for dir in ["shared", "tmp"] {
            files.mkdir(dir, true).map_err(turnError)?;
        }
        if optional(&files, ".coda.json", 16 * 1024 * 1024)
            .map_err(turnError)?
            .is_none()
        {
            let manifest = json!({"formatVersion":1,"projectId":Uuid::new_v4(),"origin":"desktop","siteId":null,"userId":null,"canvas":"工作台1.json","assets":[]});
            if let Err(e) = files.write(
                ".coda.json",
                manifest.to_string().as_bytes(),
                WriteMode::Exclusive,
                None,
            ) && e.code() != "EEXIST"
            {
                return Err(turnError(e));
            }
        }
        Ok(home)
    }
}
