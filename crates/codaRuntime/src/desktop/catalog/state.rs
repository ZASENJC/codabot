use super::*;
use crate::{
    policy::{PermissionMode, TrustedReviewContext, collectProtectedPaths},
    settings::readOptionalJson,
};
use coda_core::storage::ScopedFiles;
use std::{collections::BTreeSet, path::Path};

fn names(value: &Value) -> Result<BTreeSet<String>> {
    Ok(serde_json::from_value(value.clone())?)
}
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) struct Claims {
    pub tools: Option<BTreeSet<String>>,
    pub(super) workspace: Option<String>,
}
impl Claims {
    pub(super) fn bindings(&self) -> Bindings {
        Bindings {
            tools: self.tools.clone(),
        }
    }
}
#[derive(Clone)]
pub(crate) struct Roots {
    pub data: PathBuf,
    pub bots: PathBuf,
    pub bundle: Option<PathBuf>,
    pub protected: Vec<PathBuf>,
}
impl Roots {
    pub(super) fn conf(&self) -> Result<Value> {
        let data = ScopedFiles::openUnleased(&self.data)?;
        let value = readOptionalJson(&data, "settings.json")?.unwrap_or_else(|| json!({}));
        ensure!(value.is_object(), "设置结构无效");
        Ok(value)
    }
    pub(super) fn claims(&self, file: Option<&str>) -> Result<Claims> {
        let Some(file) = file else {
            return Ok(Claims::default());
        };
        let data = ScopedFiles::openUnleased(&self.bots)?;
        let Some(value) = readOptionalJson(&data, "bots.json")? else {
            return Ok(Claims::default());
        };
        ensure!(value["formatVersion"] == 1, "Bot 登记版本无效");
        let bots = value["bots"].as_object().context("Bot 登记结构无效")?;
        let mut result = Claims::default();
        if let Some(row) = bots.get(file) {
            ensure!(row.is_object(), "Bot 登记项无效");
            let tools = row
                .get("plugins")
                .map(|p| {
                    ensure!(p.is_object(), "Bot 插件绑定无效");
                    p.get("tools")
                        .map(names)
                        .transpose()
                        .map(Option::unwrap_or_default)
                })
                .transpose()?;
            result.tools = tools;
            result.workspace = row
                .get("workspace")
                .map(|v| v.as_str().map(str::to_owned).context("Bot 绑定目录无效"))
                .transpose()?;
        }
        Ok(result)
    }
    pub(in crate::desktop) fn mode(&self, conf: &Value) -> Result<WorkspaceMode> {
        crate::registry::tools::resolveWorkspaceMode(&self.data, self.bundle.as_deref(), conf)
    }
    pub(super) fn plugin(&self, id: &str) -> Result<Option<(String, bool)>> {
        crate::plugins::installedTool(crate::builtinTools::catalog, &self.data, self.bundle.as_deref(), id)
    }
    /// 共用目录快照，具体入口仍在自己的审批上下文里选择权限模式。
    pub(crate) fn workspaceReview(&self, cwd: &Path) -> Result<TrustedReviewContext> {
        let home = std::env::home_dir().context("缺少用户主目录")?;
        self.review(&home, cwd, false, false)
    }

    /// `settingsEditable`：App 里主人的对话可以改 `settings.json`（见 `Profile::editsSettings`），
    /// 其余回合把它当受保护路径。
    pub(super) fn review(
        &self,
        home: &Path,
        cwd: &Path,
        bot: bool,
        settingsEditable: bool,
    ) -> Result<TrustedReviewContext> {
        let conf = self.conf()?;
        let mode = conf
            .pointer("/settings/botPermissionMode")
            .map(|v| serde_json::from_value(v.clone()))
            .transpose()?
            .unwrap_or(PermissionMode::Auto);
        let protected = collectProtectedPaths(
            &self.data,
            &self.bots,
            self.bundle.as_deref(),
            &self.protected,
            bot,
            settingsEditable,
        )?;
        let readonlyOperations = crate::registry::operations::appOperations()
            .iter()
            .filter(|op| op.readOnly)
            .map(|op| op.name.clone())
            .collect();
        Ok(TrustedReviewContext {
            mode,
            workspace: Some(cwd.to_str().context("工作目录无效")?.into()),
            home: home.to_str().context("用户目录无效")?.into(),
            protectedPluginPaths: protected.paths,
            isBuiltinTeamContext: false,
            readonlyOperations,
            builtinNames: protected.builtinNames,
            tainted: false,
            remoteOrigin: false,
        })
    }
}
