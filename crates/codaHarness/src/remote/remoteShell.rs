//! 远端 shell 约定：引号转义、Coda 在远端唯一可写的缓存目录与受管 tmux socket（设计 §4.4、§4.6）。
//! 所有发往远端的命令只经这里拼接路径，避免各处各写一套转义与目录规则。

/// 受管 tmux server 的 socket 名（`tmux -L coda-harness -f /dev/null`），与用户自己的 tmux 服务互不影响。
pub(crate) const tmuxSocket: &str = "coda-harness";

/// 受管 tmux 的固定前缀：独立 socket，不读取任何配置文件（不读取、不修改 `~/.tmux.conf`）。
pub(crate) const tmuxBase: &str = "tmux -L coda-harness -f /dev/null";

/// Coda 在远端的缓存根目录（shell 表达式，须放在双引号内或直接作为单词展开）。
pub(crate) const cacheRootExpr: &str = "${XDG_CACHE_HOME:-$HOME/.cache}/coda-harness";

/// 单引号转义：`'` → `'\''`，使任意文本作为单个 shell 词安全传递。
pub(crate) fn shellQuote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// 上传目录键只允许小写字母、数字、`-` 与 `_`（tmux 会话名或终端 id），防止路径穿越。
pub(crate) fn validUploadKey(key: &str) -> bool {
    (1..=64).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// 某个终端或 tmux 会话的上传目录（shell 表达式，已加双引号）；`key` 须先经 [`validUploadKey`] 校验。
pub(crate) fn uploadsDirExpr(key: &str) -> String {
    debug_assert!(validUploadKey(key));
    format!("\"{cacheRootExpr}/uploads/{key}\"")
}

/// 上传根目录（shell 表达式，已加双引号）。
pub(crate) fn uploadsRootExpr() -> String {
    format!("\"{cacheRootExpr}/uploads\"")
}

/// 远端回收目录（shell 表达式，已加双引号）。
pub(crate) fn trashRootExpr() -> String {
    format!("\"{cacheRootExpr}/trash\"")
}
