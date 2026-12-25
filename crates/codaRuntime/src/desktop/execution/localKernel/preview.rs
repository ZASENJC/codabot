//! 仅在真人打开模型菜单时查询。使用空目录和无工具、无完全访问的独立会话，不接触单聊线程。
use super::*;
use crate::{bot::registry::isValidBotFile, request::BotPermit};
use coda_contracts::ClientKernelQuery;
use tokio::sync::{Semaphore, oneshot};

// 同时允许一次切换前后的查询，限制未完成的 CLI 启动及回收数量。
static slots: Semaphore = Semaphore::const_new(2);

impl DesktopHost {
    pub(crate) async fn botKernelCatalog(
        &self,
        input: Value,
        permit: Option<&BotPermit>,
    ) -> Result<Value, TurnError> {
        let invalid = || TurnError::bad("原生模型请求无效");
        if input.get("kernelModel").is_some_and(Value::is_null) {
            return Err(invalid());
        }
        let query: ClientKernelQuery = serde_json::from_value(input).map_err(|_| invalid())?;
        let file = &query.session_file;
        if !isValidBotFile(file)
            || !matches!(query.local_kernel.as_str(), "codex" | "agy")
            || query
                .kernel_model
                .as_deref()
                .is_some_and(|key| key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(invalid());
        }
        if self.isMobile()
            || permit.is_some_and(|p| p.revoked.is_cancelled())
            || self
                .readBotMeta(file)
                .ok()
                .is_none_or(|m| !m.is_object() || m["members"].is_array())
        {
            return Err(TurnError::forbidden("仅限电脑本机或已批准的主工作机单聊"));
        }
        if permit.is_none()
            && self.settings().map_err(|_| invalid())?["settings"]["botLocalKernels"][file]
                != query.local_kernel
        {
            return Err(TurnError::busy("内核已切换，请重新选择"));
        }
        if self.hasActiveBotThreads(self.botsDir(), file) {
            return Err(TurnError::busy("请等当前对话结束再选择模型"));
        }
        let slot = slots
            .try_acquire()
            .map_err(|_| TurnError::busy("正在读取原生模型，请稍后再试"))?;
        let shutdown = self
            .dispatch()
            .ok_or_else(TurnError::stopping)?
            .turns()
            .shutdown
            .clone();
        let guard = shutdown.enter()?;
        let revoked = permit.map(|p| p.revoked.clone()).unwrap_or_default();
        let dir = tempfile::Builder::new()
            .prefix("botModels")
            .tempdir()
            .map_err(|_| {
                TurnError::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "服务暂时不可用，请稍后再试",
                )
            })?;
        let root = dir.path().to_path_buf();
        let directory = root.to_str().ok_or_else(invalid)?.to_owned();
        let version = env!("CARGO_PKG_VERSION");
        let hub = match query.local_kernel.as_str() {
            "codex" => KernelHub::Codex(CodexHub::forBot(root, version, None)),
            "agy" => KernelHub::Acp(AcpHub::forBot(root, version, false)),
            _ => return Err(invalid()),
        };
        // 关闭菜单会断开接收端。无论正常返回、撤权、超时还是断开，都在宿主停服前收回进程。
        let (mut tx, rx) = oneshot::channel();
        tokio::spawn(async move {
            let _guard = guard;
            let _slot = slot;
            let result = tokio::select! { biased;
                _ = shutdown.stopped.cancelled() => Err(TurnError::stopping()),
                _ = revoked.cancelled() => Err(TurnError::forbidden("主工作机授权已撤销")),
                _ = tx.closed() => Err(TurnError::bad("已取消选择")),
                _ = tokio::time::sleep(Duration::from_secs(20)) => Err(TurnError::busy("读取原生模型超时，请稍后重试")),
                result = options::preview(&hub, directory, &query) => result,
            };
            let _ = tx.send(result);
            hub.shutdown().await;
            drop(dir);
        });
        rx.await.map_err(|_| TurnError::stopping())?
    }
}
