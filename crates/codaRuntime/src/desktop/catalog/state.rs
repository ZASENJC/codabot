use super::*;
use crate::{
    policy::{
        BuiltinKind, PermissionMode, ProtectedSnapshot, TrustedReviewContext, collectProtectedPaths,
    },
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
    pub(in crate::desktop) fn conf(&self) -> Result<Value> {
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
        crate::plugins::installedTool(
            crate::builtinTools::catalog,
            &self.data,
            self.bundle.as_deref(),
            id,
        )
    }

    #[cfg(any(feature = "harness", feature = "science"))]
    pub(crate) fn workspaceReview(&self, cwd: &Path) -> Result<TrustedReviewContext> {
        self.workspaceContext(cwd, &self.conf()?)
    }

    /// 外部工具执行前重新读取的配置同时用于模块准入和本次审查。
    pub(in crate::desktop) fn mcpReview(
        &self,
        cwd: &Path,
        conf: &Value,
    ) -> Result<TrustedReviewContext> {
        let mut review = self.workspaceContext(cwd, conf)?;
        review.mode = PermissionMode::Full;
        Ok(review)
    }

    fn workspaceContext(&self, cwd: &Path, conf: &Value) -> Result<TrustedReviewContext> {
        let home = std::env::home_dir().context("缺少用户主目录")?;
        Ok(self.review(conf, &home, cwd, false, false)?.intoContext())
    }

    pub(in crate::desktop) fn workspacePolicy(
        &self,
        cwd: &Path,
        openDocuments: impl FnOnce() -> Result<Vec<PathBuf>>,
    ) -> Result<FilePolicySnapshot> {
        let conf = crate::settings::readJson(&self.data, "settings.json")?;
        let mode = self.mode(&conf)?;
        let home = std::env::home_dir().context("缺少用户主目录")?;
        let review = self.review(&conf, &home, cwd, false, false)?;
        Ok(review.filePolicy(mode, openDocuments()?))
    }

    /// 只有 App 内主人会话可在本轮的保护范围里排除 settings.json。
    pub(super) fn review<'a>(
        &self,
        conf: &Value,
        home: &'a Path,
        cwd: &'a Path,
        bot: bool,
        settingsEditable: bool,
    ) -> Result<Review<'a>> {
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
        Ok(Review {
            mode,
            protected,
            workspace: cwd.to_str().context("工作目录无效")?,
            home: home.to_str().context("用户目录无效")?,
        })
    }
}

/// 路径与权限检查只做一次。文件 I/O 不需要构造完整只读操作表。
pub(super) struct Review<'a> {
    mode: PermissionMode,
    protected: ProtectedSnapshot,
    home: &'a str,
    workspace: &'a str,
}

impl Review<'_> {
    pub(super) fn filePolicy(
        mut self,
        mode: WorkspaceMode,
        openDocuments: Vec<PathBuf>,
    ) -> FilePolicySnapshot {
        FilePolicySnapshot {
            mode,
            protectedPaths: self
                .protected
                .paths
                .into_iter()
                .map(PathBuf::from)
                .collect(),
            openDocuments,
            builtinSkills: self
                .protected
                .builtinNames
                .remove(&BuiltinKind::Skill)
                .into_iter()
                .flatten()
                .collect(),
        }
    }

    pub(super) fn intoContext(self) -> TrustedReviewContext {
        let readonlyOperations = crate::registry::operations::appOperations()
            .iter()
            .filter(|op| op.readOnly)
            .map(|op| op.name.clone())
            .collect();
        TrustedReviewContext {
            mode: self.mode,
            workspace: Some(self.workspace.to_owned()),
            home: self.home.to_owned(),
            protectedPluginPaths: self.protected.paths,
            isBuiltinTeamContext: false,
            readonlyOperations,
            builtinNames: self.protected.builtinNames,
            tainted: false,
            remoteOrigin: false,
        }
    }
}
