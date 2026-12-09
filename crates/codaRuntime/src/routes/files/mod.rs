//! N4-B：工作区文件与工程目录的原生入口（20 条）。旧实现见 Bun 的 `routes/workspaces`。
//! 全局素材库（`/api/assets/*`）已于 2026-12-08 移除，`<data>/assets` 里的旧文件不再对外提供；
//! 取而代之的是按工程的「库」（`/api/workspaces/files/library/*`，见 `library.rs`）。
//! 配对设备的内部文件保护（`restrictedDeviceWorkspace`）仍在 Bun 转交前执行：配对与接力请求只经 Bun 进入。
mod audio;
mod clone;
mod directories;
pub(super) mod fsPath;
mod importImage;
mod importLocal;
#[cfg(feature = "work")]
mod library;
mod openFile;
pub(crate) use openFile::openDirectory;
pub(super) mod outbound;
pub(super) mod pairedGuard;
pub(super) mod sendFile;
mod textSnapshot;
mod workspaceFiles;

use super::{Caller, Control, Fail, invalidField, text};
use crate::dispatch::RequestSource;
use axum::{
    body::{Body, to_bytes},
    http::{Method, StatusCode, header, request::Parts},
    response::Response,
};
use serde_json::{Map, Value};
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Check,
    Clone,
    List,
    #[cfg(feature = "work")]
    ProjectList,
    #[cfg(feature = "work")]
    ProjectSave,
    FileCopy,
    FileImportImage,
    FileImportLocal,
    FileList,
    FileMkdir,
    FileOpen,
    FileRead,
    FileRemove,
    FileRename,
    FileReveal,
    FileWrite,
    #[cfg(feature = "work")]
    LibraryList,
    #[cfg(feature = "work")]
    LibraryRename,
    #[cfg(feature = "work")]
    LibraryRecord,
    #[cfg(feature = "work")]
    LibraryExport,
}

impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let delete = *method == Method::DELETE;
        Some(match path {
            "/api/workspaces/check" if get => Self::Check,
            "/api/workspaces/clone" if post => Self::Clone,
            "/api/workspaces/list" if get => Self::List,
            #[cfg(feature = "work")]
            "/api/workspaces/projects/list" if get => Self::ProjectList,
            #[cfg(feature = "work")]
            "/api/workspaces/projects/save" if post => Self::ProjectSave,
            "/api/workspaces/files/copy" if post => Self::FileCopy,
            "/api/workspaces/files/importimage" if post => Self::FileImportImage,
            "/api/workspaces/files/importlocal" if post => Self::FileImportLocal,
            "/api/workspaces/files/list" if get => Self::FileList,
            "/api/workspaces/files/mkdir" if post => Self::FileMkdir,
            "/api/workspaces/files/open" if post => Self::FileOpen,
            "/api/workspaces/files/read" if get => Self::FileRead,
            "/api/workspaces/files/remove" if delete => Self::FileRemove,
            "/api/workspaces/files/rename" if post => Self::FileRename,
            "/api/workspaces/files/reveal" if post => Self::FileReveal,
            "/api/workspaces/files/write" if put => Self::FileWrite,
            #[cfg(feature = "work")]
            "/api/workspaces/files/library/list" if get => Self::LibraryList,
            #[cfg(feature = "work")]
            "/api/workspaces/files/library/rename" if post => Self::LibraryRename,
            #[cfg(feature = "work")]
            "/api/workspaces/files/library/record" if post => Self::LibraryRecord,
            #[cfg(feature = "work")]
            "/api/workspaces/files/library/export" if post => Self::LibraryExport,
            _ => return None,
        })
    }

    /// 成功时带 `Cache-Control: no-store` 的 JSON 接口；文件响应自行设置。
    pub(super) fn noStore(self) -> bool {
        match self {
            Self::Check | Self::List | Self::FileList | Self::FileRead => true,
            #[cfg(feature = "work")]
            Self::ProjectList | Self::LibraryList => true,
            _ => false,
        }
    }
}

/// `Data` 套统一响应壳；`Raw` 是文件内容或需要自定 `data` 的错误。
pub(super) enum Out {
    Data(Value),
    Raw(Response),
}

/// 阻塞线程里需要的请求上下文。
#[derive(Clone)]
struct Scope {
    data: PathBuf,
    bots: PathBuf,
    caller: Caller,
    lease: Option<String>,
    botSessionClient: String,
}

impl Scope {
    /// `~/.coda` 由宿主级 `sessionClient` 持有，页面附件上传等写操作在同一进程内复用该身份；
    /// Work / Science 工程目录仍按请求头 `x-coda-lease` 校验单端独占租约。
    fn leaseFor<'a>(&'a self, root: &std::path::Path) -> Option<&'a str> {
        if coda_core::path::canonicalizePath(&self.bots)
            .ok()
            .is_some_and(|home| {
                coda_core::path::isSameOrWithinPath(&home, root)
                    && coda_core::path::isSameOrWithinPath(root, &home)
            })
        {
            Some(&self.botSessionClient)
        } else {
            self.lease.as_deref()
        }
    }

    fn root(&self, directory: &str) -> Result<PathBuf, Fail> {
        fsPath::workspaceRoot(&self.data, &self.bots, &self.caller, directory)
    }

    /// 返回授权后的工作区根与其中的目标路径。
    fn file(
        &self,
        directory: &str,
        path: &str,
        allowMissingParents: bool,
    ) -> Result<(PathBuf, PathBuf), Fail> {
        let root = self.root(directory)?;
        let target = fsPath::resolve(&root, path, allowMissingParents)?;
        Ok((root, target))
    }
}

/// 配对设备的内部文件保护；其他来源直接放行。在读取正文与执行任何文件操作之前调用。
async fn guardPaired(op: Op, scope: &Scope, input: &Map<String, Value>) -> Result<(), Fail> {
    if !matches!(scope.caller.source, RequestSource::Paired(_)) {
        return Ok(());
    }
    let (scope, input) = (scope.clone(), input.clone());
    blocking(move || pairedGuard::check(op, &scope, &input)).await
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Fail> + Send + 'static,
) -> Result<T, Fail> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| super::unavailable())?
}

fn optional<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    min: usize,
    max: usize,
) -> Result<Option<&'a str>, Fail> {
    match map.get(key) {
        None => Ok(None),
        Some(_) => text(map, key, min, max).map(Some),
    }
}

fn flag(map: &Map<String, Value>, key: &str) -> Result<bool, Fail> {
    match map.get(key) {
        None => Ok(false),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(invalidField(key)),
    }
}

fn choice<'a>(
    map: &'a Map<String, Value>,
    key: &str,
    allowed: &[&str],
) -> Result<Option<&'a str>, Fail> {
    match map.get(key) {
        None => Ok(None),
        Some(Value::String(value)) if allowed.contains(&value.as_str()) => Ok(Some(value)),
        Some(_) => Err(invalidField(key)),
    }
}

/// 只接受 `application/octet-stream` 原始正文，超过上限返回 413。
async fn rawBody(parts: &Parts, body: Body, limit: usize) -> Result<Vec<u8>, Fail> {
    let read = |key| parts.headers.get(key).and_then(|v| v.to_str().ok());
    let octet = read(header::CONTENT_TYPE).is_some_and(|v| {
        v.split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("application/octet-stream")
    });
    if !octet {
        return Err(fsPath::badRequest("请发送文件原始内容"));
    }
    let tooLarge = || fsPath::fail(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大");
    if read(header::CONTENT_LENGTH)
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|n| n > limit as u64)
    {
        return Err(tooLarge());
    }
    let bytes = to_bytes(body, limit).await.map_err(|error| {
        if std::error::Error::source(&error)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            tooLarge()
        } else {
            fsPath::badRequest("读取请求正文失败")
        }
    })?;
    Ok(bytes.into())
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    let scope = Scope {
        data: control.data.clone(),
        bots: control.bots.clone(),
        caller: caller.clone(),
        lease: parts
            .headers
            .get("x-coda-lease")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
        botSessionClient: control.desktopHost.internalClient().to_owned(),
    };
    // 写入原始字节的路由参数在查询串里，正文单独读取。
    if op == Op::FileWrite {
        guardPaired(op, &scope, &super::queryMap(parts)).await?;
        return workspaceFiles::write(control, scope, parts, body).await;
    }
    let input = super::input(parts, body).await?;
    guardPaired(op, &scope, &input).await?;
    match op {
        Op::Check | Op::List => blocking(move || directories::handle(op, &scope, &input)).await,
        #[cfg(feature = "work")]
        Op::ProjectList => blocking(move || directories::handle(op, &scope, &input)).await,
        #[cfg(feature = "work")]
        Op::ProjectSave => directories::save(control, caller, &input).await,
        Op::Clone => clone::handle(scope, input).await,
        Op::FileImportImage => importImage::handle(scope, input).await,
        Op::FileImportLocal => importLocal::handle(scope, input).await,
        Op::FileRead => workspaceFiles::read(scope, parts, input).await,
        Op::FileOpen | Op::FileReveal => {
            blocking(move || openFile::handle(op, &scope, &input)).await
        }
        Op::FileCopy | Op::FileList | Op::FileMkdir | Op::FileRemove | Op::FileRename => {
            blocking(move || workspaceFiles::handle(op, &scope, &input)).await
        }
        #[cfg(feature = "work")]
        Op::LibraryList => library::handle(library::Action::List, scope, input).await,
        #[cfg(feature = "work")]
        Op::LibraryRename => library::handle(library::Action::Rename, scope, input).await,
        #[cfg(feature = "work")]
        Op::LibraryRecord => library::handle(library::Action::Record, scope, input).await,
        #[cfg(feature = "work")]
        Op::LibraryExport => library::handle(library::Action::Export, scope, input).await,
        Op::FileWrite => Err(super::unavailable()),
    }
}
