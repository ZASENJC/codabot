use crate::{child::Backend, handoff::Handoff, layout::Layout, page};
use coda_runtime::routes::{UpdateFault, UpdateProgressEvent, UpdateTarget};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

/// 普通退出的原生宿主排空总时限，超时后释放工程租约并保底退出；新版确认就绪前的退出（含回滚）
/// 与更新换包仍严格确认排空。
const EXIT_DRAIN_TIMEOUT: Duration = Duration::from_secs(12);
/// 正在更新内核时，退出时限最多顺延到这么久：略大于运行时自己的等待上限（120 秒），避免把用户的程序换到一半就强停。
const KERNEL_DRAIN_TIMEOUT: Duration = Duration::from_secs(135);
/// 排空未完成时，`app.exit` 触发后等待事件循环自然结束的宽限时间，超时则直接终止进程。
const FORCE_EXIT_GRACE: Duration = Duration::from_secs(3);

type HandoffFailedCallback = Arc<dyn Fn() + Send + Sync>;
type ProgressCallback = Arc<dyn Fn(UpdateProgressEvent) + Send + Sync>;

#[derive(Default)]
struct PerformHooks {
    on_progress: Option<ProgressCallback>,
    on_failed: Option<HandoffFailedCallback>,
}

struct ActiveHandoff {
    id: String,
    handoff: Handoff,
    on_failed: Option<HandoffFailedCallback>,
}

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
    pub fn into_route_fault(self) -> UpdateFault {
        UpdateFault {
            message: self.message,
            status: self.status,
            localFailure: self.local_failure,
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
    Check,
    Download,
    Verify,
    Apply,
}
/// 已下載並驗簽、版本高於本機且未曾在啟動時自動安裝過的構建（由更新助手離線判斷）。
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    source: String,
    version: String,
    hash: String,
    tar_sha256: String,
}
impl Staged {
    pub fn version(&self) -> &str {
        &self.version
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Target {
    version: String,
    hash: String,
    tar_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout_version: Option<u32>,
    update_available: bool,
    update_ready: bool,
}

impl From<Target> for UpdateTarget {
    fn from(value: Target) -> Self {
        Self {
            version: value.version,
            hash: value.hash,
            tarSha256: value.tar_sha256,
            updateAvailable: value.update_available,
            updateReady: value.update_ready,
        }
    }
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
    if let Some(log) = coda_core::diagnostics::updateLogPath() {
        cmd.env(coda_core::diagnostics::updateLogEnv, log);
    }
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
        tracing::warn!(
            command = args.first().copied().unwrap_or_default(),
            status = ?out.status.code(),
            "更新助手執行失敗：{}",
            text.lines().last().unwrap_or_default()
        );
        return Err(serde_json::from_str(text.lines().last().unwrap_or(""))
            .unwrap_or_else(|_| Fault::local("無法執行內建更新助手")));
    }
    Ok(out.stdout)
}

pub struct Updater {
    helper: PathBuf,
    transaction: Mutex<Option<String>>,
    selected: Mutex<Option<(String, Target)>>,
    handoff: Mutex<Option<ActiveHandoff>>,
    reserved: AtomicBool,
    exit_ready: AtomicBool,
    /// 系统退出请求正在等待停服后的答复
    #[cfg(target_os = "macos")]
    terminating: AtomicBool,
    unconfirmed: AtomicBool,
    recovering: AtomicBool,
}
/// 对系统退出请求的答复。
#[cfg(target_os = "macos")]
pub enum Terminate {
    /// 已停服，可以立即结束
    Now,
    /// 开始停服，完成后经 `window::terminate::reply` 答复
    Later,
    /// 已在退出或正在换装，由原流程结束进程
    Busy,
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
            #[cfg(target_os = "macos")]
            terminating: AtomicBool::new(false),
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
                tracing::warn!("啟動交易確認失敗，交由更新助手復原");
            } else if ok {
                self.unconfirmed.store(false, Ordering::SeqCst);
            }
        }
    }
    pub fn has_transaction(&self) -> bool {
        self.transaction.lock().unwrap().is_some()
    }
    pub fn guard_new_exit(&self, app: &AppHandle, code: i32) -> bool {
        // app.exit 會再次觸發 ExitRequested；一旦停服確認完成便不再攔截後續退出請求。
        if self.exit_ready.load(Ordering::SeqCst) {
            return false;
        }
        if !self.reserved.swap(true, Ordering::SeqCst) {
            let app = app.clone();
            thread::spawn(move || app.state::<Self>().stop_before_exit(&app, code));
        }
        true
    }
    /// macOS 系统要求退出（见 `macTerminate.rs`）。
    #[cfg(target_os = "macos")]
    pub fn guard_terminate(&self, app: &AppHandle) -> Terminate {
        if self.exit_ready.load(Ordering::SeqCst) {
            return Terminate::Now;
        }
        if self.reserved.swap(true, Ordering::SeqCst) {
            return Terminate::Busy;
        }
        self.terminating.store(true, Ordering::SeqCst);
        let app = app.clone();
        thread::spawn(move || app.state::<Self>().stop_before_exit(&app, 0));
        Terminate::Later
    }
    /// 有等待答复的系统退出请求时答复它。
    #[cfg(target_os = "macos")]
    fn answer_terminate(&self, app: &AppHandle, ok: bool) -> bool {
        let waiting = self.terminating.swap(false, Ordering::SeqCst);
        if waiting {
            crate::window::terminate::reply(app, ok);
        }
        waiting
    }
    pub fn is_recovering(&self) -> bool {
        self.recovering.load(Ordering::Acquire)
    }
    fn cancel(&self, app: &AppHandle, handoff: &mut Handoff) -> bool {
        if let Err(error) = handoff.cancel() {
            self.reserved.store(true, Ordering::SeqCst);
            tracing::warn!("更新助手收尾失敗：{error}");
            app.dialog()
                .message("無法確認更新助手已結束，已保留目前的安裝及視窗。")
                .title(crate::native::currentAppName())
                .kind(MessageDialogKind::Error)
                .blocking_show();
            return false;
        }
        true
    }
    fn stop_before_exit(&self, app: &AppHandle, code: i32) {
        app.state::<crate::window::splash::Splash>().cancel_now(app);
        self.reserved.store(true, Ordering::SeqCst);
        let drained = if self.unconfirmed.load(Ordering::SeqCst) {
            // 新版尚未確認就緒（含助手要求回滾）：本進程一退出，助手就換回並啟動舊版。
            // 必須確認原生服務完整排空才退出，出錯時保留進程，不套普通退出的時限與保底。
            if let Err(error) = app.state::<Backend>().stop() {
                tracing::warn!("保留目前安裝：{error}");
                #[cfg(target_os = "macos")]
                self.answer_terminate(app, false);
                app.dialog()
                    .message("無法確認桌面服務已全部退出，未更換應用程式。請先結束受管服務。")
                    .title(crate::native::currentAppName())
                    .kind(MessageDialogKind::Error)
                    .blocking_show();
                self.reserved.store(false, Ordering::SeqCst);
                return;
            }
            true
        } else {
            drain_within_limit(app, code)
        };
        self.unconfirmed.store(false, Ordering::SeqCst);
        self.exit_ready.store(true, Ordering::SeqCst);
        self.reserved.store(false, Ordering::SeqCst);
        if !drained {
            // 先啟動保底計時，避免 `Leases::releaseAll()` 在失聯共享 / WSL 路徑上阻塞而延後退出。
            thread::spawn(move || {
                thread::sleep(FORCE_EXIT_GRACE);
                tracing::warn!(code, "事件循环未在宽限期内结束，直接终止进程");
                // 不刪運行標記：下次啟動照常提示上次沒有正常退出。
                coda_core::diagnostics::flushWithin(Duration::from_millis(500));
                std::process::exit(code);
            });
            let released = coda_core::lease::Leases::releaseAll();
            tracing::info!(releasedLeases = released, "超时退出已释放本进程持有的工程租约");
        }
        #[cfg(target_os = "macos")]
        if self.answer_terminate(app, true) {
            return;
        }
        app.exit(code);
    }
    pub fn recovered(&self, app: &AppHandle, ok: bool) {
        if !self.recovering.swap(false, Ordering::SeqCst) {
            return;
        }
        if ok {
            self.reserved.store(false, Ordering::SeqCst);
        } else {
            let app_name = crate::native::currentAppName();
            app.dialog()
                .message(format!("未更換應用程式，無法恢復原服務。請重新開啟 {app_name}。"))
                .title(app_name)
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
                let updater = app.state::<Self>();
                // 助手要求回滾：即使頁面恰好剛確認，也按未確認嚴格排空，本進程退出後助手才換回舊版。
                updater.unconfirmed.store(true, Ordering::SeqCst);
                updater.stop_before_exit(&app, 0);
            }
        });
    }
    pub fn mode(&self) -> (bool, bool) {
        let available = !cfg!(debug_assertions) && self.helper.is_file();
        if !available {
            return (true, true);
        }
        let Ok(bytes) = output(&self.helper, &["mode"]) else {
            return (true, true);
        };
        let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
            return (true, true);
        };
        let manual = value
            .get("manualUpdate")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let unavailable = value
            .get("unavailable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        (manual, unavailable)
    }

    /// 上次已在背景下載好更新卻未重啟就退出時，本次啟動在原生服務啟動前直接安裝。
    /// 更新後由新版啟動的這一次（帶交易標識）不再查找，避免連續換裝。
    pub fn staged(&self) -> Option<Staged> {
        if cfg!(debug_assertions) || !self.helper.is_file() || self.has_transaction() {
            return None;
        }
        let bytes = output(&self.helper, &["staged"]).ok()?;
        serde_json::from_slice::<Option<Staged>>(&bytes)
            .ok()
            .flatten()
    }

    /// 交給更新助手換裝並退出本進程；助手完成核對與解包前任何一步失敗都會取消交接並返回錯誤，
    /// 由呼叫方照常啟動。此時尚未啟動頁面與原生服務，沒有需要保存或排空的工作。
    pub fn install_staged(&self, app: &AppHandle, staged: &Staged) -> Result<(), Fault> {
        let _selected = self
            .selected
            .try_lock()
            .map_err(|_| Fault::local("更新操作正在進行"))?;
        let armed = serde_json::from_slice(&output(
            &self.helper,
            &[
                "launch",
                &staged.source,
                &staged.version,
                &staged.hash,
                &staged.tar_sha256,
            ],
        )?)?;
        let mut handoff = Handoff::start(app, armed, None)?;
        if let Err(error) = handoff.commit() {
            if let Err(cancel) = handoff.cancel() {
                // 無法確認助手已結束時不再啟動第二套服務；助手若已收到 commit，會在本進程退出後完成換裝。
                tracing::warn!("更新助手收尾失敗：{cancel}");
                let app_name = crate::native::currentAppName();
                app.dialog()
                    .message(format!("無法確認更新助手已結束，請重新開啟 {app_name}。"))
                    .title(app_name)
                    .kind(MessageDialogKind::Error)
                    .blocking_show();
                std::process::exit(1);
            }
            return Err(error.into());
        }
        // 持有助手私有 stdin 直到本進程退出：助手以 EOF 確認外殼已真正結束後才換裝。
        *self.handoff.lock().unwrap() = Some(ActiveHandoff {
            id: "launch".into(),
            handoff,
            on_failed: None,
        });
        self.unconfirmed.store(false, Ordering::SeqCst);
        self.exit_ready.store(true, Ordering::SeqCst);
        app.exit(0);
        Ok(())
    }

    pub fn check(&self, app: &AppHandle, base: &str) -> Result<UpdateTarget, UpdateFault> {
        let value = self
            .perform_with(app, "", Op::Check, base, "", PerformHooks::default())
            .map_err(Fault::into_route_fault)?;
        serde_json::from_value::<Target>(value)
            .map(Into::into)
            .map_err(|e| UpdateFault::local(e.to_string()))
    }

    pub fn download(
        &self,
        app: &AppHandle,
        base: &str,
        on_progress: ProgressCallback,
    ) -> Result<UpdateTarget, UpdateFault> {
        let hooks = PerformHooks {
            on_progress: Some(on_progress),
            on_failed: None,
        };
        let value = self
            .perform_with(app, "", Op::Download, base, "", hooks)
            .map_err(Fault::into_route_fault)?;
        serde_json::from_value::<Target>(value)
            .map(Into::into)
            .map_err(|e| UpdateFault::local(e.to_string()))
    }

    pub fn verify(
        &self,
        app: &AppHandle,
        base: &str,
        sha: &str,
    ) -> Result<UpdateTarget, UpdateFault> {
        let value = self
            .perform_with(app, "", Op::Verify, base, sha, PerformHooks::default())
            .map_err(Fault::into_route_fault)?;
        serde_json::from_value::<Target>(value)
            .map(Into::into)
            .map_err(|e| UpdateFault::local(e.to_string()))
    }

    pub fn apply(
        &self,
        app: &AppHandle,
        base: &str,
        on_failed: HandoffFailedCallback,
    ) -> Result<String, UpdateFault> {
        let id = uuid::Uuid::new_v4().to_string();
        let hooks = PerformHooks {
            on_progress: None,
            on_failed: Some(on_failed),
        };
        match self.perform_with(app, &id, Op::Apply, base, "", hooks) {
            Ok(_) => Ok(id),
            Err(fault) => Err(fault.into_route_fault()),
        }
    }

    pub fn finish_apply(app: &AppHandle, id: String, ok: bool) {
        let app = app.clone();
        thread::spawn(move || {
            if ok {
                // 等待 HTTP 200 最后一个字节落入内核缓冲后再停服，避免竞态断连。
                thread::sleep(Duration::from_millis(30));
            }
            Updater::responded(&app, &id, ok);
        });
    }

    fn perform_with(
        &self,
        app: &AppHandle,
        id: &str,
        op: Op,
        base: &str,
        sha: &str,
        hooks: PerformHooks,
    ) -> Result<Value, Fault> {
        let available = !cfg!(debug_assertions) && self.helper.is_file();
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
                    if let Ok(event) = serde_json::from_str::<Value>(&line)
                        && let Some(ref progress) = hooks.on_progress
                        && let Some(parsed) = parse_progress(&event)
                    {
                        progress(parsed);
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
                        Handoff::start(app, armed, Some(approval))
                    })();
                    let handoff =
                        armed.inspect_err(|_| self.reserved.store(false, Ordering::SeqCst))?;
                    *self.handoff.lock().unwrap() = Some(ActiveHandoff {
                        id: id.to_owned(),
                        handoff,
                        on_failed: hooks.on_failed,
                    });
                    let app = app.clone();
                    let id = id.to_owned();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(10));
                        Updater::responded(&app, &id, false);
                    });
                }
            }
            Op::Check => unreachable!(),
        }
        Ok(json!(target))
    }

    pub fn responded(app: &AppHandle, id: &str, ok: bool) {
        let state = app.state::<Self>();
        let mut active = state.handoff.lock().unwrap();
        let Some(entry) = active.as_mut() else {
            return;
        };
        if entry.id != id {
            return;
        }
        if ok && entry.handoff.can_exit(app).is_ok() {
            // HTTP 已 flush；单 Rust 宿主排空并释放所有原生资源（网关、回合、MCP、浏览器、插件、TLS/接力、租约）。
            // 这一步前不送 commit：即使主进程此刻崩溃，worker 收到 EOF 也不能交换。
            let backend = app.state::<Backend>();
            let stopped = backend.stop();
            let drained = stopped.is_ok();
            let result = stopped
                .and_then(|normal| {
                    if normal {
                        entry.handoff.can_exit(app)
                    } else {
                        Err(io::Error::other("桌面宿主未正常排空"))
                    }
                })
                .and_then(|_| entry.handoff.commit())
                .and_then(|_| entry.handoff.can_exit(app));
            if let Err(error) = result {
                if !state.cancel(app, &mut entry.handoff) {
                    return;
                }
                let failed = active.take().and_then(|item| item.on_failed);
                tracing::warn!("取消更新：{error}");
                drop(active);
                if let Some(cb) = failed {
                    cb();
                }
                app.state::<crate::window::Navigation>().clear_port();
                state.recovering.store(true, Ordering::SeqCst);
                if drained
                    && Layout::load()
                        .and_then(|layout| backend.start(app, layout))
                        .is_ok()
                {
                    // 原生资源已排空但未授权换包：重新启动同一安装并限时等待页面就绪。
                    let generation = backend.generation();
                    let app = app.clone();
                    thread::spawn(move || {
                        thread::sleep(Duration::from_secs(40));
                        if app.state::<Backend>().generation() == generation {
                            app.state::<Updater>().recovered(&app, false);
                        }
                    });
                    return;
                }
                state.recovered(app, false);
                return;
            }
            // 收到 armed 后继续持有 worker 私有 stdin，直到原 GUI 进程退出。
            entry.id.clear();
            state.unconfirmed.store(false, Ordering::SeqCst);
            state.exit_ready.store(true, Ordering::SeqCst);
            state.reserved.store(false, Ordering::SeqCst);
            drop(active);
            app.exit(0);
        } else {
            if !state.cancel(app, &mut entry.handoff) {
                return;
            }
            let failed = active.take().and_then(|item| item.on_failed);
            state.reserved.store(false, Ordering::SeqCst);
            drop(active);
            if let Some(cb) = failed {
                cb();
            }
        }
    }
}

/// 普通退出的排空：限時 [`EXIT_DRAIN_TIMEOUT`]，返回排空是否已結束（出錯也算結束）。
/// 超時或工作線程異常結束時記下卡住的步驟並返回 `false`，由呼叫方保底退出。
fn drain_within_limit(app: &AppHandle, code: i32) -> bool {
    let started = Instant::now();
    let (tx, rx) = mpsc::sync_channel(1);
    let worker_app = app.clone();
    thread::spawn(move || {
        let _ = tx.send(worker_app.state::<Backend>().stop());
    });
    let elapsed_ms = || started.elapsed().as_millis() as u64;
    let mut deadline = started + EXIT_DRAIN_TIMEOUT;
    let outcome = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left.min(Duration::from_millis(500))) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // 内核还在替换时顺延，结束后仍给后面的排空步骤留一份常规时限。
                if started.elapsed() < KERNEL_DRAIN_TIMEOUT && coda_runtime::routes::kernelJobCritical() {
                    deadline = Instant::now() + EXIT_DRAIN_TIMEOUT;
                }
                if Instant::now() >= deadline {
                    break Err(mpsc::RecvTimeoutError::Timeout);
                }
            }
            other => break other,
        }
    };
    match outcome {
        Ok(Ok(_)) => {
            tracing::info!(elapsedMs = elapsed_ms(), code, "桌面退出排空完成");
            true
        }
        Ok(Err(error)) => {
            tracing::warn!(
                elapsedMs = elapsed_ms(),
                code,
                "桌面退出排空返回错误，继续退出：{error}"
            );
            true
        }
        Err(mpsc::RecvTimeoutError::Timeout) => {
            tracing::warn!(
                step = app.state::<Backend>().currentStopStep(),
                timeoutSecs = started.elapsed().as_secs(),
                code,
                "桌面退出排空超时，尝试释放工程租约后强制退出"
            );
            false
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            tracing::warn!(
                step = app.state::<Backend>().currentStopStep(),
                elapsedMs = elapsed_ms(),
                code,
                "桌面退出排空工作线程异常结束，尝试释放工程租约后强制退出"
            );
            false
        }
    }
}

fn parse_progress(event: &Value) -> Option<UpdateProgressEvent> {
    let status = event.get("status").and_then(Value::as_str)?;
    match status {
        "download-progress" => {
            let details = event.get("details");
            let received = details
                .and_then(|d| d.get("bytesDownloaded"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let total = details
                .and_then(|d| d.get("totalBytes"))
                .and_then(Value::as_u64)
                .filter(|&n| n > 0);
            Some(UpdateProgressEvent::Downloading { received, total })
        }
        "downloading-patch" | "downloading-full-bundle" => Some(UpdateProgressEvent::Downloading {
            received: 0,
            total: None,
        }),
        "applying-patch" | "decompressing" => Some(UpdateProgressEvent::Preparing),
        _ => None,
    }
}
