//! 依赖当前回合的服务：`question`、`canvas`、`skills`、`assets`。
//! 每次已授权的工具调用单独构造，权限只来自本回合实际打开的通道与工作区；
//! 其余服务交给进程级实现。后台调用没有 `CallScope`，这四个服务对它们不可用。
use super::{
    assets::{self, WorkspaceAccess},
    builder, canvas,
    common::{arguments, badRequest, forbidden, upstream},
    question,
    schema::{Shape, optional, parse, required, text, trimmed},
    skills::{Scope, SkillCall, SkillService},
};
use crate::{
    approval::{Asker, CapabilityConfirmer},
    bridge::PageInteractions,
    interactions::{CommittedAnswer, pageCallTimeout},
    plugins::PluginRuntime,
};
use coda_contracts::{HostFailure, HostServiceInput, HostServiceInputService};
use coda_host::{BoxFuture, ServiceBridge, ServiceContext};
use coda_kernel::embedded::CancellationToken;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use std::{path::PathBuf, sync::Arc};

/// 本次已授权的工具调用。只能由执行器从 `ApprovedCall` 构造。
#[derive(Clone)]
pub(crate) struct CallScope {
    pub toolCallId: String,
    pub toolName: String,
    pub params: Value,
    pub pages: Arc<PageInteractions>,
    pub workspace: Option<PathBuf>,
    pub leaseClient: Option<String>,
    pub workspaceAccess: Option<WorkspaceAccess>,
    pub isOwner: bool,
    pub restricted: bool,
    pub capabilityConfirmer: CapabilityConfirmer,
    pub runtime: Arc<PluginRuntime>,
    pub cancel: CancellationToken,
    /// 只有发行身份的内置 askUser 才能把主人的回答记作本轮原话。
    pub ownerAsk: bool,
    pub proofs: Arc<Mutex<Vec<CommittedAnswer>>>,
}

pub(crate) struct TurnService {
    pub scope: CallScope,
    pub dataRoot: PathBuf,
    pub skills: Arc<SkillService>,
    pub fallback: Arc<dyn ServiceBridge>,
}

impl TurnService {
    async fn ask(
        &self,
        args: Map<String, Value>,
        cancel: &CancellationToken,
    ) -> Result<Value, HostFailure> {
        let pages = &self.scope.pages;
        let request = || question::arguments(args.clone()).map_err(badRequest);
        let id = &self.scope.toolCallId;
        if let Some(single) = &pages.singleQuestion {
            return single.ask(id, request()?, cancel).await.map_err(upstream);
        }
        let Some(channel) = &pages.question else {
            return Err(forbidden("当前宿主回合未开放提问服务"));
        };
        if self.scope.ownerAsk {
            let (answer, proof) = channel
                .askOwner(id, request()?, cancel)
                .await
                .map_err(upstream)?;
            if let Some(proof) = proof {
                self.scope.proofs.lock().push(proof);
            }
            return Ok(answer);
        }
        // 其他插件只取回答正文，不获得主人意图凭据。
        channel.ask(id, request()?, cancel).await.map_err(upstream)
    }

    async fn canvas(
        &self,
        action: &str,
        args: Map<String, Value>,
        cancel: &CancellationToken,
    ) -> Result<Value, HostFailure> {
        if !self.scope.pages.hasCanvas() {
            return Err(forbidden("当前宿主回合未开放工作台服务"));
        }
        // 审查看到的是工具名和参数，页面执行的操作必须与之一致。
        if action != self.scope.toolName || self.scope.params.as_object() != Some(&args) {
            return Err(forbidden("画布操作与许可不一致"));
        }
        let parsed = canvas::arguments(action, args)
            .ok_or_else(|| forbidden("未知的工作台操作"))?
            .map_err(badRequest)?;
        if let Some(channel) = &self.scope.pages.canvas {
            let fields = Map::from_iter([
                ("name".to_owned(), json!(action)),
                ("args".to_owned(), parsed),
            ]);
            return channel
                .call(fields, Some(pageCallTimeout), cancel)
                .await
                .map_err(upstream);
        }
        if let Some(caller) = &self.scope.pages.canvasCaller {
            return caller
                .call(action, parsed, Some(pageCallTimeout), cancel)
                .await
                .map_err(upstream);
        }
        Err(forbidden("当前宿主回合未开放工作台服务"))
    }

    async fn skills(
        &self,
        action: &str,
        args: Map<String, Value>,
        cancel: CancellationToken,
    ) -> Result<Value, HostFailure> {
        let Some(workspace) = self.scope.workspace.clone() else {
            return Err(forbidden("当前宿主回合未开放技能服务"));
        };
        let location = || {
            vec![
                required("name", trimmed(1, 128)),
                optional("scope", Shape::Choice(&["workspace", "global"])),
                optional("path", text(1, 4096)),
            ]
        };
        let fields = match action {
            "list" => vec![optional("scope", Shape::Choice(&["workspace", "global"]))],
            "read" => location(),
            _ => {
                let mut fields = location();
                fields.push(required("content", text(0, 200_000)));
                fields
            }
        };
        let parsed = parse(fields, args).map_err(badRequest)?;
        let scope = parsed.get("scope").and_then(Scope::parse);
        let field = |key: &str| parsed.get(key).and_then(Value::as_str).map(str::to_owned);
        let (name, path, content) = (field("name"), field("path"), field("content"));
        let (service, action) = (self.skills.clone(), action.to_owned());
        let lease = self.scope.leaseClient.clone();
        tokio::task::spawn_blocking(move || {
            if cancel.is_cancelled() {
                return Err(upstream("技能服务已取消"));
            }
            let call = SkillCall {
                workspace: &workspace,
                leaseClient: lease.as_deref(),
            };
            let name = name.unwrap_or_default();
            match action.as_str() {
                "list" => Ok(service.list(&call, scope)),
                "read" => service.read(&call, &name, scope, path.as_deref()),
                other => {
                    if cancel.is_cancelled() {
                        return Err(upstream("技能服务已取消"));
                    }
                    service.write(
                        &call,
                        &name,
                        scope,
                        path.as_deref(),
                        &content.unwrap_or_default(),
                        other == "create",
                    )
                }
            }
        })
        .await
        .map_err(|_| upstream("技能服务被中断"))?
    }

    async fn assets(
        &self,
        action: &str,
        args: Map<String, Value>,
        cancel: CancellationToken,
    ) -> Result<Value, HostFailure> {
        if self.scope.restricted {
            return Err(forbidden("受限回合未开放全局资产服务"));
        }
        let Some(workspace) = self.scope.workspaceAccess.clone() else {
            return Err(forbidden("当前宿主回合未开放全局资产服务"));
        };
        let dataRoot = self.dataRoot.clone();
        let action = action.to_owned();
        tokio::task::spawn_blocking(move || {
            assets::execute(&dataRoot, &workspace, &action, args, &cancel)
        })
        .await
        .map_err(|_| upstream("全局资产服务被中断"))?
    }

    pub(crate) async fn callWithCancel(
        &self,
        context: &ServiceContext,
        input: HostServiceInput,
        cancel: CancellationToken,
    ) -> Result<Value, HostFailure> {
        match input.service {
            HostServiceInputService::Question => self.ask(arguments(input), &cancel).await,
            HostServiceInputService::Canvas => {
                let action = input.action.as_str().to_owned();
                self.canvas(&action, arguments(input), &cancel).await
            }
            HostServiceInputService::Skills => {
                let action = input.action.as_str().to_owned();
                self.skills(&action, arguments(input), cancel).await
            }
            HostServiceInputService::Assets => {
                let action = input.action.as_str().to_owned();
                self.assets(&action, arguments(input), cancel).await
            }
            HostServiceInputService::PluginBuilder => {
                let action = input.action.as_str().to_owned();
                let mut scoped = self.scope.clone();
                scoped.cancel = cancel;
                builder::execute(&scoped, &action, arguments(input)).await
            }
            _ => self.fallback.call(context, input).await,
        }
    }
}

impl ServiceBridge for TurnService {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        let cancel = self.scope.cancel.clone();
        Box::pin(async move { self.callWithCancel(context, input, cancel).await })
    }
}
