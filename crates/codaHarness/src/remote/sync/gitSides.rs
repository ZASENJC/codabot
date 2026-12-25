//! 一端的 Git 状态：`HEAD`、做到一半的操作与未提交的改动（只读）。检测、开启联调前的对齐检查与归档共用。

use super::super::remoteShell::shellQuote;
use super::super::syncApi::{GitHead, SyncBinding};
use super::super::{RemoteError, RemoteHub};
use super::gitLocal;
use super::remoteScan::runSh;
use super::rules::RuleSet;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

/// 远端某条 git 命令失败时写出的标记（控制字符开头，不会与路径混淆）。
const failMark: &str = "\u{1}fail";

/// 一端的 Git 状态。
pub(crate) struct Side {
    pub head: GitHead,
    /// 做到一半的合并、变基等。
    pub operation: Option<String>,
    /// 相对 `HEAD` 改过（含已暂存、已删除）与未跟踪的路径。
    pub changed: BTreeSet<String>,
}

fn paths(raw: &[u8]) -> impl Iterator<Item = String> + '_ {
    raw.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned())
}

/// 去掉不算改动的路径：Coda 的本机专属目录等同步硬排除、系统杂项文件，以及嵌套的仓库或工作树（以 `/` 结尾）。
pub(crate) fn relevant(rules: &RuleSet, changed: impl Iterator<Item = String>) -> BTreeSet<String> {
    changed.filter(|p| !p.ends_with('/') && !rules.neverSynced(p)).collect()
}

/// 本机 `HEAD` 与相对它的全部改动（未按同步规则过滤）。会读整个工作区的状态，须在阻塞线程里调用。
pub(crate) fn localChanges(root: &Path) -> Result<(GitHead, Vec<String>), String> {
    let head = gitLocal::localHead(root).ok_or("本机目录不是 Git 仓库的根目录，或还没有任何提交")?;
    let mut changed = Vec::new();
    for args in [
        &["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z", "HEAD", "--"][..],
        &["diff", "--cached", "--no-ext-diff", "--no-renames", "--name-only", "-z", "HEAD", "--"][..],
        &["ls-files", "--others", "--exclude-standard", "-z"][..],
    ] {
        let out = gitLocal::git(root).env("GIT_OPTIONAL_LOCKS", "0").args(args).output().ok().filter(|o| o.status.success()).ok_or("读不到本机的 Git 状态")?;
        changed.extend(paths(&out.stdout));
    }
    changed.extend(gitLocal::hiddenChanges(root, &head.commit).ok_or("读不到本机的 Git 状态")?);
    Ok((head, changed))
}

/// 本机一端。须在阻塞线程里调用。
pub(crate) fn localSide(root: &Path, rules: &RuleSet) -> Result<Side, String> {
    let (head, changed) = localChanges(root)?;
    Ok(Side { head, operation: gitLocal::operationInProgress(root).map(str::to_owned), changed: relevant(rules, changed.into_iter()) })
}

/// 远端一端；外层错误为连不上，内层为目录不是可用的 Git 仓库。
pub(crate) async fn remoteSide(hub: &RemoteHub, binding: &SyncBinding, rules: &RuleSet) -> Result<Result<Side, String>, RemoteError> {
    let operations: String = gitLocal::operations.iter().map(|(name, text)| format!("[ -e \"$(git rev-parse --git-path {name})\" ] && o={text}\n")).collect();
    let script = format!(
        "cd -- {root} || exit 3\n[ -e .git ] || exit 0\nexport GIT_OPTIONAL_LOCKS=0\nh=$(git rev-parse -q --verify HEAD) || exit 0\nb=$(git symbolic-ref -q --short HEAD)\no=\n{operations}\
         printf '%s\\0%s\\0%s\\0' \"$h\" \"$b\" \"$o\"\nbad() {{ printf '\\001fail\\0'; }}\n\
         g='git -c core.fsmonitor=false'\n\
         $g diff --no-ext-diff --no-renames --name-only -z HEAD -- || bad\n\
         $g diff --cached --no-ext-diff --no-renames --name-only -z HEAD -- || bad\n\
         $g ls-files --others --exclude-standard -z || bad\n\
         git -c core.quotepath=off ls-files -v | sed -n 's/^[a-zS] //p' | while IFS= read -r p; do\n[ -f \"$p\" ] && [ ! -L \"$p\" ] || continue\n\
         [ \"$(git hash-object -- \"$p\")\" = \"$(git rev-parse -q --verify \"HEAD:$p\")\" ] || printf '%s\\0' \"$p\"\ndone\nexit 0\n",
        root = shellQuote(&binding.remotePath)
    );
    let raw = runSh(hub, &binding.hostId, &script, None, Duration::from_secs(60)).await?;
    let mut fields = raw.splitn(4, |b| *b == 0).map(|f| String::from_utf8_lossy(f).into_owned());
    let (Some(commit), Some(branch), Some(operation), Some(_)) = (fields.next(), fields.next(), fields.next(), fields.next()) else {
        return Ok(Err("远端目录不是 Git 仓库的根目录，或还没有任何提交".to_owned()));
    };
    let list = raw.splitn(4, |b| *b == 0).nth(3).unwrap_or_default();
    if paths(list).any(|p| p == failMark) {
        return Ok(Err("读不到远端的 Git 状态".to_owned()));
    }
    let some = |s: String| Some(s).filter(|s| !s.is_empty());
    Ok(Ok(Side { head: GitHead { commit, branch: some(branch) }, operation: some(operation), changed: relevant(rules, paths(list)) }))
}
