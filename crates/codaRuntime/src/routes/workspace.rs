//! 工作目录授权：与 TS `resolveWorkspace` 同一套规则，供租约及之后的工作区路由共用。
use super::Caller;
use crate::{desktop::readJson, dispatch::RequestSource, turn::TurnError};
use axum::http::StatusCode;
use coda_core::path::{canonicalizePath, isSameOrWithinPath, normalizeDirectoryInput};
use serde_json::Value;
use std::path::{Path, PathBuf};

const unavailable: &str = "服务暂时不可用，请稍后再试";
const windowsPosixPathHint: &str = "Windows 下请点击「选择文件夹」从左侧 Linux 选择 WSL 目录，或填写 \\\\wsl.localhost\\<发行版>\\... 格式的完整路径";

fn within(root: &Path, dir: &Path) -> bool {
    canonicalizePath(root).is_ok_and(|root| isSameOrWithinPath(&root, dir))
        || isSameOrWithinPath(root, dir)
}

fn settingsRoots(data: &Path, relay: bool) -> Result<Vec<PathBuf>, TurnError> {
    let conf = readJson(data, "settings.json")
        .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, unavailable))?;
    let text = |value: &Value| value.as_str().map(PathBuf::from);
    let mut roots: Vec<PathBuf> = conf["mobileLink"]["directories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(text)
        .collect();
    if relay {
        roots.extend(
            conf["knownProjects"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| text(&item["directory"])),
        );
        if let Some(primary) =
            text(&conf["cloudRelay"]["primaryDirectory"]).filter(|p| !p.as_os_str().is_empty())
        {
            roots.push(primary);
        }
    }
    Ok(roots)
}

fn botWorkspaces(bots: &Path) -> Vec<PathBuf> {
    readJson(bots, "bots.json")
        .ok()
        .and_then(|value| value["bots"].as_object().cloned())
        .map(|map| {
            map.values()
                .filter(|item| item.get("members").is_none_or(Value::is_null))
                .filter_map(|item| item["workspace"].as_str().map(PathBuf::from))
                .filter(|p| p.is_absolute())
                .collect()
        })
        .unwrap_or_default()
}

/// 解析并授权请求中的工作目录。本机主人与同账号接力的主人页面直接放行；
/// 其余来源只能进入 Coda 目录或已共享的目录。
pub fn resolveWorkspace(
    data: &Path,
    bots: &Path,
    context: &Caller,
    path: &str,
) -> Result<PathBuf, TurnError> {
    #[cfg(feature = "harness")]
    let dir = coda_harness::validateCodingDirectory(path).map_err(|err| match err {
        coda_harness::WorkspaceDirError::NotAbsolute => TurnError::bad("工作目录必须是绝对路径"),
        coda_harness::WorkspaceDirError::WindowsPosixPath => TurnError::bad(windowsPosixPathHint),
        coda_harness::WorkspaceDirError::NotFound => {
            TurnError::new(StatusCode::NOT_FOUND, "工作目录不存在，请重新选择文件夹")
        }
        coda_harness::WorkspaceDirError::NotDirectory => {
            TurnError::new(StatusCode::NOT_FOUND, "工作目录不是文件夹，请重新选择")
        }
    })?;
    #[cfg(not(feature = "harness"))]
    let dir = {
        let cleaned = normalizeDirectoryInput(path);
        if coda_core::path::isWindowsPosixPath(&cleaned) {
            return Err(TurnError::bad(windowsPosixPathHint));
        }
        let raw = Path::new(&cleaned);
        if !raw.is_absolute() {
            return Err(TurnError::bad("工作目录必须是绝对路径"));
        }
        let dir = canonicalizePath(raw)
            .map_err(|_| TurnError::new(StatusCode::NOT_FOUND, "工作目录不存在，请重新选择文件夹"))?;
        if !dir.is_dir() {
            return Err(TurnError::new(
                StatusCode::NOT_FOUND,
                "工作目录不是文件夹，请重新选择",
            ));
        }
        dir
    };
    let paired = matches!(context.source, RequestSource::Paired(_));
    if context.localOwner && !paired {
        return Ok(dir);
    }
    if canonicalizePath(bots).is_ok_and(|home| isSameOrWithinPath(&home, &dir)) {
        return Ok(dir);
    }
    match &context.source {
        RequestSource::Local => {
            if within(&data.join("workspaces"), &dir) {
                Ok(dir)
            } else {
                Err(TurnError::forbidden("服务器部署只能使用服务器工作区"))
            }
        }
        source => {
            let relay = matches!(source, RequestSource::Relay(_));
            let mut roots = settingsRoots(data, relay)?;
            if relay {
                roots.extend(botWorkspaces(bots));
            }
            if roots.iter().any(|root| within(root, &dir)) {
                Ok(dir)
            } else {
                Err(TurnError::forbidden("共享连接只能访问已共享的工作目录"))
            }
        }
    }
}

/// 配对设备不能把头像目录当作工作目录，也不能借工作区接口改动头像目录。
pub fn avatarDirectoryGuard(
    bots: &Path,
    context: &Caller,
    directory: &str,
) -> Result<(), TurnError> {
    let cleaned = normalizeDirectoryInput(directory);
    if !matches!(context.source, RequestSource::Paired(_)) || !Path::new(&cleaned).is_absolute() {
        return Ok(());
    }
    let Ok(home) = canonicalizePath(bots) else {
        return Ok(());
    };
    let avatars = home.join("assets").join("avatars");
    match canonicalizePath(Path::new(&cleaned)) {
        Ok(dir) if isSameOrWithinPath(&avatars, &dir) => Err(TurnError::forbidden(
            "头像只能在电脑本机或登录同一账号的接力设备上更换",
        )),
        _ => Ok(()),
    }
}
