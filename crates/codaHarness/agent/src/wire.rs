//! 输出端：JSON 行与载荷在同一把输出锁内连续写出；写失败（管道已断）直接退出。

use crate::{Fail, Reply};
use serde_json::{Value, json};
use std::io::Write;

/// 协议错误：立即退出（本地侧据此回退到无代理方案）。
pub fn die(reason: &str) -> ! {
    eprintln!("codaHarnessAgent: {reason}");
    std::process::exit(2);
}

fn emit(line: &Value, payload: &[u8]) {
    let mut out = std::io::stdout().lock();
    let mut bytes = serde_json::to_vec(line).unwrap_or_default();
    bytes.push(b'\n');
    if out.write_all(&bytes).is_err() || out.write_all(payload).is_err() || out.flush().is_err() {
        std::process::exit(1);
    }
}

pub fn respond(id: u64, outcome: Result<Reply, Fail>) {
    match outcome {
        Ok(Reply { mut fields, payload }) => {
            if let Some(map) = fields.as_object_mut() {
                map.insert("id".into(), json!(id));
                map.insert("ok".into(), json!(true));
                if !payload.is_empty() {
                    map.insert("payload".into(), json!(payload.len()));
                }
            }
            emit(&fields, &payload);
        }
        Err(fail) => emit(&json!({"id": id, "ok": false, "code": fail.code, "error": fail.message}), &[]),
    }
}

/// 事件（无 `id`），可从任意线程调用。
pub fn event(value: Value) {
    emit(&value, &[]);
}

/// 带载荷的事件（联调请求）：头行带 `payload` 字节数，载荷紧随其后。
pub fn eventWithPayload(mut value: Value, payload: &[u8]) {
    if !payload.is_empty() {
        value["payload"] = json!(payload.len());
    }
    emit(&value, payload);
}
