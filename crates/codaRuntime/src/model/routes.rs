use super::*;
use coda_core::offlineProviders::{OfflineModelType, OfflineProviderProtocol};
use serde::Deserialize;
use serde_json::Value;

impl ModelAuthority {
    pub(super) async fn resolve(
        &self,
        pick: &ModelSelection,
        inputs: &dyn ModelInputs,
        fresh: bool,
    ) -> Result<ResolvedModel> {
        ensure!(
            !pick.project.projectId.is_empty()
                && pick.project.userId.is_some() == pick.project.siteId.is_some(),
            ModelError::Conflict
        );
        if let Some(provider) = &pick.customProviderId {
            ensure!(pick.device == DeviceAccess::LocalOwner, ModelError::Denied);
            ensure!(
                !provider.is_empty()
                    && provider.encode_utf16().count() <= 64
                    && !provider.contains([':', ','])
                    && !provider.chars().any(char::is_whitespace),
                ModelError::Invalid
            );
            let id = if pick.modelId.starts_with("custom:") {
                pick.modelId
                    .strip_prefix(&format!("custom:{provider}:"))
                    .ok_or(ModelError::Conflict)?
            } else {
                &pick.modelId
            };
            ensure!(
                !id.is_empty() && !id.contains(',') && !id.chars().any(char::is_whitespace),
                ModelError::Invalid
            );
            return if provider == "magpie" {
                self.magpie(id, inputs)
            } else {
                self.custom(provider, id, inputs).await
            };
        }
        ensure!(
            !pick.modelId.starts_with("custom:") && !pick.modelId.is_empty(),
            ModelError::Denied
        );
        self.online(pick, inputs, fresh).await
    }
    async fn online(
        &self,
        pick: &ModelSelection,
        inputs: &dyn ModelInputs,
        fresh: bool,
    ) -> Result<ResolvedModel> {
        let project = &pick.project;
        ensure!(
            !project.cloud || project.siteId.is_some(),
            ModelError::Denied
        );
        let tenant = if project.cloud { project.siteId } else { None };
        let current = if fresh {
            self.account.listGatewayModels(tenant, true).await?
        } else {
            // 辅助绑定有等待上限。取表前可能正在轮换刷新令牌，停止等待不能中断钥匙串写回。
            // 任务只持有账号权威和租户，不携带单聊记录、工作区或回合许可。
            let account = self.account.clone();
            tokio::spawn(async move { account.listGatewayModels(tenant, false).await }).await??
        };
        ensure!(
            current.stale != Some(true),
            KernelError("MODEL_GATEWAY_UNAVAILABLE")
        );
        let snap = current.snapshot;
        ensure!(
            snap.issuer == self.account.issuer()
                && current.user.id == snap.userId
                && current.user.tenant == snap.tenant,
            ModelError::Denied
        );
        ensure!(
            !project.cloud
                || (project.userId.as_ref() == Some(&snap.userId)
                    && project.siteId == Some(snap.tenant)),
            ModelError::Conflict
        );
        if let Some((tenant, userId)) = inputs.relayIdentity() {
            ensure!(
                tenant == snap.tenant && userId == snap.userId,
                ModelError::Denied
            );
        }
        let resolvedId = coda_core::desktopAccount::resolveOnlineModelEntryId(
            &pick.modelId,
            &current.modelIds,
            &current.modelMetadata,
        )
        .ok_or(KernelError("MODEL_OFFLINE"))?;
        ensure!(!isEmbedding(resolvedId), KernelError("MODEL_OFFLINE"));
        let meta = current
            .modelMetadata
            .get(resolvedId)
            .ok_or(ModelError::Protocol)?;
        let spec: TextSpec =
            serde_json::from_value(meta["modelSpec"].clone()).map_err(|_| ModelError::Protocol)?;
        ensure!(
            spec.id == resolvedId
                && spec.kind == "text"
                && spec.protocol == "openaiChatCompletions"
                && spec.streaming,
            KernelError("MODEL_OFFLINE")
        );
        let upstream = meta["upstreamModelId"].as_str().unwrap_or(resolvedId);
        let official = inputs.official(upstream);
        let rawEndpoints = meta["supportedEndpoints"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let declared = meta["supportedProtocols"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(onlineProtocol)
            .collect::<Vec<_>>();
        // 网关声明端点受限且没有任何本端支持的文本协议（如仅限 gemini 原生端点）时前置拒绝，避免盲发 400。
        if meta["endpointConstrained"].as_bool() == Some(true)
            && !rawEndpoints.is_empty()
            && declared.is_empty()
        {
            return Err(KernelError("ENDPOINT_NOT_SUPPORTED").into());
        }
        let preferred = onlineProtocol(&meta["preferredProtocol"])
            .or(official.preferred)
            .unwrap_or(ModelProtocol::OpenAiCompletions);
        let protocol = chooseOnlineProtocol(&declared, preferred, inputs.observedOpenAi(resolvedId));
        let model = ModelDescription {
            modelId: resolvedId.to_owned(),
            protocol,
            vision: true,
            toolCalls: spec.toolCalls,
            reasoningLevels: levels(spec.reasoningLevels, &official),
            contextWindow: positive(spec.contextWindow.or(official.contextWindow), 262144)?,
            maxOutputTokens: positive(official.maxOutputTokens.or(spec.maxOutputTokens), 32768)?,
        };
        let target = Target::Online {
            tenant: snap.tenant.asStr().into(),
            epoch: snap.epoch.to_string(),
        };
        let identity = Identity::Account {
            snapshot: snap,
            upstream: upstream.into(),
            group: meta["group"].as_str().map(str::to_owned),
        };
        let usageMeta = crate::usage::UsageModelInfo {
            modelId: resolvedId.to_owned(),
            label: spec
                .label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(resolvedId)
                .to_owned(),
            vendor: ["vendor", "category", "group"]
                .iter()
                .find_map(|k| meta[*k].as_str().map(str::trim).filter(|s| !s.is_empty()))
                .unwrap_or("站点模型")
                .to_owned(),
            pricing: meta.get("pricing").cloned(),
        };
        Ok(resolved(model, usageMeta, target, identity, upstream, None))
    }
    async fn custom(
        &self,
        provider: &str,
        id: &str,
        inputs: &dyn ModelInputs,
    ) -> Result<ResolvedModel> {
        let view = self
            .providers
            .list()
            .await?
            .into_iter()
            .find(|p| p.id == provider && p.enabled)
            .ok_or(ModelError::Denied)?;
        let entry = view
            .models
            .iter()
            .find(|m| {
                m.id == id && m.modelType == OfflineModelType::Text && m.streaming != Some(false)
            })
            .ok_or(ModelError::Denied)?;
        let official = inputs.official(id);
        let key = format!("custom:{provider}:{id}");
        let observed = inputs.providerCatalog(provider, &view.baseUrl, view.updatedAt, id);
        ensure!(
            observed.supportedProtocols.iter().all(|p| matches!(
                p,
                ModelProtocol::OpenAiCompletions | ModelProtocol::OpenAiResponses
            )),
            ModelError::Protocol
        );
        let protocol = match view.protocol {
            OfflineProviderProtocol::Openai => chooseOpenAi(
                &observed.supportedProtocols,
                official
                    .preferred
                    .unwrap_or(ModelProtocol::OpenAiCompletions),
                inputs.observedOpenAi(&key),
            ),
            OfflineProviderProtocol::OpenaiCompletions => ModelProtocol::OpenAiCompletions,
            OfflineProviderProtocol::OpenaiResponses => ModelProtocol::OpenAiResponses,
            OfflineProviderProtocol::Anthropic => ModelProtocol::AnthropicMessages,
        };
        let declared = match &entry.reasoningLevels {
            Some(levels) => levels
                .iter()
                .map(|s| s.parse())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|_| ModelError::Invalid)?,
            None => observed.reasoningLevels,
        };
        let model = ModelDescription {
            modelId: key,
            protocol,
            vision: false,
            toolCalls: entry.toolCalls.unwrap_or(true),
            reasoningLevels: levels(declared, &official),
            contextWindow: positive(
                number(entry.contextWindow)?.or(official.contextWindow),
                262144,
            )?,
            maxOutputTokens: positive(
                number(entry.maxOutputTokens)?.or(official.maxOutputTokens),
                32768,
            )?,
        };
        let target = Target::Custom {
            providerId: provider.into(),
            deviceAccess: "localOwner".into(),
        };
        let identity = Identity::Provider {
            id: provider.into(),
            endpoint: view.baseUrl.clone(),
            createdAt: view.createdAt,
            updatedAt: view.updatedAt,
        };
        let usageMeta = crate::usage::UsageModelInfo {
            modelId: model.modelId.clone(),
            label: if entry.label.trim().is_empty() {
                id.to_owned()
            } else {
                entry.label.trim().to_owned()
            },
            vendor: if view.name.trim().is_empty() {
                provider.to_owned()
            } else {
                view.name.trim().to_owned()
            },
            pricing: None,
        };
        Ok(resolved(model, usageMeta, target, identity, id, Some(view)))
    }
    fn magpie(&self, id: &str, inputs: &dyn ModelInputs) -> Result<ResolvedModel> {
        let source = self
            .bridgeHomes
            .iter()
            .find_map(|home| MagpieBridge::readHome(home, id, &self.appVersion).transpose())
            .transpose()?
            .ok_or(ModelError::Conflict)?;
        let bridge = source.bridge;
        let entry = source.model;
        let official = inputs.official(id);
        let key = format!("custom:magpie:{id}");
        let preferred = if entry.declaresBothOpenAi() {
            ModelProtocol::OpenAiResponses
        } else {
            official
                .preferred
                .unwrap_or(ModelProtocol::OpenAiCompletions)
        };
        let protocol = entry.protocol(chooseOpenAi(&[], preferred, inputs.observedOpenAi(&key)))?;
        let contextWindow = positive(entry.contextWindow.or(official.contextWindow), 262144)?;
        let mut declared = Vec::new();
        for raw in &entry.efforts {
            let effort = raw.trim().to_ascii_lowercase();
            if let Ok(level) = (if effort == "none" { "off" } else { &effort }).parse()
                && !declared.contains(&level)
            {
                declared.push(level)
            }
        }
        let model = ModelDescription {
            modelId: key,
            protocol,
            vision: entry.vision == Some(true),
            toolCalls: true,
            contextWindow,
            maxOutputTokens: positive(entry.maxOutputTokens.or(official.maxOutputTokens), 16384)?
                .min(contextWindow),
            reasoningLevels: levels(declared, &official),
        };
        let target = Target::Magpie {
            providerId: "magpie".into(),
            deviceAccess: "localOwner".into(),
            bridge: bridge.clone(),
        };
        let usageMeta = crate::usage::UsageModelInfo {
            modelId: model.modelId.clone(),
            label: entry
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .to_owned(),
            vendor: "Magpie".to_owned(),
            pricing: None,
        };
        Ok(resolved(
            model,
            usageMeta,
            target,
            Identity::Magpie {
                bridge,
                directoryId: source.directoryId,
            },
            id,
            None,
        ))
    }
}

#[derive(Deserialize)]
struct TextSpec {
    id: String,
    #[serde(default)]
    label: Option<String>,
    #[serde(rename = "type")]
    kind: String,
    protocol: String,
    streaming: bool,
    toolCalls: bool,
    contextWindow: Option<usize>,
    maxOutputTokens: Option<usize>,
    #[serde(default)]
    reasoningLevels: Vec<RunOptionsThinkingLevel>,
}
pub(crate) fn isEmbedding(id: &str) -> bool {
    let id = id.trim().to_ascii_lowercase();
    !id.contains("rerank")
        && (id.contains("embed")
            || id.starts_with("voyage-")
            || ["bge-", "gte-", "e5-"].iter().any(|p| {
                id.starts_with(p)
                    || ['/', '_', '-']
                        .iter()
                        .any(|prefix| id.contains(&format!("{prefix}{p}")))
            }))
}
fn onlineProtocol(v: &Value) -> Option<ModelProtocol> {
    match v.as_str()? {
        "openai-completions" => Some(ModelProtocol::OpenAiCompletions),
        "openai-responses" => Some(ModelProtocol::OpenAiResponses),
        "anthropic-messages" => Some(ModelProtocol::AnthropicMessages),
        _ => None,
    }
}
fn chooseOnlineProtocol(
    declared: &[ModelProtocol],
    preferred: ModelProtocol,
    observed: Option<ModelProtocol>,
) -> ModelProtocol {
    // 网关声明首选为 anthropic-messages 时直接按声明走，不让历史 OpenAI 探测覆盖。
    if preferred == ModelProtocol::AnthropicMessages
        && (declared.is_empty() || declared.contains(&ModelProtocol::AnthropicMessages))
    {
        return ModelProtocol::AnthropicMessages;
    }
    observed
        .into_iter()
        .chain([preferred])
        .find(|p| {
            matches!(
                p,
                ModelProtocol::OpenAiCompletions
                    | ModelProtocol::OpenAiResponses
                    | ModelProtocol::AnthropicMessages
            ) && (declared.is_empty() || declared.contains(p))
        })
        .or_else(|| declared.first().copied())
        .unwrap_or(ModelProtocol::OpenAiCompletions)
}
fn chooseOpenAi(
    declared: &[ModelProtocol],
    preferred: ModelProtocol,
    observed: Option<ModelProtocol>,
) -> ModelProtocol {
    observed
        .into_iter()
        .chain([preferred])
        .find(|p| {
            matches!(
                p,
                ModelProtocol::OpenAiCompletions | ModelProtocol::OpenAiResponses
            ) && (declared.is_empty() || declared.contains(p))
        })
        .or_else(|| declared.first().copied())
        .unwrap_or(ModelProtocol::OpenAiCompletions)
}
fn number(n: Option<u64>) -> Result<Option<usize>> {
    Ok(n.map(usize::try_from).transpose()?)
}
fn positive(n: Option<usize>, default: usize) -> Result<usize> {
    let v = n.unwrap_or(default);
    ensure!(v > 0, ModelError::Invalid);
    Ok(v)
}
fn levels(
    declared: Vec<RunOptionsThinkingLevel>,
    defaults: &CatalogDefaults,
) -> Vec<RunOptionsThinkingLevel> {
    if !declared.is_empty() {
        return declared;
    }
    if !defaults.reasoningLevels.is_empty() {
        return defaults.reasoningLevels.clone();
    }
    use RunOptionsThinkingLevel::*;
    vec![Low, Medium, High]
}
fn resolved(
    model: ModelDescription,
    usageMeta: crate::usage::UsageModelInfo,
    target: Target,
    identity: Identity,
    upstream: &str,
    provider: Option<OfflineProviderView>,
) -> ResolvedModel {
    let grant = DesktopModelGrant {
        modelId: model.modelId.clone(),
        protocol: model.protocol,
        streaming: true,
        toolCalls: model.toolCalls,
        vision: model.vision,
        reasoningLevels: model.reasoningLevels.clone(),
        contextWindow: model.contextWindow,
        maxOutputTokens: model.maxOutputTokens,
        target,
    };
    ResolvedModel {
        description: model,
        usageMeta,
        identity,
        grant,
        upstream: upstream.into(),
        provider,
    }
}
