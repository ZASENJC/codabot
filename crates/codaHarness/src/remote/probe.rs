//! 连接后的只读探针：一次 `exec` 往返取回系统、tmux、terminfo、`loginctl` 与受管会话列表（设计 §4.4 第 1 点）。
//! 探针不写文件、不改配置。

use super::api::Terminfo;
use super::connection::ConnectionPool;
use super::remoteExec::ExecOptions;
use super::remoteShell::{shellQuote, tmuxBase};
use super::tmux::{parseVersion, shWrap, validSessionName, versionUsable};
use super::RemoteError;
use std::collections::HashMap;

/// 探针里的一个受管会话（时间为毫秒）。
pub(crate) struct RawSession {
    pub name: String,
    pub createdAt: u64,
    pub lastActivity: u64,
    pub attachedClients: u32,
    pub command: Option<String>,
    /// 活动窗格的当前目录。
    pub cwd: Option<String>,
    /// 活动窗格中 CLI Agent 经终端标题上报的会话标题（清洗掉前缀符号与主机名等非标题内容）。
    pub title: Option<String>,
}

/// 探针的原始结果。
pub(crate) struct ProbeData {
    pub system: String,
    pub tmuxInstalled: bool,
    /// `tmux -V` 去掉前缀后的版本文本（如 `3.5a`）。
    pub tmuxVersionText: Option<String>,
    pub tmuxVersion: Option<(u32, u32)>,
    pub terminfo: Terminfo,
    pub killsUserProcesses: bool,
    pub user: String,
    /// `/etc/os-release` 的 `ID` 与 `ID_LIKE` 词。
    pub osIds: Vec<String>,
    pub sessions: Vec<RawSession>,
}

impl ProbeData {
    pub(crate) fn tmuxUsable(&self) -> bool {
        self.tmuxVersion.is_some_and(versionUsable)
    }
}

/// 只读探针脚本：每行 `键=值`，会话行以 `S|` 开头（字段依次为创建时间、最近活动、附着数、前台命令、当前目录、会话名；名字放最后且字符集受限，目录可含 `|` 故按首尾切分，tmux 在非 UTF-8 环境会把制表符替换成下划线，故不用制表符）。无 `loginctl`、`tmux` 等时对应项留空，整体始终以 0 退出。
fn script() -> String {
    format!(
        r#"echo "uname=$(uname -sm 2>/dev/null)"
v=$(tmux -V 2>/dev/null) && echo "tmux=$v"
if infocmp tmux-256color >/dev/null 2>&1; then echo terminfo=tmux-256color; else echo terminfo=screen-256color; fi
( . /etc/os-release 2>/dev/null; echo "osId=${{ID:-}}"; echo "osLike=${{ID_LIKE:-}}" )
u=$(id -un 2>/dev/null)
echo "user=$u"
echo "uid=$(id -u 2>/dev/null)"
if command -v loginctl >/dev/null 2>&1; then
  echo "kill=$(loginctl show -p KillUserProcesses --value 2>/dev/null)"
  echo "linger=$(loginctl show-user "$u" -p Linger --value 2>/dev/null)"
fi
{tmuxBase} -u list-sessions -F "S|#{{session_created}}|#{{session_activity}}|#{{session_attached}}|#{{pane_current_command}}|#{{pane_current_path}}|#{{session_name}}" 2>/dev/null
{tmuxBase} -u list-sessions -F "T|#{{session_name}}|#{{pane_title}}" 2>/dev/null
exit 0"#
    )
}

/// 执行探针并解析。未连接返回 409 `NOT_CONNECTED`。
pub(crate) async fn collect(pool: &ConnectionPool, hostId: &str) -> Result<ProbeData, RemoteError> {
    let output = pool.exec(hostId, &shWrap(&script()), ExecOptions::default()).await?;
    if output.exitStatus != Some(0) {
        return Err(RemoteError::new(502, None, "远端探针执行失败"));
    }
    Ok(parse(&output.stdoutText()))
}

fn parse(text: &str) -> ProbeData {
    let mut data = ProbeData {
        system: String::new(),
        tmuxInstalled: false,
        tmuxVersionText: None,
        tmuxVersion: None,
        terminfo: Terminfo::Screen256,
        killsUserProcesses: false,
        user: String::new(),
        osIds: Vec::new(),
        sessions: Vec::new(),
    };
    let (mut kill, mut linger, mut uid, mut osId, mut osLike) = (String::new(), String::new(), String::new(), String::new(), String::new());
    let mut paneTitles: HashMap<String, String> = HashMap::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("S|") {
            data.sessions.extend(parseSession(rest));
            continue;
        }
        if let Some(rest) = line.strip_prefix("T|") {
            if let Some((name, rawTitle)) = rest.split_once('|')
                && validSessionName(name)
            {
                paneTitles.insert(name.to_owned(), rawTitle.to_owned());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key {
            "uname" => data.system = value.to_owned(),
            "tmux" => {
                data.tmuxInstalled = true;
                data.tmuxVersion = parseVersion(value);
                data.tmuxVersionText = Some(value.strip_prefix("tmux ").unwrap_or(value).to_owned());
            }
            "terminfo" if value == "tmux-256color" => data.terminfo = Terminfo::Tmux256,
            "user" => data.user = value.to_owned(),
            "uid" => uid = value.to_owned(),
            "kill" => kill = value.to_owned(),
            "linger" => linger = value.to_owned(),
            "osId" => osId = value.to_owned(),
            "osLike" => osLike = value.to_owned(),
            _ => {}
        }
    }
    // 登录会话退出会杀掉用户进程，且该用户没有开启 linger：tmux 也无法保活（root 默认在排除名单内）。
    data.killsUserProcesses = kill == "yes" && linger == "no" && uid != "0";
    data.osIds = std::iter::once(osId.as_str()).chain(osLike.split_whitespace()).filter(|s| !s.is_empty()).map(str::to_ascii_lowercase).collect();
    for session in &mut data.sessions {
        if let Some(raw) = paneTitles.get(&session.name) {
            session.title = cleanCliPaneTitle(session.command.as_deref(), raw);
        }
    }
    data
}

/// 进程名是否像 CLI Agent（`claude`、`agy`、`codex`、`node`/`bun`，或 Claude Code 原生二进制的版本号进程名如 `2.1.339`）。
fn isCliCommand(command: Option<&str>) -> bool {
    let Some(cmd) = command.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = cmd.to_ascii_lowercase();
    if matches!(lower.as_str(), "claude" | "claude-code" | "agy" | "codex" | "node" | "bun") {
        return true;
    }
    // Claude Code 2.1.x 原生二进制在 Linux 上 `/proc/<pid>/comm` 常显示为版本号（如 `2.1.339`）
    cmd.contains('.') && cmd.chars().next().is_some_and(|c| c.is_ascii_digit()) && cmd.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-'))
}

/// 从 tmux `#{pane_title}` 清洗 Claude Code / CLI Agent 上报的会话标题（去掉 `✳ ` 与盲文转圈前缀，过滤通用程序名与主机名）。
fn cleanCliPaneTitle(command: Option<&str>, raw: &str) -> Option<String> {
    if !isCliCommand(command) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Claude Code 在终端标题前附加 `✳ `（空闲）或盲文转圈字符（工作中）
    let mut chars = trimmed.chars();
    let stripped = match chars.next() {
        Some(c) if matches!(c, '✳' | '✻' | '✽' | '✶' | '✢' | '·' | '*') || ('\u{2800}'..='\u{28FF}').contains(&c) => {
            if chars.next().is_some_and(char::is_whitespace) {
                chars.as_str().trim()
            } else {
                trimmed
            }
        }
        _ => trimmed,
    };
    let cleaned: String = stripped.chars().filter(|c| !c.is_control()).take(80).collect::<String>().trim().to_owned();
    if cleaned.is_empty() || cleaned.starts_with('/') || cleaned.starts_with('~') {
        return None;
    }
    let lower = cleaned.to_ascii_lowercase();
    if matches!(lower.as_str(), "claude" | "claude code" | "agy" | "antigravity" | "codex") {
        return None;
    }
    // 排除 shell 默认的 `user@host:path` 形式标题
    if cleaned.contains('@') && cleaned.contains(':') && !cleaned.contains(' ') {
        return None;
    }
    Some(cleaned)
}

/// 只保留受管会话名（`coda-` 前缀且字符集安全）：同一 socket 上用户自建的会话不列出，也无法接入。
fn parseSession(rest: &str) -> Option<RawSession> {
    let (rest, name) = rest.rsplit_once('|')?;
    if !validSessionName(name) {
        return None;
    }
    let mut fields = rest.splitn(5, '|');
    let created: u64 = fields.next()?.trim().parse().ok()?;
    let activity: u64 = fields.next()?.trim().parse().ok()?;
    let attached: u32 = fields.next()?.trim().parse().ok()?;
    let nonEmpty = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    let command = nonEmpty(fields.next()?.trim());
    let cwd = nonEmpty(fields.next()?);
    Some(RawSession { name: name.to_owned(), createdAt: created * 1000, lastActivity: activity * 1000, attachedClients: attached, command, cwd, title: None })
}

/// 按发行版给出安装 tmux 的明文命令（由用户确认后在可见终端里执行）。
pub(crate) fn installCommand(osIds: &[String]) -> Option<String> {
    osIds.iter().find_map(|id| packageCommand(id)).map(str::to_owned)
}

fn packageCommand(id: &str) -> Option<&'static str> {
    match id {
        "debian" | "ubuntu" => Some("sudo apt-get update && sudo apt-get install -y tmux"),
        "fedora" | "rhel" | "centos" | "rocky" | "almalinux" => Some("sudo dnf install -y tmux"),
        "alpine" => Some("sudo apk add tmux"),
        "arch" => Some("sudo pacman -S --noconfirm tmux"),
        id if id.starts_with("opensuse") || id == "suse" || id == "sles" => Some("sudo zypper install -y tmux"),
        _ => None,
    }
}

/// 开启 linger 的命令（用户名含特殊字符时加引号）。
pub(crate) fn lingerCommand(user: &str) -> String {
    let plain = !user.is_empty() && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
    format!("loginctl enable-linger {}", if plain { user.to_owned() } else { shellQuote(user) })
}
