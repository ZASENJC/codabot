//! 中栏会话记录的本机缓存（设计 harnessTermViewDesign `TV-D20`，取代 `TV-D7` 的「内容不落本机」）。
//!
//! 只缓存本机索引里的中栏会话（中栏新建、续接或认领的远程 TUI 会话），每个远端会话文件一份：
//! `<data>/harness/ccCache/<hostId>/<会话 id>.ndjson`，每行是远端文件 `[from, to)` 一段完整行映射出的展示级条目
//! （与中栏看到的相同，长文本已按 `Limits::view` 截断，不含图片与全文）。主机未连接或远端记录读不到时，
//! 中栏按它只读翻页。同步只读远端、只往本机追加；左栏「删除」会话或删除主机时一并删掉，总量超上限时先删最久没更新的。

use super::{RemoteError, RemoteHub};
use super::convApi::{CcSession, ConvEntry, ConvMeta, ConvPage};
use super::hubConversation::keepLast;
use super::transcript::{self, validSessionId};
use super::transcriptView::{Limits, mapChunkFor};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

const dirName: &str = "ccCache";
const fileSuffix: &str = ".ndjson";
/// 一次读取的块大小；块里没有完整的行（超长单行）时加倍到 `lineMax`，仍没有换行就跳过这一行。
const chunkFirst: usize = 2 * 1024 * 1024;
const lineMax: usize = 16 * 1024 * 1024;
/// 单次同步最多读的远端字节：超出的下次接着读，不长时间占着连接。
const syncBudget: u64 = 64 * 1024 * 1024;
/// 本机缓存总量上限：超出时先删最久没更新的文件。
const totalMax: u64 = 512 * 1024 * 1024;
/// 一页条目数的缺省与范围（与远端分页一致）。
const pageDefault: usize = 60;
const pageMin: usize = 20;
const pageMax: usize = 1000;

/// 缓存文件的一行：远端文件 `path` 中 `[from, to)` 映射出的条目与这一段里出现过的元数据。
#[derive(Serialize, Deserialize)]
struct Chunk {
    path: String,
    from: u64,
    to: u64,
    #[serde(default)]
    entries: Vec<ConvEntry>,
    #[serde(default, skip_serializing_if = "ConvMeta::isEmpty")]
    meta: ConvMeta,
    /// 写入时间（Unix 毫秒）。
    at: u64,
}

/// 读回的缓存：从远端文件开头起连续的那一段。
struct Loaded {
    path: String,
    end: u64,
    entries: Vec<ConvEntry>,
    meta: ConvMeta,
    syncedAt: u64,
    /// 缓存文件里最后一行完好记录之后的字节位置（其后是写到一半的残行，下次追加前截掉）。
    bytes: u64,
}

/// 缓存文件的同步位置（远端文件路径、已缓存到的偏移与缓存文件的有效长度），省得每次同步都重读整份缓存。
#[derive(Clone)]
struct Tip {
    path: String,
    end: u64,
    bytes: u64,
}

/// 一个正在同步的缓存文件的状态。
#[derive(Default)]
struct SyncState {
    /// 同步期间又有人要同步：跑完这一遍再跑一遍（免得漏掉 CLI 最后写的几行）。
    rerun: bool,
    /// 同步期间会话或主机被删：不再写，也不再重跑。
    cancelled: bool,
}

pub(crate) struct ConvCache {
    root: PathBuf,
    /// 正在同步的缓存文件：同一文件同一时间只有一个同步任务在写。
    syncing: Mutex<HashMap<PathBuf, SyncState>>,
    tips: Mutex<HashMap<PathBuf, Tip>>,
}

fn nowMs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn validHostKey(hostId: &str) -> bool {
    !hostId.is_empty() && hostId.len() <= 64 && hostId.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// 合并元数据：`newer` 里有的字段覆盖 `base`。
fn mergeNewer(base: &mut ConvMeta, newer: ConvMeta) {
    let mut merged = newer;
    merged.fillFrom(std::mem::take(base));
    *base = merged;
}

#[cfg(unix)]
fn restrictDir(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
}

#[cfg(not(unix))]
fn restrictDir(_: &Path) {}

/// 打开缓存文件准备写：`create` 时新建或清空（从头重写），否则只打开已有的（文件被删了就报错，不另建一个缺头的文件）。
fn openWrite(path: &Path, create: bool) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if create {
        options.create(true).truncate(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// 读回缓存文件：只认最后一次从开头（`from == 0`）写起、且首尾相接的那一段；文件缺失或无法解析时为 `None`。
/// 按字节分行：写到一半的残行（没有换行、或解析不了）跳过，不影响其后的记录。
fn loadFile(file: &Path) -> Option<Loaded> {
    let mut reader = std::io::BufReader::new(std::fs::File::open(file).ok()?);
    let mut loaded: Option<Loaded> = None;
    let (mut pos, mut valid) = (0u64, 0u64);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(n) => pos += n as u64,
        }
        if line.last() != Some(&b'\n') {
            break;
        }
        let Ok(chunk) = serde_json::from_slice::<Chunk>(&line) else { continue };
        valid = pos;
        if chunk.from == 0 {
            loaded = Some(Loaded { path: chunk.path, end: chunk.to, entries: chunk.entries, meta: chunk.meta, syncedAt: chunk.at, bytes: 0 });
            continue;
        }
        let Some(current) = loaded.as_mut() else { continue };
        if chunk.path != current.path || chunk.from != current.end {
            continue;
        }
        current.end = chunk.to;
        current.entries.extend(chunk.entries);
        mergeNewer(&mut current.meta, chunk.meta);
        current.syncedAt = chunk.at;
    }
    loaded.map(|loaded| Loaded { bytes: valid, ..loaded })
}

/// 按 `before`（往前翻页）或 `after`（增量追平）从缓存里切一页，偏移与远端分页一致。
fn pageOf(loaded: Loaded, id: &str, before: Option<u64>, after: Option<u64>, limit: Option<usize>) -> ConvPage {
    let limit = limit.unwrap_or(pageDefault).clamp(pageMin, pageMax);
    let Loaded { path, end, entries, meta, syncedAt, .. } = loaded;
    if let Some(after) = after {
        let entries: Vec<ConvEntry> = entries.into_iter().filter(|e| e.offset >= after).collect();
        return ConvPage {
            path,
            sessionId: id.to_owned(),
            startOffset: after,
            endOffset: end.max(after),
            hasMore: after > 0,
            entries,
            meta,
            cachedAt: Some(syncedAt),
        };
    }
    let upto = before.unwrap_or(end);
    let older: Vec<ConvEntry> = entries.into_iter().filter(|e| e.offset < upto).collect();
    let total = older.len();
    let page = keepLast(older, limit);
    let startOffset = page.first().map_or(upto, |e| e.offset);
    ConvPage {
        path,
        sessionId: id.to_owned(),
        startOffset,
        endOffset: if before.is_some() { upto } else { end },
        hasMore: page.len() < total,
        entries: page,
        meta,
        cachedAt: Some(syncedAt),
    }
}

impl ConvCache {
    pub(crate) fn new(harnessDir: &Path) -> Self {
        Self { root: harnessDir.join(dirName), syncing: Mutex::new(HashMap::new()), tips: Mutex::new(HashMap::new()) }
    }

    fn fileOf(&self, hostId: &str, id: &str) -> Option<PathBuf> {
        (validHostKey(hostId) && validSessionId(id)).then(|| self.root.join(hostId).join(format!("{id}{fileSuffix}")))
    }

    /// 从缓存切一页；没有该会话的缓存时为 `Err(None)`。往前翻到缓存还没同步到的位置（`before` 超过缓存末尾，
    /// 比如末页是从远端读的、缓存还差一段）时报 `CACHE_BEHIND`，不悄悄跳过中间那段。
    pub(crate) async fn page(&self, hostId: &str, id: &str, before: Option<u64>, after: Option<u64>, limit: Option<usize>) -> Result<ConvPage, Option<RemoteError>> {
        let file = self.fileOf(hostId, id).ok_or(None)?;
        let loaded = tokio::task::spawn_blocking(move || loadFile(&file)).await.ok().flatten().ok_or(None)?;
        if loaded.entries.is_empty() {
            return Err(None);
        }
        if before.is_some_and(|before| before > loaded.end) {
            return Err(Some(RemoteError::conflict("CACHE_BEHIND", "本机缓存还没同步到这里，连上主机后再往前翻")));
        }
        Ok(pageOf(loaded, id, before, after, limit))
    }

    /// 删掉这些会话 id 的缓存（左栏「删除」）。持着同步表的锁删：正在同步的标成已取消，之后不会再把文件写回来。
    pub(crate) fn remove(&self, hostId: &str, ids: &[&str]) {
        for id in ids {
            if let Some(file) = self.fileOf(hostId, id) {
                let mut syncing = self.syncing.lock();
                if let Some(state) = syncing.get_mut(&file) {
                    state.cancelled = true;
                }
                self.tips.lock().remove(&file);
                let _ = std::fs::remove_file(file);
            }
        }
    }

    /// 删掉一台主机的全部缓存（删除主机）。
    pub(crate) fn removeHost(&self, hostId: &str) {
        if !validHostKey(hostId) {
            return;
        }
        let dir = self.root.join(hostId);
        let mut syncing = self.syncing.lock();
        for (file, state) in syncing.iter_mut() {
            if file.starts_with(&dir) {
                state.cancelled = true;
            }
        }
        self.tips.lock().retain(|file, _| !file.starts_with(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// 清理：删掉不属于 `keep`（`(hostId, 会话 id)`）的缓存文件；总量仍超上限时按修改时间从旧到新删。
    pub(crate) fn prune(&self, keep: &HashSet<(String, String)>) {
        let Ok(hosts) = std::fs::read_dir(&self.root) else { return };
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        for host in hosts.flatten() {
            // 只处理真实目录与文件，不跟随软链接
            if !host.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let hostId = host.file_name().to_string_lossy().into_owned();
            let Ok(entries) = std::fs::read_dir(host.path()) else { continue };
            for entry in entries.flatten() {
                if !entry.file_type().is_ok_and(|t| t.is_file()) {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = entry.path();
                let wanted = name.strip_suffix(fileSuffix).is_some_and(|id| keep.contains(&(hostId.clone(), id.to_owned())));
                if !wanted {
                    let syncing = self.syncing.lock();
                    if !syncing.contains_key(&path) {
                        self.tips.lock().remove(&path);
                        let _ = std::fs::remove_file(&path);
                    }
                    continue;
                }
                if let Ok(meta) = entry.metadata() {
                    files.push((meta.modified().unwrap_or(UNIX_EPOCH), meta.len(), path));
                }
            }
        }
        let mut total: u64 = files.iter().map(|f| f.1).sum();
        files.sort_by_key(|f| f.0);
        for (_, size, path) in files {
            if total <= totalMax {
                break;
            }
            let syncing = self.syncing.lock();
            if syncing.contains_key(&path) {
                continue;
            }
            self.tips.lock().remove(&path);
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
            drop(syncing);
        }
    }

    fn tipOf(&self, file: &Path) -> Option<Tip> {
        if let Some(tip) = self.tips.lock().get(file) {
            return Some(tip.clone());
        }
        let loaded = loadFile(file)?;
        let tip = Tip { path: loaded.path, end: loaded.end, bytes: loaded.bytes };
        self.tips.lock().insert(file.to_owned(), tip.clone());
        Some(tip)
    }

    /// 追加一段（`from == 0` 时重写整个文件）。追加接在同步位置记下的有效长度之后：先截掉上次写到一半的残行，
    /// 写失败也截回去，保证文件里只有完整的行。同步位置对不上（文件被删、被别处改短）时不写，丢掉同步位置，下次从文件重新读起。
    fn append(&self, file: &Path, chunk: &Chunk) -> bool {
        // 持着同步表的锁写：与删除互斥，删除之后不会再把文件写回来
        let syncing = self.syncing.lock();
        if syncing.get(file).is_none_or(|state| state.cancelled) {
            self.tips.lock().remove(file);
            return false;
        }
        let base = if chunk.from == 0 {
            Some(0)
        } else {
            self.tips.lock().get(file).filter(|t| t.path == chunk.path && t.end == chunk.from).map(|t| t.bytes)
        };
        let written = base.ok_or_else(|| std::io::Error::other("同步位置不一致")).and_then(|base| {
            let fresh = chunk.from == 0;
            if fresh && let Some(dir) = file.parent() {
                std::fs::create_dir_all(dir)?;
                restrictDir(&self.root);
                restrictDir(dir);
            }
            let mut line = serde_json::to_vec(chunk).map_err(std::io::Error::other)?;
            line.push(b'\n');
            let mut out = openWrite(file, fresh)?;
            if !fresh {
                let len = out.metadata()?.len();
                if len < base {
                    return Err(std::io::Error::other("缓存文件被改短"));
                }
                if len > base {
                    out.set_len(base)?;
                }
                out.seek(SeekFrom::Start(base))?;
            }
            if let Err(error) = out.write_all(&line).and_then(|()| out.flush()) {
                let _ = out.set_len(base);
                return Err(error);
            }
            Ok(base + line.len() as u64)
        });
        let mut tips = self.tips.lock();
        match written {
            Ok(bytes) => {
                tips.insert(file.to_owned(), Tip { path: chunk.path.clone(), end: chunk.to, bytes });
                true
            }
            Err(_) => {
                tips.remove(file);
                false
            }
        }
    }
}

/// 同步任务占用的标记：任务结束（含提前返回）时放开。
struct SyncSlot<'a> {
    cache: &'a ConvCache,
    file: PathBuf,
    released: bool,
}

impl<'a> SyncSlot<'a> {
    /// 占住这个文件；已有同步在跑时请它跑完再跑一遍，自己不跑。
    fn take(cache: &'a ConvCache, file: &Path) -> Option<Self> {
        let mut syncing = cache.syncing.lock();
        if let Some(state) = syncing.get_mut(file) {
            state.rerun = true;
            return None;
        }
        syncing.insert(file.to_owned(), SyncState::default());
        Some(Self { cache, file: file.to_owned(), released: false })
    }

    /// 跑完一遍：有人要求重跑（且没被删）时返回 `true`；否则放开占位。
    fn again(&mut self) -> bool {
        let mut syncing = self.cache.syncing.lock();
        if let Some(state) = syncing.get_mut(&self.file)
            && state.rerun
            && !state.cancelled
        {
            state.rerun = false;
            return true;
        }
        syncing.remove(&self.file);
        self.released = true;
        false
    }
}

impl Drop for SyncSlot<'_> {
    fn drop(&mut self) {
        if !self.released {
            self.cache.syncing.lock().remove(&self.file);
        }
    }
}

impl RemoteHub {
    /// 把一个中栏会话（取 `/clear` 后最新的会话 id）的远端记录追平到本机缓存：从已缓存到的偏移往后读完整行、映射、追加。
    /// 主机未连接、远端记录定位不到或同一文件已有同步在跑时直接返回；出错时停在已写入的位置，下次接着同步。
    pub(crate) async fn syncConvCache(self: &Arc<Self>, session: &CcSession) {
        let id = session.lastSessionId.clone().unwrap_or_else(|| session.sessionId.clone());
        let Some(file) = self.convCache.fileOf(&session.hostId, &id) else { return };
        if self.connections.epoch(&session.hostId).is_none() {
            return;
        }
        let Some(mut slot) = SyncSlot::take(&self.convCache, &file) else { return };
        loop {
            self.syncPass(session, &id, &file).await;
            if !slot.again() {
                break;
            }
        }
    }

    /// 同步一遍：从缓存到的位置读到远端末尾（或读满预算）。
    async fn syncPass(self: &Arc<Self>, session: &CcSession, id: &str, file: &Path) {
        let file = file.to_owned();
        let Some(tr) = self.locateIndexedTranscript(session.adapter, &session.hostId, id, Some(session.cwd.as_str())).await else { return };
        let probe = file.clone();
        let cache = Arc::clone(self);
        let tip = tokio::task::spawn_blocking(move || cache.convCache.tipOf(&probe)).await.ok().flatten();
        let mut end = tip.filter(|t| t.path == tr.path).map_or(0, |t| t.end);
        let (mut chunk, mut read) = (chunkFirst, 0u64);
        // 正在跳过一行超长记录：`Some(行首)`，找到下一个换行后从它之后接着映射
        let mut skipping: Option<u64> = None;
        while read < syncBudget {
            let Ok((size, data)) = transcript::readRaw(self, &session.hostId, &tr.path, end, chunk).await else { return };
            if size < end {
                // 远端文件变短（被重写）：从头重来
                end = 0;
                skipping = None;
                continue;
            }
            if data.is_empty() {
                return;
            }
            if let Some(lineStart) = skipping {
                match data.iter().position(|b| *b == b'\n') {
                    Some(nl) => {
                        let to = end + nl as u64 + 1;
                        let blank = Chunk { path: tr.path.clone(), from: lineStart, to, entries: Vec::new(), meta: ConvMeta::default(), at: nowMs() };
                        if !self.writeChunk(&file, blank).await {
                            return;
                        }
                        end = to;
                        skipping = None;
                        chunk = chunkFirst;
                    }
                    None if (data.len() as u64) + end >= size => return,
                    None => end += data.len() as u64,
                }
                // 跳过超长行读的字节不计入预算：否则行比预算还长时每次都从行首重读、永远前进不了
                continue;
            }
            read += data.len() as u64;
            let mut meta = ConvMeta::default();
            let (entries, consumed) = mapChunkFor(tr.format, &data, end, Limits::view, &mut meta);
            if consumed == 0 {
                if end + data.len() as u64 >= size {
                    // 末尾一行还没写完，等下次
                    return;
                }
                if chunk < lineMax {
                    chunk *= 2;
                } else {
                    skipping = Some(end);
                    end += data.len() as u64;
                }
                continue;
            }
            let to = end + consumed as u64;
            if let Some(model) = meta.model.as_deref() {
                self.ccLearnModel(&session.sessionId, model);
            }
            let piece = Chunk { path: tr.path.clone(), from: end, to, entries, meta, at: nowMs() };
            if !self.writeChunk(&file, piece).await {
                return;
            }
            end = to;
            chunk = chunkFirst;
        }
    }

    async fn writeChunk(self: &Arc<Self>, file: &Path, chunk: Chunk) -> bool {
        let hub = Arc::clone(self);
        let file = file.to_owned();
        tokio::task::spawn_blocking(move || hub.convCache.append(&file, &chunk)).await.unwrap_or(false)
    }

    /// 后台追平索引里这个会话的本机缓存（不是中栏会话时什么也不做）。
    pub(crate) fn spawnConvCacheSync(self: &Arc<Self>, sessionId: &str) {
        let Ok(session) = self.ccSession(sessionId) else { return };
        let hub = Arc::clone(self);
        tokio::spawn(async move { hub.syncConvCache(&session).await });
    }

    /// 终端接着的中栏会话（终端不属于任何中栏会话时为 `None`）。
    pub fn ccSessionOfTerminal(&self, terminalId: &str) -> Option<CcSession> {
        self.ccSessions().ok()?.sessions.into_iter().find(|s| s.terminalId.as_deref() == Some(terminalId))
    }

    /// 离线或远端读不到时按缓存回答；没有缓存时原样返回远端的错误。
    pub(crate) async fn cachedConversation(
        &self,
        hostId: &str,
        id: &str,
        before: Option<u64>,
        after: Option<u64>,
        limit: Option<usize>,
        error: super::RemoteError,
    ) -> Result<ConvPage, super::RemoteError> {
        self.convCache.page(hostId, id, before, after, limit).await.map_err(|gap| gap.unwrap_or(error))
    }

    /// 清理不再属于任何中栏会话的缓存，并把总量压到上限以内。
    pub(crate) fn pruneConvCache(&self) {
        let Ok(list) = self.ccSessions() else { return };
        let keep: HashSet<(String, String)> = list
            .sessions
            .iter()
            .flat_map(|s| {
                let latest = s.lastSessionId.clone().unwrap_or_else(|| s.sessionId.clone());
                [(s.hostId.clone(), latest), (s.hostId.clone(), s.sessionId.clone())]
            })
            .collect();
        self.convCache.prune(&keep);
    }
}
