//! `coda-local mcp`：远程联调的 stdio MCP 服务（设计 harnessRemoteLinkDesign §5，`L-D3`）。
//!
//! 工具与 `coda-local` 子命令一一对应，背后是同一个套接字与同一套本机规则；本程序只做协议转换。
//! 每次工具调用连一次套接字；`notifications/cancelled` 断开对应连接（本机随之取消请求）。

use crate::client::{Frame, connect, findSocket, readFrame};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

/// 单次工具结果里回传的文字上限（字节）。
const resultMax: usize = 1 << 20;

const instructions: &str = "coda-local 让你在远程联调中访问主人本机的同步工作区（由主人在 Coda 里按同步绑定开启）。\
明确的动作直接调用：localRead / localTail 看本机日志与文件，localRun 在本机执行命令（每条需主人在 Coda 里批准，同一条命令批准后本次联调都放行），\
localWrite 只能写同步范围外的文件（同步范围内的文件直接改远端副本，同步会带到本机）。\
只有需要本机主会话的判断或它掌握的本机上下文时才用 askMain；回复超时会给编号，用 waitReply 续等。\
路径：远端绑定目录下的绝对路径会换成本机对应路径，相对路径相对当前目录。";

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({"name": name, "description": description, "inputSchema": {"type": "object", "properties": properties, "required": required}})
}

fn tools() -> Value {
    let path = json!({"type": "string", "description": "本机工作区内的路径（相对当前目录，或远端绑定目录下的绝对路径）"});
    json!([
        tool("linkStatus", "联调状态、本机工作区与远端目录的映射、限额与排除规则。", json!({}), &[]),
        tool("localList", "列本机工作区目录。", json!({"path": path}), &[]),
        tool("localRead", "读本机文件（按字节分段）。", json!({"path": path, "offset": {"type": "integer", "minimum": 0}, "limit": {"type": "integer", "minimum": 1}}), &["path"]),
        tool("localTail", "读本机文件末尾若干行。", json!({"path": path, "lines": {"type": "integer", "minimum": 1}}), &["path"]),
        tool("localWrite", "写同步范围外的本机文件（带 base 时本机文件已变化则返回冲突）。", json!({"path": path, "content": {"type": "string"}, "base": {"type": "string", "description": "读取时的 SHA-256 摘要"}}), &["path", "content"]),
        tool("localRun", "在本机执行命令，返回输出与退出码；每条需主人在 Coda 里批准。", json!({"command": {"type": "string"}, "timeout": {"type": "integer", "minimum": 1, "maximum": 3600, "description": "秒，默认 600"}}), &["command"]),
        tool("askMain", "向本机联调会话提问并等待回复；超时返回编号。", json!({"message": {"type": "string"}, "wait": {"type": "integer", "minimum": 1, "maximum": 600, "description": "秒，默认 50"}}), &["message"]),
        tool("tellMain", "通知本机联调会话，不等回复。", json!({"message": {"type": "string"}}), &["message"]),
        tool("waitReply", "继续等待 askMain 的回复。", json!({"id": {"type": "string"}, "wait": {"type": "integer", "minimum": 1, "maximum": 600}}), &["id"]),
        tool("readInbox", "读取本机主会话未能直接送达的消息。", json!({}), &[]),
    ])
}

/// 工具名 → (`coda-local` 动作, 参数, 载荷)。
fn mapCall(name: &str, mut args: Value) -> Result<(&'static str, Value, Vec<u8>), String> {
    let op = match name {
        "linkStatus" => "status",
        "localList" => "ls",
        "localRead" => "read",
        "localTail" => "tail",
        "localWrite" => "write",
        "localRun" => "run",
        "askMain" => "ask",
        "tellMain" => "tell",
        "waitReply" => "wait",
        "readInbox" => "inbox",
        _ => return Err(format!("未知工具 {name}")),
    };
    if !args.is_object() {
        args = json!({});
    }
    let mut payload = Vec::new();
    if op == "write" {
        let content = args.as_object_mut().and_then(|m| m.remove("content"));
        payload = content.and_then(|c| c.as_str().map(|s| s.as_bytes().to_vec())).ok_or("缺少 content")?;
    }
    if op == "ask" && args.get("wait").is_none() {
        // MCP 客户端的工具时限往往比命令行短（Codex 默认 60 秒）
        args["wait"] = json!(50);
    }
    Ok((op, args, payload))
}

struct Server {
    /// `--socket` 指定的套接字；未指定时每次调用重新查找（联调可在服务启动后才开启）。
    socket: Option<String>,
    /// 来源终端（`--terminal`，缺省取 `CODA_LINK_TERMINAL`）：Agent CLI 给 MCP 服务的环境可能只是白名单子集。
    terminal: String,
    out: Mutex<std::io::Stdout>,
    active: Mutex<HashMap<String, UnixStream>>,
}

impl Server {
    fn send(&self, message: &Value) {
        let mut bytes = serde_json::to_vec(message).unwrap_or_default();
        bytes.push(b'\n');
        if let Ok(out) = self.out.lock() {
            let mut out = out.lock();
            if out.write_all(&bytes).and_then(|()| out.flush()).is_err() {
                std::process::exit(0);
            }
        }
    }

    fn reply(&self, id: &Value, result: Value) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "result": result}));
    }

    fn error(&self, id: &Value, code: i64, message: &str) {
        self.send(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    }

    fn call(&self, id: Value, params: &Value) {
        let name = params.get("name").and_then(Value::as_str).unwrap_or("");
        let args = params.get("arguments").cloned().unwrap_or(json!({}));
        let token = params.get("_meta").and_then(|m| m.get("progressToken")).cloned();
        let (op, args, payload) = match mapCall(name, args) {
            Ok(mapped) => mapped,
            Err(message) => return self.error(&id, -32602, &message),
        };
        let stream = match findSocket(self.socket.as_deref()).map_err(|(_, m)| m).and_then(|socket| connect(&socket, &self.terminal, op, args, &payload)) {
            Ok(stream) => stream,
            Err(message) => return self.reply(&id, toolResult(message, true)),
        };
        let key = id.to_string();
        if let Ok(clone) = stream.try_clone() {
            self.active.lock().map(|mut a| a.insert(key.clone(), clone)).ok();
        }
        let mut reader = BufReader::new(stream);
        let mut text = Vec::new();
        let mut progress = 0u64;
        let outcome = loop {
            let Some(Frame { head, payload }) = readFrame(&mut reader) else {
                break (69, "连接已断开（Coda 断开、联调已关闭或调用被取消）".to_owned());
            };
            match head.get("t").and_then(Value::as_str) {
                Some("out" | "err") => {
                    if text.len() < resultMax {
                        text.extend_from_slice(&payload[..payload.len().min(resultMax - text.len())]);
                    }
                }
                Some("note") => {
                    if let (Some(token), Some(note)) = (&token, head.get("text").and_then(Value::as_str)) {
                        progress += 1;
                        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": token, "progress": progress, "message": note}}));
                    }
                }
                Some("end") => {
                    let code = head.get("code").and_then(Value::as_i64).unwrap_or(0);
                    break (code, head.get("error").and_then(Value::as_str).unwrap_or("").to_owned());
                }
                _ => {}
            }
        };
        self.active.lock().map(|mut a| a.remove(&key)).ok();
        let mut body = String::from_utf8_lossy(&text).into_owned();
        if text.len() >= resultMax {
            body.push_str("\n…（输出过长，已截断）");
        }
        let (code, error) = outcome;
        if op == "run" {
            body.push_str(&format!("\n[退出码 {code}]"));
        }
        if !error.is_empty() {
            if !body.is_empty() {
                body.push('\n');
            }
            body.push_str(&error);
        }
        self.reply(&id, toolResult(&body, code != 0));
    }

    fn cancel(&self, params: &Value) {
        let key = params.get("requestId").map(Value::to_string).unwrap_or_default();
        if let Some(stream) = self.active.lock().ok().and_then(|mut a| a.remove(&key)) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

fn toolResult(text: &str, isError: bool) -> Value {
    json!({"content": [{"type": "text", "text": if text.is_empty() { "（无输出）" } else { text }}], "isError": isError})
}

/// `mcp` 子命令入口：逐行读取 JSON-RPC 请求，工具调用各自在线程里执行。
pub fn main(argv: Vec<String>) -> ! {
    let mut explicit = None;
    let mut terminal = std::env::var("CODA_LINK_TERMINAL").unwrap_or_default();
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--socket" => explicit = it.next(),
            "--terminal" => terminal = it.next().unwrap_or_default(),
            _ => {}
        }
    }
    let server = Arc::new(Server { socket: explicit, terminal, out: Mutex::new(std::io::stdout()), active: Mutex::new(HashMap::new()) });
    let mut calls: Vec<std::thread::JoinHandle<()>> = Vec::new();
    let stdin = std::io::stdin();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            server.send(&json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "无法解析的 JSON"}}));
            continue;
        };
        let method = message.get("method").and_then(Value::as_str).unwrap_or("");
        let id = message.get("id").cloned();
        let params = message.get("params").cloned().unwrap_or(json!({}));
        match (method, id) {
            ("initialize", Some(id)) => {
                let version = params.get("protocolVersion").and_then(Value::as_str).filter(|v| ["2024-11-05", "2025-03-26", "2025-06-18"].contains(v)).unwrap_or("2025-06-18");
                server.reply(&id, json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "coda-local", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": instructions,
                }));
            }
            ("ping", Some(id)) => server.reply(&id, json!({})),
            ("tools/list", Some(id)) => server.reply(&id, json!({"tools": tools()})),
            ("tools/call", Some(id)) => {
                let server = server.clone();
                calls.retain(|c| !c.is_finished());
                calls.push(std::thread::spawn(move || server.call(id, &params)));
            }
            ("notifications/cancelled", None) => server.cancel(&params),
            (_, Some(id)) => server.error(&id, -32601, "不支持的方法"),
            _ => {}
        }
    }
    // 输入结束（客户端关闭或管道用法）：等进行中的调用回完结果再退出；客户端要立即结束会发 SIGTERM
    for call in calls {
        let _ = call.join();
    }
    std::process::exit(0);
}
