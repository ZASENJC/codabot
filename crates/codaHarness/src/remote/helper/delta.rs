//! 大文件的定长分块差分传输（设计 §6.10 / §6.12，只有可选远端助手提供）。
//!
//! - 拉取：对比助手算出的远端分块摘要与本机分块摘要，只 `read` 变化的块，其余块取自本机现有文件，
//!   拼成完整内容后走既有落盘路径（`landFile`，含冲突检查与旧版本回收）；拼出的内容必须与远端整文件摘要一致，
//!   不一致（读取期间远端又变了）就放弃差分，由调用方走无代理的整文件拉取。
//! - 推回：助手按「复制远端现有块 / 字面字节」拼出临时文件，核对期望摘要后原子改名，旧版本入远端回收目录。
//!
//! 只在文件不小于 [`deltaMin`] 且已有可比对的基础版本时才会尝试；任何一步不满足就返回「不处理」，由原路径接手。

use super::super::sync::landing::Outcome;
use super::super::sync::model::{EntryKind, dateDir, nowMs};
use super::super::sync::pack::{PullEnv, PullItem};
use super::super::sync::push::{PushEnv, PushItem, openRegularNoFollow};
use super::super::sync::trash::reasonText;
use super::artifact::hex;
use super::session::HelperSession;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 不小于此大小的文件才尝试差分。
pub(crate) const deltaMin: u64 = 4 << 20;
const blockMin: u64 = 1 << 20;
const blockMax: u64 = 8 << 20;
/// 变化块占比超过 80% 时差分没有意义。
const worthwhilePercent: u64 = 80;
/// 单个文件差分时在内存中暂存的变化字节上限。
const fetchedMax: u64 = 128 << 20;
/// 每次 `read` / `write` 请求携带的数据量。
const batchBytes: u64 = 16 << 20;
const writeBatch: u64 = 4 << 20;
const callTimeout: Duration = Duration::from_secs(300);

/// 按文件大小选块：约 2048 块以内，限制在 1–8 MiB。
fn blockSizeFor(size: u64) -> u64 {
    (size / 2048).next_power_of_two().clamp(blockMin, blockMax)
}

struct LocalBlocks {
    hashes: Vec<String>,
    sha: String,
}

/// 本机文件的分块摘要与整文件摘要（统一经 `openRegularNoFollow` 打开，只读取普通文件，不跟随符号链接或目录联接）。
fn hashLocal(localRoot: &Path, rel: &str, blockSize: u64) -> std::io::Result<LocalBlocks> {
    let mut file = openRegularNoFollow(localRoot, rel)?;
    let (mut hashes, mut whole) = (Vec::new(), Sha256::new());
    let mut buf = vec![0u8; blockSize as usize];
    loop {
        let mut filled = 0;
        while filled < buf.len() {
            let n = file.read(&mut buf[filled..])?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        whole.update(&buf[..filled]);
        hashes.push(hex(&Sha256::digest(&buf[..filled])));
        if filled < buf.len() {
            break;
        }
    }
    Ok(LocalBlocks { hashes, sha: hex(&whole.finalize()) })
}

/// 读取本机普通文件指定分块（经 `openRegularNoFollow` 校验中间目录与句柄元数据，防止双阶段窗口内软链替换）。
fn readLocalBlock(localRoot: &Path, rel: &str, index: u64, blockSize: u64, size: u64) -> std::io::Result<Vec<u8>> {
    let start = index * blockSize;
    let len = blockSize.min(size.saturating_sub(start)) as usize;
    let mut file = openRegularNoFollow(localRoot, rel)?;
    file.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0u8; len];
    file.read_exact(&mut buf)?;
    Ok(buf)
}

fn blockLen(index: u64, blockSize: u64, size: u64) -> u64 {
    blockSize.min(size.saturating_sub(index * blockSize))
}

struct RemoteBlocks {
    size: u64,
    mtimeNs: i128,
    sha: String,
    hashes: Vec<String>,
}

async fn remoteBlocks(session: &HelperSession, root: &str, rel: &str, blockSize: u64) -> Option<RemoteBlocks> {
    let reply = session.call(json!({"op": "blocks", "root": root, "path": rel, "blockSize": blockSize}), Vec::new(), callTimeout).await.ok()?;
    let f = &reply.fields;
    Some(RemoteBlocks {
        size: f.get("size")?.as_u64()?,
        mtimeNs: f.get("mtimeNs")?.as_str()?.parse().ok()?,
        sha: f.get("sha256")?.as_str()?.to_owned(),
        hashes: f.get("blocks")?.as_array()?.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
    })
}

/// 把拼接结果当作一个 `Read`：变化块来自远端，其余块来自本机现有文件；读完时核对整文件摘要。
struct DeltaReader {
    localRoot: PathBuf,
    rel: String,
    blockSize: u64,
    size: u64,
    next: u64,
    fetched: HashMap<u64, Vec<u8>>,
    current: Vec<u8>,
    offset: usize,
    hasher: Sha256,
    expected: String,
    mismatch: Arc<AtomicBool>,
}

impl Read for DeltaReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        while self.offset >= self.current.len() {
            if self.next * self.blockSize >= self.size {
                if hex(&self.hasher.clone().finalize()) != self.expected {
                    self.mismatch.store(true, Ordering::SeqCst);
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "差分拼接结果与远端摘要不符"));
                }
                return Ok(0);
            }
            self.current = match self.fetched.remove(&self.next) {
                Some(block) => block,
                None => readLocalBlock(&self.localRoot, &self.rel, self.next, self.blockSize, self.size)?,
            };
            self.offset = 0;
            self.next += 1;
        }
        let n = buf.len().min(self.current.len() - self.offset);
        buf[..n].copy_from_slice(&self.current[self.offset..self.offset + n]);
        self.hasher.update(&buf[..n]);
        self.offset += n;
        Ok(n)
    }
}

/// 读取变化块（分批请求，每批总量不超过 [`batchBytes`]）。
async fn fetchBlocks(session: &HelperSession, root: &str, rel: &str, changed: &[u64], blockSize: u64, size: u64) -> Option<HashMap<u64, Vec<u8>>> {
    let mut out = HashMap::new();
    let mut batch: Vec<u64> = Vec::new();
    let mut batchTotal = 0u64;
    let mut groups: Vec<Vec<u64>> = Vec::new();
    for index in changed {
        let len = blockLen(*index, blockSize, size);
        if !batch.is_empty() && batchTotal + len > batchBytes {
            groups.push(std::mem::take(&mut batch));
            batchTotal = 0;
        }
        batch.push(*index);
        batchTotal += len;
    }
    if !batch.is_empty() {
        groups.push(batch);
    }
    for group in groups {
        let ranges: Vec<(u64, u64)> = group.iter().map(|i| (i * blockSize, blockLen(*i, blockSize, size))).collect();
        let reply = session.call(json!({"op": "read", "root": root, "path": rel, "ranges": ranges}), Vec::new(), callTimeout).await.ok()?;
        let lens: Vec<u64> = reply.fields.get("lens")?.as_array()?.iter().filter_map(Value::as_u64).collect();
        let mut at = 0usize;
        for (index, len) in group.iter().zip(lens) {
            let end = at.checked_add(len as usize).filter(|e| *e <= reply.payload.len())?;
            if len != blockLen(*index, blockSize, size) {
                return None;
            }
            out.insert(*index, reply.payload[at..end].to_vec());
            at = end;
        }
    }
    Some(out)
}

/// 一个文件的差分拉取；`None` 表示不适用或失败，调用方走整文件拉取。
async fn pullOne(env: &PullEnv<'_>, session: &HelperSession, item: &PullItem) -> Option<Outcome> {
    let size = item.entry.size;
    let blockSize = blockSizeFor(size);
    let (hashRoot, hashRel) = (env.ctx.root.clone(), item.rel.clone());
    let local = tokio::task::spawn_blocking(move || hashLocal(&hashRoot, &hashRel, blockSize)).await.ok()?.ok()?;
    let remote = remoteBlocks(session, env.root, &item.rel, blockSize).await?;
    if remote.size != size || remote.hashes.len() as u64 != size.div_ceil(blockSize) {
        return None;
    }
    let changed: Vec<u64> = (0..remote.hashes.len() as u64).filter(|i| local.hashes.get(*i as usize) != remote.hashes.get(*i as usize)).collect();
    let changedBytes: u64 = changed.iter().map(|i| blockLen(*i, blockSize, size)).sum();
    if changedBytes > fetchedMax || changedBytes * 100 > size * worthwhilePercent {
        return None;
    }
    let fetched = fetchBlocks(session, env.root, &item.rel, &changed, blockSize, size).await?;
    let mismatch = Arc::new(AtomicBool::new(false));
    let mut reader = DeltaReader { localRoot: env.ctx.root.clone(), rel: item.rel.clone(), blockSize, size, next: 0, fetched, current: Vec::new(), offset: 0, hasher: Sha256::new(), expected: remote.sha, mismatch: mismatch.clone() };
    let (ctx, rel, row, mode, force) = (env.ctx.clone(), item.rel.clone(), item.row.clone(), item.entry.mode, item.force);
    let outcome = tokio::task::spawn_blocking(move || ctx.landFile(&rel, row.as_ref(), mode, force, &mut reader)).await.ok()?;
    if mismatch.load(Ordering::SeqCst) {
        return None;
    }
    Some(outcome)
}

fn qualifiesPull(item: &PullItem, root: &Path) -> bool {
    item.entry.kind == EntryKind::File && item.entry.size >= deltaMin && item.row.is_some() && std::fs::symlink_metadata(root.join(&item.rel)).is_ok_and(|m| m.is_file())
}

/// 尝试对大文件做差分拉取；返回（需走原路径的条目，已完成条目的结果）。
pub(crate) async fn tryPulls(env: &PullEnv<'_>, files: Vec<PullItem>) -> (Vec<PullItem>, HashMap<String, Outcome>) {
    let mut results = HashMap::new();
    if !files.iter().any(|f| qualifiesPull(f, &env.ctx.root)) {
        return (files, results);
    }
    let Some(session) = env.hub.helperSession(env.hostId).await else { return (files, results) };
    let mut rest = Vec::new();
    for item in files {
        let done = if qualifiesPull(&item, &env.ctx.root) { pullOne(env, &session, &item).await } else { None };
        match done {
            Some(outcome) => {
                env.progress.doneBytes.fetch_add(item.entry.size, Ordering::Relaxed);
                results.insert(item.rel.clone(), outcome);
            }
            None => {
                if !session.alive() {
                    env.hub.helperFail(env.hostId, "助手会话中断");
                }
                rest.push(item);
            }
        }
    }
    (rest, results)
}

/// 一次写入请求要携带的步骤与字面载荷。
#[derive(Default)]
struct Chunk {
    steps: Vec<Value>,
    payload: Vec<u8>,
}

fn pushStep(chunk: &mut Chunk, step: Value) {
    chunk.steps.push(step);
}

/// 一个文件的差分推回；返回是否已由助手写入完成。
async fn pushOne(env: &PushEnv<'_>, session: &HelperSession, batch: &str, item: &PushItem) -> bool {
    let size = item.entry.size;
    let blockSize = blockSizeFor(size);
    let (hashRoot, hashRel) = (env.localRoot.clone(), item.rel.clone());
    let Some(local) = tokio::task::spawn_blocking(move || hashLocal(&hashRoot, &hashRel, blockSize)).await.ok().and_then(Result::ok) else { return false };
    let Some(remote) = remoteBlocks(session, env.root, &item.rel, blockSize).await else { return false };
    let literalBytes: u64 = (0..local.hashes.len() as u64).filter(|i| remote.hashes.get(*i as usize) != local.hashes.get(*i as usize)).map(|i| blockLen(i, blockSize, size)).sum();
    if literalBytes * 100 > size * worthwhilePercent {
        return false;
    }
    let trash = json!({"bindingId": env.bindingId, "date": dateDir(nowMs()), "batch": batch, "reason": reasonText(env.reason)});
    let head = json!({"op": "write", "root": env.root, "path": item.rel, "blockSize": blockSize, "baseSize": remote.size, "baseMtimeNs": remote.mtimeNs, "mode": if item.exec { 0o755 } else { 0o644 }, "expectSha": local.sha, "trash": trash});
    let count = local.hashes.len() as u64;
    let mut chunk = Chunk::default();
    let mut first = true;
    for index in 0..count {
        let same = remote.hashes.get(index as usize) == local.hashes.get(index as usize);
        if same {
            pushStep(&mut chunk, json!({"c": index}));
        } else {
            let (root, rel, bs, sz) = (env.localRoot.clone(), item.rel.clone(), blockSize, size);
            let Ok(Ok(block)) = tokio::task::spawn_blocking(move || readLocalBlock(&root, &rel, index, bs, sz)).await else { return false };
            pushStep(&mut chunk, json!({"l": block.len()}));
            chunk.payload.extend_from_slice(&block);
        }
        if chunk.payload.len() as u64 >= writeBatch && index + 1 < count && !sendChunk(session, &head, std::mem::take(&mut chunk), false, &mut first).await {
            return false;
        }
    }
    sendChunk(session, &head, chunk, true, &mut first).await
}

async fn sendChunk(session: &HelperSession, head: &Value, chunk: Chunk, finish: bool, first: &mut bool) -> bool {
    let mut request = head.clone();
    if let Some(map) = request.as_object_mut() {
        map.insert("ops".into(), Value::Array(chunk.steps));
        map.insert("final".into(), finish.into());
        if !*first {
            // 续写请求只需路径与步骤；基础校验与回收参数只在首个请求里使用
            for key in ["baseSize", "baseMtimeNs"] {
                map.remove(key);
            }
        }
    }
    *first = false;
    session.call(request, chunk.payload, callTimeout).await.is_ok()
}

/// 尝试对大文件做差分推回；返回仍需走原路径（暂存区 + 提交脚本）的条目。
pub(crate) async fn tryPushes(env: &PushEnv<'_>, batch: &str, files: Vec<PushItem>) -> Vec<PushItem> {
    let qualifies = |f: &PushItem| f.entry.kind == EntryKind::File && f.entry.size >= deltaMin;
    if !files.iter().any(qualifies) {
        return files;
    }
    let Some(session) = env.hub.helperSession(env.hostId).await else { return files };
    let mut rest = Vec::new();
    for item in files {
        if qualifies(&item) && pushOne(env, &session, batch, &item).await {
            env.progress.doneBytes.fetch_add(item.entry.size, Ordering::Relaxed);
        } else {
            if !session.alive() {
                env.hub.helperFail(env.hostId, "助手会话中断");
            }
            rest.push(item);
        }
    }
    rest
}
