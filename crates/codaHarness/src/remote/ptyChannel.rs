//! 在已认证连接上打开 PTY 会话通道，并把它包装成 [`PtyIo`]：读循环始终及时读空 SSH 通道，
//! 写入、改尺寸与关闭经 [`PtyControl`]。

use super::api::Launch;
use super::procTree::pidFileExpr;
use super::remoteShell::{cacheRootExpr, shellQuote, uploadsDirExpr, validUploadKey};
use super::pty::{BoxFuture, PtyControl, PtyEvent, PtyIo, PtyProgram, PtySpec};
use super::transport::ClientHandler;
use super::RemoteError;
use bytes::Bytes;
use russh::client::{Handle, Msg};
use russh::{ChannelMsg, ChannelReadHalf, ChannelWriteHalf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::{mpsc, watch};

/// 读循环到终端层的事件队列容量。
/// 终端层来不及消费时，若读循环阻塞在 `send`，russh 的每通道队列会写满并把背压传到整条 TCP 连接，
/// 拖慢同一主机上的其他终端与后续的 SFTP；所以这里用大容量队列把「读空 SSH 通道」与「终端层处理速度」解耦。
/// 单个事件至多一个 SSH 包（32 KiB），4096 条足以吸收数 MiB 的突发输出。
const eventQueueCapacity: usize = 4096;

/// 通道打开失败的分类：`Refused` 为服务器拒绝开通道（配额用尽），其余为已翻译好的错误。
pub(super) enum OpenFail {
    Refused,
    Other(RemoteError),
}

fn failed(message: &str) -> OpenFail {
    OpenFail::Other(RemoteError::new(502, Some("CONNECT_FAILED"), message))
}

/// 起始目录的 shell 片段：`~`、`~/x` 依赖远端 `$HOME` 展开，其余整体加引号。
fn cdPart(cwd: &str) -> String {
    let target = match cwd {
        "~" => "\"$HOME\"".to_owned(),
        c if c.starts_with("~/") => format!("\"$HOME\"/{}", shellQuote(&c[2..])),
        c => shellQuote(c),
    };
    format!("cd -- {target} 2>/dev/null || printf '无法进入目录，已停留在登录目录\\r\\n' >&2; ")
}

/// Claude Code 会话 id（UUID 形式）：只允许十六进制与连字符，可安全拼进命令行。
fn validSessionId(id: &str) -> bool {
    (8..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// 远端程序要打开网址时运行的转交脚本（经 `BROWSER`，Claude Code、gh、xdg-open、Python webbrowser 与 Codex 登录都认）：
/// 只收 http(s)，网址转成十六进制，以 Coda 私有的 OSC 7766 写到启动时记下的终端 TTY（受管 tmux 里包一层透传），
/// 由本机终端决定是否在本机浏览器打开（设计 §4.5）。不写 `/dev/tty`：Claude Code 会把浏览器进程放进新会话，没有控制终端。
const browserScript: [&str; 6] = [
    "#!/bin/sh",
    "# Coda Harness：把远端程序要打开的网址交给本机 Coda（设计 §4.5），可随时删除，下次打开终端会重新生成。",
    r#"case "$1" in http://*|https://*) ;; *) exit 1 ;; esac"#,
    r#"h=$(printf %s "$1" | od -An -v -tx1 | tr -d " \n")"#,
    r#"[ -n "$h" ] || exit 1"#,
    r#"if [ -n "$CODA_HARNESS_PASSTHROUGH" ]; then printf "\033Ptmux;\033\033]7766;open;%s\007\033\134" "$h"; else printf "\033]7766;open;%s\007" "$h"; fi > "${CODA_HARNESS_TTY:-/dev/tty}""#,
];

/// 远程联调的终端环境（设计 harnessRemoteLinkDesign §4.3）：本 Coda 实例的套接字名与终端标识。
/// 终端标识只用来在卡片与审计里标出来源，不是安全边界。
#[derive(Clone, Debug)]
pub struct LinkEnv {
    pub socket: String,
    pub terminal: String,
    /// 启动 `claudeCode` / `codex` / `agy` 时经 `coda-launch` 接入远程联调（开终端时该主机已开启联调）；
    /// `claudeCode` / `codex` 同时自动挂上 `coda-local mcp`，`agy` 1.5 无会话级 MCP 参数，经补齐的 `PATH` 使用 `coda-local` 命令行。
    pub mcp: bool,
}

/// Agent CLI 的启动包装：在登录 shell 的 rc 文件之后再把 `coda-local` 所在目录放到 `PATH` 前面（Debian 等发行版的
/// `/etc/profile` 会重设 `PATH`），联调开启时给 Claude Code（`--mcp-config`，可变参数须在最后）与 Codex（`-c mcp_servers…`）
/// 挂上 `coda-local mcp`。路径里有引号或反斜杠时不挂（拼不出安全的 JSON / TOML）。
#[cfg(target_os = "linux")]
const launchScriptLines: [&str; 9] = [
    "#!/bin/sh",
    "# Coda Harness 远程联调：Agent CLI 启动包装（harnessRemoteLinkDesign §4.3、§5），可随时删除，下次打开终端会重新生成。",
    r#"PATH="$CODA_LINK_BIN:$PATH"; export PATH; tool=$1; shift"#,
    r#"mcp=$CODA_LINK_MCP; unset CODA_LINK_MCP"#,
    r#"bs=$(printf '\134'); case "$CODA_LOCAL$CODA_LINK_SOCKET$CODA_LINK_TERMINAL" in *\"*|*"$bs"*) mcp= ;; esac"#,
    r#"args="[\"mcp\",\"--socket\",\"$CODA_LINK_SOCKET\",\"--terminal\",\"$CODA_LINK_TERMINAL\"]""#,
    r#"if [ -n "$mcp" ] && [ "$tool" = claude ]; then set -- "$@" --mcp-config "{\"mcpServers\":{\"codaLocal\":{\"type\":\"stdio\",\"command\":\"$CODA_LOCAL\",\"args\":$args}}}"; fi"#,
    r#"if [ -n "$mcp" ] && [ "$tool" = codex ]; then set -- -c "mcp_servers.codaLocal.command=\"$CODA_LOCAL\"" -c "mcp_servers.codaLocal.args=$args" "$@"; fi"#,
    r#"exec "$tool" "$@""#,
];

#[cfg(not(target_os = "linux"))]
const launchScriptLines: [&str; 9] = [
    "#!/bin/sh",
    "# Coda Harness 远程联调：Agent CLI 启动包装（harnessRemoteLinkDesign §4.3、§5），可随时删除，下次打开终端会重新生成。",
    r#"PATH="$CODA_LINK_BIN:$PATH"; export PATH; tool=$1; shift"#,
    r#"mcp=$CODA_LINK_MCP; unset CODA_LINK_MCP"#,
    r#"case "$CODA_LOCAL$CODA_LINK_SOCKET$CODA_LINK_TERMINAL" in *[\"\\]*) mcp= ;; esac"#,
    r#"args="[\"mcp\",\"--socket\",\"$CODA_LINK_SOCKET\",\"--terminal\",\"$CODA_LINK_TERMINAL\"]""#,
    r#"if [ -n "$mcp" ] && [ "$tool" = claude ]; then set -- "$@" --mcp-config "{\"mcpServers\":{\"codaLocal\":{\"type\":\"stdio\",\"command\":\"$CODA_LOCAL\",\"args\":$args}}}"; fi"#,
    r#"if [ -n "$mcp" ] && [ "$tool" = codex ]; then set -- -c "mcp_servers.codaLocal.command=\"$CODA_LOCAL\"" -c "mcp_servers.codaLocal.args=$args" "$@"; fi"#,
    r#"exec "$tool" "$@""#,
];

/// 联调环境：导出套接字、终端标识与 `coda-local` 路径（登录 shell 的 profile 可能重设 PATH，`CODA_LOCAL` 是绝对路径）。
/// 开终端时该主机已开启联调（`mcp`）才写出 Agent CLI 启动包装，写成功时 `codaLaunch` 为启动命令前缀（字面量，由用户 shell
/// 展开其中的 `$CODA_LINK_BIN`）。包装由 `/bin/sh` 按 `PATH` 找程序，用户 rc 里同名的别名或函数（如 `alias claude=…` 及其中的
/// 参数）不会生效，所以联调关闭时不经包装、照旧由用户 shell 直接运行。
fn linkPart(link: Option<&LinkEnv>) -> String {
    let Some(link) = link else { return String::new() };
    let safe = |s: &str| !s.is_empty() && s.len() <= 120 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'));
    if !safe(&link.socket) || !safe(&link.terminal) {
        return String::new();
    }
    let env = format!(
        "export CODA_LINK_BIN=\"$b\" PATH=\"$b:$PATH\" CODA_LOCAL=\"$b/coda-local\" CODA_LINK_SOCKET=\"{cacheRootExpr}/run/\"{socket} CODA_LINK_TERMINAL={terminal}; ",
        socket = shellQuote(&link.socket),
        terminal = shellQuote(&link.terminal),
    );
    if !link.mcp {
        return env;
    }
    let lines = launchScriptLines.iter().map(|line| shellQuote(line)).collect::<Vec<_>>().join(" ");
    format!(
        "{env}export CODA_LINK_MCP=1; \
         if (umask 077; mkdir -p \"$b\" && printf '%s\\n' {lines} > \"$b/.launch.$$\" && chmod 700 \"$b/.launch.$$\" && mv -f \"$b/.launch.$$\" \"$b/coda-launch\") 2>/dev/null; \
         then codaLaunch='\"$CODA_LINK_BIN/coda-launch\" '; fi; "
    )
}

/// 终端启动前的环境：`FORCE_HYPERLINK=0` 让远端 CLI 把网址原样写到屏幕上（受管 tmux 会剥掉 OSC 8 超链接，`PtyHub` 的屏幕快照
/// 也不保留，而 Claude Code 等用 `supports-hyperlinks` 的程序在 tmux 3.4+ 下会把网址藏进链接文字）；`BROWSER` 指向缓存目录里的
/// 转交脚本（每次启动原子地重写，写不出来就不设）；记下终端 TTY 与是否在受管 tmux 里，供脚本写回；新开终端另带远程联调环境。
fn envPrelude(link: Option<&LinkEnv>) -> String {
    let lines = browserScript.iter().map(|line| shellQuote(line)).collect::<Vec<_>>().join(" ");
    let link = linkPart(link);
    format!(
        "export FORCE_HYPERLINK=0; b=\"{cacheRootExpr}/bin\"; codaLaunch=; {link}\
         if (umask 077; mkdir -p \"$b\" && printf '%s\\n' {lines} > \"$b/.browser.$$\" && chmod 700 \"$b/.browser.$$\" && mv -f \"$b/.browser.$$\" \"$b/browser\") 2>/dev/null; \
         then export BROWSER=\"$b/browser\"; fi; \
         CODA_HARNESS_TTY=$(tty 2>/dev/null) && export CODA_HARNESS_TTY; if [ -n \"$TMUX\" ]; then export CODA_HARNESS_PASSTHROUGH=1; fi; "
    )
}

/// Claude Code 的思考强度（`--effort`，CC 2.1 实测五档）。
pub(crate) const claudeEfforts: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// 模型名：别名（`opus`、`sonnet[1m]`）或模型全名，只许字母数字与少数符号。
pub(crate) fn validClaudeModel(model: &str) -> bool {
    !model.is_empty() && model.len() <= 80 && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '[' | ']' | '/' | '@'))
}

/// 新建或续接 Claude Code 时追加的启动参数（设计 harnessTermViewDesign §6.2）：`--model`（单引号包住，`[1m]` 不被当通配）与 `--effort`。
/// 空值表示按 CLI 自己的默认；非法值报错，不静默丢弃。
pub(crate) fn claudeFlags(model: Option<&str>, effort: Option<&str>) -> Result<String, RemoteError> {
    let mut out = String::new();
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        if !validClaudeModel(model) {
            return Err(RemoteError::bad("模型名无效"));
        }
        out.push_str(&format!(" --model '{model}'"));
    }
    if let Some(effort) = effort.map(str::trim).filter(|e| !e.is_empty()) {
        if !claudeEfforts.contains(&effort) {
            return Err(RemoteError::bad("未知的思考强度"));
        }
        out.push_str(&format!(" --effort {effort}"));
    }
    Ok(out)
}

/// 登录 shell 里运行的脚本：先进入起始目录，再启动登录 shell；`claudeCode` / `codex` / `agy` 经登录且交互式的 shell
/// 运行，使 rc 文件里的 PATH 生效，程序退出即 shell 退出、通道结束。`replace` 为真时用 `exec` 替换当前进程。
/// 前导设置的 `codaLaunch`（联调启动包装的调用前缀，可能为空）由外层 sh 展开，用户 shell 再展开其中的 `$CODA_LINK_BIN`。
/// `claude` 只用于 `claudeCode`。
/// `claudeCode` 怎么启动：以 `--session-id` 新建或以 `--resume` 续接的会话 id，以及 [`claudeFlags`] 校验过的追加参数。
#[derive(Clone, Copy, Default)]
pub(crate) struct ClaudeStart<'a> {
    pub sessionId: Option<&'a str>,
    /// `sessionId` 是要续接的已有会话。
    pub resume: bool,
    pub flags: &'a str,
}

#[cfg(target_os = "linux")]
fn runInLoginShell(cliCmd: &str, replace: bool) -> String {
    let exec = if replace { "exec " } else { "" };
    format!(
        "codaSh=\"${{SHELL:-/bin/sh}}\"; [ -x \"$codaSh\" ] || codaSh=/bin/sh; \
         case \"${{codaSh##*/}}\" in \
         bash|zsh|ksh|mksh) {exec}\"$codaSh\" -l -i -c \"{cliCmd}\" ;; \
         sh|dash|ash) {exec}\"$codaSh\" -l -c \"{cliCmd}\" ;; \
         fish) export CODA_HARNESS_CMD=\"unset CODA_HARNESS_CMD; exec {cliCmd}\"; {exec}\"$codaSh\" -l -i -c 'exec /bin/sh -c \"$CODA_HARNESS_CMD\"' ;; \
         nu|nushell) export CODA_HARNESS_CMD=\"unset CODA_HARNESS_CMD; exec {cliCmd}\"; {exec}\"$codaSh\" -l -c 'exec /bin/sh -c $env.CODA_HARNESS_CMD' ;; \
         *) {exec}/bin/sh -l -c \"{cliCmd}\" ;; \
         esac"
    )
}

#[cfg(target_os = "linux")]
pub(super) fn launchScript(launch: Launch, cwd: Option<&str>, replace: bool, claude: ClaudeStart, link: Option<&LinkEnv>) -> Result<String, RemoteError> {
    let ClaudeStart { sessionId, resume, flags } = claude;
    let cwd = cwd.map(str::trim).filter(|c| !c.is_empty());
    if cwd.is_some_and(|c| c.chars().any(|ch| ch == '\0' || ch == '\n' || ch == '\r')) {
        return Err(RemoteError::bad("起始目录包含非法字符"));
    }
    let pre = format!("{}{}", cwd.map(cdPart).unwrap_or_default(), envPrelude(link));
    let exec = if replace { "exec " } else { "" };
    Ok(match launch {
        Launch::Shell => format!(
            "{pre}codaSh=\"${{SHELL:-/bin/sh}}\"; [ -x \"$codaSh\" ] || codaSh=/bin/sh; {exec}\"$codaSh\" -l"
        ),
        Launch::ClaudeCode => {
            let cli = match sessionId {
                Some(id) if validSessionId(id) && resume => format!("${{codaLaunch}}claude --resume {id}{flags}"),
                Some(id) if validSessionId(id) => format!("${{codaLaunch}}claude --session-id {id}{flags}"),
                Some(_) => return Err(RemoteError::bad("会话标识无效")),
                None => format!("${{codaLaunch}}claude{flags}"),
            };
            format!("{pre}{}", runInLoginShell(&cli, replace))
        }
        Launch::Codex => {
            // 仅本次启动显示真实线程号。共享 daemon 下，前台 CLI 不一定持有会话文件。
            let status = r#"-c 'tui.status_line=[\"session-id\",\"model-with-reasoning\",\"current-dir\"]'"#;
            let suffix = if let Some(id) = sessionId.filter(|_| resume) {
                let id = uuid::Uuid::parse_str(id).map_err(|_| RemoteError::bad("Codex 会话标识无效"))?;
                format!(" resume {id}")
            } else {
                String::new()
            };
            let cli = format!("${{codaLaunch}}codex {status}{suffix}");
            format!("{pre}{}", runInLoginShell(&cli, replace))
        }
        Launch::Agy => {
            let cli = match sessionId {
                Some(id) if validSessionId(id) && resume => format!("${{codaLaunch}}agy --conversation {id}{flags}"),
                Some(_) if resume => return Err(RemoteError::bad("会话标识无效")),
                _ => format!("${{codaLaunch}}agy{flags}"),
            };
            format!("{pre}{}", runInLoginShell(&cli, replace))
        }
    })
}

#[cfg(not(target_os = "linux"))]
pub(super) fn launchScript(launch: Launch, cwd: Option<&str>, replace: bool, claude: ClaudeStart, link: Option<&LinkEnv>) -> Result<String, RemoteError> {
    let ClaudeStart { sessionId, resume, flags } = claude;
    let cwd = cwd.map(str::trim).filter(|c| !c.is_empty());
    if cwd.is_some_and(|c| c.chars().any(|ch| ch == '\0' || ch == '\n' || ch == '\r')) {
        return Err(RemoteError::bad("起始目录包含非法字符"));
    }
    let pre = format!("{}{}", cwd.map(cdPart).unwrap_or_default(), envPrelude(link));
    let exec = if replace { "exec " } else { "" };
    let sh = "\"${SHELL:-/bin/sh}\" -l";
    Ok(match launch {
        Launch::Shell => format!("{pre}{exec}{sh}"),
        Launch::ClaudeCode => match sessionId {
            Some(id) if validSessionId(id) && resume => format!("{pre}{exec}{sh} -i -c \"${{codaLaunch}}claude --resume {id}{flags}\""),
            Some(id) if validSessionId(id) => format!("{pre}{exec}{sh} -i -c \"${{codaLaunch}}claude --session-id {id}{flags}\""),
            Some(_) => return Err(RemoteError::bad("会话标识无效")),
            None => format!("{pre}{exec}{sh} -i -c \"${{codaLaunch}}claude{flags}\""),
        },
        Launch::Codex => {
            // 仅本次启动显示真实线程号。共享 daemon 下，前台 CLI 不一定持有会话文件。
            let status = r#"-c 'tui.status_line=[\"session-id\",\"model-with-reasoning\",\"current-dir\"]'"#;
            let suffix = if let Some(id) = sessionId.filter(|_| resume) {
                let id = uuid::Uuid::parse_str(id).map_err(|_| RemoteError::bad("Codex 会话标识无效"))?;
                format!(" resume {id}")
            } else {
                String::new()
            };
            format!(r#"{pre}{exec}{sh} -i -c "${{codaLaunch}}codex {status}{suffix}""#)
        }
        Launch::Agy => match sessionId {
            Some(id) if validSessionId(id) && resume => format!("{pre}{exec}{sh} -i -c \"${{codaLaunch}}agy --conversation {id}{flags}\""),
            Some(_) if resume => return Err(RemoteError::bad("会话标识无效")),
            _ => format!("{pre}{exec}{sh} -i -c \"${{codaLaunch}}agy{flags}\""),
        },
    })
}

/// 普通终端的 `sh` 包装：`EXIT` 与 `HUP` / `TERM`（通道关闭、连接断开时 PTY 挂断）时删除该终端的上传目录，
/// 内层登录 shell 的退出码原样作为包装的退出码（设计 §5.7 第 2 级）。
fn plainCommand(spec: &PtySpec, terminalId: &str) -> Result<String, RemoteError> {
    if !validUploadKey(terminalId) {
        return Err(RemoteError::bad("终端标识无效"));
    }
    let claude = ClaudeStart { sessionId: spec.sessionId.as_deref(), resume: spec.resume, flags: &spec.claudeFlags };
    let script = launchScript(spec.launch, spec.cwd.as_deref(), false, claude, spec.link.as_ref())?;
    let uploads = uploadsDirExpr(terminalId);
    let pidFile = pidFileExpr(terminalId);
    // 包装自身的 pid 记在缓存目录里（`<缓存根>/pids/<id>`），本机据此识别终端里手动启动的 CLI；退出时与上传目录一并删除。
    // `trap : INT QUIT`：包装自身不被 Ctrl+C 杀死，而子进程仍按默认处理这些信号。
    let wrapper = format!("d={uploads}; p=\"{pidFile}\"; (umask 077; mkdir -p \"${{p%/*}}\" && echo $$ > \"$p\") 2>/dev/null; trap 'rm -rf \"$d\" \"$p\"' EXIT; trap 'exit 129' HUP; trap 'exit 143' TERM; trap : INT QUIT; {script}; exit $?");
    Ok(format!("/bin/sh -c {}", shellQuote(&wrapper)))
}

fn programCommand(spec: &PtySpec) -> Result<String, RemoteError> {
    match &spec.program {
        PtyProgram::Plain { terminalId } => plainCommand(spec, terminalId),
        PtyProgram::Command(command) => Ok(command.clone()),
    }
}

struct ChannelControl {
    write: ChannelWriteHalf<Msg>,
    closed: AtomicBool,
    /// 本端发起关闭的信号：russh 在本端先发 `close` 后不会再向读端投递 `Close`，读循环必须靠它自行结束。
    closeSignal: watch::Sender<bool>,
}

impl PtyControl for ChannelControl {
    fn write(&self, data: Bytes) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async move { self.write.data_bytes(data).await.map_err(|_| RemoteError::new(409, Some("NOT_CONNECTED"), "远端通道已关闭")) })
    }

    fn resize(&self, cols: u16, rows: u16) -> BoxFuture<'_, Result<(), RemoteError>> {
        Box::pin(async move { self.write.window_change(u32::from(cols), u32::from(rows), 0, 0).await.map_err(|_| RemoteError::new(409, Some("NOT_CONNECTED"), "远端通道已关闭")) })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if self.closed.swap(true, Ordering::SeqCst) {
                return;
            }
            // 先通知读循环收尾：连接已半死时 eof/close 可能写不出去，读循环不能被它们拖住。
            let _ = self.closeSignal.send(true);
            let _ = self.write.eof().await;
            let _ = self.write.close().await;
        })
    }
}

/// 打开会话通道、申请 PTY 并启动程序。`onClose` 在通道结束时调用一次（释放会话配额）。
pub(super) async fn open(handle: &Handle<ClientHandler>, spec: &PtySpec, onClose: Box<dyn FnOnce() + Send>) -> Result<PtyIo, OpenFail> {
    let command = programCommand(spec).map_err(OpenFail::Other)?;
    let channel = handle.channel_open_session().await.map_err(|e| match e {
        russh::Error::ChannelOpenFailure(_) => OpenFail::Refused,
        _ => failed("打开远端会话通道失败"),
    })?;
    let (mut read, write) = channel.split();
    let mut early = Vec::new();
    write.request_pty(true, spec.term, u32::from(spec.cols), u32::from(spec.rows), 0, 0, &[]).await.map_err(|_| failed("申请远端终端失败"))?;
    awaitReply(&mut read, &mut early, "服务器拒绝分配终端").await?;
    write.exec(true, command).await.map_err(|_| failed("启动远端程序失败"))?;
    awaitReply(&mut read, &mut early, "服务器拒绝启动程序").await?;
    let (closeSignal, closeRx) = watch::channel(false);
    let control = Arc::new(ChannelControl { write, closed: AtomicBool::new(false), closeSignal });
    let (tx, rx) = mpsc::channel(eventQueueCapacity);
    tokio::spawn(pump(read, control.clone(), closeRx, tx, early, onClose));
    Ok(PtyIo { events: rx, control })
}

/// 等待请求的成功或失败回复；其间到达的输出先缓存，不丢。
async fn awaitReply(read: &mut ChannelReadHalf, early: &mut Vec<PtyEvent>, refused: &str) -> Result<(), OpenFail> {
    loop {
        match read.wait().await {
            Some(ChannelMsg::Success) => return Ok(()),
            Some(ChannelMsg::Failure) => return Err(failed(refused)),
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => early.push(PtyEvent::Data(data)),
            Some(ChannelMsg::Close) | None => return Err(failed("远端通道在启动时被关闭")),
            Some(_) => {}
        }
    }
}

/// 读循环：把通道消息转成 [`PtyEvent`]。终端层丢弃接收端时主动关闭通道。
async fn pump(
    mut read: ChannelReadHalf,
    control: Arc<ChannelControl>,
    mut closeRx: watch::Receiver<bool>,
    tx: mpsc::Sender<PtyEvent>,
    early: Vec<PtyEvent>,
    onClose: Box<dyn FnOnce() + Send>,
) {
    for event in early {
        if tx.send(event).await.is_err() {
            break;
        }
    }
    loop {
        let msg = tokio::select! {
            msg = read.wait() => msg,
            () = tx.closed() => {
                control.close().await;
                break;
            }
            () = async { let _ = closeRx.wait_for(|c| *c).await; } => break,
        };
        let event = match msg {
            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => PtyEvent::Data(data),
            Some(ChannelMsg::ExitStatus { exit_status }) => PtyEvent::Exit(Some(exit_status)),
            Some(ChannelMsg::ExitSignal { .. }) => PtyEvent::Exit(None),
            Some(ChannelMsg::Close) | None => break,
            Some(_) => continue,
        };
        if tx.send(event).await.is_err() {
            control.close().await;
            break;
        }
    }
    let _ = tx.send(PtyEvent::Closed).await;
    onClose();
}
