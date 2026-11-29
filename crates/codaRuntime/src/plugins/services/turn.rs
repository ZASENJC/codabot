//! 依赖当前回合页面通道的服务：`question` 与 `canvas`。
//! 每次已授权的工具调用单独构造，权限只来自本回合实际打开的通道；其余服务交给进程级实现。
use super::{canvas, question};
use crate::{approval::Asker, bridge::PageInteractions, interactions::pageCallTimeout};
use coda_contracts::{HostFailure, HostId, HostServiceInput, HostServiceInputService};
use coda_host::{BoxFuture, ServiceBridge, ServiceContext};
use coda_kernel::embedded::CancellationToken;
use serde_json::{Map, Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;

/// 与旧 `BunServiceBridge` 一致的在途上限与单次超时。
pub(crate) const maxPendingServiceCalls: usize = 64;
const serviceTimeout: Duration = Duration::from_secs(110);

/// 本次已授权的工具调用。只能由执行器从 `ApprovedCall` 构造。
pub(crate) struct CallScope {
    pub toolCallId: String,
    pub toolName: String,
    pub params: Value,
    pub pages: Arc<PageInteractions>,
}

pub(crate) struct TurnService {
    pub scope: CallScope,
    pub permits: Arc<Semaphore>,
    pub fallback: Arc<dyn ServiceBridge>,
}

fn failure(status: i64, code: &str, message: impl Into<String>) -> HostFailure {
    HostFailure {
        status,
        code: HostId::try_from(code).expect("static host code"),
        message: message.into(),
    }
}

fn forbidden(message: &str) -> HostFailure {
    failure(403, "FORBIDDEN", message)
}

fn badRequest(message: String) -> HostFailure {
    failure(400, "INVALID_INPUT", message)
}

fn upstream(message: String) -> HostFailure {
    failure(500, "UPSTREAM_ERROR", message)
}

impl TurnService {
    async fn ask(&self, args: Map<String, Value>) -> Result<Value, HostFailure> {
        let pages = &self.scope.pages;
        let asker: &dyn Asker = match (&pages.singleQuestion, &pages.question) {
            (Some(single), _) => single.as_ref(),
            (None, Some(channel)) => channel.as_ref(),
            (None, None) => return Err(forbidden("当前宿主回合未开放提问服务")),
        };
        let request = question::arguments(args).map_err(badRequest)?;
        // 只取回答正文，不给插件主人意图凭据。调用方丢弃 future 时登记项随之撤销。
        asker
            .ask(&self.scope.toolCallId, request, &CancellationToken::new())
            .await
            .map_err(upstream)
    }

    async fn canvas(&self, action: &str, args: Map<String, Value>) -> Result<Value, HostFailure> {
        let Some(channel) = &self.scope.pages.canvas else {
            return Err(forbidden("当前宿主回合未开放工作台服务"));
        };
        // 审查看到的是工具名和参数，页面执行的操作必须与之一致。
        if action != self.scope.toolName || self.scope.params.as_object() != Some(&args) {
            return Err(forbidden("画布操作与许可不一致"));
        }
        let parsed = canvas::arguments(action, args)
            .ok_or_else(|| forbidden("未知的工作台操作"))?
            .map_err(badRequest)?;
        let fields = Map::from_iter([
            ("name".to_owned(), json!(action)),
            ("args".to_owned(), parsed),
        ]);
        channel
            .call(fields, Some(pageCallTimeout), &CancellationToken::new())
            .await
            .map_err(upstream)
    }
}

impl ServiceBridge for TurnService {
    fn call<'a>(
        &'a self,
        context: &'a ServiceContext,
        input: HostServiceInput,
    ) -> BoxFuture<'a, Result<Value, HostFailure>> {
        Box::pin(async move {
            if context.restricted {
                return Err(forbidden("受限回合不能使用业务服务"));
            }
            let _permit = self
                .permits
                .try_acquire()
                .map_err(|_| failure(429, "BUSY", "Too many concurrent service calls"))?;
            let run = async {
                match input.service {
                    HostServiceInputService::Question | HostServiceInputService::Canvas => {
                        let args = input
                            .args
                            .into_iter()
                            .map(|(key, value)| (key, value.0))
                            .collect();
                        if input.service == HostServiceInputService::Question {
                            self.ask(args).await
                        } else {
                            self.canvas(input.action.as_str(), args).await
                        }
                    }
                    _ => self.fallback.call(context, input).await,
                }
            };
            tokio::time::timeout(serviceTimeout, run)
                .await
                .unwrap_or_else(|_| Err(failure(504, "TIMEOUT", "Service call timed out")))
        })
    }
}
