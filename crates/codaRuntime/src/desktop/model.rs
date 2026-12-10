use super::*;
use crate::model::{CatalogDefaults, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog};
use anyhow::{Context as _, Result, ensure};
use coda_contracts::RunOptionsThinkingLevel;
use coda_core::model::{DeviceAccess, ModelProtocol};
use coda_kernel::embedded::BoxFuture;
use rquickjs::{Context, Function, Module, Runtime};
use std::sync::LazyLock;

/// 使用与 TS 入口完全相同的清单契约。每次授权均从同一目录句柄读当前版本，不能沿替换后的链接授权。
pub(crate) fn project(files: &ScopedFiles) -> Result<ProjectBinding> {
    let bytes = files.read(".coda.json", 16 * 1024 * 1024)?;
    let rt = Runtime::new()?;
    rt.set_memory_limit(128 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| -> Result<ProjectBinding> {
        let module = Module::declare(
            ctx.clone(),
            "coda:manifest",
            include_str!(concat!(env!("OUT_DIR"), "/manifest.js")),
        )?;
        let (module, init) = module.eval()?;
        init.finish::<()>()?;
        let parse: Function = module.get("parseProjectManifest")?;
        let input = ctx
            .json_parse(bytes)
            .map_err(|_| TurnError::bad("工程清单 .coda.json 不是有效的 JSON"))?;
        let value: rquickjs::Object = parse
            .call((input,))
            .map_err(|_| TurnError::bad("工程清单 .coda.json 格式无效，请检查项目配置"))?;
        let site: Option<String> = value.get("siteId")?;
        let siteId = site
            .map(|site| serde_json::from_value(json!(site)))
            .transpose()?;
        Ok(ProjectBinding {
            projectId: value.get("projectId")?,
            cloud: value.get::<_, String>("origin")? == "cloud",
            siteId,
            userId: value.get("userId")?,
        })
    })
}

type ModelGroup = (
    usize,
    usize,
    Vec<RunOptionsThinkingLevel>,
    Option<String>,
    Vec<String>,
);
static models: LazyLock<Vec<ModelGroup>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/models.json")))
        .expect("内置模型目录无效")
});

pub(super) struct Inputs {
    pub workspace: ScopedFiles,
    pub modelId: String,
    pub localOwner: bool,
    pub temporary: Option<String>,
    pub relay: Option<(coda_core::oidc::Tenant, String)>,
}
impl ModelInputs for Inputs {
    fn current(&self) -> BoxFuture<'_, Result<ModelSelection>> {
        Box::pin(async {
            let modelId = self.modelId.clone();
            let provider = modelId
                .strip_prefix("custom:")
                .map(|rest| -> Result<String> {
                    let (id, model) = rest.split_once(':').context("自定义模型标识无效")?;
                    ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                    Ok(id.to_owned())
                })
                .transpose()?;
            Ok(ModelSelection {
                modelId,
                customProviderId: provider,
                project: match &self.temporary {
                    Some(id) => ProjectBinding {
                        projectId: id.clone(),
                        cloud: false,
                        siteId: None,
                        userId: None,
                    },
                    None => project(&self.workspace)?,
                },
                device: if self.localOwner {
                    DeviceAccess::LocalOwner
                } else {
                    DeviceAccess::Remote
                },
            })
        })
    }
    fn relayIdentity(&self) -> Option<(coda_core::oidc::Tenant, String)> {
        self.relay.clone()
    }
    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }
    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

pub(crate) fn official(upstream: &str) -> CatalogDefaults {
    let id = upstream.trim().to_lowercase();
    let find = |id: &str| models.iter().find(|g| g.4.iter().any(|n| n == id));
    let tail = |id: &str| id.rfind('/').map_or(0, |p| p + 1);
    let settings = find(&id).or_else(|| find(&id[tail(&id)..]));
    let wire = id.split('@').next().unwrap_or(&id);
    let short = &wire[tail(wire)..];
    let preferred = find(wire)
        .or_else(|| find(short))
        .and_then(|g| g.3.as_deref());
    let responses = preferred.map_or_else(
        || {
            wire.split(['/', '-']).any(|part| part == "codex")
                || ["gpt-5", "gpt-6"].iter().any(|prefix| {
                    short
                        .strip_prefix(prefix)
                        .is_some_and(|s| s.is_empty() || s.starts_with(['.', '-']))
                })
        },
        |proto| proto == "openai-responses",
    );
    CatalogDefaults {
        preferred: Some(if responses {
            ModelProtocol::OpenAiResponses
        } else {
            ModelProtocol::OpenAiCompletions
        }),
        contextWindow: settings.map(|g| g.0),
        maxOutputTokens: settings.map(|g| g.1),
        reasoningLevels: settings.map(|g| g.2.clone()).unwrap_or_default(),
    }
}
