//! 统一文档抽取入口、上限常量与进程内有界短缓存（合计 ≤ 32 MiB，不落盘）。

pub mod pdfProbe;
#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub(crate) mod worker;

use crate::{error::DocError, format::DocFormat};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock},
};
use tokio_util::sync::CancellationToken;

pub use crate::format::maxInputBytes;
pub use pdfProbe::{
    PdfBookmark, PdfInspection, PdfRasterizeOptions, RasterizedPdfPage, extractPdfTextLayer,
    extractPdfTextLayerBlocking, inspectPdf, inspectPdfBlocking, maxPdfProbeInputBytes,
    probePdfDoiText, probePdfDoiTextBlocking, rasterizePdfPages, rasterizePdfPagesBlocking,
};

#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub use worker::{BoundedWorkerAlloc, docExtractWorkerArg, tryRunDocExtractWorker};

/// 单个二进制/表格文档抽取后的 UTF-8 文本上限（4 MiB）。
pub const maxExtractedTextBytes: usize = 4 * 1024 * 1024;
/// 单次请求所有二进制/表格文档参考累计抽取文本上限（8 MiB）。
pub const maxTotalExtractedTextBytes: usize = 8 * 1024 * 1024;
/// `files.read` 进程内抽取短缓存上限（32 MiB，不落盘）。
pub const maxExtractCacheBytes: usize = 32 * 1024 * 1024;

/// 进程内抽取缓存键：规范路径 + 字节大小 + 修改时间纳秒戳。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ExtractCacheKey {
    pub canonicalPath: PathBuf,
    pub sizeBytes: u64,
    pub mtimeNanos: i128,
}

struct CacheEntry {
    text: Arc<str>,
    bytes: usize,
    lastUsed: u64,
}

#[derive(Default)]
struct ExtractCache {
    entries: HashMap<ExtractCacheKey, CacheEntry>,
    totalBytes: usize,
    clock: u64,
}

impl ExtractCache {
    fn get(&mut self, key: &ExtractCacheKey) -> Option<Arc<str>> {
        let entry = self.entries.get_mut(key)?;
        self.clock = self.clock.wrapping_add(1);
        entry.lastUsed = self.clock;
        Some(Arc::clone(&entry.text))
    }

    fn insert(&mut self, key: ExtractCacheKey, text: Arc<str>) {
        let bytes = text.len();
        if bytes > maxExtractCacheBytes {
            return;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.totalBytes = self.totalBytes.saturating_sub(old.bytes);
        }
        while self.totalBytes.saturating_add(bytes) > maxExtractCacheBytes {
            let Some(victim) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.lastUsed)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim) {
                self.totalBytes = self.totalBytes.saturating_sub(removed.bytes);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.totalBytes = self.totalBytes.saturating_add(bytes);
        self.entries.insert(
            key,
            CacheEntry {
                text,
                bytes,
                lastUsed: self.clock,
            },
        );
    }
}

static extractCache: LazyLock<Mutex<ExtractCache>> =
    LazyLock::new(|| Mutex::new(ExtractCache::default()));

/// 查询进程内抽取缓存，命中时直接返回（供 `files.read` 翻页免重复读盘/子进程抽取）。
pub fn getCachedExtraction(key: &ExtractCacheKey) -> Option<Arc<str>> {
    extractCache.lock().get(key)
}

/// 写入进程内抽取缓存（仅内存，合计 ≤ 32 MiB，LRU 淘汰）。
pub fn putCachedExtraction(key: ExtractCacheKey, text: Arc<str>) {
    extractCache.lock().insert(key, text);
}

/// 异步安全抽取文档文字：桌面端在独立受限子进程内执行（512 MiB 内存上限 + 30s 超时/取消强杀）；
/// 非桌面平台直接返回不支持错误。
#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub async fn extractDocumentText(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: DocFormat,
    cancel: Option<&CancellationToken>,
) -> Result<String, DocError> {
    worker::extractMarkdownAsync(name, bytes, fallbackFormat, cancel).await
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub async fn extractDocumentText(
    _name: &str,
    _bytes: Vec<u8>,
    _fallbackFormat: DocFormat,
    _cancel: Option<&CancellationToken>,
) -> Result<String, DocError> {
    Err(DocError::bad("当前平台不支持原生二进制文档解析"))
}

/// 同步阻塞版安全抽取（供 `spawn_blocking` 内的调用方复用同一隔离抽取子进程与并发门限）。
#[cfg(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
))]
pub fn extractDocumentTextBlocking(
    name: &str,
    bytes: Vec<u8>,
    fallbackFormat: DocFormat,
) -> Result<String, DocError> {
    worker::extractMarkdownBlocking(name, bytes, fallbackFormat)
}

#[cfg(not(all(
    feature = "desktopWorker",
    any(target_os = "windows", target_os = "linux", target_os = "macos")
)))]
pub fn extractDocumentTextBlocking(
    _name: &str,
    _bytes: Vec<u8>,
    _fallbackFormat: DocFormat,
) -> Result<String, DocError> {
    Err(DocError::bad("当前平台不支持原生二进制文档解析"))
}
