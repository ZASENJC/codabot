use super::{
    ShellMode, ShellRequest,
    output::ShellOutput,
    process::{pause, readOutput, start},
};
use serde_json::{Value, json};
use std::{
    io,
    time::{Duration, Instant},
};

const updateInterval: Duration = Duration::from_millis(100);
const idleTimeout: Duration = Duration::from_secs(120);
const codaMaxTimeout: f64 = 600.0;
const maxOutputLength: usize = 16_000;

fn timeout(request: &ShellRequest<'_>) -> io::Result<Option<f64>> {
    let seconds = if request.mode.limited() {
        Some(
            request
                .timeout
                .unwrap_or(codaMaxTimeout)
                .clamp(1.0, codaMaxTimeout),
        )
    } else {
        request.timeout
    };
    if let Some(seconds) = seconds {
        if !seconds.is_finite() || seconds <= 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid timeout: must be a finite number of seconds",
            ));
        }
        if seconds * 1000.0 > i32::MAX as f64 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Invalid timeout: maximum is 2147483.647 seconds",
            ));
        }
    }
    Ok(seconds)
}

pub(super) fn clip(text: String) -> String {
    let mut units = 0;
    for (i, c) in text.char_indices().rev() {
        units += c.len_utf16();
        if units > maxOutputLength {
            // JS slice 按 UTF-16 计数；截在代理对中间时，交给 UTF-8 调用方的是替换字符。
            let prefix = if units == maxOutputLength + 1 && c.len_utf16() == 2 {
                "�"
            } else {
                ""
            };
            return format!(
                "[输出过长，只保留最后 {maxOutputLength} 字；需要其他部分请用 grep、head、tail 等缩小范围后重跑]\n{prefix}{}",
                &text[i + c.len_utf8()..]
            );
        }
    }
    text
}

enum Stop {
    Done,
    Aborted,
    Idle,
    TimedOut(f64),
}

fn emit(output: &ShellOutput, update: &mut dyn FnMut(Value)) {
    let (text, details) = output.snapshot(false, "");
    update(json!({"content":[{"type":"text","text":text}],"details":details}));
}

/// 阻塞入口。宿主在工作线程运行，传入本轮取消判定；进度内容是累计快照。
pub fn runShell(
    request: ShellRequest<'_>,
    cancelled: impl Fn() -> bool,
    mut onUpdate: Option<&mut dyn FnMut(Value)>,
) -> io::Result<Value> {
    let startTime = Instant::now();
    if let Some(update) = &mut onUpdate {
        update(json!({"content":[]}));
    }
    let seconds = timeout(&request)?;
    if cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Command aborted",
        ));
    }
    let (mut child, mut reader) = start(&request)?;
    let deadline = seconds.map(|s| (Instant::now() + Duration::from_secs_f64(s), s));
    let idleLimit = request.mode.limited() && request.timeout.is_none();
    let mut output = ShellOutput::new();
    let mut buffer = [0; 16 * 1024];
    let mut lastData = startTime;
    let mut lastUpdate = None;
    let mut dirty = false;
    let mut eof = false;
    let mut exitedAt = None;
    let result = (|| -> io::Result<Stop> {
        loop {
            let now = Instant::now();
            if cancelled() {
                return Ok(Stop::Aborted);
            }
            if let Some((end, s)) = deadline
                && now >= end
            {
                return Ok(Stop::TimedOut(s));
            }
            if idleLimit && now.duration_since(lastData) >= idleTimeout {
                return Ok(Stop::Idle);
            }
            if exitedAt.is_none() && child.exited()? {
                exitedAt = Some(now);
            }
            let bytes = if eof {
                0
            } else {
                match readOutput(&mut reader, &mut buffer) {
                    Ok(n) => {
                        eof = n == 0;
                        n
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            };
            if bytes > 0 {
                output.append(&buffer[..bytes], false)?;
                lastData = now;
                dirty = true;
            }
            if dirty
                && let Some(update) = &mut onUpdate
                && lastUpdate.is_none_or(|t| now.duration_since(t) >= updateInterval)
            {
                emit(&output, update);
                dirty = false;
                lastUpdate = Some(now);
            }
            // Bash 退出后给继承管道的后代一个固定收尾窗口，持续输出也不能延长它。
            if let Some(exit) = exitedAt
                && (eof || now.duration_since(exit) >= updateInterval)
            {
                return Ok(Stop::Done);
            }
            if bytes == 0 {
                pause(&reader, eof)?;
            }
        }
    })();
    let status = child.finish()?;
    let stopped = result?;
    // 先停树再读管道余量，取消与超时也保留已经写入管道的输出。
    let mut remaining = 1024 * 1024;
    while !eof && remaining > 0 {
        let limit = remaining.min(buffer.len());
        match readOutput(&mut reader, &mut buffer[..limit]) {
            Ok(0) => break,
            Ok(n) => {
                output.append(&buffer[..n], false)?;
                remaining -= n;
                dirty = true;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    output.append(&[], true)?;
    if dirty && let Some(update) = &mut onUpdate {
        emit(&output, update);
    }
    if !matches!(stopped, Stop::Done) || cancelled() {
        let stopped = if cancelled() { Stop::Aborted } else { stopped };
        return Err(stoppedError(stopped, &output, request.mode));
    }
    #[cfg(unix)]
    let code = status.code().unwrap_or_else(|| {
        use std::os::unix::process::ExitStatusExt;
        128 + status.signal().unwrap_or(0)
    });
    #[cfg(windows)]
    let code = status.code().unwrap_or(1);
    let (mut text, details) = output.snapshot(true, "(no output)");
    if code != 0 {
        text.push_str(&format!("\n\nCommand exited with code {code}"));
    }
    if request.mode.limited() {
        text = clip(text);
    }
    let mut content = vec![json!({"type":"text","text":text})];
    let elapsed = startTime.elapsed();
    if request.mode.limited() && elapsed.as_secs() >= 10 {
        content
            .push(json!({"type":"text","text":format!("终端执行用时 {} 秒。", elapsed.as_secs())}));
    }
    let mut structured = output.structured()?;
    structured["exit_code"] = json!(code);
    structured["wall_time_seconds"] = json!((elapsed.as_secs_f64() * 10.0).round() / 10.0);
    let mut value = json!({"content":content,"structuredContent":structured});
    if !details.is_null() {
        value["details"] = details;
    }
    if code != 0 {
        value["isError"] = json!(true);
    }
    Ok(value)
}

fn stoppedError(stop: Stop, output: &ShellOutput, mode: ShellMode) -> io::Error {
    let (text, _) = output.snapshot(true, "");
    let (kind, reason) = match stop {
        Stop::Done | Stop::Aborted => (io::ErrorKind::Interrupted, "Command aborted".into()),
        Stop::Idle => (
            io::ErrorKind::TimedOut,
            "连续 120 秒没有终端输出，已停止命令。".into(),
        ),
        Stop::TimedOut(s) => (
            io::ErrorKind::TimedOut,
            format!("Command timed out after {s} seconds"),
        ),
    };
    let mut message = if text.is_empty() {
        reason
    } else {
        format!("{text}\n\n{reason}")
    };
    if mode.limited() {
        message = clip(message);
        if kind == io::ErrorKind::TimedOut {
            message.push_str("\n先核对已完成的输出和可能产生的副作用，再决定如何继续剩余工作。");
        }
    }
    io::Error::new(kind, message)
}

/// 流式命令的结束方式（远程联调，设计 harnessRemoteLinkDesign §7.2）。
pub enum StreamEnd {
    Exited(i32),
    TimedOut(u64),
    Idle,
    Cancelled,
}

/// 远程联调命令的默认整体时限（秒）。
const streamDefault: u64 = 600;
/// 取消或超时后先发 SIGTERM，等这么久再强制结束整组。
const streamGrace: Duration = Duration::from_secs(3);

/// 阻塞执行一条命令并把输出（标准输出与标准错误合并）原样逐段交给 `onData`。
/// 与 Work 回合的终端命令同一套进程组与环境清理；未申明时限时按默认 600 秒并启用「连续 120 秒无输出即停」。
/// 取消与超时先向整组发 SIGTERM，3 秒后强制结束（Windows 直接终止 Job）。
pub fn runStream(
    command: &str,
    cwd: &std::path::Path,
    timeoutSecs: Option<u64>,
    onData: &mut dyn FnMut(&[u8]),
    cancelled: &dyn Fn() -> bool,
) -> io::Result<StreamEnd> {
    let seconds = timeoutSecs.unwrap_or(streamDefault).max(1);
    let request = ShellRequest {
        command,
        cwd,
        shellPath: None,
        timeout: Some(seconds as f64),
        mode: ShellMode::Work,
    };
    let (mut child, mut reader) = start(&request)?;
    let started = Instant::now();
    let deadline = started + Duration::from_secs(seconds);
    let idleLimit = timeoutSecs.is_none();
    let mut buffer = [0; 16 * 1024];
    let mut lastData = started;
    let mut eof = false;
    let mut exitedAt = None;
    let mut stopping: Option<(Instant, StreamEnd)> = None;
    let result = (|| -> io::Result<Option<StreamEnd>> {
        loop {
            let now = Instant::now();
            if stopping.is_none() {
                let reason = if cancelled() {
                    Some(StreamEnd::Cancelled)
                } else if now >= deadline {
                    Some(StreamEnd::TimedOut(seconds))
                } else if idleLimit && now.duration_since(lastData) >= idleTimeout {
                    Some(StreamEnd::Idle)
                } else {
                    None
                };
                if let Some(reason) = reason {
                    child.interrupt()?;
                    stopping = Some((now, reason));
                }
            }
            if let Some((since, _)) = &stopping
                && (now.duration_since(*since) >= streamGrace || child.exited()?)
            {
                return Ok(stopping.take().map(|(_, reason)| reason));
            }
            if exitedAt.is_none() && child.exited()? {
                exitedAt = Some(now);
            }
            let bytes = if eof {
                0
            } else {
                match readOutput(&mut reader, &mut buffer) {
                    Ok(n) => {
                        eof = n == 0;
                        n
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => 0,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(e),
                }
            };
            if bytes > 0 {
                onData(&buffer[..bytes]);
                // `onData` 可能因接收方积压而阻塞：空闲计时从交出这批输出之后算起
                lastData = Instant::now();
            }
            if stopping.is_none()
                && let Some(exit) = exitedAt
                && (eof || now.duration_since(exit) >= updateInterval)
            {
                return Ok(None);
            }
            if bytes == 0 {
                pause(&reader, eof)?;
            }
        }
    })();
    let status = child.finish();
    let stopped = result?;
    // 停树后读出管道余量（最多 1 MiB）
    let mut remaining = 1024 * 1024;
    while !eof && remaining > 0 {
        let limit = remaining.min(buffer.len());
        match readOutput(&mut reader, &mut buffer[..limit]) {
            Ok(0) => break,
            Ok(n) => {
                onData(&buffer[..n]);
                remaining -= n;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    if let Some(reason) = stopped {
        return Ok(reason);
    }
    let status = status?;
    #[cfg(unix)]
    let code = status.code().unwrap_or_else(|| {
        use std::os::unix::process::ExitStatusExt;
        128 + status.signal().unwrap_or(0)
    });
    #[cfg(windows)]
    let code = status.code().unwrap_or(1);
    Ok(StreamEnd::Exited(code))
}
