//! 工具只查看 Harness 已登记的工程，沿用页面的 Git 读取实现。没有工作区路径参数或切换分支操作。
use super::{Control, Fail, GitView, Out, branchesAt, statusAt, trackedDiff};
use crate::{
    harnessAccess::hashToken,
    memory::secret::isSecretLike,
    registry::operations::harness::{Action, Query, Scope},
    routes::{harnessRelay, workbench},
};
use anyhow::{Context, Result, anyhow, bail, ensure};
use coda_core::path::isSameOrWithinPath;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn registered(control: &Control, scope: &Scope) -> Result<Vec<(PathBuf, Value)>> {
    ensure!(
        workbench::relayHarnessAvailable(control),
        "请先在电脑安装并开启 Harness"
    );
    let projects = harnessRelay::projects(control).map_err(|_| anyhow!("无法读取工程列表"))?;
    let mut result = Vec::new();
    for item in projects {
        let Some(stored) = item["directory"].as_str() else {
            continue;
        };
        let path = Path::new(stored);
        if matches!(scope, Scope::Workspace(target) if target != path)
            || path.parent().is_none()
            || [control.data.as_path(), control.desktopHost.botsDir()]
                .into_iter()
                .chain(control.protectedRoots().iter().map(PathBuf::as_path))
                .any(|root| isSameOrWithinPath(root, path) || isSameOrWithinPath(path, root))
        {
            continue;
        }
        let name = item["name"]
            .as_str()
            .filter(|name| !name.is_empty() && !name.contains(['/', '\\']))
            .or_else(|| path.file_name()?.to_str())
            .unwrap_or("Harness");
        let name = if isSecretLike(name) {
            "Harness"
        } else {
            &name[..name.floor_char_boundary(256)]
        };
        result.push((
            path.to_owned(),
            json!({"name":name, "projectId":hashToken(stored)}),
        ));
    }
    Ok(result)
}

fn data(result: Result<Out, Fail>) -> Result<Value> {
    match result {
        Ok(Out::Data(data)) => Ok(data),
        _ => bail!("无法读取工程的 Git 信息，请检查本机 Git 与工程状态"),
    }
}

fn page(value: &mut Value, field: &str, offset: usize) -> Result<()> {
    let rows = value[field].as_array_mut().context("工程列表格式无效")?;
    let total = rows.len();
    ensure!(offset <= total, "列表已变更，请重新查询");
    let mut size = 0;
    let count = rows
        .iter()
        .skip(offset)
        .take(60)
        .take_while(|row| {
            size += row.to_string().len();
            size <= 24000
        })
        .count();
    ensure!(count > 0 || offset == total, "该条内容过长，请在电脑上查看");
    rows.truncate(offset + count);
    rows.drain(..offset);
    value["total"] = json!(total);
    if offset + count < total {
        value["nextOffset"] = json!(offset + count);
    }
    Ok(())
}

fn visiblePath(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 2048
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && !isSecretLike(path)
        && path.split('/').all(|part| {
            let part = part.to_ascii_lowercase();
            !part.is_empty()
                && !part.starts_with('.')
                && ![
                    "credential",
                    "secret",
                    "password",
                    "id_rsa",
                    "id_ed25519",
                    "private_key",
                    "apikey",
                    "api_key",
                ]
                .iter()
                .any(|s| part.contains(s))
                && ![
                    "pem",
                    "key",
                    "pfx",
                    "p12",
                    "der",
                    "kdbx",
                    "jks",
                    "env",
                    "mobileprovision",
                ]
                .contains(&part.rsplit('.').next().unwrap_or(""))
        })
}

async fn diff(root: &Path, query: &Query, entries: &[Value]) -> Result<Value> {
    let path = query.path.as_deref().context("请提供相对路径")?;
    ensure!(
        entries.iter().any(|row| row["path"] == path
            && row["untracked"] == false
            && row["conflicted"] == false
            && row["binary"] == false),
        "只支持当前改动中的已跟踪文本文件"
    );
    // 目录在文件改名后可能复用同一路径，不让 Git 按目录递归展开。
    let target = root.join(path);
    let mut local = root.to_path_buf();
    for part in path.split('/') {
        local.push(part);
        match local.symlink_metadata() {
            Ok(meta) => ensure!(
                !meta.is_symlink() && (local != target || meta.is_file()),
                "不支持链接或目录"
            ),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
            Err(_) => bail!("无法核对差异路径"),
        }
    }
    let scope = query.scope.as_deref().unwrap_or("all");
    let mut result = data(trackedDiff(GitView::Tool, root, path, None, scope).await)?;
    let raw = result
        .as_object_mut()
        .and_then(|data| data.remove("diff"))
        .context("差异格式无效")?;
    let text = raw.as_str().context("差异格式无效")?;
    if !text.is_empty() {
        // 路径原本是目录或链接时，同名文件的 Git 路径规格可能附带旧目录下的其他改动。
        let mut headers = text.lines().filter(|line| line.starts_with("diff --git "));
        let expected = format!("diff --git a/{path} b/{path}");
        ensure!(
            headers.next() == Some(expected.as_str())
                && headers.next().is_none()
                && !text
                    .lines()
                    .take_while(|line| !line.starts_with("@@ "))
                    .any(|line| line.ends_with(" 120000")),
            "该差异不属于单个普通文件，请在电脑上查看"
        );
    }
    ensure!(!isSecretLike(text), "差异可能含有凭据，请在电脑上查看");
    result["lines"] = json!(text.lines().collect::<Vec<_>>());
    page(&mut result, "lines", query.offset)?;
    Ok(result)
}

pub(in crate::routes) async fn read(
    control: &Control,
    query: Query,
    scope: Scope,
) -> Result<Value> {
    let projects = registered(control, &scope)?;
    if query.action == Action::List {
        let mut data =
            json!({"projects":projects.into_iter().map(|(_,item)|item).collect::<Vec<_>>()});
        page(&mut data, "projects", query.offset)?;
        return Ok(data);
    }
    let id = query.projectId.as_deref().context("缺少工程 ID")?;
    let (root, _) = projects
        .into_iter()
        .find(|(_, item)| item["projectId"] == id)
        .context("工程未登记或不在当前工作区范围内")?;
    let mut result = if query.action == Action::Branches {
        let mut info = data(branchesAt(root.clone()).await)?;
        page(&mut info, "branches", query.offset)?;
        info
    } else {
        GitView::checkFilters(&root)
            .await
            .map_err(|_| anyhow!("Git 过滤器或配置无法安全核对，请在 Harness 查看工程改动"))?;
        let mut info = data(statusAt(root.clone(), false, GitView::Tool).await)?;
        let object = info.as_object_mut().context("工程状态无效")?;
        object.remove("repoRoot");
        object.remove("prefix");
        let rows = info["entries"].as_array_mut().context("无法读取改动列表")?;
        rows.retain(|entry| {
            entry["path"].as_str().is_some_and(visiblePath)
                && entry["oldPath"].as_str().is_none_or(visiblePath)
        });
        if query.action == Action::Diff {
            diff(&root, &query, rows).await?
        } else {
            let sum = |field: &str| {
                rows.iter()
                    .filter_map(|entry| entry[field].as_u64())
                    .sum::<u64>()
            };
            let (added, removed) = (sum("added"), sum("removed"));
            info["totalAdded"] = json!(added);
            info["totalRemoved"] = json!(removed);
            page(&mut info, "entries", query.offset)?;
            info
        }
    };
    ensure!(
        registered(control, &scope)?
            .iter()
            .any(|(path, _)| path == &root),
        "工程登记已变更，请重新选择"
    );
    ensure!(
        !isSecretLike(&result.to_string()),
        "结果可能含有凭据，请在电脑上查看"
    );
    result["projectId"] = json!(id);
    Ok(result)
}
