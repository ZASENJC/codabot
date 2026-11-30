use super::*;
use crate::{
    approval::{ToolCall, boundIntentText},
    policy::TrustedReviewContext,
};
use coda_kernel::embedded::Model;
use tokio::sync::Mutex;
pub(super) struct Active {
    snapshot: ToolSnapshot,
    bridge: Option<Arc<BoundContext>>,
}
/// N2-A：原生宿主接管的插件。每次授权与展开都核对实例仍是同一代。
pub(super) struct NativeGate {
    pub runtime: Arc<PluginRuntime>,
    pub plugins: BTreeMap<String, (String, u64)>,
}
pub(super) struct Live {
    probe: discovery::Discovery,
    run: Mutex<Option<RunTools>>,
    catalog: ToolCatalog,
    executors: Executors,
    claims: Claims,
    file: Option<String>,
    cwd: PathBuf,
    home: PathBuf,
    model: Arc<BoundModel>,
    policy: Arc<BotPolicy>,
    plugins: BTreeMap<String, String>,
    native: Option<NativeGate>,
    delegation: Option<Arc<Delegation>>,
    allowed: Option<Vec<String>>,
    metadata: BTreeMap<String, Value>,
    pageControl: Option<Arc<PageControl>>,
    checkWorkbench: Option<Arc<dyn Fn() -> Result<Workbench> + Send + Sync>>,
    pub active: RwLock<Option<Active>>,
    pub approval: OnceLock<Weak<TurnApproval>>,
    pub handles: OnceLock<crate::driver::WeakDriverHandles>,
}
impl Live {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        probe: discovery::Discovery,
        run: Option<RunTools>,
        catalog: ToolCatalog,
        executors: Executors,
        claims: Claims,
        file: Option<String>,
        cwd: PathBuf,
        home: PathBuf,
        model: Arc<BoundModel>,
        policy: Arc<BotPolicy>,
        plugins: BTreeMap<String, String>,
        native: Option<NativeGate>,
        delegation: Option<Arc<Delegation>>,
        allowed: Option<Vec<String>>,
        metadata: BTreeMap<String, Value>,
        pageControl: Option<Arc<PageControl>>,
        checkWorkbench: Option<Arc<dyn Fn() -> Result<Workbench> + Send + Sync>>,
    ) -> Self {
        Self {
            probe,
            run: Mutex::new(run),
            catalog,
            executors,
            claims,
            file,
            cwd,
            home,
            model,
            policy,
            plugins,
            native,
            delegation,
            allowed,
            metadata,
            pageControl,
            checkWorkbench,
            active: RwLock::new(None),
            approval: OnceLock::new(),
            handles: OnceLock::new(),
        }
    }
    pub async fn bind(
        self: &Arc<Self>,
        snapshot: &ToolSnapshot,
        candidates: Option<Candidates>,
        cancel: &CancellationToken,
    ) -> Result<(Arc<DriverTools>, Active)> {
        let bridge = match candidates {
            Some(c) => Some(Arc::new(c.select(snapshot, cancel).await?)),
            None => None,
        };
        let mut tools = DriverTools::new(snapshot.revision);
        let delegated = self.delegation.as_ref().map(|d| {
            let names = d
                .descriptors()
                .into_iter()
                .filter_map(|v| v["name"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            (
                names,
                Arc::new(d.withTools(snapshot.tools.iter().map(|t| t.name().into()).collect())),
            )
        });
        for reg in &snapshot.tools {
            let exec: Arc<dyn ApprovedExecutor> = if reg.source == Source::LoadTools {
                Arc::new(GroupExecutor(Arc::downgrade(self)))
            } else if let Some((_, d)) = delegated.as_ref().filter(|(names, _)| {
                matches!(reg.source, Source::Team | Source::Host)
                    && names.iter().any(|name| name == reg.name())
            }) {
                d.clone()
            } else if let Some(exec) = self.executors.get(reg.name()) {
                exec.clone()
            } else {
                let b = bridge.as_ref().context("该工具没有执行器")?;
                ensure!(
                    b.tools()
                        .iter()
                        .any(|t| t.descriptor.name == reg.descriptor.name),
                    "工具未绑定到当前上下文"
                );
                let bridgeExec: Arc<dyn ApprovedExecutor> = Arc::new(BridgeExecutor {
                    context: b.clone(),
                    deadline: Duration::from_secs(600),
                });
                if reg.name() == "appOperation"
                    && let Some(pageControl) = &self.pageControl
                {
                    Arc::new(AppOperationBridgeExecutor {
                        inner: bridgeExec,
                        pageControl: pageControl.clone(),
                    })
                } else {
                    bridgeExec
                }
            };
            let mut descriptor = serde_json::to_value(&reg.descriptor)?;
            if let Some(raw) = self.metadata.get(reg.name()) {
                for key in ["label", "executionMode"] {
                    if let Some(v) = raw.get(key) {
                        descriptor[key] = v.clone();
                    }
                }
            }
            tools.insert(descriptor, exec)?;
        }
        Ok((
            Arc::new(tools),
            Active {
                snapshot: snapshot.clone(),
                bridge,
            },
        ))
    }
    fn revision(&self, target: &RunTarget, name: &str) -> Result<u64> {
        ensure!(*target == self.probe.target, "工具不属于当前运行");
        ensure!(
            self.claims == self.probe.roots.claims(self.file.as_deref())?,
            "Bot 绑定已变更"
        );
        let (rev, source, bridge) = {
            let guard = self.active.read();
            let active = guard.as_ref().context("当前工具目录不可用")?;
            let item = active
                .snapshot
                .tools
                .iter()
                .find(|r| r.name() == name)
                .context("工具未激活")?;
            (
                active.snapshot.revision,
                item.source.clone(),
                active.bridge.clone(),
            )
        };
        if let Source::Plugin(ref id) = source
            && let Some((gate, (instance, generation))) = self
                .native
                .as_ref()
                .and_then(|gate| gate.plugins.get(id).map(|entry| (gate, entry)))
        {
            gate.runtime
                .verify(instance, *generation)
                .map_err(anyhow::Error::msg)?;
            if id == "workspace" && matches!(name, "write" | "edit" | "downloadImage") {
                ensure!(
                    self.probe.roots.mode(&self.probe.roots.conf()?)? == WorkspaceMode::ReadWrite,
                    "工作区已只读"
                );
            }
        } else if let Source::Plugin(ref id) = source {
            let (digest, builtin) = self.probe.roots.plugin(id)?.context("插件已停用")?;
            if let Some(expected) = self.plugins.get(id) {
                ensure!(&digest == expected, "插件已替换");
            }
            if matches!(
                self.catalog.plugins.get(id),
                Some(PluginState::Ready { builtin: true, .. })
            ) {
                ensure!(builtin, "内置工具发行身份已变更");
            }
            if id == "workspace" && matches!(name, "write" | "edit" | "downloadImage") {
                ensure!(
                    self.probe.roots.mode(&self.probe.roots.conf()?)? == WorkspaceMode::ReadWrite,
                    "工作区已只读"
                );
            }
        }
        if name == "memory" {
            ensure!(
                self.probe
                    .roots
                    .conf()?
                    .pointer("/settings/personalization/memoryEnabled")
                    != Some(&Value::Bool(false)),
                "记忆已停用"
            );
        }
        if let Some(check) = &self.checkWorkbench
            && !self.executors.contains_key(name)
        {
            if name == "openInHarness" {
                ensure!(check()? == Workbench::Enabled, "工作台已关闭或尚未下载");
            } else if matches!(
                name,
                "listProjects"
                    | "workbench"
                    | "switchPanel"
                    | "getDocument"
                    | "openDocument"
                    | "writeDocument"
            ) {
                ensure!(check()? != Workbench::Missing, "工作台尚未下载或已删除");
            }
        }
        if let Some(b) = bridge
            && b.tools().iter().any(|t| t.descriptor.name.as_str() == name)
        {
            ensure!(
                self.probe
                    .bridge
                    .current()
                    .is_some_and(|g| g.id() == b.generation()),
                "工具桥已更换"
            );
            let review = self
                .probe
                .roots
                .review(&self.home, &self.cwd, self.file.is_some())?;
            ensure!(
                self.probe.binding["protectedPaths"] == json!(review.protectedPluginPaths),
                "工具桥保护路径已变更"
            );
        }
        Ok(rev)
    }
    async fn expand(
        self: &Arc<Self>,
        names: &[String],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>> {
        let handles = self
            .handles
            .get()
            .and_then(|h| h.upgrade())
            .context("运行尚未就绪")?;
        let mut guard = self.run.lock().await;
        let run = guard.as_mut().context("此入口不支持展开工具")?;
        let mut persist = false;
        let before = run.current()?.revision;
        run.setTools(
            &self.probe.target,
            &self.catalog,
            ToolChange::Expand(names),
            &self.policy,
            Cancellation::new(),
            |_, _, save| {
                persist = save;
                Ok(())
            },
        )?;
        let mut next = run.current()?.clone();
        filterAllowed(&mut next, self.allowed.as_deref());
        if before == next.revision {
            return Ok(next.loaded);
        }
        // setTools 已推进 C 的状态；后续发现或落盘失败时必须撤回旧许可。
        *self.active.write() = None;
        let discovered = self.probe.get(cancel).await?;
        ensure!(
            self.plugins == discovered.plugins
                && self
                    .native
                    .as_ref()
                    .is_none_or(|gate| gate.plugins == discovered.gates()),
            "已安装的工具在展开期间变更"
        );
        let (tools, active) = self.bind(&next, discovered.candidates, cancel).await?;
        handles.replaceToolsWith(&self.probe.target.runId,tools,||{ensure!(!cancel.is_cancelled(),"已取消");if persist{handles.history.append(json!({"type":"custom","customType":"codaToolGroups","data":{"groups":next.loaded}}))?;}*self.active.write()=Some(active);Ok(())}).await?;
        Ok(next.loaded)
    }
}
#[async_trait]
impl ApprovalHost for Live {
    fn activeRevision(&self, target: &RunTarget, name: &str) -> Option<u64> {
        self.revision(target, name).ok()
    }
    async fn reviewContext(&self) -> Result<TrustedReviewContext> {
        let mut context = self
            .probe
            .roots
            .review(&self.home, &self.cwd, self.file.is_some())?;
        if let Some((team, _)) = self.delegation.as_ref().and_then(|d| d.teamMember()) {
            context.isBuiltinTeamContext = context
                .builtinNames
                .get(&crate::policy::BuiltinKind::Agent)
                .is_some_and(|names| names.iter().any(|name| name.eq_ignore_ascii_case(team)));
        }
        Ok(context)
    }
    fn hasMediaModels(&self) -> bool {
        self.active.read().as_ref().is_some_and(|a| {
            a.snapshot.tools.iter().any(|r| {
                r.name() == "listMediaModels"
                    && r.source == Source::Plugin("mediaGeneration".into())
            })
        })
    }
    async fn mediaModels(&self, cancel: &CancellationToken) -> Result<Vec<Value>> {
        let (revision, bridge) = {
            let guard = self.active.read();
            let a = guard.as_ref().context("目录已撤回")?;
            (a.snapshot.revision, a.bridge.clone())
        };
        ensure!(self.hasMediaModels(), "本轮没有媒体目录");
        let approval = self
            .approval
            .get()
            .and_then(Weak::upgrade)
            .context("本轮审批已结束")?;
        let call = ToolCall {
            toolCallId: uuid::Uuid::new_v4().to_string(),
            name: "listMediaModels".into(),
            revision,
            label: None,
            params: json!({}),
        };
        approval.review(&call, cancel).await?;
        let result = if let Some(executor) = self.executors.get("listMediaModels") {
            executor
                .execute(approval.take(&call)?, cancel.clone(), Arc::new(|_| {}))
                .await?
        } else {
            let bridge = bridge.context("缺少媒体目录执行器")?;
            bridge
                .execute(
                    crate::bridge::Execution {
                        approved: approval.take(&call)?,
                        deadline: Duration::from_secs(30),
                        onUpdate: Arc::new(|_| {}),
                    },
                    cancel,
                )
                .await?
        };
        ensure!(result.is_error != Some(true), "媒体模型目录读取失败");
        Ok(serde_json::from_value(result.details.0)?)
    }
    async fn intentModel(
        &self,
        system: String,
        prompt: String,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let id = self.model.description().modelId.clone();
        let provider = id
            .strip_prefix("custom:")
            .and_then(|s| s.split_once(':'))
            .map(|(p, _)| p.to_owned());
        boundIntentText(
            &self.model,
            &self.probe.target,
            &Model { id, provider },
            system,
            prompt,
            cancel,
        )
        .await
    }
}
pub(super) struct GroupExecutor(Weak<Live>);
#[async_trait]
impl ApprovedExecutor for GroupExecutor {
    async fn execute(
        &self,
        approved: ApprovedCall,
        cancel: CancellationToken,
        _: UpdateSink,
    ) -> Result<KernelToolResult> {
        approved.checkActive()?;
        let groups: Vec<String> = serde_json::from_value(approved.params()["groups"].clone())?;
        let loaded = self
            .0
            .upgrade()
            .context("运行已结束")?
            .expand(&groups, &cancel)
            .await?;
        Ok(approved.finish(crate::driver::toolResult(json!({"content":[{"type":"text","text":format!("已展开：{}",loaded.join("、"))}],"details":{"groups":loaded}}))?,false))
    }
}
