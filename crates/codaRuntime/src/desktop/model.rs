use super::*;
pub(crate) use crate::model::{official, project};
use crate::model::{CatalogDefaults, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog};
use anyhow::{Result, ensure};
use coda_core::model::DeviceAccess;
use coda_kernel::embedded::BoxFuture;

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
