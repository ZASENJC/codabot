//! 开关、Bearer 与 Host/Origin 校验。设置仍由宿主写 `settings.json`，这里每次读取最新值。
//! `/mcp` 另认作用域授权令牌：远程工具包 `coda_hrt_`（设计 harnessRemoteToolkitDesign §5.3）与协作空间工具包 `coda_wst_`
//! （workWorkspaceToolkitDesign §5）。授权令牌不依赖全局 MCP 开关，同样要求回环 `Host`；授权会话只看得到授权子集内的工具。
use super::source::ToolSource;
use crate::{pageControl::PageControl, settings::SettingsStore};
use axum::http::{HeaderMap, header};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;

const defaultPort: u16 = 10588;
/// 作用域授权的认证方（远程工具包、协作空间工具包各一个，由宿主按令牌前缀装配）。
pub(crate) trait GrantAuthority: Send + Sync {
    /// 认出令牌时返回该授权的会话入口；不认识或已吊销返回 `None`。
    fn admit(&self, token: &str) -> Option<GrantAdmission>;
}

/// 一次授权令牌认证的结果。
#[derive(Clone)]
pub(crate) struct GrantAdmission {
    pub grantId: String,
    /// 授权吊销时取消：在途调用中止，该授权的 MCP 会话结束。
    pub revoked: CancellationToken,
    /// 该授权会话的工具来源（只含授权子集内的远程工具包工具）。
    pub source: Arc<dyn ToolSource>,
}

/// `/mcp` 请求的凭据身份；会话建立后每个请求必须是同一身份。
#[derive(Clone)]
pub(super) enum Identity {
    Global,
    Grant(GrantAdmission),
}

impl Identity {
    pub fn grantId(&self) -> Option<&str> {
        match self {
            Identity::Global => None,
            Identity::Grant(grant) => Some(&grant.grantId),
        }
    }
}

pub(super) struct Admit {
    pub epoch: CancellationToken,
    pub identity: Identity,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Settings {
    pub enabled: bool,
    pub token: String,
    pub port: u16,
}

impl Settings {
    pub fn usable(&self) -> bool {
        self.enabled && self.token.len() >= 32
    }
}

pub(crate) struct Access {
    data: PathBuf,
    /// 凭据代次：开关或凭证变化时取消旧代次，在途工具调用随之中止。
    epoch: Mutex<(bool, String, CancellationToken)>,
    pageControl: Option<Arc<PageControl>>,
    /// `(令牌前缀, 认证方)`；按前缀分派，前缀互不重叠。
    grants: RwLock<Vec<(&'static str, Arc<dyn GrantAuthority>)>>,
}

impl Access {
    pub fn withPageControl(data: PathBuf, pageControl: Option<Arc<PageControl>>) -> Self {
        let access = Self {
            data,
            epoch: Mutex::default(),
            pageControl,
            grants: RwLock::new(Vec::new()),
        };
        access.current();
        access
    }

    fn read(&self) -> Option<Settings> {
        let value = Value::Object(SettingsStore::open(&self.data).ok()?.read().ok()?);
        let mcp = &value["settings"]["mcp"];
        Some(Settings {
            enabled: mcp["enabled"] == Value::Bool(true),
            token: mcp["token"].as_str().unwrap_or_default().to_owned(),
            port: mcp["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port != 0)
                .unwrap_or(defaultPort),
        })
    }

    /// 读不到或内容损坏时返回 `None`：调用方拒绝本次操作，但不当作凭据变化去中止在途调用。
    pub fn current(&self) -> Option<(Settings, CancellationToken)> {
        let settings = self.read()?;
        let mut changed = false;
        let token = {
            let mut epoch = self.epoch.lock();
            if epoch.0 != settings.enabled || epoch.1 != settings.token {
                epoch.2.cancel();
                *epoch = (
                    settings.enabled,
                    settings.token.clone(),
                    CancellationToken::new(),
                );
                changed = true;
            }
            epoch.2.clone()
        };
        if changed && let Some(control) = &self.pageControl {
            control.resetAll("MCP 设置已修改，控制命令已取消");
        }
        Some((settings, token))
    }

    /// 装配一种作用域授权的认证方（同一前缀只装配一次）。
    pub(crate) fn addGrantAuthority(&self, prefix: &'static str, authority: Arc<dyn GrantAuthority>) {
        let mut grants = self.grants.write();
        if !grants.iter().any(|(p, _)| *p == prefix) {
            grants.push((prefix, authority));
        }
    }

    /// `/mcp` 入口：先认作用域授权令牌（按前缀），否则按全局令牌校验。
    pub(super) fn authorizeMcp(&self, headers: &HeaderMap, originVerified: bool) -> Option<Admit> {
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "));
        let authority = bearer.and_then(|token| {
            self.grants.read().iter().find(|(prefix, _)| token.starts_with(prefix)).map(|(_, a)| a.clone())
        });
        if let (Some(token), Some(authority)) = (bearer, authority) {
            Self::sameOrigin(headers, originVerified)?;
            let admission = authority.admit(token)?;
            return Some(Admit {
                epoch: admission.revoked.clone(),
                identity: Identity::Grant(admission),
            });
        }
        self.authorize(headers, originVerified).map(|epoch| Admit {
            epoch,
            identity: Identity::Global,
        })
    }

    /// `Host` 须为回环；带浏览器来源时须与 `Host` 一致（公开入口已核验过来源时跳过）。
    fn sameOrigin(headers: &HeaderMap, originVerified: bool) -> Option<()> {
        let read = |name| headers.get(name).and_then(|v| v.to_str().ok());
        let host = read(header::HOST)?;
        let hostname = match host.strip_prefix('[') {
            Some(rest) => &host[..rest.find(']')? + 2],
            None => host.split(':').next()?,
        };
        if !["localhost", "127.0.0.1", "[::1]"].contains(&hostname) {
            return None;
        }
        if !originVerified
            && let Some(origin) = headers.get(header::ORIGIN).filter(|v| !v.is_empty())
        {
            let url = url::Url::parse(origin.to_str().ok()?).ok()?;
            let mut authority = url.host_str()?.to_owned();
            if let Some(port) = url.port() {
                authority = format!("{authority}:{port}");
            }
            if !matches!(url.scheme(), "http" | "https") || authority != host {
                return None;
            }
        }
        Some(())
    }

    /// 通过时返回本次凭据代次。`originVerified` 表示公开回环入口已核验过浏览器来源。
    pub fn authorize(
        &self,
        headers: &HeaderMap,
        originVerified: bool,
    ) -> Option<CancellationToken> {
        let (settings, epoch) = self.current()?;
        if !settings.usable() {
            return None;
        }
        Self::sameOrigin(headers, originVerified)?;
        let expected = format!("Bearer {}", settings.token);
        let actual = headers.get(header::AUTHORIZATION)?.as_bytes();
        let same = actual.len() == expected.len()
            && actual
                .iter()
                .zip(expected.as_bytes())
                .fold(0u8, |d, (x, y)| d | (x ^ y))
                == 0;
        same.then_some(epoch)
    }
}
