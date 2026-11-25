use crate::{child::Backend, handoff::Handoff, layout::Layout, page};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Fault {
    message: String,
    status: u16,
    local_failure: bool,
}
impl Fault {
    pub fn local(message: &str) -> Self {
        Self {
            message: message.into(),
            status: 409,
            local_failure: true,
        }
    }
}
impl From<io::Error> for Fault {
    fn from(err: io::Error) -> Self {
        Self::local(&err.to_string())
    }
}
impl From<serde_json::Error> for Fault {
    fn from(err: serde_json::Error) -> Self {
        Self::local(&err.to_string())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Mode,
    Check,
    Download,
    Verify,
    Apply,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    version: String,
    hash: String,
    tar_sha256: String,
    update_available: bool,
    update_ready: bool,
}

pub fn helper_name() -> &'static str {
    if cfg!(windows) {
        "codaUpdate.exe"
    } else {
        "codaUpdate"
    }
}
pub fn valid_transaction(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    cmd.env_remove("CODA_UPDATE_TRANSACTION")
        .stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn output(path: &Path, args: &[&str]) -> Result<Vec<u8>, Fault> {
    let out = command(path).args(args).output()?;
    if !out.status.success() {
        let text = String::from_utf8_lossy(&out.stderr);
        return Err(serde_json::from_str(text.lines().last().unwrap_or(""))
            .unwrap_or_else(|_| Fault::local("無法執行內建更新助手")));
    }
    Ok(out.stdout)
}

pub struct Updater {
    helper: PathBuf,
    transaction: Mutex<Option<String>>,
    selected: Mutex<Option<(String, Target)>>,
    handoff: Mutex<Option<(String, Handoff)>>,
    reserved: AtomicBool,
    exit_ready: AtomicBool,
    unconfirmed: AtomicBool,
    recovering: AtomicBool,
}
impl Updater {
    pub fn new(layout: &Layout, transaction: Option<String>) -> Self {
        Self {
            unconfirmed: AtomicBool::new(transaction.is_some()),
            helper: layout.assets.join(helper_name()),
            transaction: Mutex::new(transaction),
            selected: Default::default(),
            handoff: Default::default(),
            reserved: AtomicBool::new(false),
            exit_ready: AtomicBool::new(false),
            recovering: AtomicBool::new(false),
        }
    }
    pub fn confirm(&self, ok: bool) {
        if let Some(id) = self.transaction.lock().unwrap().take() {
            if output(
                &self.helper,
                &["confirm", &id, if ok { "ready" } else { "failed" }],
            )
            .is_err()
            {
                eprintln!("啟動交易確認失敗，交由更新助手復原");
            } else if ok {
                self.unconfirmed.store(false, Ordering::SeqCst);
            }
        }
    }
    pub fn has_transaction(&self) -> bool {
        self.transaction.lock().unwrap().is_some()
    }
    pub fn guard_new_exit(&self, app: &AppHandle, code: i32) -> bool {
        // app.exit 會再次觸發 ExitRequested；只放行停服工作者確認後的那一次。
        if self.exit_ready.swap(false, Ordering::SeqCst) {
            return false;
        }
        if !self.reserved.swap(true, Ordering::SeqCst) {
            let app = app.clone();
            thread::spawn(move || app.state::<Self>().stop_before_exit(&app, code));
        }
        true
    }
    pub fn is_recovering(&self) -> bool {
        self.recovering.load(Ordering::Acquire)
    }
    fn cancel(&self, app: &AppHandle, handoff: &mut Handoff) -> bool {
        if let Err(error) = handoff.cancel() {
            self.reserved.store(true, Ordering::SeqCst);
            eprintln!("更新助手收尾失敗：{error}");
            app.dialog()
                .message("無法確認更新助手已結束，已保留目前的安裝及視窗。")
                .title("Coda Bot")
                .kind(MessageDialogKind::Error)
                .blocking_show();
            return false;
        }
        true
    }
    fn stop_before_exit(&self, app: &AppHandle, code: i32) {
        app.state::<crate::window::splash::Splash>().cancel_now(app);
        self.reserved.store(true, Ordering::SeqCst);
        loop {
            match app.state::<Backend>().stop() {
                Ok(_) => {
                    self.unconfirmed.store(false, Ordering::SeqCst);
                    self.exit_ready.store(true, Ordering::SeqCst);
                    self.reserved.store(false, Ordering::SeqCst);
                    app.exit(code);
                    return;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => continue,
                Err(error) => {
                    eprintln!("保留目前安裝：{error}");
                    app.dialog()
                        .message("無法確認桌面服務已全部退出，未更換應用程式。請先結束受管服務。")
                        .title("Coda Bot")
                        .kind(MessageDialogKind::Error)
                        .blocking_show();
                    self.reserved.store(false, Ordering::SeqCst);
                    return;
                }
            }
        }
    }
    pub fn backend_failed(&self, app: &AppHandle) {
        app.state::<crate::window::splash::Splash>().cancel_now(app);
        let mut active = self.handoff.lock().unwrap();
        if let Some((_, handoff)) = active.as_mut()
            && !self.cancel(app, handoff)
        {
            return;
        }
        active.take();
        drop(active);
        if self.is_recovering() {
            self.recovered(app, false);
        } else {
            self.stop_before_exit(app, 1);
        }
    }
    pub fn recovered(&self, app: &AppHandle, ok: bool) {
        if !self.recovering.swap(false, Ordering::SeqCst) {
            return;
        }
        if ok {
            self.reserved.store(false, Ordering::SeqCst);
        } else {
            app.dialog()
                .message("未更換應用程式，無法恢復原服務。請重新開啟 Coda Bot。")
                .title("Coda Bot")
                .kind(MessageDialogKind::Error)
                .blocking_show();
            self.stop_before_exit(app, 1);
        }
    }
    pub fn watch_rollback(app: &AppHandle) {
        let app = app.clone();
        thread::spawn(move || {
            let mut line = String::new();
            if io::stdin().lock().take(10).read_line(&mut line).is_ok() && line == "rollback\n" {
                app.state::<Self>().stop_before_exit(&app, 0);
            }
        });
    }
    fn perform(
        &self,
        app: &AppHandle,
        id: &str,
        op: Op,
        base: &str,
        sha: &str,
    ) -> Result<Value, Fault> {
        let available = !cfg!(debug_assertions) && self.helper.is_file();
        if matches!(op, Op::Mode) {
            return if available {
                Ok(serde_json::from_slice(&output(&self.helper, &["mode"])?)?)
            } else {
                Ok(json!({"manualUpdate":true,"unavailable":true}))
            };
        }
        if !available {
            return Err(Fault::local("開發版或缺少受信任的更新助手"));
        }
        let mut selected = self
            .selected
            .try_lock()
            .map_err(|_| Fault::local("更新操作正在進行"))?;
        if self.handoff.lock().unwrap().is_some() {
            return Err(Fault::local("已交接更新，請等待重新啟動"));
        }
        if matches!(op, Op::Check) {
            *selected = None;
            let target: Target = serde_json::from_slice(&output(&self.helper, &["check", base])?)?;
            let result = json!(target);
            *selected = Some((base.to_owned(), target));
            return Ok(result);
        }
        let (source, target) = selected
            .as_mut()
            .ok_or_else(|| Fault::local("請先確認更新"))?;
        if !target.update_available || source != base {
            return Err(Fault::local("更新來源或目標已改變"));
        }
        let args = |op| {
            [
                op,
                source.as_str(),
                &target.version,
                &target.hash,
                &target.tar_sha256,
            ]
        };
        match op {
            Op::Download => {
                target.update_ready = false;
                let mut child = command(&self.helper)
                    .args(args("download"))
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()?;
                let stderr = child.stderr.take().unwrap();
                let errors = thread::spawn(move || {
                    BufReader::new(stderr).lines().map_while(Result::ok).last()
                });
                let stdout = child.stdout.take().unwrap();
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if let Ok(event) = serde_json::from_str::<Value>(&line) {
                        let _ = app
                            .state::<Backend>()
                            .send(json!({"type":"progress","event":event}));
                    }
                }
                let status = child.wait()?;
                if !status.success() {
                    let error = errors.join().ok().flatten().unwrap_or_default();
                    return Err(serde_json::from_str(&error)
                        .unwrap_or_else(|_| Fault::local("更新下載失敗")));
                }
                target.update_ready = true;
            }
            Op::Verify | Op::Apply => {
                if !target.update_ready {
                    return Err(Fault::local("尚未準備更新"));
                }
                if matches!(op, Op::Verify) {
                    if target.tar_sha256 != sha {
                        return Err(Fault::local("準備的歸檔與簽名目標不同"));
                    }
                    if let Err(e) = output(&self.helper, &args("verify")) {
                        target.update_ready = false;
                        return Err(e);
                    }
                } else {
                    self.reserved.store(true, Ordering::SeqCst);
                    let armed = (|| -> Result<Handoff, Fault> {
                        let approval = page::Approval::request(app)?;
                        let armed = serde_json::from_slice(&output(&self.helper, &args("arm"))?)?;
                        Handoff::start(app, armed, approval)
                    })();
                    let handoff =
                        armed.inspect_err(|_| self.reserved.store(false, Ordering::SeqCst))?;
                    *self.handoff.lock().unwrap() = Some((id.to_owned(), handoff));
                    let app = app.clone();
                    let id = id.to_owned();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(10));
                        Updater::responded(&app, &id, false);
                    });
                }
            }
            _ => unreachable!(),
        }
        Ok(json!(target))
    }
    pub fn request(app: &AppHandle, id: String, op: Op, base: String, sha: String) {
        let app = app.clone();
        thread::spawn(move || {
            let result = app.state::<Self>().perform(&app, &id, op, &base, &sha);
            let frame = match result {
                Ok(value) => json!({"type":"reply","id":id,"value":value}),
                Err(error) => json!({"type":"reply","id":id,"error":error}),
            };
            let _ = app.state::<Backend>().send(frame);
        });
    }
    pub fn responded(app: &AppHandle, id: &str, ok: bool) {
        let state = app.state::<Self>();
        let mut active = state.handoff.lock().unwrap();
        let Some((reserved, handoff)) = active.as_mut() else {
            return;
        };
        if reserved != id {
            return;
        }
        if ok && handoff.can_exit(app).is_ok() {
            // HTTP 已 flush；Bun 必須成功收妥 scheduler、connection/MCP 及瀏覽器並退出。
            // 這一步前不送 commit：即使主程序此刻崩潰，worker 收到 EOF 也不能交換。
            let backend = app.state::<Backend>();
            let stopped = backend.stop();
            let drained = stopped.is_ok();
            let result = stopped
                .and_then(|normal| {
                    if normal {
                        handoff.can_exit(app)
                    } else {
                        Err(io::Error::other("Bun 未正常退出"))
                    }
                })
                .and_then(|_| handoff.commit())
                .and_then(|_| handoff.can_exit(app));
            if let Err(error) = result {
                if !state.cancel(app, handoff) {
                    return;
                }
                active.take();
                eprintln!("取消更新：{error}");
                drop(active);
                if !drained && backend.resume_live() {
                    // 終端群未清空時尚未關閉 Bun stdin，也未停閘道等服務；只需恢復接單。
                    let _ = backend.send(json!({"type":"handoffFailed"}));
                    state.reserved.store(false, Ordering::SeqCst);
                    return;
                }
                app.state::<crate::window::Navigation>().clear_port();
                state.recovering.store(true, Ordering::SeqCst);
                if drained
                    && Layout::load()
                        .and_then(|layout| backend.start(app, layout))
                        .is_ok()
                {
                    // 舊代和後代均已退出，但未授權換包。恢復同一安裝。
                    let pid = backend.pid();
                    let app = app.clone();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(40));
                        if app.state::<Backend>().pid() == pid {
                            app.state::<Updater>().recovered(&app, false);
                        }
                    });
                    return;
                }
                state.recovered(app, false);
                return;
            }
            // 收到 armed 後繼續持有 worker 私有 stdin，直到原 GUI 程序退出。
            reserved.clear();
            state.reserved.store(false, Ordering::SeqCst);
            drop(active);
            app.exit(0);
        } else {
            if !state.cancel(app, handoff) {
                return;
            }
            active.take();
            state.reserved.store(false, Ordering::SeqCst);
            let _ = app.state::<Backend>().send(json!({"type":"handoffFailed"}));
        }
    }
}
