//! 本机文件的安全打开（不跟随链接），以及远端回收目录 `<cacheRoot>/trash/<bindingId>/<日期>/<批次>/` 的列出与恢复
//! （旧版推送文件时留下的批次，由远端按保留期清理）。

use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::{RemoteError, RemoteHub};
use super::remoteScan::runSh;
use std::time::Duration;

#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// 带重解析属性（含 OneDrive 等云文件这类非链接重解析点）。
#[cfg(windows)]
fn hasReparseAttr(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

/// 真目录：不跟随的元数据上 `is_dir()` 在 Windows 只排除链接类重解析点（符号链接、目录联接），
/// OneDrive 等云目录同样带重解析属性，但不是链接，照常当目录。
fn isRealDir(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_dir()
}

/// 普通文件：`is_file()` 已排除符号链接与目录联接；云文件（非链接重解析点）照常当普通文件。
fn isRealFile(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_file()
}

#[cfg(unix)]
fn unixOpenFlags() -> i32 {
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "dragonfly", target_os = "openbsd", target_os = "netbsd"))]
    {
        // BSD/macOS：`O_NONBLOCK | O_NOFOLLOW`
        0x4 | 0x100
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let nonblock: i32 = if cfg!(any(target_arch = "mips", target_arch = "mips64", target_arch = "mips32r6", target_arch = "mips64r6")) {
            0o200
        } else if cfg!(any(target_arch = "sparc", target_arch = "sparc64")) {
            0x4000
        } else {
            0o4000
        };
        let nofollow: i32 = if cfg!(any(target_arch = "aarch64", target_arch = "arm", target_arch = "powerpc", target_arch = "powerpc64", target_arch = "m68k")) {
            0o100000
        } else {
            0o400000
        };
        nonblock | nofollow
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "linux",
        target_os = "android"
    )))]
    {
        0
    }
}

/// 逐段校验 `localRoot` 内部路径分量并原子防跟随打开普通文件（不限制 `localRoot` 祖先目录软链）。
pub(in crate::remote) fn openRegularNoFollow(localRoot: &std::path::Path, rel: &str) -> std::io::Result<std::fs::File> {
    if !super::names::validRelPath(rel) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "非法相对路径"));
    }
    let mut parts = rel.split('/').peekable();
    let mut cur = localRoot.to_path_buf();
    while let Some(part) = parts.next() {
        let mut comps = std::path::Path::new(part).components();
        if !matches!((comps.next(), comps.next()), (Some(std::path::Component::Normal(_)), None)) {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "非法路径分量"));
        }
        cur.push(part);
        if parts.peek().is_some() {
            let dirMeta = std::fs::symlink_metadata(&cur)?;
            if !isRealDir(&dirMeta) {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "路径包含符号链接或非目录"));
            }
        }
    }
    let before = std::fs::symlink_metadata(&cur)?;
    if !isRealFile(&before) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "非普通文件"));
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    // 不带重解析属性的普通文件按 OPEN_REPARSE_POINT 打开：期间被换成链接也只会打开链接本身，下面的类型检查会拒绝。
    // 云文件带这个标志会绕过云筛选器，改为正常打开，打开后再核对仍是同一个文件。
    #[cfg(windows)]
    if !hasReparseAttr(&before) {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let flags = unixOpenFlags();
        if flags != 0 {
            opts.custom_flags(flags);
        }
    }
    let file = opts.open(&cur)?;
    let after = file.metadata()?;
    if !isRealFile(&after) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "非普通文件"));
    }
    #[cfg(windows)]
    if hasReparseAttr(&before) {
        use std::os::windows::fs::MetadataExt;
        if !hasReparseAttr(&after) || before.creation_time() != after.creation_time() || before.last_write_time() != after.last_write_time() || before.file_size() != after.file_size() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "文件在读取前被替换"));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "文件在读取前被替换"));
        }
    }
    Ok(file)
}

/// 远端回收批次（供 `listTrash`）：`(批次号, 时间, 原因, 文件数, 字节数, 样本)`。
pub(crate) type RemoteTrashBatch = (String, i64, String, u32, u64, Vec<String>);

pub(crate) async fn listRemoteTrash(hub: &RemoteHub, hostId: &str, bindingId: &str) -> Result<Vec<RemoteTrashBatch>, RemoteError> {
    let script = format!(
        "T=\"{cacheRootExpr}/trash/{bindingId}\"\n[ -d \"$T\" ] || exit 0\ncd \"$T\" || exit 0\nfind . -mindepth 3 \\( -type f -o -type l \\) -not -name .reason -printf '%P\\0%s\\0%T@\\0' 2>/dev/null\nfor r in */*/.reason; do [ -f \"$r\" ] && printf 'R\\0%s\\0%s\\0' \"$r\" \"$(cat \"$r\")\"; done\nexit 0\n"
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(60)).await?;
    Ok(parseRemoteTrash(&out))
}

fn parseRemoteTrash(data: &[u8]) -> Vec<RemoteTrashBatch> {
    let parts: Vec<String> = data.split(|b| *b == 0).map(|f| String::from_utf8_lossy(f).into_owned()).collect();
    let mut batches: std::collections::BTreeMap<String, RemoteTrashBatch> = Default::default();
    let mut reasons = std::collections::HashMap::new();
    let mut i = 0;
    while i + 2 < parts.len() {
        if parts[i] == "R" {
            reasons.insert(parts[i + 1].trim_end_matches("/.reason").to_owned(), parts[i + 2].clone());
        } else {
            let (path, size, mtime) = (&parts[i], parts[i + 1].parse::<u64>().unwrap_or(0), parts[i + 2].parse::<f64>().unwrap_or(0.0));
            let mut seg = path.splitn(3, '/');
            let (date, id, rest) = (seg.next().unwrap_or(""), seg.next().unwrap_or(""), seg.next().unwrap_or(""));
            let entry = batches.entry(format!("{date}/{id}")).or_insert_with(|| (id.to_owned(), (mtime * 1000.0) as i64, String::new(), 0, 0, Vec::new()));
            entry.3 += 1;
            entry.4 += size;
            if entry.5.len() < 20 {
                entry.5.push(rest.to_owned());
            }
        }
        i += 3;
    }
    batches.into_iter().map(|(key, mut b)| {
        b.2 = reasons.get(&key).cloned().unwrap_or_else(|| "overwrite".to_owned());
        b
    }).collect()
}

/// 把远端回收批次恢复到原位（目标已存在的先覆盖，覆盖前不再二次回收：恢复本身即撤销）。
pub(crate) async fn restoreRemoteBatch(hub: &RemoteHub, hostId: &str, root: &str, bindingId: &str, batchId: &str) -> Result<u32, RemoteError> {
    if !batchId.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(RemoteError::bad("批次号无效"));
    }
    // 回收目录里既有文件也有符号链接（`keep` 两种都收），两种都恢复。目标或源是符号链接时先删目标，
    // 避免 `cp` 顺着目标处的链接写到同步根之外。任何一项没恢复成功就保留整个批次并报错（回收批次可能是唯一的副本），
    // 已恢复的项重试时会被同样覆盖，不受影响。
    let script = format!(
        "R={root}\nn=0\nfailed=0\nfor d in \"{cacheRootExpr}/trash/{bindingId}\"/*/{batchId}; do\n  [ -d \"$d\" ] || continue\n  cd \"$d\" || {{ failed=1; continue; }}\n  if find . \\( -type f -o -type l \\) -not -name .reason -print0 | xargs -0 -r sh -c 'for f; do mkdir -p \"$(dirname \"$0/$f\")\" || exit 1; if [ -L \"$f\" ] || [ -L \"$0/$f\" ]; then rm -f -- \"$0/$f\" || exit 1; fi; cp -a \"$f\" \"$0/$f\" || exit 1; done' \"$R\"; then\n    n=$((n + $(find . \\( -type f -o -type l \\) -not -name .reason | wc -l)))\n    cd /; rm -rf \"$d\"\n  else\n    failed=1; cd /\n  fi\ndone\necho \"$n $failed\"\nexit 0\n",
        root = shellQuote(root)
    );
    let out = runSh(hub, hostId, &script, None, Duration::from_secs(300)).await?;
    let text = String::from_utf8_lossy(&out);
    let mut fields = text.split_whitespace();
    let restored = fields.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    if fields.next() != Some("0") {
        return Err(RemoteError::new(502, None, "部分文件没能恢复到原位，回收批次已保留，可排除原因后重试"));
    }
    Ok(restored)
}
