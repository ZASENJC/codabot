//! 拉取传输（设计 §6.5、§6.12）：大批量经远端 `tar` + `zstd`（回退 `gzip`、再回退无压缩）的打包流，
//! 本机**逐条目校验**后落盘；小批量（≤ 20 个文件且 ≤ 1 MiB）经已有 SFTP 会话流水线读取。
//! 绝不整包解压：只接受请求清单内的普通文件与根内相对符号链接，其余条目一律拒绝。

use super::super::execStream::{StreamClass, StreamItem};
use super::super::link::Cancel;
use super::super::remoteShell::shellQuote;
use super::super::{RemoteError, RemoteHub};
use super::db::FileRow;
use super::landing::{LandCtx, Outcome, StagedFile};
use super::model::{Entry, EntryKind};
use super::names::{linkTargetInside, validRelPath};
use super::remoteTools::Tools;
use super::super::sftp::{Governor, SftpLink};
use bytes::Bytes;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tokio::task::JoinSet;

pub(crate) const smallFiles: usize = 20;
pub(crate) const smallBytes: u64 = 1 << 20;
/// 每个打包段的原始字节上限（压缩后通常 ≤ 4 MiB，§6.12）。
const segmentRawBytes: u64 = 8 << 20;
const segmentFiles: usize = 2000;
const sftpInflight: usize = 32;
const foregroundWaitMax: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub(crate) struct PullItem {
    pub rel: String,
    pub entry: Entry,
    pub row: Option<FileRow>,
    /// 以远端为准：本机已改动也覆盖（旧版本入回收目录）。
    pub force: bool,
}

/// 传输进度（供状态条速率与剩余时间）。
#[derive(Default)]
pub(crate) struct Progress {
    pub doneBytes: AtomicU64,
}

pub(crate) struct PullEnv<'a> {
    pub hub: &'a RemoteHub,
    pub hostId: &'a str,
    pub root: &'a str,
    pub ctx: Arc<LandCtx>,
    pub tools: Tools,
    pub progress: &'a Progress,
    /// 联调停止时置位：剩下的文件不再落盘。
    pub stop: Option<Cancel>,
}

impl PullEnv<'_> {
    fn stopped(&self) -> bool {
        self.stop.as_ref().is_some_and(Cancel::isCancelled)
    }
}

/// 读取方：把异步收到的数据块交给阻塞线程里的 tar 解析。
struct ChanReader {
    rx: std::sync::mpsc::Receiver<Bytes>,
    cur: Bytes,
}

impl Read for ChanReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.cur.is_empty() {
            match self.rx.recv() {
                Ok(next) => self.cur = next,
                Err(_) => return Ok(0),
            }
        }
        let n = buf.len().min(self.cur.len());
        buf[..n].copy_from_slice(&self.cur[..n]);
        self.cur = self.cur.slice(n..);
        Ok(n)
    }
}

enum StagedEntry {
    File(StagedFile),
    Link { row: Option<FileRow>, target: String, force: bool },
}

/// 逐条目校验并写入暂存；`expected` 为请求清单。返回即刻结果（冲突/跳过/失败）、待提交暂存条目与被拒绝的条目名。
fn unpackArchive(ctx: &LandCtx, expected: &HashMap<String, PullItem>, comp: Compression, reader: impl Read) -> (HashMap<String, Outcome>, HashMap<String, StagedEntry>, Vec<String>) {
    let mut outcomes = HashMap::new();
    let mut staged = HashMap::new();
    let mut rejected = Vec::new();
    let boxed: Box<dyn Read> = match comp {
        Compression::Zstd => match zstd::stream::read::Decoder::new(reader) {
            Ok(d) => Box::new(d),
            Err(_) => return (outcomes, staged, vec!["解压失败".to_owned()]),
        },
        Compression::Gzip => Box::new(flate2::read::GzDecoder::new(reader)),
        Compression::None => Box::new(reader),
    };
    let mut archive = tar::Archive::new(boxed);
    let Ok(entries) = archive.entries() else { return (outcomes, staged, vec!["归档无法读取".to_owned()]) };
    for entry in entries {
        let Ok(mut entry) = entry else {
            rejected.push("归档损坏".to_owned());
            break;
        };
        handleEntry(ctx, expected, &mut entry, &mut outcomes, &mut staged, &mut rejected);
    }
    (outcomes, staged, rejected)
}

fn handleEntry<R: Read>(ctx: &LandCtx, expected: &HashMap<String, PullItem>, entry: &mut tar::Entry<'_, R>, outcomes: &mut HashMap<String, Outcome>, staged: &mut HashMap<String, StagedEntry>, rejected: &mut Vec<String>) {
    let raw = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
    let kind = entry.header().entry_type();
    if kind.is_dir() {
        return;
    }
    let rel = raw.strip_prefix("./").unwrap_or(&raw).to_owned();
    if !validRelPath(&rel) {
        rejected.push(raw);
        return;
    }
    let Some(item) = expected.get(&rel) else {
        rejected.push(raw);
        return;
    };
    if kind.is_file() || kind.is_contiguous() {
        if item.entry.kind != EntryKind::File || entry.size() != item.entry.size {
            rejected.push(raw);
            return;
        }
        match ctx.stageFileWithSize(&rel, item.row.as_ref(), item.entry.mode, item.force, Some(item.entry.size), entry) {
            Ok(file) => {
                outcomes.remove(&rel);
                staged.insert(rel, StagedEntry::File(file));
            }
            Err(outcome) => {
                staged.remove(&rel);
                outcomes.insert(rel, outcome);
            }
        }
    } else if kind.is_symlink() {
        if item.entry.kind != EntryKind::Link {
            rejected.push(raw);
            return;
        }
        let target = entry.link_name_bytes().map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        if !linkTargetInside(&rel, &target) {
            rejected.push(raw);
            return;
        }
        outcomes.remove(&rel);
        staged.insert(rel, StagedEntry::Link { row: item.row.clone(), target, force: item.force });
    } else {
        // 硬链接、设备、管道等一律拒绝
        rejected.push(raw);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Compression {
    Zstd,
    Gzip,
    None,
}

pub(crate) fn chooseCompression(tools: &Tools) -> Compression {
    if tools.zstd {
        Compression::Zstd
    } else if tools.gzip {
        Compression::Gzip
    } else {
        Compression::None
    }
}

fn segments(items: Vec<PullItem>) -> Vec<Vec<PullItem>> {
    let mut out = Vec::new();
    let mut cur: Vec<PullItem> = Vec::new();
    let mut bytes = 0u64;
    for item in items {
        if !cur.is_empty() && (bytes + item.entry.size > segmentRawBytes || cur.len() >= segmentFiles) {
            out.push(std::mem::take(&mut cur));
            bytes = 0;
        }
        bytes += item.entry.size;
        cur.push(item);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

async fn waitForeground(env: &PullEnv<'_>) {
    let started = std::time::Instant::now();
    while env.hub.humanActive(env.hostId) && started.elapsed() < foregroundWaitMax {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn packScript(root: &str, comp: Compression) -> String {
    let pipe = match comp {
        Compression::Zstd => "zstd -3 -q -c",
        Compression::Gzip => "gzip -1 -c",
        Compression::None => {
            return format!("cd -- {} || exit 3\ntar --null --no-recursion -T - -cf - 2>/dev/null\n", shellQuote(root));
        }
    };
    format!(
        "cd -- {} || exit 3\nexec 3>&1\nt=1\nc=1\neval \"$(exec 4>&1\n  {{ tar --null --no-recursion -T - -cf - 2>/dev/null 3>&- 4>&-; printf 't=%d\\n' $? >&4; }} | {{ {pipe} >&3 3>&- 4>&-; printf 'c=%d\\n' $? >&4; }}\n)\"\nexec 3>&-\ncase \"$t\" in 126|127) exit \"$t\";; esac\ncase \"$c\" in 126|127) exit \"$c\";; esac\n[ \"$t\" -ne 0 ] && exit \"$t\"\nexit \"$c\"\n",
        shellQuote(root)
    )
}

fn nulNames(items: &[PullItem]) -> Bytes {
    let mut out = Vec::new();
    for item in items {
        out.extend_from_slice(b"./");
        out.extend_from_slice(item.rel.as_bytes());
        out.push(0);
    }
    Bytes::from(out)
}

/// 一个打包段：远端打包 → 流式接收（立即取走，不因落盘慢而堵连接）→ 阻塞线程逐条目校验落盘。
async fn packSegment(env: &PullEnv<'_>, comp: Compression, items: Vec<PullItem>) -> Result<(HashMap<String, Outcome>, Vec<String>), RemoteError> {
    let mut stream = env.hub.connections.openStream(env.hostId, &packScript(env.root, comp), StreamClass::Bulk, Duration::from_secs(30)).await?;
    let input = stream.input();
    let names = nulNames(&items);
    tokio::spawn(async move {
        let _ = input.write(names).await;
        input.finish().await;
    });
    let (tx, rx) = std::sync::mpsc::channel::<Bytes>();
    let expected: HashMap<String, PullItem> = items.iter().map(|i| (i.rel.clone(), i.clone())).collect();
    let ctx = env.ctx.clone();
    let worker = tokio::task::spawn_blocking(move || unpackArchive(&ctx, &expected, comp, ChanReader { rx, cur: Bytes::new() }));
    let mut exit = None;
    while let Some(item) = stream.items.recv().await {
        match item {
            StreamItem::Stdout(bytes) => {
                let _ = tx.send(bytes);
            }
            StreamItem::Stderr => {}
            StreamItem::Exit(code) => {
                exit = code;
                break;
            }
        }
    }
    drop(tx);
    let (mut outcomes, mut staged, rejected) = worker.await.map_err(|_| RemoteError::new(500, None, "解包任务异常"))?;
    if exit.is_some_and(|c| c == 127 || c == 126) {
        return Err(RemoteError::new(502, None, "远端缺少 tar 或压缩工具"));
    }
    if outcomes.is_empty() && staged.is_empty() && !items.is_empty() {
        return Err(RemoteError::new(502, None, "远端打包未产出有效文件，回退 SFTP"));
    }
    // 仅在远端正常退出（或非零退出但经过远端摘要核对通过）后才把暂存条目提交落盘，绝不在未知退出码前覆写工作树。
    let toCommit: Vec<(String, StagedEntry)> = if exit == Some(0) {
        staged.drain().collect()
    } else {
        let verifyPaths: Vec<String> = staged.iter().filter(|(_, entry)| matches!(entry, StagedEntry::File(_))).map(|(rel, _)| rel.clone()).collect();
        if verifyPaths.is_empty() {
            for (rel, entry) in staged.drain() {
                if let StagedEntry::File(file) = entry {
                    file.discard();
                }
                outcomes.insert(rel, Outcome::Failed("打包传输非零退出且无法核对条目".to_owned()));
            }
            Vec::new()
        } else {
            match super::remoteScan::hashPaths(env.hub, env.hostId, env.root, &verifyPaths).await {
                Ok(hashes) => {
                    let mut verified = Vec::new();
                    for (rel, entry) in staged.drain() {
                        match entry {
                            StagedEntry::File(file) => {
                                if hashes.get(&rel).is_some_and(|h| h == file.sha()) {
                                    verified.push((rel, StagedEntry::File(file)));
                                } else {
                                    file.discard();
                                    outcomes.insert(rel, Outcome::Failed("打包传输非零退出且内容核对不符".to_owned()));
                                }
                            }
                            StagedEntry::Link { .. } => {
                                outcomes.insert(rel, Outcome::Failed("打包传输非零退出且无法核对符号链接".to_owned()));
                            }
                        }
                    }
                    verified
                }
                Err(_) => {
                    for (rel, entry) in staged.drain() {
                        if let StagedEntry::File(file) = entry {
                            file.discard();
                        }
                        outcomes.insert(rel, Outcome::Failed("打包传输非零退出且无法核对远端摘要".to_owned()));
                    }
                    Vec::new()
                }
            }
        }
    };
    if !toCommit.is_empty() {
        let ctx = env.ctx.clone();
        let committed = tokio::task::spawn_blocking(move || {
            toCommit
                .into_iter()
                .map(|(rel, entry)| {
                    let outcome = match entry {
                        StagedEntry::File(file) => ctx.commitStaged(file),
                        StagedEntry::Link { row, target, force } => ctx.landLink(&rel, row.as_ref(), &target, force),
                    };
                    (rel, outcome)
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|_| RemoteError::new(500, None, "落盘提交任务异常"))?;
        outcomes.extend(committed);
    }
    Ok((outcomes, rejected))
}

/// 拉取一批文件并落盘；返回每个路径的结果。缺失的路径（远端在打包期间变化）不在结果里，由下一轮重试。
pub(crate) async fn pullItems(env: &PullEnv<'_>, items: Vec<PullItem>) -> HashMap<String, Outcome> {
    let mut results = HashMap::new();
    let (links, files): (Vec<_>, Vec<_>) = items.into_iter().partition(|i| i.entry.kind == EntryKind::Link);
    if !links.is_empty() {
        let ctx = env.ctx.clone();
        let landed = tokio::task::spawn_blocking(move || {
            links
                .into_iter()
                .map(|item| {
                    let target = item.entry.linkTarget.clone().unwrap_or_default();
                    let outcome = ctx.landLink(&item.rel, item.row.as_ref(), &target, item.force);
                    (item.rel, outcome)
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        results.extend(landed);
    }
    // 可选远端助手：大文件按分块差分只拉变化的块（未授权或不适用时原样放行）
    let (files, deltaDone) = super::super::helper::tryPulls(env, files).await;
    results.extend(deltaDone);
    if files.is_empty() {
        return results;
    }
    let total: u64 = files.iter().map(|i| i.entry.size).sum();
    if !env.tools.tar || (files.len() <= smallFiles && total <= smallBytes) {
        results.extend(pullSftp(env, files).await);
        return results;
    }
    let comp = chooseCompression(&env.tools);
    let mut fallback = Vec::new();
    for segment in segments(files) {
        if env.stopped() {
            return results;
        }
        waitForeground(env).await;
        let sizes: HashMap<String, u64> = segment.iter().map(|i| (i.rel.clone(), i.entry.size)).collect();
        match packSegment(env, comp, segment.clone()).await {
            Ok((outcomes, _rejected)) => {
                for (rel, outcome) in outcomes {
                    if !matches!(outcome, Outcome::Failed(_)) {
                        env.progress.doneBytes.fetch_add(sizes.get(&rel).copied().unwrap_or(0), Ordering::Relaxed);
                    }
                    results.insert(rel, outcome);
                }
            }
            Err(_) => fallback.extend(segment),
        }
    }
    if !fallback.is_empty() {
        results.extend(pullSftp(env, fallback).await);
    }
    results
}

/// 经 SFTP 顺序读取远端文件，逐块交给 `sink`，最多读 `limit` 字节；返回实际读到的字节数。
async fn readChunks(link: &SftpLink, path: &str, limit: u64, mut sink: impl FnMut(&[u8]) -> std::io::Result<()>) -> Result<u64, RemoteError> {
    let sftpErr = |e: SftpError| RemoteError::new(502, None, format!("读取远端文件失败：{}", super::super::sftp::describe(&e)));
    let handle = link.raw.open(path.to_owned(), OpenFlags::READ, FileAttributes::empty()).await.map_err(sftpErr)?.handle;
    let mut got = 0u64;
    let outcome = loop {
        if got >= limit {
            break Ok(got);
        }
        let want = (limit - got).min(64 * 1024) as u32;
        match link.raw.read(handle.clone(), got, want).await {
            Ok(chunk) if chunk.data.is_empty() => break Ok(got),
            Ok(chunk) => {
                got += chunk.data.len() as u64;
                if sink(&chunk.data).is_err() {
                    break Err(RemoteError::new(500, None, "写入本机文件失败"));
                }
            }
            Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break Ok(got),
            Err(e) => break Err(sftpErr(e)),
        }
    };
    let _ = link.raw.close(handle).await;
    outcome
}

/// 读取远端文件的前 `limit` 字节到内存（只用于对比视图等有上限的场合）。
pub(crate) async fn readRemoteFile(link: &SftpLink, path: &str, limit: u64) -> Result<Vec<u8>, RemoteError> {
    let mut data = Vec::new();
    readChunks(link, path, limit, |chunk| {
        data.extend_from_slice(chunk);
        Ok(())
    })
    .await?;
    Ok(data)
}

/// 把远端文件完整复制到本机 `dest`（经阻塞线程先写同目录临时文件再改名，不整块读入内存，也不在 Tokio 异步线程上做同步落盘）。
pub(crate) async fn copyRemoteFile(link: &SftpLink, path: &str, dest: &std::path::Path) -> Result<(), RemoteError> {
    let failed = || RemoteError::new(500, None, "写入本机文件失败");
    let sftpErr = |e: SftpError| RemoteError::new(502, None, format!("读取远端文件失败：{}", super::super::sftp::describe(&e)));
    let handle = link.raw.open(path.to_owned(), OpenFlags::READ, FileAttributes::empty()).await.map_err(sftpErr)?.handle;
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Option<Bytes>>(8);
    let dest = dest.to_path_buf();
    let writer = tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temp = dest.with_file_name(format!("{}{}", super::rules::tempPrefix, uuid::Uuid::new_v4().simple()));
        let mut file = std::fs::File::create(&temp)?;
        let mut complete = false;
        let writeRes = (|| -> std::io::Result<()> {
            while let Some(msg) = rx.blocking_recv() {
                match msg {
                    Some(chunk) => file.write_all(&chunk)?,
                    None => {
                        complete = true;
                        break;
                    }
                }
            }
            if complete {
                file.flush()?;
            }
            Ok(())
        })();
        drop(file);
        if complete && writeRes.is_ok() {
            if let Err(err) = std::fs::rename(&temp, &dest) {
                let _ = std::fs::remove_file(&temp);
                return Err(err);
            }
            Ok(())
        } else {
            let _ = std::fs::remove_file(&temp);
            writeRes.and(Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "远端文件读取中断")))
        }
    });
    let mut got = 0u64;
    let readRes = loop {
        match link.raw.read(handle.clone(), got, 64 * 1024).await {
            Ok(chunk) if chunk.data.is_empty() => break Ok(()),
            Ok(chunk) => {
                got += chunk.data.len() as u64;
                if tx.send(Some(Bytes::from(chunk.data))).await.is_err() {
                    break Err(failed());
                }
            }
            Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
            Err(e) => break Err(sftpErr(e)),
        }
    };
    let _ = link.raw.close(handle).await;
    if readRes.is_ok() {
        let _ = tx.send(None).await;
    }
    drop(tx);
    let writeRes = writer.await.map_err(|_| failed())?;
    readRes?;
    writeRes.map_err(|_| failed())
}

/// 阻塞线程里读取异步收到的数据块；未读满预期大小就结束视为传输中断（报错，不落盘半截文件）。
struct StreamReader {
    rx: tokio::sync::mpsc::Receiver<Bytes>,
    cur: Bytes,
    left: u64,
}

impl Read for StreamReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.cur.is_empty() {
            match self.rx.blocking_recv() {
                Some(next) => self.cur = next,
                None if self.left == 0 => return Ok(0),
                None => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "远端文件读取中断")),
            }
        }
        let n = buf.len().min(self.cur.len());
        buf[..n].copy_from_slice(&self.cur[..n]);
        self.cur = self.cur.slice(n..);
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

/// 单个文件：流水线读取（与写入共用在途量调速）边读边交给落盘，不整块读入内存。
async fn pullOne(link: Arc<SftpLink>, path: String, item: PullItem, ctx: Arc<LandCtx>, foreground: Arc<AtomicBool>) -> Outcome {
    let (tx, rx) = tokio::sync::mpsc::channel::<Bytes>(8);
    let size = item.entry.size;
    let (rel, row, mode, force) = (item.rel.clone(), item.row.clone(), item.entry.mode, item.force);
    let writer = tokio::task::spawn_blocking(move || ctx.landFileWithSize(&rel, row.as_ref(), mode, force, Some(size), &mut StreamReader { rx, cur: Bytes::new(), left: size }));
    let mut governor = Governor::new(move || foreground.load(Ordering::Relaxed));
    let read = super::super::sftp::readFile(&link, &path, size, &mut governor, &tx, |_| {}).await;
    drop(tx);
    let landed = writer.await.unwrap_or_else(|_| Outcome::Failed("落盘任务异常".to_owned()));
    match read {
        Err(e) if !matches!(landed, Outcome::Conflict(_) | Outcome::Skipped) => Outcome::Failed(e.message),
        _ => landed,
    }
}

async fn pullSftp(env: &PullEnv<'_>, items: Vec<PullItem>) -> HashMap<String, Outcome> {
    let mut results = HashMap::new();
    let link = match env.hub.sftpLink(env.hostId).await {
        Ok(l) => l,
        Err(e) => {
            for item in items {
                results.insert(item.rel, Outcome::Failed(e.message.clone()));
            }
            return results;
        }
    };
    let gate = Arc::new(tokio::sync::Semaphore::new(sftpInflight));
    let foreground = Arc::new(AtomicBool::new(env.hub.humanActive(env.hostId)));
    let mut set = JoinSet::new();
    for item in items {
        let (link, gate, ctx, foreground) = (link.clone(), gate.clone(), env.ctx.clone(), foreground.clone());
        let path = format!("{}/{}", env.root.trim_end_matches('/'), item.rel);
        let stop = env.stop.clone();
        set.spawn(async move {
            let _permit = gate.acquire_owned().await;
            if stop.is_some_and(|s| s.isCancelled()) {
                return (item.rel, 0, Outcome::Failed("联调已停止".to_owned()));
            }
            let (rel, size) = (item.rel.clone(), item.entry.size);
            (rel, size, pullOne(link, path, item, ctx, foreground).await)
        });
    }
    // 单个任务异常只丢它自己的结果（由下一轮重试），不能提前结束收集、连带中止其余仍在传输的文件
    while let Some(joined) = set.join_next().await {
        let Ok((rel, size, outcome)) = joined else { continue };
        env.progress.doneBytes.fetch_add(size, Ordering::Relaxed);
        results.insert(rel, outcome);
    }
    results
}
