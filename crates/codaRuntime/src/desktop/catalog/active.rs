use super::*;
use crate::{
    approval::{ToolCall, boundIntentText},
    policy::TrustedReviewContext,
};
use coda_kernel::embedded::Model;
use tokio::sync::Mutex;
pub(super) struct Active {
    snapshot: ToolSnapshot,
}
/// N2-A：原生宿主接管的插件。每次授权与展开都核对实例仍是同一代。
pub(super) struct NativeGate {
    pub runtime: Arc<PluginRuntime>,
    pub plugins: BTreeMap<String, (String, u64)>,
}
pub(super) struct Live {
    probe: discovery::Discovery,
    target: RunTarget,
    run: Mutex<Option<RunTools>>,
    registered: RegisteredTools,
    claims: Claims,
    file: Option<String>,
    cwd: PathBuf,
    home: PathBuf,
    model: Option<Arc<BoundModel>>,
    policy: Arc<BotPolicy>,
    native: Option<NativeGate>,
    delegation: Option<Arc<Delegation>>,
    allowed: Option<Vec<String>>,
    checkWorkbench: Option<Arc<dyn Fn() -> Result<Workbench> + Send + Sync>>,
    #[cfg_attr(not(feature = "science"), allow(dead_code))]
    checkScience: Option<Arc<dyn Fn() -> Result<ScienceState> + Send + Sync>>,
    pub active: RwLock<Option<Active>>,
    pub approval: OnceLock<Weak<TurnApproval>>,
    /// 同步工作区信任门的数据面（装配了 Harness 中枢的桌面回合才有）。
    pub syncGate: OnceLock<Arc<dyn crate::approval::SyncGate>>,
    pub handles: OnceLock<crate::driver::WeakDriverHandles>,
    /// App 里主人的对话可以改 settings.json（`Profile::editsSettings`）。
    settingsEditable: bool,
}
impl Live {
    pub(super) async fn open(
        input: CatalogInput,
        workspace: Workspace,
        probe: discovery::Discovery,
        tools: RegisteredTools,
        selected: selection::SelectedTools,
        gates: BTreeMap<String, (String, u64)>,
    ) -> Result<OpenedCatalog> {
        // 只保留运行时重查所需的回调和句柄，初次装配的完整上下文到此为止。
        let live = Arc::new(Self {
            probe,
            target: input.target.clone(),
            run: Mutex::new(selected.run),
            registered: tools,
            claims: workspace.claims,
            cwd: workspace.cwd,
            home: workspace.home,
            file: input.file,
            model: input.model,
            policy: input.policy.clone(),
            native: input.scope.plugins.map(|runtime| NativeGate {
                runtime,
                plugins: gates,
            }),
            delegation: input.delegation,
            allowed: input.allowedTools,
            checkWorkbench: input
                .scope
                .access
                .as_ref()
                .map(|access| access.checkWorkbench.clone()),
            checkScience: input
                .scope
                .access
                .as_ref()
                .map(|access| access.checkScience.clone()),
            settingsEditable: input.profile.editsSettings(),
            active: RwLock::new(None),
            approval: OnceLock::new(),
            syncGate: OnceLock::new(),
            handles: OnceLock::new(),
        });
        let (tools, active) = live.bind(&selected.snapshot).await?;
        *live.active.write() = Some(active);
        let approval = Arc::new(TurnApproval::new(ApprovalOptions {
            target: input.target,
            host: live.clone(),
            policy: input.policy,
            question: selected.asker,
            standing: input.standing,
            ownerWords: input.ownerWords,
            profile: input.profile,
            initialGuard: input.initialGuard,
        }));
        live.approval.set(Arc::downgrade(&approval)).ok();
        #[cfg(feature = "harness")]
        if let Some(access) = input.scope.access {
            live.syncGate
                .set(crate::desktop::syncGate::syncGateFor(
                    access.host.as_ref().clone(),
                ))
                .ok();
        }
        Ok(OpenedCatalog {
            tools,
            approval,
            live,
            goal: input.goal,
        })
    }

    pub async fn bind(
        self: &Arc<Self>,
        snapshot: &ToolSnapshot,
    ) -> Result<(Arc<DriverTools>, Active)> {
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
            let binding = self.registered.bindings.get(reg.name());
            let exec: Arc<dyn ApprovedExecutor> = if reg.source == Source::LoadTools {
                Arc::new(GroupExecutor(Arc::downgrade(self)))
            } else if let Some((_, d)) = delegated.as_ref().filter(|(names, _)| {
                matches!(reg.source, Source::Team | Source::Host)
                    && names.iter().any(|name| name == reg.name())
            }) {
                d.clone()
            } else {
                binding.context("该工具没有原生执行器")?.executor.clone()
            };
            let mut descriptor = serde_json::to_value(&reg.descriptor)?;
            if let Some(binding) = binding {
                if let Some(label) = &binding.label {
                    descriptor["label"] = label.clone();
                }
                if let Some(mode) = &binding.executionMode {
                    descriptor["executionMode"] = mode.clone();
                }
            }
            // 原生文件工具与后备执行器共用 files 登记。描述符中的 executionMode 不授予并发资格。
            let trustedFiles = matches!(&reg.source, Source::Plugin(id) if id == "files")
                && matches!(
                    self.registered.catalog.plugins.get("files"),
                    Some(PluginState::Ready { builtin: true, .. })
                );
            tools.insertBound(descriptor, exec, trustedFiles)?;
        }
        Ok((
            Arc::new(tools),
            Active {
                snapshot: snapshot.clone(),
            },
        ))
    }
    fn verifyPlugin(&self, id: &str) -> Result<()> {
        let roots = &self.probe.roots;
        if crate::builtinTools::BuiltinToolRegistry::contains(id) {
            ensure!(
                crate::builtinTools::isEnabled(&roots.data, id),
                "插件已停用"
            );
        } else if let Some(gate) = &self.native
            && let Some((instance, generation)) = gate.plugins.get(id)
        {
            gate.runtime
                .verify(instance, *generation)
                .map_err(anyhow::Error::msg)?;
        } else {
            let (_, builtin) = roots.plugin(id)?.context("插件已停用")?;
            if matches!(
                self.registered.catalog.plugins.get(id),
                Some(PluginState::Ready { builtin: true, .. })
            ) {
                ensure!(builtin, "内置工具发行身份已变更");
            }
        }
        Ok(())
    }

    fn revision(&self, target: &RunTarget, name: &str) -> Result<u64> {
        ensure!(*target == self.target, "工具不属于当前运行");
        ensure!(
            self.claims == self.probe.roots.claims(self.file.as_deref())?,
            "Bot 绑定已变更"
        );
        let (rev, source) = {
            let guard = self.active.read();
            let active = guard.as_ref().context("当前工具目录不可用")?;
            let item = active
                .snapshot
                .tools
                .iter()
                .find(|r| r.name() == name)
                .context("工具未激活")?;
            (active.snapshot.revision, item.source.clone())
        };
        if let Source::Plugin(id) = &source {
            self.verifyPlugin(id)?;
            if id == "files" && matches!(name, "write" | "edit" | "downloadImage") {
                let roots = &self.probe.roots;
                ensure!(
                    roots.mode(&roots.conf()?)? == WorkspaceMode::ReadWrite,
                    "工作区已只读"
                );
            }
        }
        if matches!(&source, Source::Plugin(id) if id == "workspace")
            && let Some(check) = &self.checkWorkbench
        {
            let wb = check()?;
            if name == "openInWorkspace" {
                ensure!(
                    wb == Workbench::Enabled,
                    "Coda for Work 界面已关闭或尚未下载"
                );
            } else {
                ensure!(wb != Workbench::Missing, "Coda for Work 尚未下载或已删除");
            }
        }
        if name == "memory" {
            ensure!(
                crate::memory::parseSettingsConfig(&self.probe.roots.conf()?).enabled,
                "记忆已停用"
            );
        }
        if let Some(check) = &self.checkWorkbench
            && !self.registered.bindings.contains_key(name)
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
        #[cfg(feature = "science")]
        if let Some(check) = &self.checkScience
            && crate::science::toolBridge::isScienceToolName(name)
        {
            if name == "openInScience" {
                ensure!(
                    check()? == ScienceState::Enabled,
                    "Coda for Science 已关闭或尚未下载"
                );
            } else {
                ensure!(
                    check()? != ScienceState::Missing,
                    "Coda for Science 尚未下载或已删除"
                );
            }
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
            &self.target,
            &self.registered.catalog,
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
        let conf = self.probe.roots.conf()?;
        let mode = self.probe.roots.mode(&conf)?;
        let discovered = self.probe.get(&conf, mode).await;
        ensure!(
            self.native
                .as_ref()
                .is_none_or(|gate| gate.plugins == discovered.gates()),
            "已安装的工具在展开期间变更"
        );
        let (tools, active) = self.bind(&next).await?;
        handles
            .replaceToolsWith(&self.target.runId, tools, || {
                ensure!(!cancel.is_cancelled(), "已取消");
                if persist {
                    handles.history.append(json!({
                        "type": "custom",
                        "customType": "codaToolGroups",
                        "data": { "groups": next.loaded }
                    }))?;
                }
                *self.active.write() = Some(active);
                Ok(())
            })
            .await?;
        Ok(next.loaded)
    }
}
#[async_trait]
impl ApprovalHost for Live {
    fn activeRevision(&self, target: &RunTarget, name: &str) -> Option<u64> {
        self.revision(target, name).ok()
    }
    async fn reviewContext(&self) -> Result<TrustedReviewContext> {
        let roots = &self.probe.roots;
        let mut context = roots
            .review(
                &roots.conf()?,
                &self.home,
                &self.cwd,
                self.file.is_some(),
                self.settingsEditable,
            )?
            .intoContext();
        if let Some((team, _)) = self.delegation.as_ref().and_then(|d| d.teamMember()) {
            context.isBuiltinTeamContext = context
                .builtinNames
                .get(&crate::policy::BuiltinKind::Agent)
                .is_some_and(|names| names.iter().any(|name| name.eq_ignore_ascii_case(team)));
        }
        Ok(context)
    }
    fn syncGate(&self) -> Option<Arc<dyn crate::approval::SyncGate>> {
        self.syncGate.get().cloned()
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
        let revision = {
            let guard = self.active.read();
            let a = guard.as_ref().context("目录已撤回")?;
            a.snapshot.revision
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
        let binding = self
            .registered
            .bindings
            .get("listMediaModels")
            .context("缺少媒体目录原生执行器")?;
        let result = binding
            .executor
            .execute(approval.take(&call)?, cancel.clone(), Arc::new(|_| {}))
            .await?;
        ensure!(result.is_error != Some(true), "媒体模型目录读取失败");
        Ok(serde_json::from_value(result.details.0)?)
    }
    async fn intentModel(
        &self,
        system: String,
        prompt: String,
        cancel: &CancellationToken,
    ) -> Result<String> {
        let model = self
            .model
            .as_ref()
            .context("未选择 Coda 复核模型，需由主人确认")?;
        let id = model.description().modelId.clone();
        let provider = id
            .strip_prefix("custom:")
            .and_then(|s| s.split_once(':'))
            .map(|(p, _)| p.to_owned());
        boundIntentText(
            model,
            &self.target,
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
    fn effect(&self, _: &str) -> crate::driver::ToolEffect {
        crate::driver::ToolEffect::Session
    }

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
