//! 宿主能力的集合运算和安装确认凭据。与插件安装、持久化及制品读取无关。
use coda_contracts::{
    FileRoot, HostCapabilities, HostCapabilitiesBrowserItem, HostCapabilitiesFsItem,
    HostCapabilitiesFsItemAccessItem, HostCapabilitiesNetwork,
    HostCapabilitiesNetworkCredentialsItem, HostCapabilitiesProcessItem,
    HostCapabilitiesRoutesItem, HostCapabilitiesServicesItem,
};
use std::collections::{BTreeMap, HashSet};

/// 主人在安装时对能力授权的显式确认凭据。
/// 字段私有：非空能力的确认凭据只能由审批路径（`approval::CapabilityConfirmer`）在主人点击授权卡
/// 「允许这次」后经 `fromOwnerConfirmation` 签发，构建器与安装器无法自行伪造。
#[derive(Clone, Debug)]
pub struct OwnerApproval {
    approved: HostCapabilities,
    ownerConfirmed: bool,
}

impl OwnerApproval {
    /// 仅允许零能力安装（不授予任何宿主能力）。
    pub fn zeroCapabilitiesOnly() -> Self {
        Self {
            approved: HostCapabilities::default(),
            ownerConfirmed: false,
        }
    }

    /// 仅限 `approval` 模块在主人明确通过授权卡后签发。
    pub(super) fn fromOwnerConfirmation(approved: HostCapabilities) -> Self {
        Self {
            approved,
            ownerConfirmed: true,
        }
    }

    /// 核对本次要授予的能力是否已得到本凭据的覆盖：空能力始终放行，非空能力必须经主人确认且不越界。
    pub(crate) fn permits(&self, requested: &HostCapabilities) -> bool {
        if isEmptyCapabilities(requested) {
            return true;
        }
        self.ownerConfirmed && capabilitiesSubset(requested, &self.approved)
    }

    /// 是否经过主人显式确认（用于拒绝零能力凭据静默降权安装非空能力插件）。
    pub(crate) fn isConfirmed(&self) -> bool {
        self.ownerConfirmed
    }
}

pub(crate) fn isEmptyCapabilities(caps: &HostCapabilities) -> bool {
    let networkEmpty = caps.network.as_ref().is_none_or(|n| {
        n.origins.is_empty()
            && n.credentials.is_empty()
            && n.request_origin != Some(true)
            && n.websocket != Some(true)
    });
    networkEmpty
        && caps.fs.is_empty()
        && caps.browser.is_empty()
        && caps.process.is_empty()
        && caps.routes.is_empty()
        && caps.services.is_empty()
        && caps.asr != Some(true)
        && caps.events != Some(true)
        && caps.ffmpeg != Some(true)
        && caps.kv != Some(true)
        && caps.lease != Some(true)
        && caps.log != Some(true)
        && caps.random != Some(true)
        && caps.secret_store != Some(true)
        && caps.sqlite != Some(true)
}

/// 将 `HostCapabilities` 格式化为给主人展示的中文能力列表。
pub(crate) fn summarizeCapabilities(caps: &HostCapabilities) -> Vec<String> {
    let mut labels = Vec::new();
    for item in &caps.fs {
        let access: Vec<&str> = item
            .access
            .iter()
            .map(|a| match a {
                HostCapabilitiesFsItemAccessItem::Read => "read",
                HostCapabilitiesFsItemAccessItem::Write => "write",
                HostCapabilitiesFsItemAccessItem::Remove => "remove",
            })
            .collect();
        labels.push(format!("文件({}:{})", item.root, access.join("/")));
    }
    if let Some(net) = &caps.network {
        if !net.origins.is_empty() {
            let list: Vec<&str> = net.origins.iter().map(|o| o.as_str()).collect();
            labels.push(format!("网络({})", list.join(", ")));
        }
        if net.request_origin == Some(true) {
            labels.push("网络(动态来源)".to_owned());
        }
        if net.websocket == Some(true) {
            labels.push("网络(WebSocket)".to_owned());
        }
        if !net.credentials.is_empty() {
            let list: Vec<String> = net.credentials.iter().map(ToString::to_string).collect();
            labels.push(format!("网络凭据({})", list.join(", ")));
        }
    }
    if caps.kv == Some(true) {
        labels.push("键值存储(kv)".to_owned());
    }
    if caps.secret_store == Some(true) {
        labels.push("凭据库(secretStore)".to_owned());
    }
    if caps.sqlite == Some(true) {
        labels.push("SQLite 存储(sqlite)".to_owned());
    }
    if caps.lease == Some(true) {
        labels.push("工作区租约(lease)".to_owned());
    }
    if caps.ffmpeg == Some(true) {
        labels.push("音视频处理(ffmpeg)".to_owned());
    }
    if caps.asr == Some(true) {
        labels.push("语音转写(asr)".to_owned());
    }
    if !caps.browser.is_empty() {
        let list: Vec<String> = caps.browser.iter().map(ToString::to_string).collect();
        labels.push(format!("浏览器({})", list.join(", ")));
    }
    if !caps.services.is_empty() {
        let list: Vec<String> = caps.services.iter().map(ToString::to_string).collect();
        labels.push(format!("宿主服务({})", list.join(", ")));
    }
    if !caps.process.is_empty() {
        let list: Vec<String> = caps.process.iter().map(ToString::to_string).collect();
        labels.push(format!("外部程序({})", list.join(", ")));
    }
    if !caps.routes.is_empty() {
        let list: Vec<String> = caps.routes.iter().map(ToString::to_string).collect();
        labels.push(format!("本地路由({})", list.join(", ")));
    }
    if caps.log == Some(true) {
        labels.push("日志(log)".to_owned());
    }
    if caps.events == Some(true) {
        labels.push("事件(events)".to_owned());
    }
    if caps.random == Some(true) {
        labels.push("随机数(random)".to_owned());
    }
    labels
}

fn fsSubset(requested: &[HostCapabilitiesFsItem], approved: &[HostCapabilitiesFsItem]) -> bool {
    let mut allowed: BTreeMap<FileRoot, HashSet<HostCapabilitiesFsItemAccessItem>> =
        BTreeMap::new();
    for item in approved {
        allowed
            .entry(item.root)
            .or_default()
            .extend(item.access.iter().copied());
    }
    requested.iter().all(|item| {
        allowed
            .get(&item.root)
            .is_some_and(|set| item.access.iter().all(|a| set.contains(a)))
    })
}

fn networkSubset(
    requested: Option<&HostCapabilitiesNetwork>,
    approved: Option<&HostCapabilitiesNetwork>,
) -> bool {
    let Some(req) = requested else {
        return true;
    };
    let reqEmpty = req.origins.is_empty()
        && req.credentials.is_empty()
        && req.request_origin != Some(true)
        && req.websocket != Some(true);
    if reqEmpty {
        return true;
    }
    let Some(app) = approved else {
        return false;
    };
    let origins: HashSet<&str> = app.origins.iter().map(|o| o.as_str()).collect();
    let creds: HashSet<HostCapabilitiesNetworkCredentialsItem> =
        app.credentials.iter().copied().collect();
    req.origins.iter().all(|o| origins.contains(o.as_str()))
        && req.credentials.iter().all(|c| creds.contains(c))
        && (req.request_origin != Some(true) || app.request_origin == Some(true))
        && (req.websocket != Some(true) || app.websocket == Some(true))
}

fn listSubset<T: Copy + Eq + std::hash::Hash>(requested: &[T], approved: &[T]) -> bool {
    let set: HashSet<T> = approved.iter().copied().collect();
    requested.iter().all(|item| set.contains(item))
}

fn boolSubset(requested: Option<bool>, approved: Option<bool>) -> bool {
    requested != Some(true) || approved == Some(true)
}

/// 判断 `requested` 是否完全包含于 `approved`。
pub(crate) fn capabilitiesSubset(
    requested: &HostCapabilities,
    approved: &HostCapabilities,
) -> bool {
    boolSubset(requested.asr, approved.asr)
        && listSubset(&requested.browser, &approved.browser)
        && boolSubset(requested.events, approved.events)
        && boolSubset(requested.ffmpeg, approved.ffmpeg)
        && fsSubset(&requested.fs, &approved.fs)
        && boolSubset(requested.kv, approved.kv)
        && boolSubset(requested.lease, approved.lease)
        && boolSubset(requested.log, approved.log)
        && networkSubset(requested.network.as_ref(), approved.network.as_ref())
        && listSubset(&requested.process, &approved.process)
        && boolSubset(requested.random, approved.random)
        && listSubset(&requested.routes, &approved.routes)
        && boolSubset(requested.secret_store, approved.secret_store)
        && listSubset(&requested.services, &approved.services)
        && boolSubset(requested.sqlite, approved.sqlite)
}

fn intersectFs(
    declared: &[HostCapabilitiesFsItem],
    approved: &[HostCapabilitiesFsItem],
) -> Vec<HostCapabilitiesFsItem> {
    let mut grantedAccess: BTreeMap<FileRoot, HashSet<HostCapabilitiesFsItemAccessItem>> =
        BTreeMap::new();
    for item in approved {
        grantedAccess
            .entry(item.root)
            .or_default()
            .extend(item.access.iter().copied());
    }
    let mut out = Vec::new();
    for item in declared {
        let Some(allowed) = grantedAccess.get(&item.root) else {
            continue;
        };
        let access: Vec<_> = item
            .access
            .iter()
            .copied()
            .filter(|a| allowed.contains(a))
            .collect();
        if !access.is_empty() {
            out.push(HostCapabilitiesFsItem {
                root: item.root,
                access,
            });
        }
    }
    out
}

fn intersectNetwork(
    declared: Option<&HostCapabilitiesNetwork>,
    approved: Option<&HostCapabilitiesNetwork>,
) -> Option<HostCapabilitiesNetwork> {
    let (Some(d), Some(a)) = (declared, approved) else {
        return None;
    };
    let approvedOrigins: HashSet<&str> = a.origins.iter().map(|o| o.as_str()).collect();
    let origins: Vec<_> = d
        .origins
        .iter()
        .filter(|o| approvedOrigins.contains(o.as_str()))
        .cloned()
        .collect();
    let approvedCreds: HashSet<HostCapabilitiesNetworkCredentialsItem> =
        a.credentials.iter().copied().collect();
    let credentials: Vec<_> = d
        .credentials
        .iter()
        .copied()
        .filter(|c| approvedCreds.contains(c))
        .collect();
    let requestOrigin = (d.request_origin == Some(true) && a.request_origin == Some(true))
        .then_some(true);
    let websocket = (d.websocket == Some(true) && a.websocket == Some(true)).then_some(true);
    if origins.is_empty() && credentials.is_empty() && requestOrigin.is_none() && websocket.is_none()
    {
        return None;
    }
    Some(HostCapabilitiesNetwork {
        origins,
        request_origin: requestOrigin,
        websocket,
        credentials,
    })
}

fn intersectBool(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    (a == Some(true) && b == Some(true)).then_some(true)
}

fn intersectList<T: Copy + Eq + std::hash::Hash>(declared: &[T], approved: &[T]) -> Vec<T> {
    let set: HashSet<T> = approved.iter().copied().collect();
    let mut seen = HashSet::new();
    declared
        .iter()
        .copied()
        .filter(|item| set.contains(item) && seen.insert(*item))
        .collect()
}

/// 严格计算 `declared ∩ approved`，确保授予能力永远不超出插件清单申请范围。
pub(crate) fn intersectCapabilities(
    declared: &HostCapabilities,
    approved: &HostCapabilities,
) -> HostCapabilities {
    HostCapabilities {
        asr: intersectBool(declared.asr, approved.asr),
        browser: intersectList::<HostCapabilitiesBrowserItem>(&declared.browser, &approved.browser),
        events: intersectBool(declared.events, approved.events),
        ffmpeg: intersectBool(declared.ffmpeg, approved.ffmpeg),
        fs: intersectFs(&declared.fs, &approved.fs),
        kv: intersectBool(declared.kv, approved.kv),
        lease: intersectBool(declared.lease, approved.lease),
        log: intersectBool(declared.log, approved.log),
        network: intersectNetwork(declared.network.as_ref(), approved.network.as_ref()),
        process: intersectList::<HostCapabilitiesProcessItem>(&declared.process, &approved.process),
        random: intersectBool(declared.random, approved.random),
        routes: intersectList::<HostCapabilitiesRoutesItem>(&declared.routes, &approved.routes),
        secret_store: intersectBool(declared.secret_store, approved.secret_store),
        services: intersectList::<HostCapabilitiesServicesItem>(
            &declared.services,
            &approved.services,
        ),
        sqlite: intersectBool(declared.sqlite, approved.sqlite),
    }
}
