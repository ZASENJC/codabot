//! H3 远端 `git diff` 审阅视图的路由类型，与 `packages/contracts/src/harnessRemote.ts` 逐字段对应。

use serde::{Deserialize, Serialize};

/// 单次状态最多返回的条目数，超出时 `truncated`。
pub const gitEntriesMax: usize = 2000;
/// 单个文件差异文本的上限（字节），超出时 `truncated`。
pub const gitDiffMax: usize = 512 * 1024;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitStatusRequest {
    /// 仓库内任意目录（绝对路径或以 `~` 开头），状态始终相对仓库根。
    pub path: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GitDiffRequest {
    /// 仓库内任意目录。
    pub path: String,
    /// 相对仓库根的文件路径（取自状态条目）。
    pub file: String,
    /// 重命名条目的旧路径，带上后差异按重命名呈现。
    #[serde(default)]
    pub origPath: Option<String>,
    #[serde(default)]
    pub staged: bool,
    #[serde(default)]
    pub untracked: bool,
}

/// 某一侧的增删行数；二进制文件为 `null`。
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitCounts {
    pub added: Option<u64>,
    pub removed: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitEntry {
    /// 相对仓库根。
    pub path: String,
    pub origPath: Option<String>,
    /// 暂存区状态字母（`M` `A` `D` `R` `C` `T` `U`），无改动为空串。
    pub index: String,
    /// 工作树状态字母，无改动为空串。
    pub worktree: String,
    pub untracked: bool,
    pub conflicted: bool,
    /// 该侧无改动时为 `null`；未跟踪文件两侧均为 `null`。
    pub staged: Option<GitCounts>,
    pub unstaged: Option<GitCounts>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatus {
    pub root: String,
    pub branch: Option<String>,
    pub detached: bool,
    /// 当前提交的短哈希；尚无提交时为 `null`。
    pub head: Option<String>,
    pub upstream: Option<String>,
    pub ahead: Option<u64>,
    pub behind: Option<u64>,
    pub entries: Vec<GitEntry>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GitDiff {
    /// 统一差异文本（按 UTF-8 宽松解码）；二进制文件为空串。
    pub text: String,
    pub binary: bool,
    pub truncated: bool,
}
