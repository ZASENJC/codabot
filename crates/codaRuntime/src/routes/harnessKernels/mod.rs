//! Harness 本机内核管理路由（`/api/harness/kernels*`）：安装、更新、`dsh` 来源切换与插件管理。
//! 设计见 `docs/harnessKernelManagerDesign.md`。
//!
//! 仅限本机桌面窗口（`relayLocalOnly` + `pairedLocalOnly` + `guard::strictLocal`）。页面只能传内核、动作与插件名；
//! 程序、参数与下载地址全部由后端决定。每次安装、更新都由主人点击确认后发起，没有自动更新。

mod jobs;
pub(super) use jobs::{Manager, critical};

use super::{
    Caller, Control, Fail, Out, guard,
    harnessAcp::{acpFail, jsonBody},
};
use crate::turn::TurnError;
use axum::{
    body::Body,
    http::{Method, request::Parts},
};
use coda_harness::acp::{AcpVendorId, KernelHub};
use serde::Deserialize;
use serde_json::json;

const maxBodyBytes: usize = 16 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    List,
    Install,
    Cancel,
    Select,
    Remove,
    Restart,
    Plugins,
    PluginAction,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let path = path.strip_suffix('/').unwrap_or(path).to_ascii_lowercase();
        let rest = path.strip_prefix("/api/harness/kernels")?;
        Some(match (method.as_str(), rest) {
            ("GET", "") => Self::List,
            ("POST", "/install") => Self::Install,
            ("POST", "/cancel") => Self::Cancel,
            ("POST", "/select") => Self::Select,
            ("POST", "/remove") => Self::Remove,
            ("POST", "/restart") => Self::Restart,
            ("GET", "/plugins") => Self::Plugins,
            ("POST", "/plugins") => Self::PluginAction,
            _ => return None,
        })
    }
}

/// 安装目标。`official` 为官方安装器全新安装，`update` 按现有来源更新；后两项只用于 `dsh`：
/// `managed` 装到 Coda 目录，`existing` 把用户原有的换成受支持版本。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Target {
    Official,
    Update,
    Managed,
    Existing,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InstallRequest {
    kernel: AcpVendorId,
    target: Target,
    /// 改用国内镜像（只影响 Coda 自装的 Node.js 与 `dsh`）。
    #[serde(default)]
    mirror: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KernelRequest {
    kernel: AcpVendorId,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectRequest {
    /// Coda 自装的版本；缺省为使用原有的。
    #[serde(default)]
    version: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RemoveRequest {
    version: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum PluginVerb {
    Import,
    Update,
    Remove,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PluginRequest {
    pub action: PluginVerb,
    pub name: String,
    /// 导入来源 profile，只用于 `import`。
    #[serde(default)]
    pub profile: Option<String>,
    /// 主人已单独确认放行的安装脚本；只接受上一次任务报告被拦下的包名。
    #[serde(default)]
    pub allowBuilds: Vec<String>,
}

fn hub(control: &Control, vendor: AcpVendorId) -> KernelHub {
    control
        .kernels
        .hub(vendor, &control.data, control.model.as_ref(), &control.toolkits)
        .clone()
}

fn ok() -> Result<Out, Fail> {
    Ok(Out::Data(json!({ "ok": true })))
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    parts: &Parts,
    body: Body,
) -> Result<Out, Fail> {
    guard::strictLocalWith(caller, "请在电脑本机上管理内核")?;
    let manager = &control.kernelManager;
    let root = jobs::managedRoot(&control.data);
    match op {
        Op::List => {
            let query = parts.uri.query().unwrap_or("");
            // `check=1` 用缓存，`check=force` 重新查；不带时不联网。
            let check = query.split('&').find_map(|pair| pair.strip_prefix("check="));
            let hubs = [AcpVendorId::Codex, AcpVendorId::Agy, AcpVendorId::Dsh].map(|vendor| hub(control, vendor));
            Ok(Out::Data(manager.list(&hubs, &root, check).await))
        }
        Op::Install => {
            let req: InstallRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager
                .install(hub(control, req.kernel), root, req.kernel, req.target, req.mirror)
                .await
                .map_err(acpFail)?;
            ok()
        }
        Op::Cancel => {
            let req: KernelRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.cancel(req.kernel).map_err(acpFail)?;
            ok()
        }
        Op::Select => {
            let req: SelectRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager
                .select(&hub(control, AcpVendorId::Dsh), &root, req.version.as_deref())
                .await
                .map_err(acpFail)?;
            ok()
        }
        Op::Remove => {
            let req: RemoveRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.remove(&hub(control, AcpVendorId::Dsh), &root, &req.version).await.map_err(acpFail)?;
            ok()
        }
        Op::Restart => {
            let req: KernelRequest = jsonBody(parts, body, maxBodyBytes).await?;
            let hub = hub(control, req.kernel);
            hub.releaseIdle().await.map_err(acpFail)?;
            hub.reprobe().await;
            ok()
        }
        Op::Plugins => Ok(Out::Data(jobs::pluginList().await.map_err(|message| -> Fail {
            TurnError::bad(&message).into()
        })?)),
        Op::PluginAction => {
            let req: PluginRequest = jsonBody(parts, body, maxBodyBytes).await?;
            manager.plugin(hub(control, AcpVendorId::Dsh), root, req).await.map_err(acpFail)?;
            ok()
        }
    }
}
