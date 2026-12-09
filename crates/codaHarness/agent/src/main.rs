//! Coda Harness 远端助手（设计 `H-D16`）：只在 SSH `exec` 通道存活期间运行的单进程小程序。
//!
//! # 协议（版本 2）
//!
//! 标准输入与标准输出传输 JSON 行（UTF-8，一行一个对象，以 `\n` 结尾），二进制载荷紧跟在对应 JSON 行之后：
//!
//! - 请求：`{"id":<u64>,"op":"<操作>",...}`；写入类请求带 `"payload":<N>`，表示该行之后紧跟 N 字节原始数据。
//! - 响应：`{"id":<u64>,"ok":true,...}` 或 `{"id":..,"ok":false,"code":"<码>","error":"<说明>"}`；
//!   读取类响应带 `"payload":<N>`，该行之后紧跟 N 字节原始数据（头行与载荷在同一把输出锁内连续写出，不会被事件打断）。
//! - 事件（无 `id`）：`{"event":"watch","watchId":<N>,"paths":[...],"rescan":false}`、`{"event":"degraded","watchId":<N>,"reason":"..."}`。
//! - 请求按序处理；监听事件由独立线程在输出锁保护下穿插写出。
//! - 协议 2 起：`linkOpen` / `linkClose` / `linkSend` 与事件 `link`（带载荷）、`linkCancel`，见 [`link`]（远程联调，harnessRemoteLinkDesign §4）。
//!
//! 生命周期：标准输入 EOF 或任何协议错误立即退出；不 fork、不后台化、不打开任何网络套接字（联调只在 `<缓存根>/run/` 下监听一个 Unix 套接字）。
//! 写入范围：只写绑定根目录（且仅在 `write` 请求时）与 `${XDG_CACHE_HOME:-~/.cache}/coda-harness/`。
//!
//! 以 `link` 子命令运行时是远端的 `coda-local` 客户端（[`client`]、[`mcp`]），不读标准输入协议。
//! 所有路径都经 [`paths`] 校验：相对、无 `..`、无绝对路径、无 NUL，且不穿过符号链接。
#![allow(non_snake_case, non_upper_case_globals)]
// 远端助手运行在 VPS 上，stderr 经 SSH 通道回到本机，不接入本机诊断日志。
#![allow(clippy::disallowed_macros)]

mod client;
mod digest;
mod link;
mod list;
mod mcp;
mod paths;
mod rules;
mod watch;
mod wire;
mod write;

use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, Read};

/// 协议版本；本地侧握手时必须一致。
const protocol: u32 = 2;
/// 单行请求上限。
const lineMax: u64 = 4 << 20;
/// 单个请求附带的载荷上限。
const payloadMax: u64 = 32 << 20;

/// 请求：各操作用到的字段并集，缺省为零值。
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Request {
    pub id: u64,
    pub op: String,
    pub root: String,
    pub rules: rules::RuleSpec,
    pub paths: Vec<String>,
    pub path: String,
    pub blockSize: u64,
    pub ranges: Vec<(u64, u64)>,
    pub ops: Vec<write::Step>,
    pub payload: u64,
    /// 监听编号（由本地分配，同一会话内每个监听根一个）。
    pub watchId: u64,
    #[serde(rename = "final")]
    pub finish: bool,
    pub mode: u32,
    pub baseSize: Option<u64>,
    pub baseMtimeNs: Option<i128>,
    pub expectSha: Option<String>,
    pub trash: Option<write::TrashSpec>,
    /// 联调：套接字文件名（`linkOpen`）。
    pub socket: String,
    /// 联调：客户端请求编号与转给它的帧（`linkSend`）。
    pub reqId: u64,
    pub frame: Option<Value>,
    pub close: bool,
}

pub struct Fail {
    pub code: &'static str,
    pub message: String,
}

impl Fail {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
    pub fn io(error: std::io::Error) -> Self {
        Self::new("io", error.to_string())
    }
}

/// 一次响应：JSON 字段与可选载荷。
pub struct Reply {
    pub fields: Value,
    pub payload: Vec<u8>,
}

impl Reply {
    pub fn json(fields: Value) -> Self {
        Self { fields, payload: Vec::new() }
    }
}

type Outcome = Result<Reply, Fail>;

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("link") {
        client::main(args.collect());
    }
    let stdin = std::io::stdin();
    let mut input = stdin.lock();
    let mut session = Session::default();
    loop {
        let mut line = Vec::new();
        match (&mut input).take(lineMax + 1).read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) if line.len() as u64 > lineMax || line.last() != Some(&b'\n') => wire::die("请求行过长或不完整"),
            Ok(_) => {}
            Err(_) => break,
        }
        let request: Request = match serde_json::from_slice(&line) {
            Ok(r) => r,
            Err(_) => wire::die("请求不是有效的 JSON"),
        };
        if request.payload > payloadMax {
            wire::die("载荷过大");
        }
        let mut payload = vec![0u8; request.payload as usize];
        if std::io::Read::read_exact(&mut input, &mut payload).is_err() {
            break;
        }
        let id = request.id;
        wire::respond(id, dispatch(&mut session, request, payload));
    }
    session.shutdown();
}

/// 一次连接内的可变状态：进行中的写入与监听。
#[derive(Default)]
pub struct Session {
    pub write: Option<write::Pending>,
    /// 已启动的监听：编号 → 监听的目录数。
    pub watches: std::collections::HashMap<u64, u64>,
    /// 远程联调的套接字监听。
    pub link: Option<link::LinkServer>,
}

impl Session {
    fn shutdown(&mut self) {
        if let Some(pending) = self.write.take() {
            pending.abort();
        }
        link::shutdown(self);
    }
}

fn dispatch(session: &mut Session, request: Request, payload: Vec<u8>) -> Outcome {
    match request.op.as_str() {
        "hello" => Ok(Reply::json(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": protocol,
            "arch": std::env::consts::ARCH,
            "os": std::env::consts::OS,
            "pid": std::process::id(),
        }))),
        "list" => list::list(&request),
        "stat" => list::stat(&request),
        "hash" => digest::hash(&request),
        "blocks" => digest::blocks(&request),
        "read" => digest::read(&request),
        "write" => write::write(session, &request, &payload),
        "watch" => watch::start(session, &request),
        "linkOpen" => link::open(session, &request),
        "linkClose" => link::close(session),
        "linkSend" => link::send(session, &request, payload),
        _ => Err(Fail::new("badOp", "未知操作")),
    }
}
