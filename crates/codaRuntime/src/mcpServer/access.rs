//! 开关、Bearer 与 Host/Origin 校验。设置仍由宿主写 `settings.json`，这里每次读取最新值。
use crate::registry::control::PageControl;
use axum::http::{HeaderMap, header};
use parking_lot::Mutex;
use serde_json::Value;
use std::{path::PathBuf, sync::Arc};
use tokio_util::sync::CancellationToken;

const defaultPort: u16 = 10588;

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
}

impl Access {
    pub fn withPageControl(data: PathBuf, pageControl: Option<Arc<PageControl>>) -> Self {
        let access = Self {
            data,
            epoch: Mutex::default(),
            pageControl,
        };
        access.current();
        access
    }

    fn read(&self) -> Option<Settings> {
        let value = crate::desktop::readJson(&self.data, "settings.json").ok()?;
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

    /// 通过时返回本次凭据代次。`originVerified` 表示公开回环入口已核验过浏览器来源。
    pub fn authorize(
        &self,
        headers: &HeaderMap,
        originVerified: bool,
    ) -> Option<CancellationToken> {
        let (settings, epoch) = self.current()?;
        let read = |name| headers.get(name).and_then(|v| v.to_str().ok());
        let host = read(header::HOST)?;
        let hostname = match host.strip_prefix('[') {
            Some(rest) => &host[..rest.find(']')? + 2],
            None => host.split(':').next()?,
        };
        if !settings.usable() || !["localhost", "127.0.0.1", "[::1]"].contains(&hostname) {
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
