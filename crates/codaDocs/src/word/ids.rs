//! 稳定块 ID 分配器（`docs/codaDocsWordDesign.md` `CDW-D7`）。
//!
//! 规则：
//! - 同一磁盘版本内确定：优先使用段落自带的 `w14:paraId`（格式化为 `p:<UPPER_HEX>`）；
//! - 若整篇文档内出现任何重复的 `w14:paraId`，整篇回退为文档顺序号 `o:<index>`，杜绝寻址歧义；
//! - 表格、分节/分页符等无 `w14:paraId` 的块使用 `o:<index>`；
//! - 会话内新建块分配单调递增的 `n:<seq>`，并生成不冲突的 8 位十六进制 `w14:paraId`。

use crate::word::ir::BlockId;
use std::collections::HashSet;

#[derive(Debug, Clone)]
pub struct BlockIdAllocator {
    useOrdinalFallback: bool,
    usedParaIds: HashSet<String>,
    nextNewSeq: u64,
    nextParaSeed: u32,
}

impl BlockIdAllocator {
    /// 基于文档顶层块提取出的原始 `w14:paraId` 列表初始化分配器，并返回每个顶层块的稳定 `BlockId`。
    pub fn assignTopLevel(rawParaIds: &[Option<String>]) -> (Self, Vec<BlockId>) {
        let mut seen = HashSet::new();
        let mut hasDuplicate = false;

        for raw in rawParaIds.iter().flatten() {
            let norm = normalizeParaId(raw);
            if norm.is_empty() {
                continue;
            }
            if !seen.insert(norm) {
                hasDuplicate = true;
                break;
            }
        }

        let mut ids = Vec::with_capacity(rawParaIds.len());
        let mut usedParaIds = HashSet::new();
        for (idx, raw) in rawParaIds.iter().enumerate() {
            if !hasDuplicate
                && let Some(rawId) = raw
            {
                let norm = normalizeParaId(rawId);
                if !norm.is_empty() {
                    usedParaIds.insert(norm.clone());
                    ids.push(BlockId(format!("p:{norm}")));
                    continue;
                }
            }
            ids.push(BlockId(format!("o:{idx}")));
        }

        let allocator = Self {
            useOrdinalFallback: hasDuplicate,
            usedParaIds,
            nextNewSeq: 1,
            nextParaSeed: 0x1000_0001,
        };
        (allocator, ids)
    }

    pub fn usedOrdinalFallback(&self) -> bool {
        self.useOrdinalFallback
    }

    /// 为会话内新建块分配稳定的 `BlockId` 与对应的 8 位十六进制 `w14:paraId`。
    pub fn allocateNewBlock(&mut self) -> (BlockId, String) {
        let seq = self.nextNewSeq;
        self.nextNewSeq += 1;
        let paraHex = self.allocateFreshParaIdHex();
        (BlockId(format!("n:{seq}")), paraHex)
    }

    /// 分配一个与当前文档不冲突的合法 8 位十六进制 `w14:paraId`（OOXML 要求范围 `00000001..7FFFFFFE`）。
    pub fn allocateFreshParaIdHex(&mut self) -> String {
        loop {
            let candidate = (self.nextParaSeed & 0x7FFF_FFFE).max(1);
            self.nextParaSeed = self.nextParaSeed.wrapping_add(0x0001_0003);
            let hex = format!("{candidate:08X}");
            if self.usedParaIds.insert(hex.clone()) {
                return hex;
            }
        }
    }
}

/// 规范化 `w14:paraId` 属性值（去空白、转大写、校验仅包含 ASCII 十六进制字符）。
pub fn normalizeParaId(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 16 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return String::new();
    }
    trimmed.to_ascii_uppercase()
}
