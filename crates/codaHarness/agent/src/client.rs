//! `coda-local`：远端进程使用远程联调的命令行入口（设计 harnessRemoteLinkDesign §5，`L-D3`）。
//!
//! 由 `<缓存根>/bin/coda-local` 包装脚本执行本程序的 `link` 子命令。每次调用连一次套接字、发一个请求，
//! 把本机回传的帧写到标准输出 / 标准错误，最后以本机给出的退出码退出。本程序不做任何判断，能做什么全部由本机决定。

use crate::paths::cacheRoot;
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// 退出码（sysexits 约定，设计 §5）。
pub const exitUsage: i32 = 64;
pub const exitUnavailable: i32 = 69;
const payloadMax: u64 = 32 << 20;

const help: &str = "coda-local：在远程联调中访问本机（由主人在 Coda 里按同步绑定开启）

用法：coda-local [--socket <路径>] <命令> [参数]

  status                              联调状态、本机工作区映射与限额
  ls [路径]                            列本机工作区目录
  read <路径> [--offset N] [--limit N]  读本机文件（按字节分段）
  tail <路径> [-n 行数] [-f]            读末尾，-f 持续跟随
  write <路径> [--base <摘要>]          把标准输入写到同步范围外的本机文件
  run [--timeout 秒] [--] <命令>        在本机执行命令（每条需主人在 Coda 里批准）
  ask \"<消息>\" [--wait 秒]             向本机联调会话提问并等待回复
  tell \"<消息>\"                        通知本机联调会话，不等回复
  wait <编号> [--wait 秒]               继续等待 ask 的回复
  inbox                               读取本机主会话未能直接送达的消息
  mcp                                 以 stdio MCP 服务运行（工具与上面一一对应）

路径：远端绑定目录下的绝对路径会换成本机对应路径；相对路径相对当前目录在本机的对应位置。
建议：看日志、读文件、跑测试这类明确的动作直接用 read / tail / run；需要本机主会话判断时才用 ask。

退出码：0 成功；run 原样返回命令的退出码；64 用法错误；65 路径越界、被排除或写冲突；
69 联调未开启或 Coda 未连接；75 仍在处理（附编号）；77 主人拒绝或主人不在。";

pub fn fail(code: i32, message: &str) -> ! {
    eprintln!("coda-local: {message}");
    std::process::exit(code);
}

fn usage(message: &str) -> ! {
    eprintln!("coda-local: {message}（coda-local --help 查看用法）");
    std::process::exit(exitUsage);
}

/// 找本 Coda 实例的套接字：`--socket` → `CODA_LINK_SOCKET` → `run/` 下唯一的套接字。失败时给出退出码与说明。
pub fn findSocket(explicit: Option<&str>) -> Result<PathBuf, (i32, &'static str)> {
    if let Some(path) = explicit {
        return Ok(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("CODA_LINK_SOCKET").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let dir = cacheRoot().map(|root| root.join("run")).map_err(|_| (exitUnavailable, "联调未开启（找不到缓存目录）"))?;
    let found: Vec<PathBuf> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with("link-") && e.file_type().is_ok_and(|t| t.is_socket()))
                .map(|e| e.path())
                .collect()
        })
        .unwrap_or_default();
    match found.len() {
        0 => Err((exitUnavailable, "联调未开启：请主人在 Coda 的同步状态条里开启「联调」")),
        1 => Ok(found.into_iter().next().unwrap_or_default()),
        _ => Err((exitUsage, "有多个 Coda 实例开启了联调，请用 --socket 指定")),
    }
}

/// 连接套接字发出请求，返回连接（之后逐帧读取）。
pub fn connect(socket: &PathBuf, terminal: &str, op: &str, args: Value, payload: &[u8]) -> Result<UnixStream, &'static str> {
    let mut stream = UnixStream::connect(socket).map_err(|_| "联调未开启或 Coda 未连接")?;
    let cwd = std::env::current_dir().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut request = json!({"op": op, "cwd": cwd, "terminal": terminal, "args": args});
    if !payload.is_empty() {
        request["payload"] = json!(payload.len());
    }
    let mut bytes = serde_json::to_vec(&request).unwrap_or_default();
    bytes.push(b'\n');
    bytes.extend_from_slice(payload);
    stream.write_all(&bytes).map_err(|_| "联调连接已断开")?;
    Ok(stream)
}

/// 一帧：头（JSON）与载荷。
pub struct Frame {
    pub head: Value,
    pub payload: Vec<u8>,
}

pub fn readFrame(reader: &mut BufReader<UnixStream>) -> Option<Frame> {
    let mut line = Vec::new();
    match (&mut *reader).take(16 << 20).read_until(b'\n', &mut line) {
        Ok(n) if n > 0 && line.last() == Some(&b'\n') => {}
        _ => return None,
    }
    let head: Value = serde_json::from_slice(&line).ok()?;
    let size = head.get("payload").and_then(Value::as_u64).unwrap_or(0);
    let mut payload = vec![0u8; size as usize];
    reader.read_exact(&mut payload).ok()?;
    Some(Frame { head, payload })
}

fn number(value: Option<String>, name: &str) -> u64 {
    value.and_then(|v| v.parse().ok()).unwrap_or_else(|| usage(&format!("{name} 需要一个非负整数")))
}

struct Parsed {
    socket: Option<String>,
    op: String,
    args: Map<String, Value>,
    readStdin: bool,
}

fn parse(argv: Vec<String>) -> Parsed {
    let mut socket = None;
    let mut rest = Vec::new();
    let mut it = argv.into_iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--socket" if rest.is_empty() => socket = Some(it.next().unwrap_or_else(|| usage("--socket 需要路径"))),
            "-h" | "--help" | "help" if rest.is_empty() => {
                println!("{help}");
                std::process::exit(0);
            }
            _ => {
                rest.push(arg);
                rest.extend(it.by_ref());
            }
        }
    }
    let mut words = rest.into_iter();
    let op = words.next().unwrap_or_else(|| usage("缺少命令"));
    let mut args = Map::new();
    let mut positional = Vec::new();
    let mut readStdin = false;
    let mut rawTail = false;
    while let Some(word) = words.next() {
        if rawTail {
            positional.push(word);
            continue;
        }
        match (op.as_str(), word.as_str()) {
            (_, "--") => rawTail = true,
            ("read", "--offset") => _ = args.insert("offset".into(), json!(number(words.next(), "--offset"))),
            ("read", "--limit") => _ = args.insert("limit".into(), json!(number(words.next(), "--limit"))),
            ("tail", "-n") => _ = args.insert("lines".into(), json!(number(words.next(), "-n"))),
            ("tail", "-f") => _ = args.insert("follow".into(), json!(true)),
            ("write", "--base") => _ = args.insert("base".into(), json!(words.next().unwrap_or_else(|| usage("--base 需要摘要")))),
            ("run", "--timeout") => _ = args.insert("timeout".into(), json!(number(words.next(), "--timeout"))),
            ("ask" | "wait", "--wait") => _ = args.insert("wait".into(), json!(number(words.next(), "--wait"))),
            _ if word.starts_with('-') && op != "run" => usage(&format!("未知选项 {word}")),
            _ => {
                // run 的第一个非选项参数起都属于命令
                positional.push(word);
                if op == "run" {
                    rawTail = true;
                }
            }
        }
    }
    let one = |positional: &[String], what: &str| -> String {
        match positional {
            [only] => only.clone(),
            [] => usage(&format!("缺少{what}")),
            _ => usage(&format!("{what}只能有一个（含空格时请加引号）")),
        }
    };
    match op.as_str() {
        "status" | "inbox" => {
            if !positional.is_empty() {
                usage("这个命令不带参数");
            }
        }
        "ls" => {
            if positional.len() > 1 {
                usage("ls 只接受一个路径");
            }
            args.insert("path".into(), json!(positional.first().cloned().unwrap_or_default()));
        }
        "read" | "tail" => _ = args.insert("path".into(), json!(one(&positional, "路径"))),
        "write" => {
            args.insert("path".into(), json!(one(&positional, "路径")));
            readStdin = true;
        }
        "run" => {
            if positional.is_empty() {
                usage("缺少要执行的命令");
            }
            args.insert("command".into(), json!(positional.join(" ")));
        }
        "ask" | "tell" => _ = args.insert("message".into(), json!(one(&positional, "消息"))),
        "wait" => _ = args.insert("id".into(), json!(one(&positional, "编号"))),
        _ => usage(&format!("未知命令 {op}")),
    }
    Parsed { socket, op, args, readStdin }
}

/// `link` 子命令入口。
pub fn main(argv: Vec<String>) -> ! {
    if argv.first().map(String::as_str) == Some("mcp") {
        crate::mcp::main(argv.into_iter().skip(1).collect());
    }
    let parsed = parse(argv);
    let socket = findSocket(parsed.socket.as_deref()).unwrap_or_else(|(code, message)| fail(code, message));
    let mut payload = Vec::new();
    if parsed.readStdin && std::io::stdin().lock().take(payloadMax + 1).read_to_end(&mut payload).is_err() {
        fail(exitUsage, "无法读取标准输入");
    }
    if payload.len() as u64 > payloadMax {
        fail(exitUsage, "写入内容过大（上限 32 MiB）");
    }
    let terminal = std::env::var("CODA_LINK_TERMINAL").unwrap_or_default();
    let stream = connect(&socket, &terminal, &parsed.op, Value::Object(parsed.args), &payload).unwrap_or_else(|message| fail(exitUnavailable, message));
    let mut reader = BufReader::new(stream);
    let mut out = std::io::stdout().lock();
    loop {
        let Some(frame) = readFrame(&mut reader) else {
            let _ = out.flush();
            fail(exitUnavailable, "连接已断开（Coda 断开或联调已关闭）");
        };
        match frame.head.get("t").and_then(Value::as_str) {
            Some("out") => {
                if out.write_all(&frame.payload).and_then(|()| out.flush()).is_err() {
                    std::process::exit(1);
                }
            }
            Some("err") => {
                let _ = std::io::stderr().write_all(&frame.payload);
            }
            Some("note") => {
                if let Some(text) = frame.head.get("text").and_then(Value::as_str) {
                    eprintln!("coda-local: {text}");
                }
            }
            Some("end") => {
                let _ = out.flush();
                if let Some(error) = frame.head.get("error").and_then(Value::as_str).filter(|e| !e.is_empty()) {
                    eprintln!("coda-local: {error}");
                }
                let code = frame.head.get("code").and_then(Value::as_i64).unwrap_or(0);
                std::process::exit(i32::try_from(code).unwrap_or(1));
            }
            _ => {}
        }
    }
}
