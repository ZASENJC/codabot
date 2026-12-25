//! 原生路由共用的来源守卫。后续批次（N4-B/C/D 等）的路由先过这里，再进入各自的业务。
//!
//! 来源只取已认证入口给出的 `RequestSource` 与 `RequestContext`；请求头不能声明主人或本机。
use super::Caller;
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::http::Method;

const sharedDenied: &str = "共享连接不能访问本机管理接口";
const relayDenied: &str = "请在电脑本机上完成此操作";

// 同账号接力等同电脑本机主人，只拦必须在电脑本机完成或会切断接力本身的操作。
const relayLocalOnly: &[&str] = &[
    "/api/bot/kernelaccess",
    "/api/bot/kernelcatalog",
    "/api/bot/relay/manage",
    "/api/harness/relay/manage",
    "/mcp",
    "/a2a",
    "/api/agent/services",
    "/api/desktop",
    "/api/diagnostics",
    "/api/mobilelink",
    "/api/connection",
    "/api/devicescreen",
    "/api/remotedesktop/settings",
    "/api/harness/acp",
    "/api/harness/kernels",
    "/api/harness/remote",
    "/api/harness/git/stage",
    "/api/harness/git/unstage",
    "/api/harness/git/discard",
    "/api/harness/git/commit",
    "/api/news/pulse",
    "/api/news/sources",
    "/api/workspaces/selectdirectory",
    "/api/workspaces/files/open",
    "/api/workspaces/files/reveal",
    "/api/workspaces/files/importlocal",
    "/api/workspaces/files/library/export",
    "/api/science/zotero/collections",
    "/api/science/zotero/items",
    "/api/science/zotero/sync",
    "/api/science/figures/rerun",
    "/api/workspace/createlocal",
    "/api/workspace/openlocal",
    "/api/workspace/connectonline",
    "/api/workspace/switchorigin",
    "/api/workspace/remove",
    "/api/workspace/cf",
    "/api/workspace/agenttokens/create",
    "/api/workspace/agenttokens/revoke",
    "/api/workspace/archive",
    "/api/workspace/notion",
];
// 本地配对设备未核验账号身份，按此清单限权。
const pairedLocalOnly: &[&str] = &[
    "/api/bot/kernelaccess",
    "/api/bot/kernelcatalog",
    "/api/bot/relay",
    "/api/harness/relay",
    "/mcp",
    "/a2a",
    "/api/agent/services",
    "/api/browser",
    "/api/mcp",
    "/api/agent/goal",
    "/api/bot/group",
    "/api/desktop",
    "/api/diagnostics",
    "/api/mobilelink",
    "/api/connection",
    "/api/devicescreen",
    "/api/remotedesktop",
    "/api/harness/acp",
    "/api/harness/kernels",
    "/api/harness/remote",
    "/api/news/pulse",
    "/api/news/sources",
    "/api/settings/personalization",
    "/api/settings/memory",
    "/api/settings/systemprompt",
    "/api/singleagent",
    "/api/plugins",
    "/api/skills",
    "/api/agents/a2a",
    "/api/audiotranscription/config",
    "/api/ffmpeg/download",
    "/api/ffmpeg/cancel",
    "/api/ffmpeg/execute",
    "/api/workspaces/selectdirectory",
    "/api/workspaces/projects/save",
    "/api/workspaces/files/open",
    "/api/workspaces/files/reveal",
    "/api/workspaces/files/importlocal",
    "/api/workspaces/files/library",
    "/api/usage",
    "/api/harness/git",
    "/api/science/install",
    "/api/science/remove",
    "/api/science/projects/create",
    "/api/science/projects/remove",
    "/api/science/sessions/delete",
    "/api/science/zotero/collections",
    "/api/science/zotero/items",
    "/api/science/zotero/sync",
    "/api/science/figures/rerun",
    "/api/workspace/createlocal",
    "/api/workspace/openlocal",
    "/api/workspace/connectonline",
    "/api/workspace/switchorigin",
    "/api/workspace/remove",
    "/api/workspace/cf",
    "/api/workspace/agenttokens/create",
    "/api/workspace/agenttokens/revoke",
    "/api/workspace/archive",
    "/api/workspace/notion",
    "/api/workspace/members/update",
    "/api/workspace/invites/create",
    "/api/workspace/invites/revoke",
    "/api/workspace/kb/review",
    "/api/workspace/docs/delete",
    "/api/workspace/todos/delete",
    "/api/workspace/surveys/delete",
    "/api/workspace/docs/share",
];
const pluginPrefixes: &[&str] = &[
    "/api/agents",
    "/api/skills",
    "/api/tools",
    "/api/nodes",
    "/api/ext",
    "/api/workbench",
    "/api/harness",
];
// ACT: TS 清单里这些前缀带大写字母，与已转小写的路径比较永远不匹配；此处统一小写，等于把原本想拦的拦住。
const botConfig: &[&str] = &[
    "/api/bot/avatar",
    "/api/bot/create",
    "/api/bot/dock",
    "/api/bot/folder",
    "/api/bot/intro",
    "/api/bot/members",
    "/api/bot/memory",
    "/api/bot/persona",
    "/api/bot/remove",
    "/api/bot/removepreview",
    "/api/bot/skill",
    "/api/bot/timer",
    "/api/bot/workbenchresult",
    "/api/bot/workspace",
    "/api/bot/model",
];
const readonlyPaths: &[&str] = &[
    "/api/desktop/account/status",
    "/api/desktop/account/me",
    "/api/desktop/account/entitlement",
    "/api/desktop/account/avatar",
    "/api/mobilelink/heartbeat",
];

fn matches(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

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

/// 与 TS `normalizedPath` 等价：解码一次、反斜杠转斜杠、折叠 `.` `..` `//`、转小写、去掉末尾斜杠。
pub fn normalizedPath(path: &str) -> Option<String> {
    let decoded = percentDecode(path)?.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    Some(format!("/{}", parts.join("/")).to_lowercase())
}

fn isNewsRememberPath(path: &str) -> bool {
    path.strip_prefix("/api/news/items/")
        .and_then(|rest| rest.strip_suffix("/remember"))
        .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

/// 设备限权：配对设备与同账号接力能走哪些路径。本机来源不受限。
pub fn devicePolicy(source: &RequestSource, method: &Method, path: &str) -> Result<(), TurnError> {
    if matches!(source, RequestSource::Local) {
        return Ok(());
    }
    let denied = |message| TurnError::forbidden(message);
    let Some(path) = normalizedPath(path) else {
        return Err(denied(sharedDenied));
    };
    if method == Method::GET && readonlyPaths.contains(&path.as_str()) {
        return Ok(());
    }
    if matches!(source, RequestSource::Relay(_)) {
        return if relayLocalOnly.iter().any(|p| matches(&path, p)) || isNewsRememberPath(&path) {
            Err(denied(relayDenied))
        } else {
            Ok(())
        };
    }
    let write = !matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
        && pluginPrefixes.iter().any(|p| matches(&path, p));
    if write
        || isNewsRememberPath(&path)
        || botConfig.iter().any(|p| matches(&path, p))
        || pairedLocalOnly.iter().any(|p| matches(&path, p))
    {
        return Err(denied(sharedDenied));
    }
    Ok(())
}

/// 账号、供应商、接力控制只给本机主人的 Coda Bot 页面；同账号接力与配对设备已由各自入口核验，
/// 能走到这里说明设备限权已放行。
pub fn localClient(caller: &Caller) -> Result<(), TurnError> {
    if matches!(caller.source, RequestSource::Local) && !(caller.localOwner && caller.desktop) {
        return Err(TurnError::forbidden("仅允许本机客户端管理账号"));
    }
    Ok(())
}

/// 桌面外壳 POST 操作（对应 `lib/desktop.ts` 的 `desktopRequest`）：只允许本机客户端页面，不要求工作区头。
pub fn desktopPost(caller: &Caller) -> Result<(), TurnError> {
    if !matches!(caller.source, RequestSource::Local)
        || !(caller.appPage && caller.desktop && caller.localClient)
    {
        return Err(TurnError::forbidden("仅允许本机客户端页面发起操作。"));
    }
    Ok(())
}

/// 远程 VPS、本地资讯写操作与远控管理接口只给本机桌面客户端页面里的本机主人；不复用对非本机来源放行的 `localClient`。
#[allow(dead_code)]
pub fn strictLocalWith(caller: &Caller, message: &str) -> Result<(), TurnError> {
    let local = matches!(caller.source, RequestSource::Local)
        && caller.appPage
        && caller.desktop
        && caller.localClient
        && caller.localOwner;
    if local {
        Ok(())
    } else {
        Err(TurnError::forbidden(message))
    }
}

/// 远程 VPS 专用严格本机守卫。
#[allow(dead_code)]
pub fn strictLocal(caller: &Caller) -> Result<(), TurnError> {
    strictLocalWith(caller, "仅允许本机桌面客户端访问远程主机。")
}

/// 只核对页面来源的接口（图片、音视频标签带不了自定义头）；设备连接已凭设备凭据鉴权。
pub fn pageRequest(caller: &Caller) -> Result<(), TurnError> {
    if matches!(caller.source, RequestSource::Local) && !caller.appPage {
        return Err(TurnError::forbidden("只允许 Coda Bot 页面访问控制连接"));
    }
    Ok(())
}

/// 工作区接口只接受本应用页面（Origin/Referer 同源且带工作区头）。
pub fn appRequest(caller: &Caller) -> Result<(), TurnError> {
    if matches!(caller.source, RequestSource::Local) && !(caller.appPage && caller.workspacePage) {
        return Err(TurnError::forbidden("只允许 Coda Bot 页面访问控制连接"));
    }
    Ok(())
}
