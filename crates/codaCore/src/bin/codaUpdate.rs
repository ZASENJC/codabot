//! 已安裝外殼的私有更新助手。從自己的位置推導安裝根，頁面不能指定路徑或信任金鑰。
#![allow(non_snake_case)]
// stdout / stderr 是与外壳之间的 JSON 协议；运行日志另写 update.log（diagnostics::appendUpdateLog）。
#![allow(clippy::disallowed_macros)]
use coda_core::update::{
    AppTarget, Feed, Layout as ArchiveLayout, checkTree, compareVersions,
    deserializeOptionalLayout, verifyReleaseForApp,
};
use ring::{
    digest,
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use std::{
    env,
    error::Error,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, Read, Seek, Write},
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};
#[path = "codaUpdate/owner.rs"]
mod owner;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Local {
    identifier: String,
    channel: String,
    version: String,
    hash: String,
    updateTrack: Option<String>,
    #[serde(default, deserialize_with = "deserializeOptionalLayout")]
    layoutVersion: Option<u32>,
}
#[derive(Serialize, Deserialize)]
struct Proof {
    source: String,
    manifest: String,
    signature: String,
}
#[derive(Serialize)]
struct Staged {
    source: String,
    version: String,
    hash: String,
    tarSha256: String,
}
#[derive(Serialize, Deserialize)]
struct Plan {
    resources: PathBuf,
    proof: Proof,
    version: String,
    hash: String,
    sha: String,
}

struct Layout {
    resources: PathBuf,
    app: PathBuf,
    cache: PathBuf,
    local: Local,
    appTarget: AppTarget,
    layout: ArchiveLayout,
    manual: bool,
}

fn plainFile(path: &Path) -> Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err("更新檔案不是一般檔案".into());
    }
    Ok(File::open(path)?)
}
fn readJson<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let mut bytes = Vec::new();
    plainFile(path)?.take(100_001).read_to_end(&mut bytes)?;
    if bytes.len() > 100_000 {
        return Err("更新記錄過大".into());
    }
    Ok(serde_json::from_slice(&bytes)?)
}
fn writeJson(path: &Path, value: &impl Serialize, replace: bool) -> Result<()> {
    let mut f = NamedTempFile::new_in(path.parent().ok_or("缺少父目錄")?)?;
    serde_json::to_writer(f.as_file_mut(), value)?;
    f.as_file_mut().sync_all()?;
    if replace {
        f.persist(path)?;
    } else {
        f.persist_noclobber(path)?;
    }
    Ok(())
}
fn validHash(h: &str) -> bool {
    !h.is_empty() && h.len() <= 64 && h.bytes().all(|b| b.is_ascii_alphanumeric())
}
fn txId(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn helperName() -> &'static str {
    if cfg!(windows) {
        "codaUpdate.exe"
    } else {
        "codaUpdate"
    }
}
fn parent(path: &Path) -> Result<&Path> {
    path.parent().ok_or_else(|| "安裝路徑不完整".into())
}

impl Layout {
    fn installed() -> Result<Self> {
        let exe = fs::canonicalize(env::current_exe()?)?;
        let layout = Self::fromResources(parent(parent(&exe)?)?)?;
        if exe != layout.resources.join("app").join(helperName()) {
            return Err("不是從已安裝的更新助手啟動".into());
        }
        Ok(layout)
    }
    fn fromResources(resources: &Path) -> Result<Self> {
        let resources = fs::canonicalize(resources)?;
        if resources.file_name() != Some(OsStr::new("Resources")) {
            return Err("資源目錄不符".into());
        }
        let appTarget = AppTarget::current()?;
        let local: Local = readJson(&resources.join("version.json"))?;
        let layout = ArchiveLayout::parse(local.layoutVersion)?;
        if local.identifier != appTarget.identifier()
            || !matches!(local.channel.as_str(), "stable" | "canary")
            || !validHash(&local.hash)
        {
            return Err("安裝身分無效".into());
        }
        let mac = cfg!(target_os = "macos");
        let app = if mac {
            parent(parent(&resources)?)?
        } else {
            parent(&resources)?
        }
        .to_owned();
        let installRoot = parent(&app)?;
        let mut manual = false;
        let cache = if mac {
            if app.file_name() != Some(OsStr::new(appTarget.topDir("macos")))
                || !resources.ends_with("Contents/Resources")
            {
                return Err("不是有效的应用程式目錄".into());
            }
            let data = fs::canonicalize(env::var_os("HOME").ok_or("無法確認使用者家目錄")?)?
                .join("Library/Application Support")
                .join(&local.identifier);
            let modern = data.join(&local.channel);
            let roots = [
                modern.clone(),
                data.join("CodaBot"),
                data.join(if local.channel == "stable" {
                    "Coda Bot".into()
                } else {
                    format!("Coda Bot-{}", local.channel)
                }),
            ];
            let root = roots
                .iter()
                .find(|p| {
                    p.join("self-extraction")
                        .join(format!("{}.tar", local.hash))
                        .is_file()
                })
                .or_else(|| {
                    roots
                        .iter()
                        .find(|p| p.join(".electrobun-uninstall.json").is_file())
                })
                .unwrap_or(&modern);
            root.join("self-extraction")
        } else {
            if cfg!(target_os = "linux") {
                let isSystemPkg = env::var_os("FLATPAK_ID").is_some_and(|v| !v.is_empty())
                    || env::var_os("CODA_LINUX_PACKAGE_FORMAT").is_some_and(|v| !v.is_empty());
                if isSystemPkg || app.file_name() != Some(OsStr::new("app")) {
                    manual = true;
                } else {
                    let data = env::var_os("XDG_DATA_HOME")
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute() && p.parent().is_some())
                        .or_else(|| {
                            env::var_os("HOME")
                                .map(PathBuf::from)
                                .filter(|p| p.is_absolute())
                                .map(|p| p.join(".local/share"))
                        });
                    manual = match data {
                        Some(base) => {
                            fs::canonicalize(base.join(&local.identifier).join(&local.channel))
                                .ok()
                                .as_deref()
                                != Some(installRoot)
                        }
                        None => true,
                    };
                }
            } else if app.file_name() != Some(OsStr::new("app")) {
                manual = true;
            }
            installRoot.join("self-extraction")
        };
        Ok(Self {
            resources,
            app,
            cache,
            local,
            appTarget,
            layout,
            manual,
        })
    }
    fn writable(&self) -> Result<()> {
        if self.manual {
            return Err("系統套件僅支援套件管理器更新".into());
        }
        fs::create_dir_all(&self.cache)?;
        if !fs::symlink_metadata(&self.cache)?.is_dir()
            || fs::canonicalize(&self.cache)? != self.cache
        {
            return Err("更新快取不能是連結".into());
        }
        Ok(())
    }
    fn proofPath(&self, hash: &str) -> Result<PathBuf> {
        if !validHash(hash) {
            return Err("構建標識無效".into());
        }
        Ok(self.cache.join(format!("tauri-{hash}.json")))
    }
    /// 啟動時自動安裝過的構建標記；每個構建只自動嘗試一次，失敗後改由頁面提示，不在每次啟動重試。
    fn launchMarker(&self, hash: &str) -> Result<PathBuf> {
        if !validHash(hash) {
            return Err("構建標識無效".into());
        }
        Ok(self.cache.join(format!("tauri-{hash}.launch")))
    }
    /// 離線找出已下載完成、簽名有效且版本高於本機的最高構建；只讀，不雜湊歸檔（`launch` 會完整核對）。
    fn staged(&self) -> Option<Staged> {
        if self.manual {
            return None;
        }
        let mut best: Option<Staged> = None;
        for entry in fs::read_dir(&self.cache).ok()?.flatten() {
            let name = entry.file_name();
            let Some(hash) = name
                .to_str()
                .and_then(|n| n.strip_prefix("tauri-"))
                .and_then(|n| n.strip_suffix(".json"))
            else {
                continue;
            };
            if !validHash(hash)
                || hash == self.local.hash
                || self
                    .launchMarker(hash)
                    .ok()
                    .is_none_or(|p| p.try_exists().unwrap_or(true))
                || !fs::symlink_metadata(self.cache.join(format!("{hash}.tar")))
                    .is_ok_and(|m| m.is_file())
            {
                continue;
            }
            let Ok(proof) = readJson::<Proof>(&entry.path()) else {
                continue;
            };
            let Ok(target) = verifyReleaseForApp(
                proof.manifest.as_bytes(),
                proof.signature.as_bytes(),
                &self.local.channel,
                &self.local.version,
                Some(self.layout),
                &self.appTarget,
            ) else {
                continue;
            };
            // 同版本重建不在啟動時自動換裝，避免與舊歸檔來回切換；仍可由頁面手動更新。
            if target.hash() != hash
                || compareVersions(target.version(), &self.local.version)
                    != Some(std::cmp::Ordering::Greater)
                || best.as_ref().is_some_and(|b| {
                    compareVersions(&b.version, target.version()) != Some(std::cmp::Ordering::Less)
                })
            {
                continue;
            }
            best = Some(Staged {
                source: proof.source,
                version: target.version().into(),
                hash: hash.into(),
                tarSha256: target.tarSha256().into(),
            });
        }
        best
    }
    fn open(&self, p: &Plan) -> Result<File> {
        let target = verifyReleaseForApp(
            p.proof.manifest.as_bytes(),
            p.proof.signature.as_bytes(),
            &self.local.channel,
            &self.local.version,
            Some(self.layout),
            &self.appTarget,
        )?;
        if target.version() != p.version
            || target.hash() != p.hash
            || target.tarSha256() != p.sha
            || p.resources != self.resources
            || self.local.hash == p.hash
        {
            return Err("本機、簽名或已確認的目標已改變".into());
        }
        let mut f = plainFile(&self.cache.join(format!("{}.tar", p.hash)))?;
        target.verifyTar(&mut f)?;
        f.rewind()?;
        Ok(f)
    }
    fn plan(&self, source: &str, version: &str, hash: &str, sha: &str) -> Result<Plan> {
        self.writable()?;
        let proof: Proof = readJson(&self.proofPath(hash)?)?;
        if proof.source != source {
            return Err("更新來源已改變，請重新檢查".into());
        }
        Ok(Plan {
            resources: self.resources.clone(),
            proof,
            version: version.into(),
            hash: hash.into(),
            sha: sha.into(),
        })
    }
}

fn arm(layout: &Layout, plan: Plan) -> Result<()> {
    layout.open(&plan)?;
    let mut bytes = [0; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "無法產生更新交易標識")?;
    let id: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    let dir = layout.cache.join(format!("tauri-{id}"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&dir)?;
    }
    #[cfg(not(unix))]
    fs::create_dir(&dir)?;
    let result = (|| -> Result<()> {
        writeJson(&dir.join("plan.json"), &plan, false)?;
        let helper = dir.join(helperName());
        fs::copy(env::current_exe()?, &helper)?;
        println!("{}", json!({"transaction":id,"helper":helper}));
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(dir);
    }
    result
}

fn fileDigest(path: &Path) -> Result<digest::Digest> {
    let mut f = plainFile(path)?;
    let mut digest = digest::Context::new(&digest::SHA256);
    let mut buf = [0; 65536];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        digest.update(&buf[..n]);
    }
    Ok(digest.finish())
}

fn extract(archive: File, stage: &TempDir, appTarget: &AppTarget) -> Result<PathBuf> {
    let top = appTarget.topDir(env::consts::OS);
    let mut links = Vec::new();
    for entry in tar::Archive::new(archive).entries()? {
        let mut entry = entry?;
        let path = entry.path()?;
        if !path.starts_with(top)
            || path
                .components()
                .any(|p| !matches!(p, Component::Normal(_)))
        {
            return Err("歸檔路徑不在程式內".into());
        }
        let kind = entry.header().entry_type();
        if kind.is_symlink() {
            links.push(stage.path().join(&*path));
            let mut depth = path.components().count().saturating_sub(2);
            for component in entry.link_name()?.ok_or("連結無目標")?.components() {
                match component {
                    Component::Normal(_) => depth += 1,
                    Component::CurDir => (),
                    Component::ParentDir if depth > 0 => depth -= 1,
                    _ => return Err("外部歸檔連結".into()),
                }
            }
        } else if !kind.is_file() && !kind.is_dir() {
            return Err("不支援的歸檔項目".into());
        }
        if !entry.unpack_in(stage.path())? {
            return Err("歸檔項目越界".into());
        }
    }
    let app = stage.path().join(top);
    if !fs::symlink_metadata(&app)?.is_dir() {
        return Err("歸檔頂層不是程式目錄".into());
    }
    for link in links {
        if !fs::canonicalize(&link)?.starts_with(&app) {
            return Err("歸檔中的連結鏈超出程式目錄".into());
        }
    }
    Ok(app)
}

#[cfg(any(windows, target_os = "linux"))]
fn swapWithThreeRenames(current: &Path, other: &Path) -> Result<()> {
    let parked = parent(other)?.join("previous");
    if parked.try_exists()? {
        return Err("暫存中已有待復原版本，未更換程式".into());
    }
    fs::rename(current, &parked)?;
    if let Err(e) = fs::rename(other, current) {
        fs::rename(&parked, current)?;
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&parked, other) {
        fs::rename(current, other)?;
        fs::rename(&parked, current)?;
        return Err(e.into());
    }
    Ok(())
}

// 成功時兩邊都仍有完整目錄。Windows 或不支援 RENAME_EXCHANGE 的 Linux 檔案系統（如 FUSE/eCryptfs/NFSv3）：
// 先在同卷保留舊目錄，失敗就還原。
fn swap(current: &Path, other: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::{ffi::CString, os::unix::ffi::OsStrExt};
        let a = CString::new(current.as_os_str().as_bytes())?;
        let b = CString::new(other.as_os_str().as_bytes())?;
        #[cfg(target_os = "macos")]
        let result = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if result != 0 {
            let err = io::Error::last_os_error();
            #[cfg(target_os = "linux")]
            if matches!(
                err.raw_os_error(),
                Some(libc::ENOSYS | libc::EINVAL | libc::EOPNOTSUPP | libc::EXDEV)
            ) {
                return swapWithThreeRenames(current, other);
            }
            return Err(err.into());
        }
    }
    #[cfg(windows)]
    {
        swapWithThreeRenames(current, other)?;
    }
    Ok(())
}

fn launch(app: &Path, tx: Option<&str>) -> Result<std::process::Child> {
    let executable = if cfg!(target_os = "macos") {
        let new = app.join("Contents/MacOS/coda-desktop");
        if new.is_file() {
            new
        } else {
            app.join("Contents/MacOS/launcher")
        }
    } else if cfg!(windows) {
        let bridge = app.join("Resources/app/startupLauncher.exe");
        if tx.is_none() && bridge.is_file() {
            bridge
        } else {
            app.join("bin/launcher.exe")
        }
    } else {
        app.join("bin/launcher")
    };
    if !fs::canonicalize(&executable)?.starts_with(app) {
        return Err("啟動路徑不屬於已安裝程式".into());
    }
    let mut cmd = Command::new(executable);
    cmd.current_dir(if cfg!(target_os = "macos") {
        app.join("Contents/MacOS")
    } else {
        app.join("bin")
    })
    .stdin(if tx.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .env_remove("CODA_UPDATE_TRANSACTION")
    .env_remove(coda_core::diagnostics::updateLogEnv)
    .env_remove("CODA_STARTUP_PID")
    .env_remove("ELECTROBUN_LAUNCHER_PID");
    if let Some(id) = tx {
        cmd.env("CODA_UPDATE_TRANSACTION", id);
    }
    Ok(cmd.spawn()?)
}

fn worker(ownerPid: &str) -> Result<()> {
    let exe = fs::canonicalize(env::current_exe()?)?;
    let dir = parent(&exe)?;
    let id = dir
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|s| s.strip_prefix("tauri-"))
        .filter(|id| txId(id))
        .ok_or("不是本次更新助手")?;
    let plan: Plan = readJson(&dir.join("plan.json"))?;
    let layout = Layout::fromResources(&plan.resources)?;
    layout.writable()?;
    let owner = owner::Owner::open(ownerPid, &layout.app)?;
    if parent(dir)? != layout.cache
        || fileDigest(&exe)?.as_ref()
            != fileDigest(&layout.resources.join("app").join(helperName()))?.as_ref()
    {
        return Err("助手或交易不屬於目前安裝".into());
    }
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(layout.cache.join("tauriInstall.lock"))?;
    lock.try_lock().map_err(|_| "已有更新交易在執行")?;
    let stage = tempfile::Builder::new()
        .prefix("codaUpdate-")
        .tempdir_in(parent(&layout.app)?)?;
    let newApp = extract(layout.open(&plan)?, &stage, &layout.appTarget)?;
    writeJson(&dir.join("exchange.json"), &newApp, false)?;
    let sub = if cfg!(target_os = "macos") {
        "Contents/Resources"
    } else {
        "Resources"
    };
    let newInfo: Local = readJson(&newApp.join(sub).join("version.json"))?;
    if newInfo.updateTrack.as_deref() != Some("tauri")
        || newInfo.identifier != layout.local.identifier
        || newInfo.channel != layout.local.channel
        || newInfo.hash != plan.hash
        || newInfo.version != plan.version
    {
        return Err("新版程式與已確認的更新目標不符".into());
    }
    // 現行布局驗 sidecar.js 與助手；原生布局驗真實宿主、助手與靜態資源。跨布局與未知布局一律拒絕。
    let newLayout = ArchiveLayout::parse(newInfo.layoutVersion)?;
    if newLayout != layout.layout {
        return Err("新版程式的布局版本與目前安裝不相容，請手動覆蓋安裝".into());
    }
    checkTree(newLayout, env::consts::OS, &newApp)?;
    if cfg!(target_os = "macos")
        && !Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&newApp)
            .status()?
            .success()
    {
        return Err("新版 macOS 應用程式簽名無效".into());
    }
    // 只接受本機主程式持有的私有 stdin：同意後仍要等其完整退出釋放管線。取消、超時或提前斷線不動安裝。
    let (send, recv) = mpsc::sync_channel(2);
    thread::spawn(move || {
        let stdin = io::stdin();
        let mut stdin = stdin.lock();
        loop {
            let mut line = String::new();
            match (&mut stdin).take(32).read_line(&mut line) {
                Ok(n) => {
                    if send.send(line).is_err() || n == 0 {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
    println!("ready");
    io::stdout().flush()?;
    // 停服可能較久，私有管線的 EOF 就是尚未提交時的取消。
    if recv.recv()? != "commit\n" {
        return Err("已取消更新交接".into());
    }
    println!("armed");
    io::stdout().flush()?;
    if !recv.recv_timeout(Duration::from_secs(60))?.is_empty() {
        return Err("外殼未正常退出".into());
    }
    owner.wait()?;
    let stage = stage.keep(); // 從這裡開始舊版備份必須跨 panic／程序終止保留。
    // 換裝或新版確認失敗的構建不在之後的啟動時再自動重裝（頁面發起的更新同樣適用）；標記寫不成不影響復原。
    let markFailed = || {
        if let Ok(marker) = layout.launchMarker(&plan.hash) {
            let _ = writeJson(&marker, &true, false);
        }
    };
    if let Err(e) = swap(&layout.app, &newApp) {
        markFailed();
        // 第一個 rename 可能被防毒/權限擋下；只有確定原程式沒有換掉才重啟它。
        if Layout::fromResources(&layout.resources).is_ok_and(|l| l.local.hash == layout.local.hash)
        {
            launch(&layout.app, None)?;
        }
        return Err(e);
    }
    let started = dir.join("started.json");
    let mut child = launch(&layout.app, Some(id));
    let result = (|| -> Result<()> {
        let child = child.as_mut().map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if child.try_wait()?.is_some() {
                return Err("新版本在視窗就緒前退出".into());
            }
            if started.try_exists()? {
                if readJson::<bool>(&started)? {
                    return Ok(());
                }
                break;
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        Err("新版本未能確認主視窗就緒".into())
    })();
    if let Err(error) = result {
        markFailed();
        if let Ok(child) = child.as_mut()
            && child.try_wait()?.is_none()
        {
            // 由新外殼走和真正退出相同的收尾路徑；不可只殺父程序後啟第二套 sidecar。
            if let Some(mut control) = child.stdin.take() {
                let _ = control.write_all(b"rollback\n");
            }
            child.wait()?; // 保留等待者；真正退出後才復原，不另開第二個寫資料的程序。
        }
        swap(&layout.app, &newApp)?;
        launch(&layout.app, None)?;
        fs::remove_dir_all(&newApp)?;
        fs::remove_dir(&stage)?;
        return Err(error);
    }
    fs::remove_dir_all(&newApp)?;
    fs::remove_dir(&stage)?;
    Ok(())
}

fn execute() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    if let [cmd, pid] = args.as_slice()
        && cmd == "run"
    {
        return worker(pid);
    }
    let layout = Layout::installed()?;
    match args.as_slice() {
        [cmd] if cmd == "mode" => println!("{}", json!({"manualUpdate":layout.manual})),
        [cmd] if cmd == "staged" => println!("{}", json!(layout.staged())),
        [cmd, base] if cmd == "check" => {
            let feed = Feed::checkForApp(
                base,
                &layout.local.channel,
                &layout.local.version,
                Some(layout.layout),
                &layout.appTarget,
            )?;
            let release = feed.target();
            let ready = layout
                .plan(base, release.version(), release.hash(), release.tarSha256())
                .and_then(|p| layout.open(&p))
                .is_ok();
            println!(
                "{}",
                json!({"version":release.version(),"hash":release.hash(),"tarSha256":release.tarSha256(),"layoutVersion":release.layout().asU32(),"updateAvailable":release.hash()!=layout.local.hash,"updateReady":ready})
            );
        }
        [cmd, base, v, h, sha] if cmd == "download" => {
            layout.writable()?;
            let feed = Feed::checkForApp(
                base,
                &layout.local.channel,
                &layout.local.version,
                Some(layout.layout),
                &layout.appTarget,
            )?;
            let release = feed.target();
            if (release.version(), release.hash(), release.tarSha256()) != (v, h, sha)
                || layout.local.hash == *h
            {
                return Err("已確認的更新目標已改變".into());
            }
            feed.prepareWithProgress(&layout.cache, &layout.local.hash,&mut |status,received,total| {
                println!("{}",json!({"status":status,"details":{"bytesDownloaded":received,"totalBytes":total}}));
            })?;
            let (m, s) = feed.documents();
            writeJson(
                &layout.proofPath(h)?,
                &Proof {
                    source: base.clone(),
                    manifest: std::str::from_utf8(m)?.into(),
                    signature: std::str::from_utf8(s)?.into(),
                },
                true,
            )?;
        }
        [cmd, base, v, h, sha] if matches!(cmd.as_str(), "verify" | "arm" | "launch") => {
            let p = layout.plan(base, v, h, sha)?;
            match cmd.as_str() {
                "verify" => {
                    layout.open(&p)?;
                }
                "launch" => {
                    // 先留標記再交接：之後無論交接、換裝或新版確認哪一步失敗，都不會在下次啟動重試同一構建。
                    writeJson(&layout.launchMarker(h)?, &true, false)?;
                    arm(&layout, p)?;
                }
                _ => arm(&layout, p)?,
            }
        }
        [cmd, id, outcome]
            if cmd == "confirm" && txId(id) && matches!(outcome.as_str(), "ready" | "failed") =>
        {
            let dir = layout.cache.join(format!("tauri-{id}"));
            let p: Plan = readJson(&dir.join("plan.json"))?;
            if p.resources != layout.resources
                || p.version != layout.local.version
                || p.hash != layout.local.hash
            {
                return Err("就緒回報不屬於本次安裝".into());
            }
            writeJson(&dir.join("started.json"), &(outcome == "ready"), false)?;
        }
        _ => return Err("不支援的更新操作".into()),
    }
    Ok(())
}

fn main() {
    use coda_core::diagnostics::{Level, appendUpdateLog};
    let args: Vec<_> = env::args().skip(1).collect();
    let command = args.first().map(String::as_str).unwrap_or_default();
    // 只记会改动安装的操作；版本号或就绪结果之外的参数（更新源地址等）不写进日志。
    let detail = match command {
        "download" | "verify" | "arm" | "launch" | "confirm" => args.get(2).map(String::as_str),
        _ => None,
    }
    .map(|value| format!(" {value}"))
    .unwrap_or_default();
    let result = execute();
    match &result {
        Ok(()) if matches!(command, "download" | "verify" | "arm" | "launch" | "run" | "confirm") => {
            appendUpdateLog(Level::Info, &format!("{command}{detail} 完成"));
        }
        Err(err) => appendUpdateLog(Level::Error, &format!("{command}{detail} 失败：{err}")),
        _ => {}
    }
    if let Err(err) = result {
        use coda_core::update::Error;
        let (status, local) = match err.downcast_ref::<Error>() {
            Some(Error::Unavailable(_)) => (503, false),
            Some(Error::InvalidDocument(_)) => (502, false),
            Some(Error::Conflict(_)) => (409, false),
            Some(Error::Configuration(_) | Error::Io(_)) | None => (409, true),
        };
        eprintln!(
            "{}",
            json!({"message":err.to_string(),"status":status,"localFailure":local})
        );
        std::process::exit(1);
    }
}
