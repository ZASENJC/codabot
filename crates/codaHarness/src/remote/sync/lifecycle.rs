//! 绑定生命周期：启动恢复、连接事件、创建（含首次初始化）、暂停、恢复、更新与删除（设计 §3.1、§3.2）。

use super::super::api::Event;
use super::super::connection::PoolEvent;
use super::super::remoteShell::cacheRootExpr;
use super::super::syncApi::*;
use super::super::{RemoteError, RemoteHub};
use super::cycle::{CycleOptions, runCycle};
use super::db::Db;
use super::handoff::pushPending;
use super::heads::restoreHeads;
use super::loops;
use super::model::nowMs;
use super::preflight::{defaultFilter, pathInvalid, preflightWith};
use super::remoteScan::runSh;
use super::runtime::Runtime;
use super::rules::firstInvalidRule;
use super::store::{containsDirectory, sameDirectory};
use coda_core::lease::{SyncBindingLockError, acquireSyncBindingLock};
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::Duration;
use tokio::sync::broadcast::error::RecvError;

fn bindingNotFound() -> RemoteError {
    RemoteError::notFound("BINDING_NOT_FOUND", "同步绑定不存在")
}

fn locked(holder: Option<String>) -> RemoteError {
    let who = holder.filter(|h| !h.is_empty()).unwrap_or_else(|| "另一个 Coda App".to_owned());
    RemoteError::conflict("BINDING_LOCKED", format!("该本机目录正被「{who}」的同步绑定占用"))
}

impl RemoteHub {
    pub(crate) fn runtimeFor(&self, bindingId: &str) -> Result<Arc<Runtime>, RemoteError> {
        self.sync.runtime(bindingId).ok_or_else(bindingNotFound)
    }

    /// 启动：载入全部绑定（同步完成，随后 `listBindings` 即可见），再在后台恢复与监听连接事件。
    pub(crate) fn startSync(self: &Arc<Self>) {
        let _ = self.sync.weak.set(Arc::downgrade(self));
        for binding in self.sync.store.all() {
            if let Some(rt) = self.buildRuntime(binding) {
                self.sync.runtimes.write().insert(rt.id.clone(), rt);
            }
        }
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let hub = self.clone();
        tokio::spawn(async move {
            for rt in hub.sync.all() {
                hub.resumeOnStart(&rt).await;
            }
        });
        let weak = Arc::downgrade(self);
        let mut events = self.connections.events();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(event) => {
                        let Some(hub) = weak.upgrade() else { break };
                        hub.onPoolEvent(event).await;
                    }
                    Err(RecvError::Lagged(_)) => {}
                    Err(RecvError::Closed) => break,
                }
            }
        });
        let weak = Arc::downgrade(self);
        tokio::spawn(trashSweeper(weak));
    }

    fn buildRuntime(&self, binding: SyncBinding) -> Option<Arc<Runtime>> {
        let dir = self.sync.store.bindingDir(&binding.bindingId);
        std::fs::create_dir_all(&dir).ok()?;
        let db = Arc::new(Db::open(&dir.join("state.db")).ok()?);
        let userPaused = db.metaGet("userPaused").is_some();
        let rt = Runtime::new(binding, String::new(), db, dir, self.streams.clone());
        restoreHeads(&rt);
        super::worktree::restoreKnown(&rt);
        if userPaused {
            rt.st.lock().userPaused = true;
            rt.st.lock().pause = Some(userPause("已停止同步"));
            rt.st.lock().state = SyncState::Paused;
        }
        Some(rt)
    }

    /// 启动时恢复：主人停止过的绑定保持停止（记在状态库），其余照常检测改动（检测只登记，不落盘）。
    async fn resumeOnStart(self: &Arc<Self>, rt: &Arc<Runtime>) {
        if let Ok(host) = self.hosts.get(&rt.binding().hostId).await {
            *rt.alias.lock() = host.alias;
        }
        if rt.st.lock().userPaused {
            return;
        }
        let _ = self.activate(rt).await;
    }

    async fn onPoolEvent(self: &Arc<Self>, event: PoolEvent) {
        match event {
            PoolEvent::Connected { hostId } => {
                // 重新连接后继续检测；主人停止过的与目录被占用的保持原样，等主人处理
                for rt in self.sync.forHost(&hostId) {
                    if rt.st.lock().userPaused || rt.st.lock().pause.as_ref().is_some_and(|p| p.kind == SyncPauseKind::Lock) {
                        continue;
                    }
                    let _ = self.activate(&rt).await;
                }
            }
            PoolEvent::Lost { hostId, .. } | PoolEvent::Disconnected { hostId } => {
                for rt in self.sync.forHost(&hostId) {
                    rt.abortTasks();
                    if !rt.st.lock().userPaused && !rt.isPaused() {
                        rt.setState(SyncState::Offline);
                    }
                }
            }
        }
    }

    /// 持锁并（主机已连接时）启动检测循环；主机未连接则显示离线，连上后自动继续检测。
    /// 熔断、分支切换等待主人确认的停顿保留（检测循环停顿期间跳过，答复后接着检测），只清掉停止与占用。
    pub(crate) async fn activate(self: &Arc<Self>, rt: &Arc<Runtime>) -> Result<(), RemoteError> {
        self.lockBinding(rt)?;
        let hostId = rt.binding().hostId;
        if self.connections.epoch(&hostId).is_none() {
            rt.setState(SyncState::Offline);
            return Ok(());
        }
        let waiting = rt.st.lock().pause.as_ref().is_some_and(|p| p.kind != SyncPauseKind::User && p.kind != SyncPauseKind::Lock);
        if waiting {
            rt.setState(SyncState::Paused);
        } else {
            rt.clearPause();
            rt.setState(SyncState::Idle);
        }
        loops::start(self, rt);
        Ok(())
    }

    pub(super) fn lockBinding(&self, rt: &Arc<Runtime>) -> Result<(), RemoteError> {
        if rt.lock.lock().is_some() {
            return Ok(());
        }
        match acquireSyncBindingLock(&rt.root()) {
            Ok(lock) => {
                *rt.lock.lock() = Some(lock);
                Ok(())
            }
            Err(SyncBindingLockError::Held { holder }) => {
                rt.setPause(lockPause("本机目录正被另一个 Coda App 的同步绑定占用".to_owned()));
                Err(locked(holder))
            }
            // 目录不见了或暂时访问不到（重启后外接盘未挂载、目录被移走、系统未授权）属于环境问题：
            // 停在可见的暂停卡上说明原因，用户处理后点「恢复同步」重试，不当作内部错误。
            Err(SyncBindingLockError::DirectoryMissing) => {
                let message = format!("本机目录不存在：{}。恢复该目录后点「恢复同步」，或删除这条同步绑定", rt.root().display());
                rt.setPause(lockPause(message.clone()));
                Err(RemoteError::conflict("LOCAL_MISSING", message))
            }
            Err(SyncBindingLockError::Unavailable { detail }) => {
                let message = format!("无法取得同步绑定锁（{detail}），处理后点「恢复同步」重试");
                rt.setPause(lockPause(message.clone()));
                Err(RemoteError::conflict("BINDING_LOCK_UNAVAILABLE", message))
            }
        }
    }

    // ---- 公开操作 ----

    pub(crate) async fn bindingList(&self) -> Vec<SyncStatus> {
        let mut all: Vec<SyncStatus> = self.sync.all().iter().map(|rt| rt.snapshot()).collect();
        all.sort_by_key(|s| s.binding.createdAt);
        all
    }

    pub(crate) async fn bindingStatusOf(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        Ok(self.runtimeFor(bindingId)?.snapshot())
    }

    pub(crate) async fn createBindingImpl(self: &Arc<Self>, input: SyncBindingInput) -> Result<SyncStatus, RemoteError> {
        self.createBindingWith(input, None).await
    }

    /// 建立绑定；`origin` 为工作树工程的来历（由 `worktreeProject` 传入），同时记下远端主工作树。
    pub(crate) async fn createBindingWith(self: &Arc<Self>, input: SyncBindingInput, origin: Option<SyncWorktreeOrigin>) -> Result<SyncStatus, RemoteError> {
        let host = self.hosts.get(&input.hostId).await?;
        if self.connections.epoch(&input.hostId).is_none() {
            return Err(RemoteError::conflict("NOT_CONNECTED", "主机尚未连接"));
        }
        validateInput(&input)?;
        let local = Path::new(&input.localDirectory);
        if self.sync.store.all().iter().any(|b| sameDirectory(&b.localDirectory, &input.localDirectory)) {
            return Err(RemoteError::conflict("BINDING_EXISTS", "该本机目录已有同步绑定"));
        }
        // 同步可落在工程子目录后，上下级目录各自绑定会让两条同步写同一批文件：一律拒绝嵌套。
        if let Some(other) = self.sync.store.all().into_iter().find(|b| containsDirectory(&b.localDirectory, &input.localDirectory) || containsDirectory(&input.localDirectory, &b.localDirectory)) {
            return Err(RemoteError::conflict("BINDING_EXISTS", format!("本机目录与已有同步目录「{}」互相包含，不能嵌套同步", other.localDirectory)));
        }
        let createdDir = prepareLocal(&input, local)?;
        let rollback = |lock: Option<coda_core::lease::SyncBindingLock>| {
            drop(lock);
            if createdDir {
                let _ = std::fs::remove_dir(local);
            }
        };
        let lock = match acquireSyncBindingLock(local) {
            Ok(l) => l,
            Err(SyncBindingLockError::Held { holder }) => {
                rollback(None);
                return Err(locked(holder));
            }
            Err(SyncBindingLockError::DirectoryMissing) => {
                rollback(None);
                return Err(pathInvalid("本机目录不存在"));
            }
            Err(SyncBindingLockError::Unavailable { detail }) => {
                rollback(None);
                return Err(RemoteError::conflict("BINDING_LOCK_UNAVAILABLE", format!("无法取得同步绑定锁：{detail}")));
            }
        };
        let check = self.initialChoice(&input).await;
        let initial = match check {
            Ok(v) => v,
            Err(e) => {
                rollback(Some(lock));
                return Err(e);
            }
        };
        let binding = SyncBinding {
            bindingId: uuid::Uuid::new_v4().simple().to_string(),
            hostId: input.hostId.clone(),
            remotePath: input.remotePath.trim_end_matches('/').to_owned(),
            localDirectory: local.to_string_lossy().into_owned(),
            landing: input.landing,
            filter: input.filter.clone(),
            limits: input.limits.clone().unwrap_or_default(),
            buildPresets: normalizePresets(input.buildPresets),
            createdAt: nowMs(),
            repoRoot: origin.as_ref().map(|o| o.remoteMain.clone()),
            worktreeOf: origin,
        };
        self.sync.store.put(binding.clone())?;
        let Some(rt) = self.buildRuntime(binding) else {
            rollback(Some(lock));
            return Err(RemoteError::new(500, None, "无法创建同步状态库"));
        };
        *rt.alias.lock() = host.alias;
        *rt.lock.lock() = Some(lock);
        self.sync.runtimes.write().insert(rt.id.clone(), rt.clone());
        rt.setState(SyncState::Initializing);
        let hub = self.clone();
        let runner = rt.clone();
        tokio::spawn(async move { hub.runInitial(&runner, initial).await });
        Ok(rt.snapshot())
    }

    /// 预检并确定首次初始化方向：远端是 git 工作树时默认按 git 对齐；需要三选一而未选时 `INITIAL_REQUIRED`。
    async fn initialChoice(&self, input: &SyncBindingInput) -> Result<Option<SyncInitial>, RemoteError> {
        let request = SyncPreflightRequest { hostId: input.hostId.clone(), remotePath: input.remotePath.clone(), localDirectory: input.localDirectory.clone(), landing: input.landing, filter: Some(input.filter.clone()) };
        let (result, alignable) = preflightWith(self, request, false).await?;
        if !result.remote.exists {
            return Err(RemoteError::notFound("FILE_NOT_FOUND", "远端目录不存在"));
        }
        if input.initial == Some(SyncInitial::Git) && !alignable {
            return Err(RemoteError::conflict("INITIAL_REQUIRED", "两端不能按 git 对齐（远端不是 git 工作树或本机是另一个仓库，且没有这对目录的同步记录），请选择以远端为准、以本机为准或双向合并"));
        }
        if result.needsChoice && input.initial.is_none() {
            return Err(RemoteError::conflict("INITIAL_REQUIRED", "两端都有内容且存在差异，请先选择以远端为准、以本机为准或双向合并"));
        }
        Ok(input.initial.or(alignable.then_some(SyncInitial::Git)))
    }

    /// 首次初始化：按所选方向做第一轮对账（开启同步即主人确认的一次同步），必要时推回，随后只检测改动。
    async fn runInitial(self: &Arc<Self>, rt: &Arc<Runtime>, initial: Option<SyncInitial>) {
        let result = self.initialRound(rt, initial).await;
        match result {
            Ok(()) => {
                rt.st.lock().error = None;
                rt.setState(SyncState::Idle);
                loops::start(self, rt);
            }
            Err(e) => rt.setError(e.message),
        }
    }

    async fn initialRound(self: &Arc<Self>, rt: &Arc<Runtime>, initial: Option<SyncInitial>) -> Result<(), RemoteError> {
        let _op = rt.op.lock().await;
        if initial == Some(SyncInitial::Git) {
            return self.gitInitialRound(rt).await;
        }
        rt.st.lock().prefer = match initial {
            Some(SyncInitial::Remote) => Some(SyncSide::Remote),
            Some(SyncInitial::Local) => Some(SyncSide::Local),
            _ => None,
        };
        runCycle(self, rt, CycleOptions::landing(true)).await?;
        let pushAll = matches!(initial, Some(SyncInitial::Local | SyncInitial::Merge)) || (initial.is_none() && rt.db.count("WHERE baseSha IS NULL AND pushState='added'") > 0 && rt.db.count("WHERE remoteMtime IS NOT NULL") == 0);
        if pushAll {
            pushPending(self, rt, SyncTrashReason::Initial, None).await?;
        }
        Ok(())
    }

    /// 按 git 对齐的首轮：写入判定好的基准记录后跑一轮常规对账（不推回，本机改动留在「待推回」），
    /// 本机 git 落后时再把远端提交取入本机并让 `HEAD` 跟过去。调用方须已持有 `rt.op`。
    async fn gitInitialRound(self: &Arc<Self>, rt: &Arc<Runtime>) -> Result<(), RemoteError> {
        rt.st.lock().prefer = None;
        let plan = super::gitAlign::seedInitial(self, rt).await?;
        if let Some(head) = plan.as_ref().and_then(|p| p.localHead.as_ref()) {
            // 对齐前本机检出的提交是主人自己的内容：信任门据此认出远端改回来的已知版本
            rt.db.metaSet(super::gitTrust::trustHeadKey, &head.commit);
        }
        rt.requestFull();
        runCycle(self, rt, CycleOptions::landing(true)).await?;
        if plan.is_some_and(|p| p.follow) {
            let _ = super::worktree::follow(self, rt).await;
            {
                let mut st = rt.st.lock();
                (st.remoteHead, st.localHead) = (None, None);
            }
            let hostId = rt.binding().hostId;
            super::heads::checkHeads(self, rt, &hostId, true).await?;
        }
        Ok(())
    }

    pub(crate) async fn updateBindingImpl(self: &Arc<Self>, bindingId: &str, patch: SyncBindingPatch) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        let mut binding = rt.binding();
        let filterChanged = patch.filter.is_some();
        if let Some(filter) = patch.filter {
            validateFilter(&filter)?;
            binding.filter = filter;
        }
        if let Some(limits) = patch.limits {
            binding.limits = limits;
        }
        if let Some(presets) = patch.buildPresets {
            binding.buildPresets = normalizePresets(presets);
        }
        self.sync.store.put(binding.clone())?;
        *rt.binding.lock() = binding;
        if filterChanged {
            let mut cache = rt.rules.lock();
            (cache.local, cache.remote) = (None, None);
            drop(cache);
            rt.requestFull();
        }
        rt.emit();
        Ok(rt.snapshot())
    }

    pub(crate) async fn deleteBindingImpl(&self, bindingId: &str) -> Result<(), RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        rt.abortTasks();
        let _op = rt.op.lock().await;
        self.deleteBindingLocal(&rt)?;
        *rt.lock.lock() = None;
        self.clearBindingRemote(&rt.binding()).await;
        Ok(())
    }

    /// 调用者已停后台任务并持有 rt.op。跨 App 绑定锁由调用者在删除绑定或完成归档后释放。
    pub(super) fn deleteBindingLocal(&self, rt: &Runtime) -> Result<(), RemoteError> {
        let bindingId = rt.id.as_str();
        self.runtimeFor(bindingId)?;
        self.sync.store.remove(bindingId)?;
        self.sync.forget(bindingId);
        let b = rt.binding();
        // 留存同步记录：同一对目录日后重建绑定时，首次对齐据此认出本机仍是上次从远端同步来的内容
        if let Ok(rows) = rt.db.all() {
            super::record::save(&self.sync.store.recordDir(), &b.hostId, &b.remotePath, &b.localDirectory, &rows);
        }
        let _ = std::fs::remove_dir_all(&rt.dir);
        self.streams.broadcast(Event::SyncRemoved { bindingId: bindingId.to_owned() });
        Ok(())
    }

    pub(super) async fn clearBindingRemote(&self, b: &SyncBinding) {
        let bindingId = &b.bindingId;
        if self.connections.epoch(&b.hostId).is_some() {
            let script = format!("rm -rf -- \"{cacheRootExpr}/sync/{bindingId}\" \"{cacheRootExpr}/sync/{bindingId}.marker\" \"{cacheRootExpr}/sync/{bindingId}.marker.new\"\nexit 0\n");
            let _ = runSh(self, &b.hostId, &script, None, Duration::from_secs(20)).await;
        }
    }

    pub(crate) async fn pauseBindingImpl(&self, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        let guard = rt.op.lock().await;
        rt.abortTasks();
        *rt.lock.lock() = None;
        rt.db.metaSet("userPaused", "1");
        {
            let mut st = rt.st.lock();
            st.userPaused = true;
            st.transfer = None;
        }
        rt.setPause(userPause("已停止同步"));
        drop(guard);
        Ok(rt.snapshot())
    }

    pub(crate) async fn resumeBindingImpl(self: &Arc<Self>, bindingId: &str) -> Result<SyncStatus, RemoteError> {
        let rt = self.runtimeFor(bindingId)?;
        self.lockBinding(&rt)?;
        rt.db.metaRemove("userPaused");
        {
            let mut st = rt.st.lock();
            st.userPaused = false;
            st.pause = None;
        }
        self.activate(&rt).await?;
        Ok(rt.snapshot())
    }
}

fn lockPause(message: String) -> SyncPause {
    SyncPause { kind: SyncPauseKind::Lock, message, burst: None, head: None }
}

fn userPause(message: &str) -> SyncPause {
    SyncPause { kind: SyncPauseKind::User, message: message.to_owned(), burst: None, head: None }
}

fn normalizePresets(presets: Vec<BuildPreset>) -> Vec<BuildPreset> {
    presets.into_iter().map(|mut p| {
        if p.presetId.is_empty() {
            p.presetId = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
        }
        p
    }).collect()
}

fn validateFilter(filter: &SyncFilter) -> Result<(), RemoteError> {
    for list in [&filter.rules, &filter.forceInclude, &filter.exclude] {
        if firstInvalidRule(list).is_some() {
            return Err(RemoteError::bad("过滤规则语法无效"));
        }
    }
    Ok(())
}

fn validateInput(input: &SyncBindingInput) -> Result<(), RemoteError> {
    if !input.remotePath.starts_with('/') {
        return Err(pathInvalid("远端路径必须是绝对路径"));
    }
    if !Path::new(&input.localDirectory).is_absolute() {
        return Err(pathInvalid("本机目录必须是绝对路径"));
    }
    validateFilter(&input.filter)?;
    let _ = defaultFilter;
    Ok(())
}

/// `inner` 相对 `outer` 的路径（相等为空串，分隔符统一为 `/`）；`inner` 不在 `outer` 之内返回 `None`。
pub(crate) fn relativeDirectory(outer: &str, inner: &str) -> Option<String> {
    let canon = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| Path::new(p).to_path_buf());
    let rel = canon(inner).strip_prefix(canon(outer)).ok()?.to_path_buf();
    Some(rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

/// 落点校验：独立落点要求空目录或新目录（返回是否新建）；绑定当前工作区要求目录已存在。
fn prepareLocal(input: &SyncBindingInput, local: &Path) -> Result<bool, RemoteError> {
    match input.landing {
        SyncLanding::Dedicated => {
            if local.exists() {
                let empty = local.is_dir() && std::fs::read_dir(local).map(|mut r| r.next().is_none()).unwrap_or(false);
                if !empty {
                    return Err(RemoteError::conflict("DIRECTORY_NOT_EMPTY", "独立落点要求选择空目录或新目录"));
                }
                return Ok(false);
            }
            std::fs::create_dir_all(local).map_err(|_| pathInvalid("无法创建本机目录"))?;
            Ok(true)
        }
        SyncLanding::Current => {
            if !local.is_dir() {
                return Err(pathInvalid("本机目录不存在"));
            }
            Ok(false)
        }
    }
}

/// 每小时清理各绑定的本机回收目录（保留 7 天并受配额约束）。
async fn trashSweeper(weak: Weak<RemoteHub>) {
    loop {
        {
            let Some(hub) = weak.upgrade() else { return };
            for rt in hub.sync.all() {
                let (dir, db) = (rt.dir.clone(), rt.db.clone());
                let _ = tokio::task::spawn_blocking(move || {
                    super::trash::sweepLocal(&dir);
                    super::base::BaseStore::new(&dir).sweep(&db.baseShas(), super::base::graceDefault);
                })
                .await;
            }
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

impl RemoteHub {
    /// 应用退出：停止全部同步任务并释放绑定锁。
    pub(crate) fn shutdownSync(&self) {
        for rt in self.sync.all() {
            rt.abortTasks();
            *rt.lock.lock() = None;
        }
    }

    /// 某主机上的远端命令或适配器状态刚变化：立即检查一次该主机上各绑定的远端改动（设计 §6.5 第 3 步）。
    pub(crate) fn nudgeSync(&self, hostId: &str) {
        self.sync.nudge(hostId);
    }

    /// 本机目录（含其子目录）所属绑定的待审项（信任门，纯内存，无 I/O）；目录不在任何绑定内时汇集其内部全部有待审项的子目录绑定。
    pub fn syncReviewsFor(&self, directory: &str) -> Vec<SyncReviewItem> {
        self.reviewBindingsFor(directory)
            .into_iter()
            .flat_map(|rt| rt.reviews.lock().clone())
            .collect()
    }

    /// 信任门对应的绑定列表：若目录落在某个绑定内，返回该绑定；
    /// 否则目录不在任何绑定内（同步落在工程子目录）时，返回该目录之内全部有待审项的绑定（按本机目录与编号排序）。
    pub(crate) fn reviewBindingsFor(&self, directory: &str) -> Vec<Arc<Runtime>> {
        if let Some(rt) = self.bindingFor(directory) {
            return vec![rt];
        }
        let mut list: Vec<Arc<Runtime>> = self
            .sync
            .all()
            .into_iter()
            .filter(|rt| {
                let root = rt.binding.lock().localDirectory.clone();
                containsDirectory(directory, &root) && !rt.reviews.lock().is_empty()
            })
            .collect();
        list.sort_by(|a, b| {
            let da = a.binding.lock().localDirectory.clone();
            let db = b.binding.lock().localDirectory.clone();
            da.cmp(&db).then_with(|| a.id.cmp(&b.id))
        });
        list
    }

    /// 本机目录（含其子目录）所属绑定的编号。
    pub fn bindingIdFor(&self, directory: &str) -> Option<String> {
        self.bindingFor(directory).map(|rt| rt.id.clone())
    }

    /// 本机目录相对所属绑定根目录的路径（根目录本身为空串，分隔符统一为 `/`）。
    pub(crate) fn syncRelativeDirImpl(&self, directory: &str) -> Option<String> {
        let rt = self.bindingFor(directory)?;
        let root = rt.binding.lock().localDirectory.clone();
        relativeDirectory(&root, directory)
    }

    pub(crate) fn bindingFor(&self, directory: &str) -> Option<Arc<Runtime>> {
        self.sync.all().into_iter().find(|rt| containsDirectory(&rt.binding.lock().localDirectory, directory))
    }
}
