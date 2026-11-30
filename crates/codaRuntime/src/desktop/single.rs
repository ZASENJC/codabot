use super::*;
use crate::{
    approval::{ApprovedCall, Asker},
    bridge::{PageInteractions, UpdateSink},
    context::projection::{ProjectionHost, ProjectionOptions},
    driver::{ApprovedExecutor, DriverHistory, DriverHost, toolResult},
    files::FileGrant,
    management::single::{SingleBinding, TemporaryDriver, TemporarySession},
    policy::BotPolicy,
    tools::{RunTarget, SingleReference},
    turn::single::*,
};
use coda_contracts::{KernelToolResult, ToolDescriptor};
use std::{collections::BTreeMap, num::NonZeroU16};
use tokio_util::sync::CancellationToken;

fn public(error: anyhow::Error) -> SingleError {
    if let Some(p) = error.downcast_ref::<coda_plugin_host::PluginError>()
        && (400..500).contains(&p.status)
    {
        return SingleError::new(
            StatusCode::from_u16(p.status as u16).unwrap_or(StatusCode::BAD_REQUEST),
            &p.message,
        );
    }
    let e = turnError(error);
    SingleError::new(e.status, e.message)
}
fn invalid(message: &str) -> SingleError {
    SingleError::new(StatusCode::BAD_REQUEST, message)
}
pub(crate) struct ProbeQuestion;
#[async_trait]
impl Asker for ProbeQuestion {
    async fn ask(&self, _: &str, _: Value, _: &CancellationToken) -> Result<Value, String> {
        Err("工具声明阶段不能执行提问".into())
    }
}
struct Page(SingleRun);
#[async_trait]
impl Asker for Page {
    async fn ask(
        &self,
        id: &str,
        request: Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        tokio::select! {_=cancel.cancelled()=>Err("提问已取消".into()),result=self.0.question(id,request)=>result.map_err(|e|e.message)}
    }
}
#[async_trait]
impl ApprovedExecutor for Page {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        update: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let response = tokio::select! {_=cancel.cancelled()=>anyhow::bail!("工具调用已取消"),result=self.0.clientTool(approved.toolCallId(),approved.name(),approved.params().clone(),|value|{let parsed=toolResult(value);async {let part=parsed.map_err(|_|invalid("工具返回了无效的进度数据"))?;update(part);Ok(())}})=>result};
        let value = match response {
            Ok(value) => value,
            Err(error) => json!({"isError":true,"content":[{"type":"text","text":error.message}]}),
        };
        Ok(approved.finish(toolResult(value)?, false))
    }
}
struct Projection {
    files: ScopedFiles,
    vision: bool,
}
struct Files {
    files: ScopedFiles,
    history: DriverHistory,
}
impl ProjectionHost for Files {
    fn files(&self) -> &ScopedFiles {
        &self.files
    }
    fn appendCustom(&mut self, kind: &str, data: Value) -> Result<()> {
        self.history
            .append(json!({"type":"custom","customType":kind,"data":data}))
            .map(|_| ())
    }
    fn snapshotImage(
        &mut self,
        id: &str,
        path: &str,
        mime: &str,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        ensure!(!cancel.is_cancelled(), "运行已取消");
        inputs::snapshotImage(&self.files, id, path, mime)
    }
    fn nextProgressNote(&mut self, _: usize, _: bool, _: i64) -> Result<Option<String>> {
        Ok(None)
    }
}
#[async_trait]
impl DriverHost for Projection {
    async fn emit(&self, _: Value) -> Result<()> {
        anyhow::bail!("临时对话缺少输出通道")
    }
    fn projection(
        &self,
        history: DriverHistory,
    ) -> Result<(ProjectionOptions, Box<dyn ProjectionHost + Send + '_>)> {
        Ok((
            ProjectionOptions {
                vision: self.vision,
                prune: false,
                progress: false,
                nowMs: chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now())
                    .timestamp_millis(),
            },
            Box::new(Files {
                files: self.files.clone(),
                history,
            }),
        ))
    }
}
#[async_trait]
impl TemporaryDriver for DesktopHost {
    async fn resolveWorkspace(&self, context: &RequestContext, dir: &str) -> SingleResult<PathBuf> {
        DesktopHost::resolveWorkspace(self, context, dir)
            .map_err(|e| SingleError::new(e.status, e.message))
    }
    async fn prepare(
        &self,
        _: &RequestContext,
        s: &TemporarySession,
        cancel: &CancellationToken,
    ) -> SingleResult<Vec<ToolDescriptor>> {
        let policy = Arc::new(BotPolicy::start().map_err(|e| public(e.into()))?);
        catalog::singleDescriptors(
            catalog::SingleProbe {
                data: self.data.clone(),
                bots: self.bots.clone(),
                bundleTools: self.bundleTools.clone(),
                protectedRoots: self.protectedRoots.clone(),
                bridge: self.bridge.clone(),
                profile: s.profile.clone(),
                policy,
                workspace: s.cwd.clone(),
                target: RunTarget {
                    sessionId: s.historyId.clone(),
                    runId: s.id.to_string(),
                },
                plugins: self.plugins.clone(),
            },
            &s.references,
            cancel,
        )
        .await
        .map_err(public)
    }
    async fn bind(
        &self,
        context: &RequestContext,
        s: &TemporarySession,
        prompt: &SinglePrompt,
        run: &SingleRun,
        expected: &[ToolDescriptor],
    ) -> SingleResult<SingleBinding> {
        let cancel = run.cancellation();
        if s.workspaceAvailable
            && DesktopHost::resolveWorkspace(
                self,
                context,
                s.cwd.to_str().ok_or_else(|| invalid("无效的工作目录"))?,
            )
            .map_err(|e| SingleError::new(e.status, e.message))?
                != s.cwd
        {
            return Err(invalid("工作目录已变化"));
        }
        let lease = Leases::open(&s.cwd, self.client(context)).map_err(|e| public(e.into()))?;
        Leases::assertWrite(&s.cwd, Some(self.client(context))).map_err(|e| public(e.into()))?;
        lease.claim().map_err(|e| public(e.into()))?;
        let files = lease.scope("").map_err(|e| public(e.into()))?;
        let model = self
            .bindModel(
                context,
                &s.cwd,
                &prompt.modelId,
                (!s.workspaceAvailable).then_some(s.historyId.as_str()),
                &cancel,
            )
            .await
            .map_err(public)?;
        if prompt.thinkingLevel.as_ref().is_some_and(|level| {
            !model
                .description()
                .reasoningLevels
                .iter()
                .any(|item| item.to_string() == *level)
        }) {
            return Err(invalid("所选模型不支持这一档思考强度，请重新选择"));
        }
        let policy = Arc::new(BotPolicy::start().map_err(|e| public(e.into()))?);
        let page = Arc::new(Page(run.clone()));
        let accountScope = if self.plugins.is_some() {
            crate::plugins::currentAccountScope(self.account().map(Arc::as_ref)).await
        } else {
            None
        };
        let input = catalog::CatalogInput {
            data: self.data.clone(),
            bots: self.bots.clone(),
            file: None,
            bundleTools: self.bundleTools.clone(),
            protectedRoots: self.protectedRoots.clone(),
            openDocuments: self.openDocuments(),
            bridge: self.bridge.clone(),
            profile: s.profile.clone(),
            target: RunTarget {
                sessionId: s.historyId.clone(),
                runId: prompt.runId.to_string(),
            },
            fileGrant: FileGrant {
                workspace: s.cwd.clone(),
                clientId: self.client(context).into(),
                botStoreId: None,
                boundWorkspace: None,
                globalSkills: None,
                userHome: std::env::home_dir(),
                restricted: false,
            },
            memory: None,
            model: model.clone(),
            policy,
            pages: Arc::new(PageInteractions {
                singleQuestion: Some(page.clone()),
                ..Default::default()
            }),
            canvas: None,
            connectionId: None,
            ownerWords: vec![],
            loadedGroups: vec![],
            delegation: None,
            mcp: None,
            allowedTools: None,
            collab: None,
            plugins: self.plugins.clone(),
            pageControl: None,
            resolveDirectory: None,
            checkWorkbench: None,
            pinnedWorkPage: None,
            accountScope,
            host: None,
            source: context.source.clone(),
            lease: context.lease.clone(),
        };
        let clients = s
            .declarations
            .iter()
            .filter_map(|v| {
                Some((
                    v["name"].as_str()?.to_owned(),
                    (v.clone(), page.clone() as Arc<dyn ApprovedExecutor>),
                ))
            })
            .collect::<BTreeMap<_, _>>();
        // 旧插件均可能经 ToolContext 使用浏览器，归属登记覆盖所有经桥执行的插件；
        // N2-E 桌面原生插件宿主接管后由 NativeBrowserBridge 直接按 ownerSessionId 回收，不再经 Bun 桥登记。
        let usesBridge = self.plugins.is_none()
            && s.references
                .iter()
                .any(|r| matches!(r, SingleReference::Plugin { plugin, .. } if plugin != "workspace"));
        let generation = if usesBridge {
            let generation = self.bridge.current().ok_or_else(|| {
                SingleError::new(StatusCode::SERVICE_UNAVAILABLE, "临时浏览器服务不可用")
            })?;
            let source = match &context.source {
                RequestSource::Local => "local".into(),
                RequestSource::Relay(s) => format!("relay:{s}"),
                RequestSource::Paired(_) => {
                    return Err(SingleError::new(
                        StatusCode::FORBIDDEN,
                        "共享连接不能访问本机管理接口",
                    ));
                }
            };
            *s.browserGeneration.lock() = Some(generation.id().to_owned());
            generation.temporaryOwner(s.id,json!({"action":"open","sessionId":s.id,"directory":s.cwd,"historyId":s.historyId,"source":source,"lease":context.lease,"localOwner":context.localOwner}),&cancel).await.map_err(|e|public(e.into()))?;
            Some(generation)
        } else {
            None
        };
        let opened = catalog::single(input, &s.references, clients, Some(page), &cancel)
            .await
            .map_err(public)?;
        if generation.is_some_and(|g| !self.bridge.current().is_some_and(|c| Arc::ptr_eq(&g, &c))) {
            return Err(SingleError::new(
                StatusCode::CONFLICT,
                "浏览器连接已变化，请重新发送",
            ));
        }
        let descriptors:Vec<Value>=opened.descriptors.iter().map(|d|json!({"name":d["name"],"description":d["description"],"parameters":d["parameters"]})).collect();
        if serde_json::to_value(expected).map_err(|e| public(e.into()))?
            != Value::Array(descriptors)
        {
            return Err(SingleError::new(
                StatusCode::CONFLICT,
                "已选工具发生变化，请重新打开临时对话",
            ));
        }
        Ok(SingleBinding {
            host: Arc::new(Projection {
                files,
                vision: model.description().vision,
            }),
            model,
            approval: opened.approval,
            tools: opened.tools,
            maxRequests: NonZeroU16::new(64).expect("positive request limit"),
        })
    }
    async fn close(&self, s: &TemporarySession) -> SingleResult<()> {
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        if let Some(browser) = self.browser.get() {
            let workspaceId = s
                .workspaceAvailable
                .then(|| s.cwd.to_string_lossy().into_owned());
            browser
                .closeOwner(&crate::executors::browser::BrowserOwner {
                    workspaceId,
                    ownerSessionId: s.historyId.clone(),
                })
                .await;
        }
        let owner = s.browserGeneration.lock().clone();
        if let Some(owner) = owner
            && let Some(g) = self.bridge.current().filter(|g| g.id() == owner)
        {
            g.temporaryOwner(
                s.id,
                json!({"action":"close","sessionId":s.id}),
                &CancellationToken::new(),
            )
            .await
            .map_err(|e| public(e.into()))?;
        }
        Ok(())
    }
}
