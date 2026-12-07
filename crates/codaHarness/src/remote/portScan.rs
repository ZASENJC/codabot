//! 远端监听端口发现（`GET /hosts/:hostId/ports`）：优先 `ss -ltnp`，没有 `ss` 时读 `/proc/net/tcp{,6}`
//! 并经 `/proc/*/fd` 把监听套接字对应到进程；随后读各进程的名字与工作目录，供界面标出「当前工程」起的服务。
//! 非 root 登录时只看得到自己进程的归属，其余端口照常列出、不带进程信息。远端输出是不可信文字：
//! 进程名与目录去控制字符并截断。

use super::api::ListeningPort;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr};

/// 一次最多补读详情的进程数。
const maxDetailPids: usize = 64;
/// 进程名与工作目录的最大字符数。
const nameChars: usize = 64;
const cwdChars: usize = 512;

/// 扫描方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScanMethod {
    Ss,
    Proc,
    /// 远端既没有 `ss` 也读不到 `/proc/net/tcp`（如非 Linux 主机）。
    None,
}

impl ScanMethod {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Ss => "ss",
            Self::Proc => "proc",
            Self::None => "none",
        }
    }
}

/// 第一步：列出监听套接字。行格式（制表符分隔）：
/// `M <方式>`；`S <本地地址:端口> <进程列>`（ss）；`P <十六进制地址:端口> <inode>` 与 `F /proc/<pid>/fd socket:[<inode>]`（/proc）。
pub(crate) fn scanCommand() -> &'static str {
    concat!(
        "if command -v ss >/dev/null 2>&1; then ",
        "printf 'M\\tss\\n'; ",
        "ss -ltnp 2>/dev/null | tail -n +2 | awk '{ printf \"S\\t%s\\t\", $4; for (i = 6; i <= NF; i++) printf \"%s \", $i; printf \"\\n\" }'; ",
        "elif [ -r /proc/net/tcp ]; then ",
        "printf 'M\\tproc\\n'; ",
        "awk 'FNR > 1 && $4 == \"0A\" { printf \"P\\t%s\\t%s\\n\", $2, $10 }' /proc/net/tcp /proc/net/tcp6 2>/dev/null; ",
        "find /proc/[0-9]*/fd -maxdepth 1 -lname 'socket:*' -printf 'F\\t%h\\t%l\\n' 2>/dev/null; ",
        "else printf 'M\\tnone\\n'; fi; true"
    )
}

/// 第二步：补读进程名与工作目录。行格式：`C <pid> <comm> <cwd>`。
pub(crate) fn detailCommand(pids: &[u32]) -> Option<String> {
    if pids.is_empty() {
        return None;
    }
    let list: Vec<String> = pids.iter().take(maxDetailPids).map(u32::to_string).collect();
    Some(format!(
        "for p in {}; do c=$(cat /proc/$p/comm 2>/dev/null); d=$(readlink /proc/$p/cwd 2>/dev/null); printf 'C\\t%s\\t%s\\t%s\\n' \"$p\" \"$c\" \"$d\"; done; true",
        list.join(" ")
    ))
}

/// 一个监听套接字。
#[derive(Clone, Debug)]
struct Socket {
    address: String,
    port: u16,
    pids: Vec<u32>,
    name: Option<String>,
}

/// 第一步的解析结果。
pub(crate) struct Scan {
    pub(crate) method: ScanMethod,
    sockets: Vec<Socket>,
}

impl Scan {
    /// 需要补读详情的进程（去重、保持出现顺序）。
    pub(crate) fn pids(&self) -> Vec<u32> {
        let mut seen = BTreeSet::new();
        self.sockets.iter().flat_map(|s| s.pids.iter().copied()).filter(|p| seen.insert(*p)).collect()
    }
}

fn clean(raw: &str, limit: usize) -> Option<String> {
    let text: String = raw.trim().chars().filter(|c| !c.is_control()).take(limit).collect();
    (!text.is_empty()).then_some(text)
}

/// 归一绑定地址：去掉方括号与网卡后缀（`%lo`），`*` 视为 IPv4 任意地址，IPv4 映射的 IPv6 还原为 IPv4。
fn normalizeAddress(raw: &str) -> String {
    let bare = raw.trim_start_matches('[').trim_end_matches(']');
    let bare = bare.split('%').next().unwrap_or(bare);
    if bare == "*" {
        return "0.0.0.0".to_owned();
    }
    if let Ok(v6) = bare.parse::<Ipv6Addr>() {
        if let Some(v4) = v6.to_ipv4_mapped() {
            return v4.to_string();
        }
        return v6.to_string();
    }
    bare.to_owned()
}

/// `ss` 的本地地址列：`127.0.0.1:5173`、`*:80`、`[::]:22`、`127.0.0.53%lo:53`。
fn splitHostPort(local: &str) -> Option<(String, u16)> {
    let (host, port) = local.rsplit_once(':')?;
    let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
    Some((normalizeAddress(host), port))
}

/// `ss -p` 的进程列：`users:(("node",pid=1234,fd=21),("node",pid=1235,fd=21))`。
fn parseUsers(rest: &str) -> (Vec<u32>, Option<String>) {
    let mut pids = Vec::new();
    let mut name = None;
    for part in rest.split("pid=").skip(1) {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(pid) = digits.parse() {
            pids.push(pid);
        }
    }
    if let Some(start) = rest.find("((\"") {
        let tail = &rest[start + 3..];
        if let Some(end) = tail.find('"') {
            name = clean(&tail[..end], nameChars);
        }
    }
    (pids, name)
}

/// `/proc/net/tcp*` 的本地地址：IPv4 为 8 位、IPv6 为 32 位十六进制，按 32 位字以主机字节序（小端）书写；端口为大端十六进制。
fn parseProcAddress(raw: &str) -> Option<(String, u16)> {
    let (hex, port) = raw.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok().filter(|p| *p > 0)?;
    let words: Option<Vec<[u8; 4]>> = (0..hex.len() / 8).map(|i| u32::from_str_radix(hex.get(i * 8..i * 8 + 8)?, 16).ok().map(u32::to_le_bytes)).collect();
    let words = words?;
    let address = match (hex.len(), words.as_slice()) {
        (8, [w]) => Ipv4Addr::from(*w).to_string(),
        (32, [a, b, c, d]) => {
            let mut bytes = [0u8; 16];
            for (i, w) in [a, b, c, d].iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&w[..]);
            }
            normalizeAddress(&Ipv6Addr::from(bytes).to_string())
        }
        _ => return None,
    };
    Some((address, port))
}

/// 解析第一步输出。
pub(crate) fn parseScan(text: &str) -> Scan {
    let mut method = ScanMethod::None;
    let mut sockets = Vec::new();
    let mut procSockets: Vec<(String, u16, String)> = Vec::new();
    let mut inodePids: HashMap<String, Vec<u32>> = HashMap::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields.as_slice() {
            ["M", "ss"] => method = ScanMethod::Ss,
            ["M", "proc"] => method = ScanMethod::Proc,
            ["S", local, rest @ ..] => {
                if let Some((address, port)) = splitHostPort(local) {
                    let (pids, name) = parseUsers(&rest.join("\t"));
                    sockets.push(Socket { address, port, pids, name });
                }
            }
            ["P", local, inode] => {
                if let Some((address, port)) = parseProcAddress(local) {
                    procSockets.push((address, port, (*inode).to_owned()));
                }
            }
            ["F", dir, link] => {
                let pid = dir.strip_prefix("/proc/").and_then(|d| d.strip_suffix("/fd")).and_then(|p| p.parse::<u32>().ok());
                let inode = link.strip_prefix("socket:[").and_then(|l| l.strip_suffix(']'));
                if let (Some(pid), Some(inode)) = (pid, inode) {
                    inodePids.entry(inode.to_owned()).or_default().push(pid);
                }
            }
            _ => {}
        }
    }
    for (address, port, inode) in procSockets {
        let pids = if inode == "0" { Vec::new() } else { inodePids.get(&inode).cloned().unwrap_or_default() };
        sockets.push(Socket { address, port, pids, name: None });
    }
    Scan { method, sockets }
}

/// 解析第二步输出：pid → （进程名，工作目录）。
pub(crate) fn parseDetails(text: &str) -> HashMap<u32, (Option<String>, Option<String>)> {
    text.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\t');
            if fields.next()? != "C" {
                return None;
            }
            let pid: u32 = fields.next()?.parse().ok()?;
            let comm = clean(fields.next().unwrap_or(""), nameChars);
            let cwd = clean(fields.next().unwrap_or(""), cwdChars).filter(|d| d.starts_with('/'));
            Some((pid, (comm, cwd)))
        })
        .collect()
}

/// 同一端口上合并后的套接字。
#[derive(Default)]
struct PortSlot {
    addresses: BTreeSet<String>,
    pids: Vec<u32>,
    name: Option<String>,
}

fn isLoopback(address: &str) -> bool {
    address.parse::<Ipv4Addr>().is_ok_and(|a| a.is_loopback()) || address == "::1"
}

/// 转发时连向的远端地址：绑定了 `127.0.0.1` 或任意地址时用 `127.0.0.1`；只绑定 IPv6 回环或 IPv6 任意地址时用 `::1`；
/// 否则用它实际绑定的地址（如 `127.0.0.53`、内网地址）。
fn connectHostOf(addresses: &BTreeSet<String>) -> String {
    if addresses.contains("127.0.0.1") || addresses.contains("0.0.0.0") {
        return "127.0.0.1".to_owned();
    }
    if addresses.contains("::1") || addresses.contains("::") {
        return "::1".to_owned();
    }
    addresses.iter().next().cloned().unwrap_or_else(|| "127.0.0.1".to_owned())
}

/// 按端口合并（同一端口常同时监听 IPv4 与 IPv6），补上进程信息，按端口号排序。
pub(crate) fn assemble(scan: &Scan, details: &HashMap<u32, (Option<String>, Option<String>)>) -> Vec<ListeningPort> {
    let mut byPort: BTreeMap<u16, PortSlot> = BTreeMap::new();
    for socket in &scan.sockets {
        let slot = byPort.entry(socket.port).or_default();
        slot.addresses.insert(socket.address.clone());
        for pid in &socket.pids {
            if !slot.pids.contains(pid) {
                slot.pids.push(*pid);
            }
        }
        if slot.name.is_none() {
            slot.name = socket.name.clone();
        }
    }
    byPort
        .into_iter()
        .map(|(port, PortSlot { addresses, pids, name })| {
            let pid = pids.first().copied();
            let (comm, cwd) = pid.and_then(|p| details.get(&p).cloned()).unwrap_or((None, None));
            ListeningPort {
                port,
                connectHost: connectHostOf(&addresses),
                loopbackOnly: addresses.iter().all(|a| isLoopback(a)),
                addresses: addresses.into_iter().collect(),
                process: name.or(comm),
                pid,
                cwd,
            }
        })
        .collect()
}
