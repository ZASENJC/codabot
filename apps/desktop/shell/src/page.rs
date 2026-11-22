use crate::window::Navigation;
use serde::Deserialize;
use std::{
    io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

#[derive(Deserialize)]
struct Page {
    id: String,
    ready: String,
    leave: String,
    approved: Option<bool>,
    remote: bool,
}

// 頁面只能提供已載入／已保存的結果，沒有 invoke、交易編號、更新或檔案系統權限。
fn read(app: &AppHandle, prepare: Option<&str>) -> io::Result<Page> {
    let main = app
        .get_webview_window("main")
        .ok_or_else(|| io::Error::other("主視窗尚未就緒"))?;
    let port = app.state::<Navigation>().port();
    let origin = format!("http://127.0.0.1:{port}");
    let start = prepare
        .map(|token| format!("if(p.ready!=='ready'||q.get('remote')==='1')return null;void p.requestLeave('{token}');"))
        .unwrap_or_default();
    let script = format!(
        "(()=>{{const p=window.__codaDesktopPage,q=new URL(location.href).searchParams;if(location.origin!=='{origin}'||location.pathname!=='/'||q.get('desktop')!=='1'||!p)return null;{start}return {{id:p.id,ready:p.ready,leave:p.leave,approved:p.approved,remote:q.get('remote')==='1'}}}})()"
    );
    let (tx, rx) = mpsc::channel();
    main.eval_with_callback(script, move |json| {
        let _ = tx.send(json);
    })
    .map_err(io::Error::other)?;
    let json = rx
        .recv_timeout(Duration::from_secs(4))
        .map_err(io::Error::other)?;
    let page: Page = serde_json::from_str(&json).map_err(io::Error::other)?;
    let navigation = app.state::<Navigation>();
    if port == 0 || navigation.port() != port || navigation.remote() != page.remote {
        return Err(io::Error::other("主視窗已導覽"));
    }
    Ok(page)
}

pub fn startup(app: &AppHandle, failed: bool) -> io::Result<bool> {
    let page = read(app, None)?;
    match page.ready.as_str() {
        "ready" if !failed => Ok(true),
        "failed" if page.remote || failed => Ok(page.remote),
        _ => Err(io::Error::other("不是當次主頁的就緒結果")),
    }
}

pub struct Approval {
    page: String,
    token: String,
}
impl Approval {
    pub fn request(app: &AppHandle) -> io::Result<Self> {
        let token = uuid::Uuid::new_v4().to_string();
        let first = read(app, Some(&token))?;
        let approval = Self {
            page: first.id,
            token,
        };
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            match approval.status(app)? {
                Some(true) => return Ok(approval),
                Some(false) => return Err(io::Error::other("已取消更新重啟")),
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(150)),
                None => return Err(io::Error::other("等待保存工作區逾時")),
            }
        }
    }
    fn status(&self, app: &AppHandle) -> io::Result<Option<bool>> {
        let page = read(app, None)?;
        if page.id != self.page || page.leave != self.token || page.remote || page.ready != "ready"
        {
            return Err(io::Error::other("原主頁的退出批准已失效"));
        }
        Ok(page.approved)
    }
    pub fn check(&self, app: &AppHandle) -> io::Result<()> {
        if self.status(app)? != Some(true) {
            return Err(io::Error::other("退出未獲批准"));
        }
        Ok(())
    }
}
