use std::{io, sync::Mutex};
use tauri::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePhase {
    Idle,
    Loading { generation: u64 },
    Ready { generation: u64 },
    Failed { generation: u64 },
}

struct State {
    allow_app_origin: bool,
    port: u16,
    generation: u64,
    phase: PagePhase,
}

/// 桌面與行動端共用的 WebView 導航核准與頁面世代狀態。
/// 僅由可信宿主層呼叫 `approve_loopback`／`revoke`，不接受頁面或日誌傳入任意 URL。
pub struct NavigationPolicy {
    state: Mutex<State>,
}

impl NavigationPolicy {
    pub fn new(allow_app_origin: bool) -> Self {
        Self {
            state: Mutex::new(State {
                allow_app_origin,
                port: 0,
                generation: 0,
                phase: PagePhase::Idle,
            }),
        }
    }

    pub fn approve_loopback(&self, port: u16) -> io::Result<u64> {
        if port == 0 {
            return Err(io::Error::other("本機服務缺少有效端口"));
        }
        let mut state = self.state.lock().unwrap();
        state.generation = state.generation.wrapping_add(1);
        state.port = port;
        state.phase = PagePhase::Loading {
            generation: state.generation,
        };
        Ok(state.generation)
    }

    pub fn revoke(&self) {
        let mut state = self.state.lock().unwrap();
        state.generation = state.generation.wrapping_add(1);
        state.port = 0;
        state.phase = PagePhase::Idle;
    }

    pub fn mark_loading(&self) {
        let mut state = self.state.lock().unwrap();
        if state.port != 0 {
            state.phase = PagePhase::Loading {
                generation: state.generation,
            };
        }
    }

    pub fn mark_ready(&self, generation: u64, ok: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.port == 0 || state.generation != generation {
            return false;
        }
        state.phase = if ok {
            PagePhase::Ready { generation }
        } else {
            PagePhase::Failed { generation }
        };
        true
    }

    pub fn allows_navigation(&self, url: &Url) -> bool {
        let state = self.state.lock().unwrap();
        if !url.username().is_empty() || url.password().is_some() {
            return false;
        }
        if state.allow_app_origin && is_app_asset_url(url) {
            return true;
        }
        state.port != 0
            && url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(state.port)
    }

    pub fn is_external_openable(url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https" | "mailto")
    }

    pub fn port(&self) -> u16 {
        self.state.lock().unwrap().port
    }

    pub fn generation(&self) -> u64 {
        self.state.lock().unwrap().generation
    }

    pub fn phase(&self) -> PagePhase {
        self.state.lock().unwrap().phase
    }
}

fn is_app_asset_url(url: &Url) -> bool {
    if url.port().is_some() {
        return false;
    }
    (url.scheme() == "tauri" && url.host_str() == Some("localhost"))
        || (matches!(url.scheme(), "http" | "https") && url.host_str() == Some("tauri.localhost"))
}

pub fn loopback_url(port: u16, path_and_query: &str) -> io::Result<Url> {
    if port == 0 {
        return Err(io::Error::other("本機服務缺少有效端口"));
    }
    if !path_and_query.starts_with('/')
        || path_and_query.starts_with("//")
        || path_and_query
            .bytes()
            .any(|b| matches!(b, b'\r' | b'\n' | b'\0' | b'\\'))
    {
        return Err(io::Error::other("無效的本機導航路徑"));
    }
    let url = Url::parse(&format!("http://127.0.0.1:{port}{path_and_query}"))
        .map_err(io::Error::other)?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port() != Some(port)
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(io::Error::other("無效的本機導航目標"));
    }
    Ok(url)
}

pub fn is_desktop_main_page(source: &str, port: u16) -> bool {
    Url::parse(source).is_ok_and(|url| {
        port != 0
            && url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(port)
            && url.username().is_empty()
            && url.password().is_none()
            && url.path() == "/"
            && url.query_pairs().any(|(k, v)| k == "desktop" && v == "1")
    })
}
