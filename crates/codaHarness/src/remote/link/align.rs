//! 开启联调前的 Git 对齐检查（设计 §3.1，`L-D14`）：两端同一分支、同一提交，且都没有未提交的改动、没有做到一半的合并或变基时，
//! 联调期间直接传文件不会与任何一端自己的改动混在一起。没有对齐（含某一端没有 Git）时交给主人决定是否仍要开启。

use super::clip;
use crate::remote::syncApi::{GitHead, SyncBinding};
use crate::remote::sync::gitSides::{Side, localSide, remoteSide};
use crate::remote::sync::rules::RuleSet;
use crate::remote::{RemoteError, RemoteHub};

/// 提示里列出的样本路径数。
const sampleMax: usize = 5;

fn name(head: &GitHead) -> String {
    format!("{}@{}", head.branch.as_deref().map_or("（未在分支上）".to_owned(), |b| clip(b, 60)), clip(&head.commit, 7).trim_end_matches('…'))
}

fn sideProblems(who: &str, side: &Side, out: &mut Vec<String>) {
    if let Some(operation) = &side.operation {
        out.push(format!("{who}有做到一半的{operation}：先完成或中止"));
    }
    if !side.changed.is_empty() {
        let samples: Vec<String> = side.changed.iter().take(sampleMax).map(|p| clip(p, 80)).collect();
        let more = if side.changed.len() > sampleMax { " 等" } else { "" };
        out.push(format!("{who}有 {} 处未提交的改动（{}{more}）：先提交、暂存到 stash 或还原", side.changed.len(), samples.join("、")));
    }
}

/// 两端差在哪里，逐条说明；空表示已对齐。
pub(super) async fn problems(hub: &RemoteHub, binding: &SyncBinding) -> Result<Vec<String>, RemoteError> {
    let rules = RuleSet::new(&binding.filter, Vec::new(), None);
    let remote = remoteSide(hub, binding, &rules).await?;
    let root = std::path::PathBuf::from(&binding.localDirectory);
    let local = tokio::task::spawn_blocking(move || localSide(&root, &rules)).await.map_err(|_| RemoteError::new(500, None, "本机 Git 查询异常"))?;
    let mut problems = Vec::new();
    match (&local, &remote) {
        (Ok(l), Ok(r)) => {
            if l.head != r.head {
                problems.push(format!("本机在 {}，远端在 {}：先让两边停在同一分支的同一个提交", name(&l.head), name(&r.head)));
            }
            sideProblems("本机", l, &mut problems);
            sideProblems("远端", r, &mut problems);
        }
        _ => problems.extend([local.err(), remote.err()].into_iter().flatten()),
    }
    Ok(problems)
}
