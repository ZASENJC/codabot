//! 桌面装配只向后台分发会话查询、投递、记忆与回合入口。租约、会话目录与活动回合只在这里解析。
use super::DesktopHost;
use crate::{
    delegation::background::BackgroundRequest,
    dispatch::NativeDispatch,
    history::HistoryDirectory,
    plugins::{
        BackgroundPlugins, PluginRuntime,
        background::{
            BackgroundServices, RoutineResumer,
            qqOfficial::{InboundThread, QqInbound, QqSessions},
        },
        services::mailbox::MailboxDelivery,
    },
    settings::SettingsStore,
};
use coda_core::{desktopAccount::DesktopAccountAuthority, lease::Leases};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

impl BackgroundPlugins {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        handle: &tokio::runtime::Handle,
        dataRoot: PathBuf,
        profile: String,
        runtime: Arc<PluginRuntime>,
        desktopHost: Arc<DesktopHost>,
        dispatch: Arc<NativeDispatch>,
        resumeRoutine: RoutineResumer,
        settings: Arc<SettingsStore>,
        account: Option<Arc<DesktopAccountAuthority>>,
        isLocal: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Arc<Self> {
        let registry = desktopHost.botRegistry().clone();
        let delivery: Arc<dyn MailboxDelivery> = desktopHost.clone();
        runtime.attachMailboxDelivery(&delivery);
        let services = BackgroundServices {
            readBots: Arc::new(move || registry.read().ok()),
            permissions: desktopHost.permissionContext(),
            delivery,
            qq: QqInbound {
                sessions: desktopHost.clone(),
                memory: desktopHost,
                runTurn: Box::new(move |turn| {
                    let dispatch = dispatch.clone();
                    Box::pin(async move {
                        dispatch
                            .background(BackgroundRequest::Run(Box::new(turn)))
                            .await
                    })
                }),
            },
            resumeRoutine,
        };
        Self::startWithServices(
            handle, dataRoot, profile, runtime, services, settings, account, isLocal,
        )
    }
}

#[async_trait::async_trait]
impl QqSessions for DesktopHost {
    fn legacyConfigDir(&self) -> Option<PathBuf> {
        Some(self.ensureBotHome().ok()?.join(".agent").join("qqOfficial"))
    }

    fn prepareThread(
        self: Arc<Self>,
        configuredId: &str,
        resumeFile: Option<&str>,
        threadKey: u64,
    ) -> Option<InboundThread> {
        let home = self.ensureBotHome().ok()?;
        let registry = self.botRegistry().read().ok()?;
        let (botFile, fallbackFiles) = registry.inboundTarget(configuredId, resumeFile)?;
        let stem = botFile.strip_suffix(".jsonl")?;
        let fileName = format!("qqOfficial-{threadKey:016x}.jsonl");
        let threadFile = format!("qq/{stem}/{fileName}");
        let sessionSubdir = format!(".agent/sessions/qq/{stem}");
        let _ = std::fs::create_dir_all(home.join(&sessionSubdir));
        let client = self.internalClient();
        if Leases::open(&home, client).and_then(|l| l.claim()).is_ok()
            && let Ok(dir) = HistoryDirectory::open(home.to_str()?, &sessionSubdir, client)
            && !home.join(&sessionSubdir).join(&fileName).exists()
        {
            let _ = dir.create(&fileName, None, &[]);
        }

        // 只允许依次读取本次快照选出的会话，不把工作区路径、租约或任意文件读取能力交给连接器。
        let models = std::iter::once(botFile.clone())
            .chain(fallbackFiles)
            .map(move |file| {
                self.readSessionLastModelSync(&home, &file)
                    .unwrap_or_else(|| readSessionLastModel(&home, &file))
            });
        Some(InboundThread {
            botFile,
            threadFile,
            models: Box::new(models),
        })
    }

    async fn textModels(&self) -> Vec<Value> {
        let Some(authority) = self.model() else {
            return Vec::new();
        };
        authority
            .listTextCatalog(true, None, false)
            .await
            .unwrap_or_default()
    }
}

// 活动回合与当前历史格式都无法给出模型选择时，仍兼容旧会话记录。
fn parseSessionModelField(model: &Value) -> Option<String> {
    if let Some(id) = model.as_str().map(str::trim).filter(|s| !s.is_empty()) {
        return Some(id.to_owned());
    }
    let id = model["modelId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let key = match model["customProviderId"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(provider) => format!("custom:{provider}:{id}"),
        None => id.to_owned(),
    };
    Some(key)
}

fn readSessionLastModel(home: &Path, botFile: &str) -> (Option<String>, Option<String>) {
    let path = home.join(".agent").join("sessions").join(botFile);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return (None, None);
    };
    let mut modelId: Option<String> = None;
    let mut fallbackModelId: Option<String> = None;
    let mut thinkingLevel: Option<String> = None;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        match row["type"].as_str() {
            Some("model") => {
                if let Some(id) = parseSessionModelField(&row["model"]) {
                    modelId = Some(id);
                }
            }
            Some("model_change") => {
                if let Some(id) = row["modelId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    modelId = Some(id.to_owned());
                }
            }
            Some("usage") => {
                if let Some(id) = parseSessionModelField(&row["model"]) {
                    fallbackModelId = Some(id);
                }
            }
            Some("message") => {
                if row["message"]["role"].as_str() == Some("assistant")
                    && let Some(id) = row["message"]["model"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    fallbackModelId = Some(id.to_owned());
                }
            }
            Some("custom") if row["name"].as_str() == Some("codaReasoning") => {
                thinkingLevel = row["data"]["value"]["thinkingLevel"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("custom") if row["customType"].as_str() == Some("codaReasoning") => {
                thinkingLevel = row["data"]["thinkingLevel"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
            }
            Some("thinkingLevel") => {
                if let Some(level) = row["level"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    thinkingLevel = Some(level.to_owned());
                }
            }
            Some("thinking_level_change") => {
                if let Some(level) = row["thinkingLevel"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    thinkingLevel = Some(level.to_owned());
                }
            }
            _ => {}
        }
    }
    (modelId.or(fallbackModelId), thinkingLevel)
}
