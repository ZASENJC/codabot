//! 受管 tmux：会话命名、受管选项与启动 / 接入 / 结束 / 取历史的命令拼接（设计 §4.4）。
//! 一律使用独立 socket 与空配置文件（`tmuxBase`），不读取、不修改用户自己的 `~/.tmux.conf` 与 tmux 服务。

use super::api::{Launch, Terminfo};
use super::ptyChannel::launchScript;
use super::remoteShell::{cacheRootExpr, shellQuote, tmuxBase, validUploadKey};
use super::RemoteError;

/// 受管会话名前缀；会话名形如 `coda-<本机短标识>-<6 位随机十六进制>`。
const namePrefix: &str = "coda-";
/// tmux 3.0 起才支持受管选项所需的全部能力；更旧的版本视为不可用。
const minVersion: (u32, u32) = (3, 0);
/// 真彩色经 `terminal-features` 声明需要 tmux 3.2+；更旧的版本用 `terminal-overrides` 的 `Tc`。
const featuresVersion: (u32, u32) = (3, 2);
/// `allow-passthrough` 从 tmux 3.3 起才有（更早的版本无条件透传）。
const passthroughVersion: (u32, u32) = (3, 3);
/// 历史取回的最大行数。
pub(crate) const historyLines: u32 = 50_000;
/// 滚轮私有键（与前端 `terminalWheel.ts` 一致，设计 §4.5）：tmux 终端的备用屏属于 tmux，窗格里的程序没开鼠标时前端改发这两个序列，
/// 由受管 tmux 按窗格判断：程序在备用屏（less、vim 等）就给它发方向键，否则进入回滚模式翻看 tmux 自己的历史。每个序列滚一行。
pub(crate) const wheelUpKey: &[u8] = b"\x1b[7766~";
pub(crate) const wheelDownKey: &[u8] = b"\x1b[7767~";
/// 退出回滚模式的私有键：回滚模式会吞掉按键，滚轮之后第一次真人按键、粘贴或 Harness 写入前先发它（不在回滚模式时 tmux 什么也不做）。
pub(crate) const leaveScrollKey: &[u8] = b"\x1b[7768~";

/// 受管 tmux 的运行环境（来自探针）：决定 `default-terminal` 与按版本取舍的选项。
#[derive(Clone, Copy, Debug)]
pub(crate) struct TmuxTarget {
    pub terminfo: Terminfo,
    pub version: (u32, u32),
}

/// 一个 tmux 终端绑定的远端会话（终端在连接中断后据此接回）。
#[derive(Clone, Debug)]
pub(crate) struct TmuxBinding {
    pub sessionName: String,
    pub target: TmuxTarget,
}

/// 从 `tmux 3.5a`、`tmux next-3.6` 之类的输出取出 `主.次` 版本号。
pub(crate) fn parseVersion(text: &str) -> Option<(u32, u32)> {
    let rest = &text[text.find(|c: char| c.is_ascii_digit())?..];
    let mut parts = rest.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: String = parts.next()?.chars().take_while(char::is_ascii_digit).collect();
    Some((major, minor.parse().ok()?))
}

pub(crate) fn versionUsable(version: (u32, u32)) -> bool {
    version >= minVersion
}

/// 新会话名：`coda-<localId>-<6 位随机十六进制>`（满足 [`validUploadKey`]）。
pub(crate) fn newSessionName(localId: &str) -> String {
    format!("{namePrefix}{localId}-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
}

/// 可接入或结束的受管会话名：只接受 `coda-` 开头且字符集安全的名字。
pub(crate) fn validSessionName(name: &str) -> bool {
    name.starts_with(namePrefix) && validUploadKey(name)
}

/// 会话名属于本机（前缀带本机短标识）。
pub(crate) fn belongsToLocal(name: &str, localId: &str) -> bool {
    name.starts_with(&format!("{namePrefix}{localId}-"))
}

/// 经 `/bin/sh -c` 执行脚本：不依赖用户登录 shell 的语法（如 fish）。
pub(crate) fn shWrap(script: &str) -> String {
    format!("/bin/sh -c {}", shellQuote(script))
}

/// 单个词在 shell 中安全即原样输出，否则加单引号。
fn word(text: &str) -> String {
    let plain = !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b));
    if plain { text.to_owned() } else { shellQuote(text) }
}

/// 把若干条 tmux 命令串成一次调用（命令之间以单独的 `;` 参数分隔，tmux 在同一命令队列中顺序执行）。
fn chain(commands: &[Vec<String>]) -> String {
    let mut line = format!("{tmuxBase} -u");
    for (index, command) in commands.iter().enumerate() {
        if index > 0 {
            line.push_str(" ';'");
        }
        for arg in command {
            line.push(' ');
            line.push_str(&word(arg));
        }
    }
    line
}

fn cmd(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// `session-closed` 钩子：会话结束时在远端清扫其上传目录，不依赖本机在线（设计 §4.6）。
/// 同步 `run-shell`（不带 `-b`）：最后一个会话结束、server 即将退出时后台任务会被丢弃。
/// 会话名只在 `coda-` 开头且仅含 `[a-z0-9_-]` 时才拼进路径，防止他人手建的怪名字造成越界删除。
fn hookCommand() -> String {
    let script = format!(
        "n=\"#{{hook_session_name}}\"; case $n in coda-*) ;; *) exit 0;; esac; case $n in *[!a-z0-9_-]*) exit 0;; esac; rm -rf \"{cacheRootExpr}/uploads/$n\""
    );
    debug_assert!(!script.contains('\''));
    format!("run-shell '{script}'")
}

/// 把私有键登记为 tmux 的 `User<index>` 键。`user-keys` 要的是原始字节，命令行参数里的 `\e` 不会被转义，
/// 所以借 `if -F 1` 把赋值交给 tmux 的命令解析器，由它把双引号里的 `\e` 转成 ESC，整条命令仍是可见字符。
fn userKey(index: usize, key: &[u8]) -> Vec<String> {
    let rest = std::str::from_utf8(&key[1..]).unwrap_or_default();
    debug_assert!(key[0] == 0x1b && rest.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\'));
    vec!["if".to_owned(), "-F".to_owned(), "1".to_owned(), format!("set -s user-keys[{index}] \"\\e{rest}\"")]
}

/// 滚轮与退出回滚的键位（根键表；前缀为空时仍会先查根键表，窗格在回滚模式时同样生效）。
fn wheelBindings() -> Vec<Vec<String>> {
    vec![
        userKey(0, wheelUpKey),
        userKey(1, wheelDownKey),
        userKey(2, leaveScrollKey),
        // 一次滚动会连发多个私有键：默认 1 毫秒内到达的按键被当作粘贴、跳过键位直接交给窗格，这里关掉这条判断（根键表只有这几个私有键）
        cmd(&["set", "-g", "assume-paste-time", "0"]),
        // 上滚：已在回滚模式或窗格不在备用屏时进入（`-e`：滚回底部自动退出）并上滚一行；备用屏里的程序收到方向键
        cmd(&["bind", "-n", "User0", "if", "-F", "#{?pane_in_mode,1,#{?alternate_on,0,1}}", "copy-mode -e ; send -X scroll-up", "send-keys Up"]),
        // 下滚：回滚模式里下滚一行（到底即退出）；备用屏里的程序收到方向键；其余（shell 提示符）什么也不做，不去翻命令历史
        cmd(&["bind", "-n", "User1", "if", "-F", "#{pane_in_mode}", "send -X scroll-down", "if -F '#{alternate_on}' 'send-keys Down'"]),
        cmd(&["bind", "-n", "User2", "if", "-F", "#{pane_in_mode}", "send -X cancel"]),
    ]
}

/// 受管选项：随每次新建 / 接入的命令整体应用（幂等，数组类选项用固定下标赋值，不会重复追加）。
fn serverSetup(target: TmuxTarget) -> Vec<Vec<String>> {
    let mut commands = vec![
        cmd(&["start-server"]),
        // 前缀与第二前缀置空：前缀键表无法再被触发，Ctrl+B 等按键原样到达 TUI；多终端由侧边栏 Tab 管理。
        // 不再 `unbind -a` 清空键表：实测在已清空的 server 上再次附着会让客户端立刻静默退出（断线重连必现），
        // 而前缀置空后默认键表本就不可达；根键表只剩鼠标转发绑定，保留以便应用的鼠标模式照常工作。
        cmd(&["set", "-g", "prefix", "None"]),
        cmd(&["set", "-g", "prefix2", "None"]),
        cmd(&["set", "-s", "default-terminal", terminfoName(target.terminfo)]),
    ];
    // 真彩色：3.2+ 用 terminal-features 的 RGB，更旧的版本用 terminal-overrides 的 Tc。
    // 括号粘贴（?2004）tmux 默认就向外层终端透传，无需额外选项。
    if target.version >= featuresVersion {
        commands.push(cmd(&["set", "-s", "terminal-features[100]", "xterm*:RGB"]));
    } else {
        commands.push(cmd(&["set", "-s", "terminal-overrides[100]", "xterm*:Tc"]));
    }
    // 远端程序要打开网址时由 `BROWSER` 转交脚本经透传写给本机终端（设计 §4.5）；透传内容同样经过 `PtyHub` 与前端的转义过滤。
    if target.version >= passthroughVersion {
        commands.push(cmd(&["set", "-g", "allow-passthrough", "on"]));
    }
    commands.extend([
        cmd(&["set", "-g", "history-limit", "50000"]),
        cmd(&["set", "-s", "escape-time", "10"]),
        cmd(&["set", "-s", "focus-events", "on"]),
        cmd(&["set", "-g", "status", "off"]),
        cmd(&["set", "-g", "mouse", "off"]),
        cmd(&["set", "-s", "set-clipboard", "off"]),
        cmd(&["set", "-g", "window-size", "latest"]),
        vec!["set-hook".to_owned(), "-g".to_owned(), "session-closed".to_owned(), hookCommand()],
    ]);
    commands.extend(wheelBindings());
    commands
}

pub(crate) fn terminfoName(terminfo: Terminfo) -> &'static str {
    match terminfo {
        Terminfo::Tmux256 => "tmux-256color",
        Terminfo::Screen256 => "screen-256color",
    }
}

/// 整条命令前先清掉 `TMUX`：否则从另一个 tmux 里发起的 SSH 会被「会话嵌套」检查拒绝。
fn wrapped(chained: &str) -> String {
    shWrap(&format!("unset TMUX; exec {chained}"))
}

/// 新建受管会话并附着：先应用受管选项，再 `new-session`（会话命令经登录 shell 运行，程序退出即会话结束）。
pub(crate) fn newSessionCommand(name: &str, target: TmuxTarget, launch: Launch, cwd: Option<&str>, sessionId: Option<&str>, resume: bool, link: Option<&super::ptyChannel::LinkEnv>) -> Result<String, RemoteError> {
    // 窗格命令交给 /bin/sh 执行：用户的登录 shell 可能是 fish 等非 POSIX 语法，而 tmux 默认用它来跑命令
    let pane = format!("exec {}", shWrap(&launchScript(launch, cwd, true, sessionId, resume, link)?));
    let mut commands = serverSetup(target);
    commands.push(vec!["new-session".to_owned(), "-s".to_owned(), name.to_owned(), pane]);
    Ok(wrapped(&chain(&commands)))
}

/// 附着到已存在的受管会话（同样先应用受管选项）。
pub(crate) fn attachCommand(name: &str, target: TmuxTarget) -> String {
    let mut commands = serverSetup(target);
    commands.push(vec!["attach-session".to_owned(), "-t".to_owned(), format!("={name}")]);
    wrapped(&chain(&commands))
}

/// 会话是否存在：退出码 0 存在，1 不存在。
pub(crate) fn hasSessionCommand(name: &str) -> String {
    shWrap(&format!("{tmuxBase} has-session -t {} 2>/dev/null", shellQuote(&format!("={name}"))))
}

pub(crate) fn killSessionCommand(name: &str) -> String {
    shWrap(&format!("{tmuxBase} kill-session -t {} 2>/dev/null", shellQuote(&format!("={name}"))))
}

/// 取可见屏幕之上的历史：带转义（`-e`）、合并折行（`-J`），到可见区第一行之前（`-E -1`）。
pub(crate) fn historyCommand(name: &str) -> String {
    let target = shellQuote(&format!("={name}:"));
    shWrap(&format!("{tmuxBase} -u capture-pane -p -e -J -S -{historyLines} -E -1 -t {target}"))
}

/// 取可见屏幕之上最近 `lines` 行的纯文本历史（不带转义，合并折行）。
pub(crate) fn historyTailCommand(name: &str, lines: u32) -> String {
    let target = shellQuote(&format!("={name}:"));
    shWrap(&format!("{tmuxBase} -u capture-pane -p -J -S -{lines} -E -1 -t {target}"))
}
