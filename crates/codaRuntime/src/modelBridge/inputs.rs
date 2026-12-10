//! 按登记的工程目录得出模型授权输入：有 `.coda.json` 的目录按清单绑定（云端工程由 `BoundModel` 复核站点与账号），
//! 没有清单的按「不在工程内」处理（与判断模型、`/api/ai/generate` 不在工程内的生成相同）；设备访问级别固定 `LocalOwner`。

use crate::{
    desktop::model::{official, project},
    model::{CatalogDefaults, ModelInputs, ModelSelection, ProjectBinding, ProviderCatalog},
};
use anyhow::{Context, ensure};
use coda_core::{model::DeviceAccess, oidc::Tenant, storage::ScopedFiles};
use coda_kernel::embedded::BoxFuture;
use std::path::{Path, PathBuf};

const manifestName: &str = ".coda.json";

pub(super) struct DirInputs {
    pub directory: PathBuf,
    pub modelId: String,
    /// 不在工程内时的占位工程 ID（同一登记内保持不变，`BoundModel` 才能前后比对）。
    pub detachedId: String,
}

impl ModelInputs for DirInputs {
    fn current(&self) -> BoxFuture<'_, anyhow::Result<ModelSelection>> {
        Box::pin(async {
            let customProviderId = match self.modelId.strip_prefix("custom:") {
                Some(rest) => {
                    let (id, model) = rest.split_once(':').context("自定义模型标识无效")?;
                    ensure!(!id.is_empty() && !model.is_empty(), "自定义模型标识无效");
                    Some(id.to_owned())
                }
                None => None,
            };
            let binding = if self.directory.join(manifestName).exists() {
                project(&ScopedFiles::openUnleased(&self.directory)?)?
            } else {
                ProjectBinding { projectId: self.detachedId.clone(), cloud: false, siteId: None, userId: None }
            };
            Ok(ModelSelection {
                modelId: self.modelId.clone(),
                customProviderId,
                project: binding,
                device: DeviceAccess::LocalOwner,
            })
        })
    }
    fn official(&self, upstream: &str) -> CatalogDefaults {
        official(upstream)
    }
    fn providerCatalog(&self, _: &str, _: &str, _: u64, _: &str) -> ProviderCatalog {
        ProviderCatalog::default()
    }
}

/// 目录所属云端工程的站点（算在线模型目录用）；不在工程内或清单无法解析时为 `None`。
pub(super) fn cloudSite(directory: &Path) -> Option<Tenant> {
    if !directory.join(manifestName).exists() {
        return None;
    }
    let binding = project(&ScopedFiles::openUnleased(directory).ok()?).ok()?;
    binding.cloud.then_some(binding.siteId).flatten()
}
