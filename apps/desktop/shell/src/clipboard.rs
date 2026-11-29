#![allow(non_snake_case, non_upper_case_globals)]
use arboard::{Clipboard, Error};
use serde_json::{Value, json};
use std::sync::Mutex;

// Linux 剪贴板内容由最后写入的进程托管，Windows 不允许并行打开：保留单个实例并串行访问。
// ACT: 只承接文字读写；Tauri 下图片剪贴板仍未接入，需要时启用 arboard 的 image-data 再补。
static shared: Mutex<Option<Clipboard>> = Mutex::new(None);

fn withClipboard(
    keepOnError: bool,
    run: impl FnOnce(&mut Clipboard) -> Result<Value, Error>,
) -> Result<Value, String> {
    let mut slot = shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut clipboard = match slot.take() {
        Some(clipboard) => clipboard,
        None => Clipboard::new().map_err(|err| err.to_string())?,
    };
    let result = run(&mut clipboard);
    // 写入出错时丢弃实例、下次重建，避免失效的系统连接一直卡住；
    // 读取出错保留实例，以免 Linux 上本进程托管的已复制内容随之丢失。
    if result.is_ok() || keepOnError {
        *slot = Some(clipboard);
    }
    result.map_err(|err| err.to_string())
}

pub fn readText() -> Result<Option<String>, String> {
    let value = withClipboard(true, |clipboard| match clipboard.get_text() {
        Ok(text) => Ok(Value::String(text)),
        Err(Error::ContentNotAvailable) => Ok(Value::Null),
        Err(err) => Err(err),
    })?;
    Ok(value.as_str().map(str::to_owned))
}

pub fn writeText(text: &str) -> Result<(), String> {
    withClipboard(false, |clipboard| {
        clipboard.set_text(text).map(|()| Value::Null)
    })?;
    Ok(())
}

pub fn handle(frame: &Value) -> Option<Value> {
    let id = frame.get("id").and_then(Value::as_str)?;
    let result = match frame.get("op").and_then(Value::as_str) {
        Some("readText") => readText().map(|text| match text {
            Some(s) => Value::String(s),
            None => Value::Null,
        }),
        Some("writeText") => match frame.get("text").and_then(Value::as_str) {
            Some(text) => writeText(text).map(|()| Value::Null),
            None => Err("缺少剪贴板内容".to_string()),
        },
        _ => Err("不支持的剪贴板操作".to_string()),
    };
    Some(match result {
        Ok(value) => json!({ "type": "clipboard", "id": id, "ok": true, "value": value }),
        Err(message) => json!({ "type": "clipboard", "id": id, "ok": false, "message": message }),
    })
}
