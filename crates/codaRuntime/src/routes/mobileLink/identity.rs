//! 设备唯一标识符（对照 `utils/mobileLink/deviceIdentity.ts`）、本机主机名与局域网私有 IPv4 枚举。
#![allow(non_snake_case, non_upper_case_globals)]

use coda_core::storage::{ScopedFiles, WriteMode};
use ring::digest::{SHA256, digest};
use std::{collections::HashSet, net::Ipv4Addr, path::Path, sync::OnceLock};
#[cfg(any(target_os = "macos", windows))]
use std::{
    io::Read as _,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use uuid::Uuid;

static cachedHardwareId: OnceLock<String> = OnceLock::new();
#[cfg(any(target_os = "macos", windows))]
const cmdTimeout: Duration = Duration::from_secs(2);
#[cfg(any(target_os = "macos", windows))]
const cmdMaxOutputBytes: usize = 64 * 1024;

#[cfg(any(target_os = "macos", windows))]
fn runCommandBounded(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const createNoWindow: u32 = 0x0800_0000;
        // 工作目录切离安装目录，免得占住目录挡住更新换包。
        cmd.current_dir(coda_core::path::windowsNeutralWorkingDir())
            .creation_flags(createNoWindow);
    }
    let mut child = cmd.spawn().ok()?;
    // Job 不可用时照常读取，不能因此退回随机设备标识。
    #[cfg(windows)]
    let job = coda_core::supervisor::processGroup::Group::tryAdopt(
        std::os::windows::io::AsRawHandle::as_raw_handle(&child),
    );
    let stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut limited = stdout.take((cmdMaxOutputBytes + 1) as u64);
        let _ = limited.read_to_end(&mut buf);
        buf
    });
    let deadline = Instant::now() + cmdTimeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    #[cfg(windows)]
                    if let Some(job) = &job {
                        let _ = job.terminate();
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                #[cfg(windows)]
                if let Some(job) = &job {
                    let _ = job.terminate();
                }
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    #[cfg(windows)]
    if let Some(job) = job {
        let _ = job.terminate();
    }
    let output = reader.join().ok()?;
    let st = status?;
    if !st.success() || output.len() > cmdMaxOutputBytes {
        return None;
    }
    Some(output)
}

pub(crate) fn isValidDeviceUuid(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 36 && Uuid::parse_str(trimmed).is_ok()
}

/// 与 `deviceIdentity.ts` 的 `deriveDeterministicDeviceUuid` 逐字节一致。
pub(crate) fn deriveDeterministicDeviceUuid(seed: &str) -> String {
    let mut input = Vec::with_capacity(22 + seed.len());
    input.extend_from_slice(b"codaDeviceUniqueId:v2:");
    input.extend_from_slice(seed.as_bytes());
    let hash = digest(&SHA256, &input);
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&hash.as_ref()[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Uuid::from_bytes(bytes).hyphenated().to_string()
}

fn readPlatformUniqueSeed() -> Option<String> {
    if let Ok(envSeed) = std::env::var("CODA_DEVICE_UNIQUE_ID") {
        let trimmed = envSeed.trim();
        if !trimmed.is_empty() {
            return Some(format!("env:{trimmed}"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(stdout) =
            runCommandBounded("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"])
            && let Ok(text) = String::from_utf8(stdout)
        {
            for line in text.lines() {
                if let Some(pos) = line.to_ascii_lowercase().find("\"ioplatformuuid\"") {
                    let rest = &line[pos + "\"ioplatformuuid\"".len()..];
                    if let Some(eq) = rest.find('=') {
                        let rhs = rest[eq + 1..].trim();
                        if let Some(inner) = rhs.strip_prefix('"').and_then(|s| s.split('"').next())
                        {
                            let id = inner.trim().to_ascii_lowercase();
                            if id.len() >= 8 {
                                return Some(format!("darwin:{id}"));
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(stdout) = runCommandBounded(
            "reg.exe",
            &[
                "query",
                r"HKLM\SOFTWARE\Microsoft\Cryptography",
                "/v",
                "MachineGuid",
            ],
        ) && let Ok(text) = String::from_utf8(stdout)
        {
            for line in text.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 3
                    && parts[0].eq_ignore_ascii_case("MachineGuid")
                    && parts[1].eq_ignore_ascii_case("REG_SZ")
                {
                    let id = parts[2].trim().to_ascii_lowercase();
                    if id.len() >= 8 {
                        return Some(format!("win32:{id}"));
                    }
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    {
        for candidate in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
            if let Ok(raw) = std::fs::read_to_string(candidate) {
                let first = raw
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if first.len() >= 16 && !first.bytes().all(|b| b == b'0') {
                    return Some(format!("linux:{first}"));
                }
            }
        }
    }

    None
}

/// 取得本机确定性 UUID，与 TS `getUniqueDeviceId()` 完全一致；硬件标识不可读时回退 `<dataDir>/deviceUniqueId`。
pub(crate) fn getUniqueDeviceId(dataDir: &Path) -> String {
    if let Some(id) = cachedHardwareId.get() {
        return id.clone();
    }
    if let Some(seed) = readPlatformUniqueSeed() {
        let derived = deriveDeterministicDeviceUuid(&seed);
        let _ = cachedHardwareId.set(derived.clone());
        return derived;
    }

    if let Ok(files) = ScopedFiles::openUnleased(dataDir) {
        if let Ok(bytes) = files.read("deviceUniqueId", 4096)
            && let Ok(text) = String::from_utf8(bytes)
        {
            let saved = text.trim();
            if saved.len() >= 16 {
                let derived = deriveDeterministicDeviceUuid(&format!("fallback:{saved}"));
                let _ = cachedHardwareId.set(derived.clone());
                return derived;
            }
        }
        let generatedSeed = Uuid::new_v4().to_string();
        let _ = files.write(
            "deviceUniqueId",
            generatedSeed.as_bytes(),
            WriteMode::Atomic,
            None,
        );
        let derived = deriveDeterministicDeviceUuid(&format!("fallback:{generatedSeed}"));
        let _ = cachedHardwareId.set(derived.clone());
        return derived;
    }

    let generatedSeed = Uuid::new_v4().to_string();
    let derived = deriveDeterministicDeviceUuid(&format!("fallback:{generatedSeed}"));
    let _ = cachedHardwareId.set(derived.clone());
    derived
}

/// 对应 Node `process.platform`。
pub(crate) fn nodePlatform() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "darwin"
    }
    #[cfg(target_os = "windows")]
    {
        "win32"
    }
    #[cfg(target_os = "linux")]
    {
        "linux"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
    {
        std::env::consts::OS
    }
}

/// 对应 Node `os.hostname()`。
pub(crate) fn hostName() -> String {
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `gethostname` writes at most `buf.len()` bytes into valid writable buffer.
        let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast::<libc::c_char>(), buf.len()) };
        if rc == 0 {
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            if let Ok(name) = std::str::from_utf8(&buf[..len]) {
                let trimmed = name.trim();
                if !trimmed.is_empty() {
                    return trimmed.to_owned();
                }
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(name) = std::env::var("COMPUTERNAME") {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
    }
    "Coda Bot".to_owned()
}

fn isPrivateLanIpv4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    a == 10
        || (a == 192 && b == 168)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 100 && (64..=127).contains(&b))
}

/// 枚举本机非回环私有 IPv4 地址并格式化为 `https://<ip>:<port>`，`192.168.*` 排在前面并去重。
pub(crate) fn listLanHttpsAddresses(port: u16) -> Vec<String> {
    if port == 0 {
        return Vec::new();
    }
    let mut ips = collectPrivateIpv4();
    ips.sort_by_key(|ip| {
        let [a, b, _, _] = ip.octets();
        !(a == 192 && b == 168)
    });
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for ip in ips {
        if seen.insert(ip) {
            out.push(format!("https://{ip}:{port}"));
        }
    }
    out
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn collectPrivateIpv4() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    let mut ifap: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: `getifaddrs` allocates a linked list freed by `freeifaddrs` below.
    if unsafe { libc::getifaddrs(&mut ifap) } != 0 || ifap.is_null() {
        return out;
    }
    let mut cur = ifap;
    while !cur.is_null() {
        // SAFETY: `cur` is a non-null node from `getifaddrs`.
        let ifa = unsafe { &*cur };
        let flags = ifa.ifa_flags as i32;
        let isUp = (flags & libc::IFF_UP) != 0;
        let isLoopback = (flags & libc::IFF_LOOPBACK) != 0;
        if isUp && !isLoopback && !ifa.ifa_addr.is_null() {
            // SAFETY: `ifa_addr` is non-null; check `sa_family == AF_INET` before casting.
            let family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            if family == libc::AF_INET {
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                if !ip.is_loopback() && isPrivateLanIpv4(ip) {
                    out.push(ip);
                }
            }
        }
        cur = ifa.ifa_next;
    }
    // SAFETY: `ifap` was returned by `getifaddrs`.
    unsafe { libc::freeifaddrs(ifap) };
    out
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn collectPrivateIpv4() -> Vec<Ipv4Addr> {
    // ACT: Windows 避免新增 windows-sys 网络 feature 或外部依赖，解析 `ipconfig` 的 IPv4 行；
    // 后续若跨平台抽公共网络枚举模块可改为 GetAdaptersAddresses。
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if let Some(stdout) = runCommandBounded("ipconfig.exe", &[]) {
            let text = String::from_utf8_lossy(&stdout);
            for line in text.lines() {
                if let Some((_, rhs)) = line.rsplit_once(':') {
                    let candidate = rhs.split('(').next().unwrap_or(rhs).trim();
                    if let Ok(ip) = candidate.parse::<Ipv4Addr>()
                        && !ip.is_loopback()
                        && isPrivateLanIpv4(ip)
                    {
                        out.push(ip);
                    }
                }
            }
        }
    }
    out
}
