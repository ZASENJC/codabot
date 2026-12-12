//! 会话子进程内有界 Tile LRU 缓存（默认 128 MiB）与受限并发 Tile 渲染调度。

use crate::error::DocError;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    sync::atomic::{AtomicBool, Ordering},
};

/// 会话子进程内 Tile 缓存默认上限（128 MiB）。
pub const defaultTileCacheBytes: usize = 128 * 1024 * 1024;

/// Tile 传输格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TileFormat {
    Rgba,
    Png,
    Jpeg,
}

impl TileFormat {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "rgba" => Some(Self::Rgba),
            "png" => Some(Self::Png),
            "jpeg" | "jpg" => Some(Self::Jpeg),
            _ => None,
        }
    }

    pub fn contentType(self) -> &'static str {
        match self {
            Self::Rgba => "application/octet-stream",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
        }
    }
}

/// 唯一标识单个渲染 Tile 的缓存键。
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub page: u32,
    pub zoomMilli: u32,
    pub dpr: u8,
    pub tileX: u32,
    pub tileY: u32,
    pub preview: bool,
    pub format: TileFormat,
    pub revision: String,
}

/// 已渲染的单个 Tile 结果。
#[derive(Debug, Clone)]
pub struct RenderedTile {
    pub width: u32,
    pub height: u32,
    pub format: TileFormat,
    pub contentType: String,
    pub revision: String,
    pub bytes: Vec<u8>,
}

/// 按字节预算 LRU 淘汰的 Tile 缓存。
pub struct TileCache {
    budgetBytes: usize,
    usedBytes: usize,
    entries: HashMap<TileKey, RenderedTile>,
    lruOrder: VecDeque<TileKey>,
}

impl Default for TileCache {
    fn default() -> Self {
        Self::new(defaultTileCacheBytes)
    }
}

impl TileCache {
    pub fn new(budgetBytes: usize) -> Self {
        Self {
            budgetBytes: budgetBytes.max(2 * 1024 * 1024),
            usedBytes: 0,
            entries: HashMap::new(),
            lruOrder: VecDeque::new(),
        }
    }

    pub fn usedBytes(&self) -> usize {
        self.usedBytes
    }

    pub fn get(&mut self, key: &TileKey) -> Option<RenderedTile> {
        let hit = self.entries.get(key)?.clone();
        if let Some(pos) = self.lruOrder.iter().position(|k| k == key) {
            self.lruOrder.remove(pos);
        }
        self.lruOrder.push_back(key.clone());
        Some(hit)
    }

    pub fn insert(&mut self, key: TileKey, tile: RenderedTile) {
        let cost = tile.bytes.len() + 128;
        if cost > self.budgetBytes {
            return;
        }
        if let Some(prev) = self.entries.remove(&key) {
            self.usedBytes = self.usedBytes.saturating_sub(prev.bytes.len() + 128);
            if let Some(pos) = self.lruOrder.iter().position(|k| k == &key) {
                self.lruOrder.remove(pos);
            }
        }
        while self.usedBytes + cost > self.budgetBytes {
            let Some(oldest) = self.lruOrder.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.usedBytes = self.usedBytes.saturating_sub(removed.bytes.len() + 128);
            }
        }
        self.usedBytes += cost;
        self.lruOrder.push_back(key.clone());
        self.entries.insert(key, tile);
    }

    pub fn invalidatePage(&mut self, page: u32) {
        let victims: Vec<TileKey> = self
            .entries
            .keys()
            .filter(|k| k.page == page)
            .cloned()
            .collect();
        for key in victims {
            if let Some(removed) = self.entries.remove(&key) {
                self.usedBytes = self.usedBytes.saturating_sub(removed.bytes.len() + 128);
            }
            if let Some(pos) = self.lruOrder.iter().position(|k| k == &key) {
                self.lruOrder.remove(pos);
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.lruOrder.clear();
        self.usedBytes = 0;
    }
}

/// 遵循设计文档 §8.1：会话子进程内并行渲染线程上限为 `min(核数 / 2, 4)`（至少 1）。
pub fn tileWorkerThreads() -> usize {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    (cpus / 2).clamp(1, 4)
}

/// 在受限并发线程池中并行渲染一批 Tile，并在收到取消标记时立刻跳过未启动任务。
pub fn renderTilesParallel<T, F>(
    items: &[T],
    cancelled: &AtomicBool,
    renderOne: F,
) -> Result<Vec<RenderedTile>, DocError>
where
    T: Sync,
    F: Fn(&T) -> Result<RenderedTile, DocError> + Sync + Send,
{
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() == 1 || tileWorkerThreads() <= 1 {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            if cancelled.load(Ordering::Acquire) {
                return Err(DocError::cancelled());
            }
            out.push(renderOne(item)?);
        }
        return Ok(out);
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(tileWorkerThreads())
        .build()
        .map_err(|_| DocError::bad("创建 Tile 渲染线程池失败"))?;

    pool.install(|| {
        items
            .par_iter()
            .map(|item| {
                if cancelled.load(Ordering::Acquire) {
                    return Err(DocError::cancelled());
                }
                renderOne(item)
            })
            .collect()
    })
}
