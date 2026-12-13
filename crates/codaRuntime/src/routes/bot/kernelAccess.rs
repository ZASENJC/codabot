//! 单聊外部内核的安装提示与分享授权。接力、设备和模型工具没有管理入口。
use super::{Caller, Control, Fail, guard};
use crate::{
    bot::{kernelAccess, registry::isValidBotFile},
    history::Selection,
    routes::{invalidField, strictObject, unavailable},
    turn::TurnError,
    turnError::turnError,
};
use serde_json::{Map, Value, json};

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    guard::strictLocalWith(caller, "请在电脑本机管理外部内核授权")?;
    if caller.agentOperation || !control.nativeBot || control.desktopHost.isMobile() {
        return Err(TurnError::forbidden("仅限本机 Bot 页面").into());
    }
    strictObject(input, &["file", "forget", "revision"])?;
    let file = input
        .get("file")
        .and_then(Value::as_str)
        .filter(|f| isValidBotFile(f))
        .ok_or_else(|| invalidField("file"))?
        .to_owned();
    let forget = match (input.get("forget"), input.get("revision")) {
        (None, None) => None,
        (Some(Value::String(kernel)), Some(Value::String(revision)))
            if kernelAccess::channels.contains(&kernel.as_str()) && revision.len() == 64 =>
        {
            Some((kernel.clone(), revision.clone()))
        }
        _ => return Err(invalidField("forget")),
    };
    let host = control.desktopHost.clone();
    let info = tokio::task::spawn_blocking(move || {
        let meta = host.readBotMeta(&file).map_err(turnError)?;
        if !meta.is_object() || meta["members"].is_array() {
            return Err(TurnError::bad("请先打开已登记的单聊"));
        }
        let dir = host.openSessionsDirectorySync(host.botsDir())?;
        if let Some((kernel, revision)) = forget {
            if host.hasActiveBotThreads(host.botsDir(), &file) {
                return Err(TurnError::busy("请等当前对话结束再撤回授权"));
            }
            // 与答卡写入持有相同的会话写者，不能在已通过授权、尚未启动原生内核时抢先撤回。
            let history = dir.take(&file, Selection::Last).map_err(turnError)?;
            let folder = kernelAccess::directory(&file, history.id());
            kernelAccess::inspect(host.dataDir(), &folder, Some((&kernel, &revision)))
        } else {
            let id = dir.syncIdentity(&file).map_err(turnError)?;
            kernelAccess::inspect(host.dataDir(), &kernelAccess::directory(&file, &id), None)
        }
    })
    .await
    .map_err(|_| unavailable())??;
    Ok(json!(info))
}
