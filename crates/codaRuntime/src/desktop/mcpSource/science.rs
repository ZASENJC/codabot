//! 科研工具的目录选择。打开工程需要指定页面，创建工程允许目标目录尚不存在。
use super::{McpCall, NativeMcpSource};
use crate::{
    approval::redactSecrets,
    profile::ScienceState,
    registry::{
        mcpSource::{McpScope, makeMcpApprovedCall},
        mcpTarget::{McpTarget, assertWrite, matchedConnectionLease, requirePage},
        tools::resolveCanonicalDirectory,
    },
    science::toolBridge::{
        McpScienceWorkspaceOpener, ScienceContextParams, buildScienceToolContext,
        wrapScienceMcpResult,
    },
};
use coda_science::{
    error::ScienceError,
    tools::{ScienceWorkspaceOpener, ToolCatalogMode, executeScienceTool},
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Default)]
struct ScienceTarget {
    directory: Option<PathBuf>,
    client: Option<String>,
    opener: Option<Arc<dyn ScienceWorkspaceOpener>>,
}

fn argumentDirectory(args: &Value) -> Option<&str> {
    args.get("directory")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn setDirectory(args: &mut Value, dir: &Path) {
    if let Some(obj) = args.as_object_mut() {
        obj.insert("directory".into(), json!(dir.to_string_lossy()));
    }
}

fn requiresWrite(name: &str, action: Option<&str>) -> bool {
    matches!(
        (name, action),
        ("scienceKnowledge", Some("saveCard" | "importPaper"))
            | ("scienceManuscript", Some("proposeEdit" | "create"))
            | ("runScienceFigure", None | Some("run" | "rollback"))
            | ("scienceOcrWorkflow", Some("run" | "export"))
    )
}

impl ScienceTarget {
    fn workspace(name: &str, target: &McpTarget<'_>, args: &mut Value) -> Result<Self, String> {
        let (directory, client) = if let Some(raw) = argumentDirectory(args) {
            // 工具参数中的目录优先，只有页面也指向该目录时才能借用它的租约。
            let dir = resolveCanonicalDirectory(Some(raw))?;
            let connection = target.connectionAt(Some(&dir))?;
            let client = matchedConnectionLease(connection.as_ref(), &dir);
            (dir, client)
        } else {
            let ws = target.workspace()?;
            setDirectory(args, &ws.directory);
            (ws.directory, ws.leaseClient)
        };
        if requiresWrite(name, args.get("action").and_then(Value::as_str)) {
            assertWrite(&directory, client.as_deref())?;
        }
        Ok(Self {
            directory: Some(directory),
            client,
            opener: None,
        })
    }

    fn create(target: &McpTarget<'_>, args: &Value) -> Result<Self, String> {
        let connection = target.connection()?;
        let Some(raw) = argumentDirectory(args) else {
            return Ok(Self::default());
        };
        let path = Path::new(raw);
        if !path.is_absolute() {
            return Err("directory 必须是绝对路径".into());
        }
        if !path.exists() {
            return Ok(Self::default());
        }
        let directory = resolveCanonicalDirectory(Some(raw))?;
        let client = matchedConnectionLease(connection.as_ref(), &directory);
        assertWrite(&directory, client.as_deref())?;
        // 创建时只核对已有目录的租约，审批仍使用宿主数据根。
        Ok(Self {
            client,
            ..Self::default()
        })
    }

    fn feed(target: &McpTarget<'_>, args: &mut Value) -> Result<Self, String> {
        let connection = target.connection()?;
        let Some(raw) = argumentDirectory(args).or(target.directory) else {
            return Ok(Self::default());
        };
        let directory = resolveCanonicalDirectory(Some(raw))?;
        setDirectory(args, &directory);
        let client = matchedConnectionLease(connection.as_ref(), &directory);
        if args
            .get("markSeen")
            .and_then(Value::as_bool)
            .unwrap_or(true)
        {
            assertWrite(&directory, client.as_deref())?;
        }
        Ok(Self {
            directory: Some(directory),
            client,
            opener: None,
        })
    }
}

impl NativeMcpSource {
    fn scienceTarget(&self, call: &mut McpCall<'_>) -> Result<ScienceTarget, String> {
        let target = &call.target;
        let args = &mut call.args;
        match call.name {
            "openScienceProject" => {
                let conn = requirePage(target.connection()?)?;
                let dir = resolveCanonicalDirectory(argumentDirectory(args).or(target.directory))?;
                setDirectory(args, &dir);
                Ok(ScienceTarget {
                    directory: Some(dir),
                    client: None,
                    opener: Some(Arc::new(McpScienceWorkspaceOpener {
                        pageControl: self.pageControl.clone(),
                        connectionId: conn.id,
                        instanceId: conn.instanceId,
                    })),
                })
            }
            "createScienceProject" => ScienceTarget::create(target, args),
            "literatureFeed" => ScienceTarget::feed(target, args),
            "scienceKnowledge" | "scienceManuscript" | "runScienceFigure"
            | "scienceOcrWorkflow"
                if !(call.name == "scienceOcrWorkflow"
                    && args.get("action").and_then(Value::as_str) == Some("status")) =>
            {
                ScienceTarget::workspace(call.name, target, args)
            }
            _ => {
                target.connection()?;
                Ok(ScienceTarget::default())
            }
        }
    }

    pub(super) async fn science(&self, mut call: McpCall<'_>) -> Result<Value, String> {
        let (target, review, science) = {
            let roots = self.desktop.catalogRoots();
            let conf = roots.conf().map_err(|e| e.to_string())?;
            let science = self
                .desktop
                .scienceState(Some(&conf))
                .map_err(|e| e.to_string())?;
            if science == ScienceState::Missing {
                return Err("Coda for Science 模块尚未下载或已删除".into());
            }
            if call.name == "openScienceProject" && science != ScienceState::Enabled {
                return Err("Coda for Science 模块已在设置中关闭，不能打开科研工作区".into());
            }
            let target = self.scienceTarget(&mut call)?;
            let reviewDir = target.directory.as_deref().unwrap_or(&self.desktop.data);
            let review = roots
                .mcpReview(reviewDir, &conf)
                .map_err(|e| e.to_string())?;
            (target, review, science)
        };
        let policy = self.catalog.policy().map_err(|e| e.to_string())?;
        let (_approval, approved) = makeMcpApprovedCall(
            policy,
            review,
            call.runTarget(),
            call.name,
            call.args,
            McpScope::Tool(science),
            call.cancel,
        )
        .await
        .map_err(|e| e.to_string())?;
        let outbound = self.desktop.scienceOutbound().map_err(|e| e.to_string())?;
        let params = approved.params();
        let ctx = buildScienceToolContext(ScienceContextParams {
            dataRoot: self.desktop.data.clone(),
            workspace: target.directory,
            clientId: target.client,
            outbound: Some(outbound),
            model: self.desktop.model(),
            memory: Some(self.desktop.memory().as_ref()),
            localOwner: true,
            relayIdentity: None,
            visionModelId: params
                .get("visionModelId")
                .and_then(Value::as_str)
                .map(str::to_owned),
            resolveDirectory: Some(Arc::new(|raw: &str| {
                resolveCanonicalDirectory(Some(raw)).map_err(ScienceError::forbidden)
            })),
            openWorkspaceHandler: target.opener,
        })
        .await
        .map_err(|e| e.message)?;
        let result = executeScienceTool(&ctx, ToolCatalogMode::Mcp, call.name, params, call.cancel)
            .await
            .map_err(|e| e.message)?;
        wrapScienceMcpResult(redactSecrets(&result))
    }
}
