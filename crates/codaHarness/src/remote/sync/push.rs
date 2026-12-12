//! 推回传输（设计 §6.5、§6.6、§6.12）：本机待推回改动先送到远端缓存目录的暂存区，再由一条提交脚本逐个改名就位；
//! 被覆盖或删除的远端旧版本先移入远端回收目录 `<cacheRoot>/trash/<bindingId>/<日期>/<批次>/`。
//! 小批量走 SFTP 流水线，大批量走本机打包的 `tar` 流（远端解包到暂存区，不直接写工作树）。

use super::super::execStream::{StreamClass, StreamItem};
use super::super::remoteShell::{cacheRootExpr, shellQuote};
use super::super::sftp::{Governor, Piece, writeFile};
use super::super::syncApi::SyncTrashReason;
use super::super::{RemoteError, RemoteHub};
use super::model::{Entry, EntryKind, dateDir, nowMs};
use super::pack::{Compression, Progress, chooseCompression, smallBytes, smallFiles};
use super::remoteScan::runSh;
use super::remoteWatch::Tools;
use super::trash::reasonText;
use bytes::Bytes;
use russh_sftp::protocol::OpenFlags;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::mpsc;

const segmentRawBytes: u64 = 8 << 20;
const commitChunk: usize = 400;

#[derive(Clone)]
pub(crate) struct PushItem {
    pub rel: String,
    pub entry: Entry,
    /// 远端目标应有的可执行位（来自本机或 `state.db`）。
    pub exec: bool,
}

pub(crate) struct PushEnv<'a> {
    pub hub: &'a RemoteHub,
    pub hostId: &'a str,
    pub root: &'a str,
    pub localRoot: PathBuf,
    pub bindingId: &'a str,
    pub tools: Tools,
    pub progress: &'a Progress,
    pub reason: SyncTrashReason,
}

fn stageExpr(bindingId: &str, batch: &str) -> String {
    format!("\"{cacheRootExpr}/sync/{bindingId}/stage/{batch}\"")
}

fn trashExpr(bindingId: &str, batch: &str) -> String {
    format!("\"{cacheRootExpr}/trash/{bindingId}/{}/{batch}\"", dateDir(nowMs()))
}

/// 推送文件与删除；返回本批的远端回收批次号。
pub(crate) async fn pushItems(env: &PushEnv<'_>, files: Vec<PushItem>, deletes: Vec<String>) -> Result<String, RemoteError> {
    let batch = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
    let stage = stageExpr(env.bindingId, &batch);
    // 可选远端助手：已有远端版本的大文件按分块差分原地写入，其余走暂存区
    let files = super::super::helper::tryPushes(env, &batch, files).await;
    let (links, regular): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|f| f.entry.kind == EntryKind::Link);
    let landed = async {
        if !regular.is_empty() {
            prepareStage(env, &stage, &regular).await?;
            let total: u64 = regular.iter().map(|f| f.entry.size).sum();
            if regular.len() <= smallFiles && total <= smallBytes {
                uploadSftp(env, &batch, &regular).await?;
            } else {
                uploadPack(env, &stage, regular.clone()).await?;
            }
        }
        commit(env, &batch, &stage, &files, &links, &deletes).await
    }
    .await;
    // 成败都清掉本批暂存区：失败的批次下一轮会重新上传，留着只会让远端暂存目录每轮增长。
    let _ = runSh(env.hub, env.hostId, &format!("rm -rf -- {stage}\nexit 0\n"), None, Duration::from_secs(60)).await;
    landed?;
    Ok(batch)
}

async fn prepareStage(env: &PushEnv<'_>, stage: &str, files: &[PushItem]) -> Result<(), RemoteError> {
    let mut dirs = BTreeSet::new();
    for f in files {
        if let Some((dir, _)) = f.rel.rsplit_once('/') {
            dirs.insert(dir.to_owned());
        }
    }
    let mut list = Vec::new();
    for d in dirs {
        list.extend_from_slice(d.as_bytes());
        list.push(0);
    }
    let script = format!("S={stage}\nmkdir -p \"$S\" || exit 1\ncd \"$S\" || exit 1\nxargs -0 -r mkdir -p --\nexit 0\n");
    runSh(env.hub, env.hostId, &script, Some(list), Duration::from_secs(60)).await.map(|_| ())
}

async fn stageAbsolute(env: &PushEnv<'_>, batch: &str) -> Result<String, RemoteError> {
    let root = super::super::sweep::resolveRoot(env.hub, env.hostId).await?;
    Ok(format!("{root}/sync/{}/stage/{batch}", env.bindingId))
}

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

/// 读取普通文件且绝不跟随符号链接或目录联接。
fn readRegularNoFollow(localRoot: &std::path::Path, rel: &str) -> std::io::Result<Vec<u8>> {
    let mut file = openRegularNoFollow(localRoot, rel)?;
    let cap = file.metadata().map(|m| m.len() as usize).unwrap_or(0);
    let mut buf = Vec::with_capacity(cap);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

async fn uploadSftp(env: &PushEnv<'_>, batch: &str, files: &[PushItem]) -> Result<(), RemoteError> {
    let link = env.hub.sftpLink(env.hostId).await?;
    let stage = stageAbsolute(env, batch).await?;
    let gate = Arc::new(tokio::sync::Semaphore::new(32));
    let foreground = Arc::new(std::sync::atomic::AtomicBool::new(env.hub.humanActive(env.hostId)));
    let mut set = tokio::task::JoinSet::new();
    for f in files {
        let (link, gate) = (link.clone(), gate.clone());
        let localRoot = env.localRoot.clone();
        let rel = f.rel.clone();
        let path = format!("{stage}/{}", f.rel);
        let foreground = foreground.clone();
        let progress = f.entry.size;
        set.spawn(async move {
            let _p = gate.acquire_owned().await;
            let data = tokio::task::spawn_blocking(move || readRegularNoFollow(&localRoot, &rel)).await.map_err(|_| RemoteError::bad("读取本机文件失败"))?.map_err(|_| RemoteError::bad("读取本机文件失败"))?;
            let (tx, mut rx) = mpsc::channel(2);
            let sha = super::localScan::sha256Bytes(&data);
            let size = data.len() as u64;
            tx.send(Piece::Data(Bytes::from(data))).await.ok();
            tx.send(Piece::End { sha, size }).await.ok();
            let mut governor = Governor::new(move || foreground.load(Ordering::Relaxed));
            writeFile(&link, &path, OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::TRUNCATE, Some(0o644), &mut rx, &mut governor, |_| {}).await?;
            Ok::<u64, RemoteError>(progress)
        });
    }
    let mut failure = None;
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok(n)) => {
                env.progress.doneBytes.fetch_add(n, Ordering::Relaxed);
            }
            Ok(Err(e)) => failure = Some(e),
            Err(_) => failure = Some(RemoteError::new(500, None, "上传任务异常")),
        }
    }
    failure.map_or(Ok(()), Err)
}

struct ChanWriter(mpsc::Sender<Bytes>);

impl Write for ChanWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.blocking_send(Bytes::copy_from_slice(buf)).map_err(|_| std::io::Error::other("通道已关闭"))?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn buildTar(localRoot: PathBuf, files: Vec<PushItem>, comp: Compression, tx: mpsc::Sender<Bytes>) -> std::io::Result<()> {
    let sink = std::io::BufWriter::with_capacity(64 * 1024, ChanWriter(tx));
    match comp {
        Compression::Zstd => {
            let enc = zstd::stream::write::Encoder::new(sink, 3)?;
            let mut builder = tar::Builder::new(enc);
            appendAll(&mut builder, &localRoot, &files)?;
            builder.into_inner()?.finish()?.flush()
        }
        Compression::Gzip => {
            let enc = flate2::write::GzEncoder::new(sink, flate2::Compression::fast());
            let mut builder = tar::Builder::new(enc);
            appendAll(&mut builder, &localRoot, &files)?;
            builder.into_inner()?.finish()?.flush()
        }
        Compression::None => {
            let mut builder = tar::Builder::new(sink);
            appendAll(&mut builder, &localRoot, &files)?;
            builder.into_inner()?.flush()
        }
    }
}

fn appendAll<W: Write>(builder: &mut tar::Builder<W>, root: &std::path::Path, files: &[PushItem]) -> std::io::Result<()> {
    // 不跟随符号链接：逐段校验内部路径并经已核验句柄写入归档，避免打开前被替换为链接或指向根外文件
    builder.follow_symlinks(false);
    for f in files {
        let mut file = openRegularNoFollow(root, &f.rel)?;
        builder.append_file(&f.rel, &mut file)?;
    }
    Ok(())
}

fn segments(files: Vec<PushItem>) -> Vec<Vec<PushItem>> {
    let mut out = Vec::new();
    let mut cur = Vec::new();
    let mut bytes = 0u64;
    for f in files {
        if !cur.is_empty() && bytes + f.entry.size > segmentRawBytes {
            out.push(std::mem::take(&mut cur));
            bytes = 0;
        }
        bytes += f.entry.size;
        cur.push(f);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

async fn uploadPack(env: &PushEnv<'_>, stage: &str, files: Vec<PushItem>) -> Result<(), RemoteError> {
    let comp = chooseCompression(&env.tools);
    let decode = match comp {
        Compression::Zstd => "zstd -d -q -c | ",
        Compression::Gzip => "gzip -d -c | ",
        Compression::None => "",
    };
    for segment in segments(files) {
        let started = std::time::Instant::now();
        while env.hub.humanActive(env.hostId) && started.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let size: u64 = segment.iter().map(|f| f.entry.size).sum();
        let script = format!("cd {stage} || exit 3\n{decode}tar -x --no-same-owner --no-same-permissions -f -\n");
        let mut stream = env.hub.connections.openStream(env.hostId, &script, StreamClass::Bulk, Duration::from_secs(30)).await?;
        let input = stream.input();
        let (tx, mut rx) = mpsc::channel::<Bytes>(16);
        let (root, seg) = (env.localRoot.clone(), segment);
        let builder = tokio::task::spawn_blocking(move || buildTar(root, seg, comp, tx));
        let pump = tokio::spawn(async move {
            while let Some(chunk) = rx.recv().await {
                if input.write(chunk).await.is_err() {
                    return;
                }
            }
            input.finish().await;
        });
        let mut exit = None;
        while let Some(item) = stream.items.recv().await {
            if let StreamItem::Exit(code) = item {
                exit = code;
                break;
            }
        }
        let built = builder.await.map_err(|_| RemoteError::new(500, None, "打包任务异常"))?;
        let _ = pump.await;
        if built.is_err() || exit != Some(0) {
            return Err(RemoteError::new(502, Some("UPLOAD_FAILED"), "推回打包传输失败"));
        }
        env.progress.doneBytes.fetch_add(size, Ordering::Relaxed);
    }
    Ok(())
}

/// 提交脚本跑完全部步骤时最后打印的标记；`runSh` 不看退出码，缺这个标记即视为有文件没能就位。
const commitOk: &str = "codaSyncCommitOk";

/// 提交脚本：旧版本先入远端回收目录，再把暂存文件改名就位；删除同样先入回收目录。
/// 每步都写成独立命令：`set -e` 不会因 `a && b` 里前一条失败而退出，写成 `&&` 会把失败的落地报成成功。
async fn commit(env: &PushEnv<'_>, batch: &str, stage: &str, files: &[PushItem], links: &[PushItem], deletes: &[String]) -> Result<(), RemoteError> {
    let trash = trashExpr(env.bindingId, batch);
    let mut lines: Vec<String> = Vec::new();
    // 删除排在落地之前：本机把文件 `a` 换成目录 `a/…` 时，要先删掉远端的文件 `a` 才能建目录。
    for rel in deletes {
        let q = shellQuote(rel);
        lines.push(format!("keep {q}; rm -f -- \"$R\"/{q}"));
    }
    for f in files.iter().filter(|f| f.entry.kind == EntryKind::File) {
        let rel = shellQuote(&f.rel);
        lines.push(format!(
            "keep {rel}; mkdir -p \"$(dirname \"$R\"/{rel})\"; mv -f \"$S\"/{rel} \"$R\"/{rel}; chmod {} \"$R\"/{rel}",
            if f.exec { "755" } else { "644" }
        ));
    }
    for f in links {
        let rel = shellQuote(&f.rel);
        let target = shellQuote(f.entry.linkTarget.as_deref().unwrap_or(""));
        lines.push(format!("keep {rel}; mkdir -p \"$(dirname \"$R\"/{rel})\"; rm -f \"$R\"/{rel}.codaSync-tmp; ln -s {target} \"$R\"/{rel}.codaSync-tmp; mv -fT \"$R\"/{rel}.codaSync-tmp \"$R\"/{rel}"));
    }
    let header = format!(
        "R={root}\nS={stage}\nT={trash}\nmkdir -p \"$T\" && printf '%s' {reason} > \"$T/.reason\"\nkeep() {{ if [ -e \"$R\"/\"$1\" ] || [ -L \"$R\"/\"$1\" ]; then mkdir -p \"$(dirname \"$T\"/\"$1\")\"; ln \"$R\"/\"$1\" \"$T\"/\"$1\" 2>/dev/null || cp -a \"$R\"/\"$1\" \"$T\"/\"$1\"; fi; }}\n",
        root = shellQuote(env.root),
        reason = shellQuote(reasonText(env.reason))
    );
    for chunk in lines.chunks(commitChunk) {
        let script = format!("{header}set -e\n{}\nprintf '%s' {commitOk}\nexit 0\n", chunk.join("\n"));
        let out = runSh(env.hub, env.hostId, &script, None, Duration::from_secs(180)).await?;
        if !out.ends_with(commitOk.as_bytes()) {
            return Err(RemoteError::new(502, Some("UPLOAD_FAILED"), "推回落地失败：远端有文件未能就位"));
        }
    }
    Ok(())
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
