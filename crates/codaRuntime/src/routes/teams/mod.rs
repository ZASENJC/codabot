//! N4-G3：团队与 A2A 配置原生路由（9 条）。
//!
//! 路由清单：
//! - `GET /api/agents/get`
//! - `GET /api/agents/read`
//! - `PUT /api/agents/save`
//! - `PUT /api/agents/setEnabled`
//! - `POST /api/agents/connect`
//! - `POST /api/agents/install`
//! - `DELETE /api/agents/uninstall`
//! - `GET /api/agents/a2a/get`
//! - `PUT /api/agents/a2a/save`
//!
//! 团队目录读写、校验、锁串行化与安装全部复用 `registry::teams`（单一事实源），
//! A2A 凭证只存 OS 钥匙串（`coda_core::credentials::Vault::a2a`），响应绝不回传明文。
#![allow(non_snake_case, non_upper_case_globals)]
#[cfg_attr(not(feature = "work"), allow(dead_code))]
mod a2a;
#[cfg(feature = "work")]
pub(crate) mod a2aServer;
mod remoteClient;

#[cfg(feature = "work")]
pub use a2a::verifyIncomingA2aBearer;
#[cfg(feature = "work")]
pub use a2aServer::A2aServer;
pub(crate) use remoteClient::runRemoteTeam;

#[cfg(feature = "work")]
use super::{
    Caller, Control, Fail, Reply,
    files::{
        fsPath::{badRequest, fail, forbidden},
        outbound,
    },
    invalidField, skills, strictObject, text,
};
#[cfg(feature = "work")]
use crate::{
    registry::teams::{self, TeamError, maxTeamBytes, validTeamName},
    turn::TurnError,
};
#[cfg(feature = "work")]
use axum::http::{HeaderMap, Method, StatusCode};
#[cfg(feature = "work")]
use base64::{Engine as _, engine::general_purpose::STANDARD};
#[cfg(feature = "work")]
use serde_json::{Map, Value, json};
#[cfg(feature = "work")]
use url::Url;

#[cfg(feature = "work")]
const maxBase64Len: usize = maxTeamBytes.div_ceil(3) * 4;

#[cfg(feature = "work")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    Get,
    Read,
    Save,
    SetEnabled,
    Connect,
    Install,
    Uninstall,
    A2aGet,
    A2aSave,
}

#[cfg(feature = "work")]
impl Op {
    /// `path` 已去掉末尾斜杠并转小写。
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        let put = *method == Method::PUT;
        let del = *method == Method::DELETE;
        Some(match path {
            "/api/agents/get" if get => Self::Get,
            "/api/agents/read" if get => Self::Read,
            "/api/agents/save" if put => Self::Save,
            "/api/agents/setenabled" if put => Self::SetEnabled,
            "/api/agents/connect" if post => Self::Connect,
            "/api/agents/install" if post => Self::Install,
            "/api/agents/uninstall" if del => Self::Uninstall,
            "/api/agents/a2a/get" if get => Self::A2aGet,
            "/api/agents/a2a/save" if put => Self::A2aSave,
            _ => return None,
        })
    }

    pub(super) fn noStore(self) -> bool {
        matches!(self, Self::A2aGet | Self::A2aSave)
    }
}

#[cfg(feature = "work")]
pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    headers: &HeaderMap,
    input: &Map<String, Value>,
) -> Reply {
    match op {
        Op::Get => handleGet(control, caller, headers).await,
        Op::Read => handleRead(control, caller, input).await,
        Op::Save => handleSave(control, caller, input).await,
        Op::SetEnabled => handleSetEnabled(control, caller, input).await,
        Op::Connect => a2a::handleConnect(control, caller, input).await,
        Op::Install => handleInstall(control, caller, input).await,
        Op::Uninstall => handleUninstall(control, caller, input).await,
        Op::A2aGet => a2a::handleGet(control, caller, headers).await,
        Op::A2aSave => a2a::handleSave(control, caller, headers, input).await,
    }
}

#[cfg(feature = "work")]
pub(super) fn mapTeamError(err: TeamError) -> Fail {
    TurnError::new(
        StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        err.message,
    )
    .into()
}

#[cfg(feature = "work")]
pub(super) fn requireLocal(caller: &Caller, message: &'static str) -> Result<(), Fail> {
    if !caller.localOwner {
        return Err(forbidden(message));
    }
    Ok(())
}

#[cfg(feature = "work")]
fn isValidLoopbackHost(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['/', '\\', '@', ' ', '\r', '\n']) {
        return false;
    }
    let (host, port) = if let Some(rest) = trimmed.strip_prefix("[::1]") {
        ("[::1]", rest.strip_prefix(':'))
    } else if let Some((h, p)) = trimmed.split_once(':') {
        (h, Some(p))
    } else {
        (trimmed, None)
    };
    let hostOk = host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "[::1]";
    let portOk = port.is_none_or(|p| !p.is_empty() && p.parse::<u16>().is_ok());
    hostOk && portOk
}

#[cfg(feature = "work")]
pub(super) fn a2aBaseUrl(headers: &HeaderMap) -> String {
    // 桌面本机仅认网关已核验的回环 Host，忽略未核验的 x-forwarded-proto，避免展示地址被伪造。
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|h| isValidLoopbackHost(h))
        .unwrap_or("127.0.0.1");
    format!("http://{host}/a2a")
}

#[cfg(feature = "work")]
fn requireTeamNameField(input: &Map<String, Value>) -> Result<String, Fail> {
    let raw = text(input, "name", 1, 96)?;
    if !validTeamName(raw) {
        return Err(invalidField("name"));
    }
    Ok(raw.to_owned())
}

#[cfg(feature = "work")]
async fn handleGet(control: &Control, caller: &Caller, headers: &HeaderMap) -> Reply {
    let data = control.data.clone();
    let settings = control.settings.clone();
    let vaultProfile = control.vaultProfile().to_owned();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let base = a2aBaseUrl(headers);
    let canManage = caller.localOwner;
    let agents = tokio::task::spawn_blocking(move || {
        a2a::migrateLegacyRemoteTokens(&settings, &vaultProfile);
        teams::listTeams(
            &data,
            &settings,
            bundleTools.as_deref(),
            &protectedRoots,
            &base,
        )
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取团队列表失败"))?
    .map_err(mapTeamError)?;
    Ok((json!({ "agents": agents, "canManage": canManage }), "成功"))
}

#[cfg(feature = "work")]
async fn handleRead(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    let name = requireTeamNameField(input)?;
    requireLocal(caller, "请在桌面端或服务器本机读取团队文件")?;
    let data = control.data.clone();
    let result = tokio::task::spawn_blocking(move || teams::readEditableTeam(&data, &name))
        .await
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取团队文件失败"))?
        .map_err(mapTeamError)?;
    Ok((result, "成功"))
}

#[cfg(feature = "work")]
async fn handleSave(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "path", "content"])?;
    let name = requireTeamNameField(input)?;
    let path = text(input, "path", 1, 1024)?.to_owned();
    let Some(content) = input.get("content").and_then(Value::as_str).map(str::to_owned) else {
        return Err(invalidField("content"));
    };
    requireLocal(caller, "请在桌面端或服务器本机编辑团队文件")?;
    let data = control.data.clone();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let agentOperation = caller.agentOperation;
    tokio::task::spawn_blocking(move || {
        teams::saveTeamFile(
            &data,
            bundleTools.as_deref(),
            &protectedRoots,
            &name,
            &path,
            &content,
            agentOperation,
        )
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存团队文件失败"))?
    .map_err(mapTeamError)?;
    Ok((Value::Null, "已保存"))
}

#[cfg(feature = "work")]
async fn handleSetEnabled(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name", "enabled"])?;
    let name = requireTeamNameField(input)?;
    let Some(enabled) = input.get("enabled").and_then(Value::as_bool) else {
        return Err(invalidField("enabled"));
    };
    requireLocal(caller, "请在桌面端或服务器本机管理团队")?;
    let data = control.data.clone();
    let settings = control.settings.clone();
    let teamName = name.clone();
    tokio::task::spawn_blocking(move || teams::setTeamEnabled(&data, &settings, &teamName, enabled))
        .await
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "更新团队状态失败"))?
        .map_err(mapTeamError)?;
    Ok((json!({ "name": name, "enabled": enabled }), "成功"))
}

#[cfg(feature = "work")]
async fn handleUninstall(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["name"])?;
    let name = requireTeamNameField(input)?;
    requireLocal(caller, "请在桌面端或服务器本机卸载团队")?;
    let data = control.data.clone();
    let settings = control.settings.clone();
    let vaultProfile = control.vaultProfile().to_owned();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let agentOperation = caller.agentOperation;
    tokio::task::spawn_blocking(move || {
        teams::uninstallTeam(
            &data,
            &settings,
            &vaultProfile,
            bundleTools.as_deref(),
            &protectedRoots,
            &name,
            agentOperation,
        )
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "卸载团队失败"))?
    .map_err(mapTeamError)?;
    Ok((Value::Null, "团队已卸载"))
}

#[cfg(feature = "work")]
fn validAgentFileName(fileName: &str) -> bool {
    fileName.len() <= 128
        && !fileName.contains(['/', '\\'])
        && fileName.strip_suffix(".agent.zip").is_some_and(|stem| {
            let mut chars = stem.chars();
            chars.next().is_some_and(|c| c.is_ascii_lowercase())
                && chars.all(|c| c.is_ascii_alphanumeric())
        })
}

#[cfg(feature = "work")]
fn percentDecode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = raw.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[cfg(feature = "work")]
async fn handleInstall(control: &Control, caller: &Caller, input: &Map<String, Value>) -> Reply {
    strictObject(input, &["fileName", "base64", "url", "force"])?;
    let fileNameInput = match input.get("fileName") {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(input, "fileName", 0, 128)?.to_owned()),
    };
    let base64Input = match input.get("base64") {
        None | Some(Value::Null) => None,
        Some(_) => Some(text(input, "base64", 1, maxBase64Len)?.to_owned()),
    };
    let urlInput = match input.get("url") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let raw = text(input, "url", 1, 4096)?;
            Url::parse(raw).map_err(|_| invalidField("url"))?;
            Some(raw.to_owned())
        }
    };
    let force = match input.get("force") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(invalidField("force")),
    };
    requireLocal(caller, "请在桌面端或服务器本机安装团队")?;

    let validPair = if urlInput.is_some() {
        base64Input.is_none()
    } else {
        fileNameInput.is_some() && base64Input.is_some()
    };
    if !validPair {
        return Err(badRequest("请选择文件或填写远端地址"));
    }

    let (fileName, bytes) = if let Some(rawUrl) = urlInput {
        let parsed = outbound::remoteAddress(&rawUrl, false)?;
        let resolvedName = match fileNameInput {
            Some(name) => name,
            None => {
                let last = parsed
                    .path_segments()
                    .and_then(|mut s| s.next_back())
                    .unwrap_or("");
                percentDecode(last)
                    .ok_or_else(|| badRequest("下载地址中的文件名编码无效，请重新生成下载链接"))?
            }
        };
        if resolvedName.is_empty() {
            return Err(badRequest(
                "下载地址缺少文件名，请使用指向文件的地址，例如 exampleTeam.agent.zip",
            ));
        }
        if resolvedName.len() > 128 || resolvedName.contains(['/', '\\']) {
            return Err(badRequest("插件文件名无效，不能包含目录路径或超过 128 字符"));
        }
        if !validAgentFileName(&resolvedName) {
            return Err(fail(
                StatusCode::BAD_REQUEST,
                format!(
                    "下载文件名“{resolvedName}”不符合 agent 类型规范，文件名示例：exampleTeam.agent.zip；改名后请重新生成下载链接"
                ),
            ));
        }
        let (_, downloaded) = skills::downloadRemotePackage(&rawUrl, "团队").await?;
        (resolvedName, downloaded)
    } else {
        let rawB64 = base64Input.expect("checked");
        let decoded = STANDARD.decode(&rawB64).map_err(|_| invalidField("base64"))?;
        (fileNameInput.expect("checked"), decoded)
    };

    let data = control.data.clone();
    let settings = control.settings.clone();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let agentOperation = caller.agentOperation;
    let result = tokio::task::spawn_blocking(move || {
        teams::installTeam(
            &data,
            &settings,
            bundleTools.as_deref(),
            &protectedRoots,
            &fileName,
            &bytes,
            force,
            agentOperation,
        )
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "安装团队失败"))?
    .map_err(mapTeamError)?;
    Ok((result, "团队已安装"))
}
