//! 必须在已连接页面上分派的命令，以及转交应用路由和会话执行器的调用。
use super::{McpCall, NativeMcpSource};
use crate::{
    approval::redactSecrets,
    dispatch::RequestSource,
    profile::Workbench,
    registry::{
        mcpSource::{McpCatalogListing, validateUpdateSettingsPatch},
        mcpTarget::requirePage,
        operations::{executeAppOperation, listAppOperationsResult},
        tools::{resolveCanonicalDirectory, validateDocumentArgs},
    },
    tools::Source,
};
use serde_json::{Value, json};

impl NativeMcpSource {
    pub(super) async fn pageAction(
        &self,
        call: McpCall<'_>,
        workbench: Workbench,
    ) -> Result<Value, String> {
        match call.name {
            "openProject" => {
                if workbench != Workbench::Enabled {
                    return Err("工作台已关闭或尚未下载，不能打开工程".into());
                }
                resolveCanonicalDirectory(call.args["directory"].as_str())?;
            }
            "updateSettings" => validateUpdateSettingsPatch(&call.args)?,
            _ => {}
        }
        let conn = requirePage(call.target.connection()?)?;
        let mut result = self
            .pageControl
            .callControl(
                &conn.id,
                Some(conn.instanceId),
                call.name,
                call.args,
                None,
                None,
                call.cancel,
            )
            .await?;
        Ok(if call.name == "openProject" {
            result
        } else {
            // 兼容还没有裁剪分享范围的旧页面。获取与更新设置的回读都不能带出这些本机字段。
            if let Some(settings) = result.as_object_mut() {
                settings.remove("botLocalKernels");
                settings.remove("botPermissionMode");
                if let Some(stores) = settings.get_mut("stores").and_then(Value::as_object_mut) {
                    stores.remove(crate::settings::harnessProjectKey);
                }
            }
            redactSecrets(&result)
        })
    }

    pub(super) async fn document(
        &self,
        call: McpCall<'_>,
        workbench: Workbench,
    ) -> Result<Value, String> {
        if workbench == Workbench::Missing {
            return Err("工作台尚未下载或已删除".into());
        }
        let args = validateDocumentArgs(call.name, &call.args).map_err(|e| e.to_string())?;
        let workspace = call.target.workspace()?;
        let conn = workspace
            .connection
            .as_ref()
            .ok_or("请先打开 Coda Bot 桌面或网页")?;
        if call.name == "writeDocument" {
            workspace.checkWrite()?;
        }
        self.pageControl
            .callControl(
                &conn.id,
                Some(conn.instanceId),
                call.name,
                args,
                Some(&workspace.directory.to_string_lossy()),
                call.target.canvasId,
                call.cancel,
            )
            .await
    }

    pub(super) async fn operation(&self, mut call: McpCall<'_>) -> Result<Value, String> {
        let list = call.name == "listAppOperations";
        let obj = call.args.as_object_mut().ok_or("参数必须是对象")?;
        for key in obj.keys() {
            if key != "name" && (list || key != "parameters") {
                return Err(format!("不支持的参数：{key}"));
            }
        }
        let params = obj.remove("parameters").unwrap_or_else(|| json!({}));
        let name = obj.get("name").and_then(Value::as_str);
        if list {
            return Ok(listAppOperationsResult(name));
        }
        let name = name.filter(|s| !s.is_empty()).ok_or("缺少参数 name")?;
        let router = self
            .desktop
            .operationRouter()
            .ok_or("应用操作路由尚未就绪")?;
        let (directory, lease) = match name {
            "listAgentSessions" | "createAgentSession" | "getAgentSession"
            | "renameAgentSession" => {
                let workspace = call.target.workspace()?;
                workspace.checkWrite()?;
                (
                    Some(workspace.directory.to_string_lossy().into_owned()),
                    workspace.leaseClient,
                )
            }
            _ => (None, None),
        };
        executeAppOperation(
            &router,
            &self.pageControl,
            name,
            params,
            directory,
            RequestSource::Local,
            true,
            lease.as_deref(),
            call.cancel,
        )
        .await
        .map_err(|e| e.to_string())
    }

    pub(super) async fn run(
        &self,
        call: McpCall<'_>,
        listing: &McpCatalogListing,
    ) -> Result<Value, String> {
        let workspace = call.target.workspace()?;
        workspace.checkWrite()?;
        let result = if call.name == "runTeam" {
            let tools = listing
                .selected
                .tools
                .iter()
                .filter(|t| t.source != Source::Mcp)
                .map(|t| t.name().to_owned())
                .collect();
            let policy = self.catalog.policy().map_err(|e| e.to_string())?;
            self.desktop
                .runTeamFromMcp(&workspace, tools, call.args, policy, call.cancel)
                .await
        } else {
            self.desktop
                .runAgentFromMcp(&workspace, call.args, call.cancel)
                .await
        }
        .map_err(|e| e.to_string())?;
        Ok(redactSecrets(&result))
    }
}
