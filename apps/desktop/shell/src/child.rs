#![allow(non_snake_case, non_upper_case_globals)]
use crate::{group::Group, layout::Layout, native::Native, window};
use coda_core::{
    desktopAccount::{RelayAgent, proxy as accountProxy},
    lanTls::{self as lanTls, LanTlsManager},
    lease::{LeaseOutcome, Leases},
    offlineProviders::OfflineProviderProxy,
    storage::StorageError,
    storageProxy,
    supervisor::{
        policy::{
            HealthPolicy, HeartbeatOutcome, HeartbeatTracker, RestartTracker, StartupPolicy,
            SupervisorState,
        },
        runtime::{GatewayHost, GenerationResources, SidecarLeases, generateInternalAuthToken},
    },
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    mem,
    path::Path,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

const controlWriterQueueCapacity: usize = 256;
const controlLineRetainBytes: usize = 64 * 1024;

type StdinSender = tauri::async_runtime::Sender<Vec<u8>>;

fn encodeFrame<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let mut payload = serde_json::to_vec(message)?;
    payload.push(b'\n');
    Ok(payload)
}

fn writeRaw(stdin: &mut ChildStdin, payload: &[u8]) -> io::Result<()> {
    stdin.write_all(payload)?;
    stdin.flush()
}

fn cloneLayout(layout: &Layout) -> Layout {
    Layout {
        root: layout.root.clone(),
        assets: layout.assets.clone(),
        bun: layout.bun.clone(),
        install: layout.install.clone(),
    }
}

fn leaseError(id: &str, err: &StorageError) -> Value {
    json!({
        "type": "workspaceLease",
        "id": id,
        "ok": false,
        "status": err.status(),
        "code": err.code(),
    })
}

fn leaseOutcome(id: &str, outcome: LeaseOutcome) -> Value {
    match outcome {
        LeaseOutcome::Granted { expiresAt } => json!({
            "type": "workspaceLease",
            "id": id,
            "ok": true,
            "value": { "expiresAt": expiresAt },
        }),
        LeaseOutcome::Held { holderLabel } => json!({
            "type": "workspaceLease",
            "id": id,
            "ok": false,
            "status": 409,
            "code": "leaseHeld",
            "holderLabel": holderLabel,
        }),
        LeaseOutcome::Lost { holderLabel } => json!({
            "type": "workspaceLease",
            "id": id,
            "ok": false,
            "status": 409,
            "code": "leaseLost",
            "holderLabel": holderLabel,
        }),
    }
}

// 认领与释放经本代登记表，Bun 退出时只撤销本代认领的租约。
fn handleWorkspaceLease(frame: &Value, sidecar: &SidecarLeases) -> Option<Value> {
    let id = frame.get("id").and_then(Value::as_str)?;
    let op = frame.get("op").and_then(Value::as_str);
    let directory = frame.get("directory").and_then(Value::as_str);
    let (Some(op), Some(directory)) = (op, directory) else {
        return Some(leaseError(id, &StorageError::Invalid));
    };
    let path = Path::new(directory);
    let answer = match op {
        "claim" => {
            let clientId = frame.get("clientId").and_then(Value::as_str);
            let label = frame.get("label").and_then(Value::as_str);
            let force = frame.get("force").and_then(Value::as_bool);
            match (clientId, label, force) {
                (Some(clientId), Some(label), Some(force)) => {
                    match sidecar.claim(path, clientId, label, force) {
                        Ok(outcome) => leaseOutcome(id, outcome),
                        Err(err) => leaseError(id, &err),
                    }
                }
                _ => leaseError(id, &StorageError::Invalid),
            }
        }
        "renew" => match frame.get("clientId").and_then(Value::as_str) {
            Some(clientId) => match Leases::open(path, clientId) {
                Ok(lease) => leaseOutcome(id, lease.renewDetailed()),
                Err(err) => leaseError(id, &err),
            },
            None => leaseError(id, &StorageError::Invalid),
        },
        "assert" => {
            let clientId = match frame.get("clientId") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.as_str())),
                Some(_) => Err(StorageError::Invalid),
            };
            match clientId.and_then(|cid| Leases::assertWrite(path, cid)) {
                Ok(()) => json!({ "type": "workspaceLease", "id": id, "ok": true, "value": {} }),
                Err(err) => leaseError(id, &err),
            }
        }
        "release" => match frame.get("clientId").and_then(Value::as_str) {
            Some(clientId) => match sidecar.release(path, clientId) {
                Ok(()) => json!({
                    "type": "workspaceLease",
                    "id": id,
                    "ok": true,
                    "value": { "released": true },
                }),
                Err(err) => leaseError(id, &err),
            },
            None => leaseError(id, &StorageError::Invalid),
        },
        _ => leaseError(id, &StorageError::Invalid),
    };
    Some(answer)
}

struct SupervisorControl {
    state: SupervisorState,
    generationId: u64,
    layout: Option<Layout>,
    internalAuthToken: Option<String>,
    restartTracker: RestartTracker,
    heartbeat: HeartbeatTracker,
    manualStop: bool,
    updateHandoffActive: bool,
    pendingApplyId: Option<String>,
}

impl SupervisorControl {
    fn new() -> Self {
        Self {
            state: SupervisorState::Stopped,
            generationId: 0,
            layout: None,
            internalAuthToken: None,
            restartTracker: RestartTracker::withDefaults(),
            heartbeat: HeartbeatTracker::withDefaults(),
            manualStop: false,
            updateHandoffActive: false,
            pendingApplyId: None,
        }
    }
}

pub struct Backend {
    child: Mutex<Option<(Child, Group)>>,
    supervisor: Mutex<SupervisorControl>,
    input: Mutex<Option<Arc<StdinSender>>>,
    resources: Mutex<GenerationResources>,
    kernel: Mutex<Option<crate::kernel::Generation>>,
    pub(crate) toolBridge: Arc<coda_runtime::bridge::ToolBridge>,
    native: Mutex<Option<Native>>,
    gateway: Mutex<GatewayHost>,
    activePid: AtomicU32,
}

impl Backend {
    pub fn pid(&self) -> u32 {
        self.activePid.load(Ordering::Acquire)
    }

    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
            supervisor: Mutex::new(SupervisorControl::new()),
            input: Mutex::new(None),
            resources: Mutex::new(GenerationResources::default()),
            kernel: Mutex::new(None),
            toolBridge: coda_runtime::bridge::ToolBridge::new(),
            native: Mutex::default(),
            gateway: Mutex::new(GatewayHost::new()),
            activePid: AtomicU32::new(0),
        }
    }

    pub fn start(&self, app: &AppHandle, layout: Layout) -> io::Result<()> {
        {
            let mut sup = self.supervisor.lock().unwrap();
            sup.manualStop = false;
            sup.updateHandoffActive = false;
            sup.pendingApplyId = None;
            sup.restartTracker.reset();
            sup.layout = Some(cloneLayout(&layout));
        }
        let native = Native::start(
            app,
            &layout,
            self.toolBridge.clone(),
            &mut self.gateway.lock().unwrap(),
        )?;
        *self.native.lock().unwrap() = Some(native);
        if let Err(error) = self.spawnGeneration(app, &layout) {
            let updater = app.state::<crate::update::Updater>();
            if updater.has_transaction() || updater.is_recovering() {
                return Err(error);
            }
            eprintln!("桌面兼容服务无法启动：{error}");
            self.showDetached(app)?;
            let id = self.supervisor.lock().unwrap().generationId;
            self.handleRestartSpawnFailure(app, id);
        }
        Ok(())
    }

    fn showDetached(&self, app: &AppHandle) -> io::Result<()> {
        if app.state::<window::Navigation>().port() != 0 {
            return Ok(());
        }
        let port = self
            .gateway
            .lock()
            .unwrap()
            .port()
            .ok_or_else(|| io::Error::other("桌面入口未启动"))?;
        let remote = self
            .native
            .lock()
            .unwrap()
            .as_ref()
            .is_none_or(|n| *n.device.read() != coda_core::gateway::ExecutionDevice::Local);
        window::event(
            app,
            window::Event::Navigate {
                port,
                remote,
                open: "打开 Coda Bot".into(),
                quit: "退出 Coda Bot".into(),
            },
        )
        .map_err(io::Error::other)?;
        app.state::<window::splash::Splash>().finish(app);
        Ok(())
    }

    fn spawnGeneration(&self, app: &AppHandle, layout: &Layout) -> io::Result<()> {
        let mut generation = self.child.lock().unwrap();
        if generation.is_some() {
            return Err(io::Error::other("先前的桌面服務尚未退出"));
        }
        let bun = layout
            .bun
            .as_ref()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "缺少桌面兼容服务"))?;
        let rtHandle = tauri::async_runtime::handle();
        let tokioHandle = rtHandle.inner();
        let publicPort = self
            .gateway
            .lock()
            .unwrap()
            .port()
            .ok_or_else(|| io::Error::other("桌面入口未启动"))?;
        let native = self
            .native
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| io::Error::other("桌面权威未启动"))?;
        let mcpSwitched = native.mcpClients.is_some();
        let nativeLinkEnabled = native.mobileLink.is_some();
        let registrySwitched = native.nativeRegistry;
        let nativeMediaEnabled = native.nativeMedia;
        let nativeBotEnabled = native.nativeBot;
        let nativePluginsEnabled = native.plugins.is_some();
        let internalAuthToken = generateInternalAuthToken()?;
        let relayControlToken = generateInternalAuthToken()?;
        *native.relayControl.write() = Some(zeroize::Zeroizing::new(relayControlToken.clone()));
        let (roots, injectBotHome, isolatedVaultProfile) = layout.resolve_data_roots()?;
        let accountBundle = native.account.clone().map(|a| {
            let relay = if nativeLinkEnabled {
                None
            } else {
                let agent = RelayAgent::new(a.clone());
                *native.relayAgent.lock() = Some(agent.clone());
                Some(agent)
            };
            (a, relay)
        });
        let accountEnabled = accountBundle.is_some();

        let lanTlsManager = if nativeLinkEnabled {
            None
        } else {
            let lanTlsProfile = lanTls::deriveVaultProfile(&roots.data, isolatedVaultProfile)
                .map_err(|err| {
                    io::Error::other(format!("無法初始化區網 TLS 權威：{}", err.code()))
                })?;
            Some(Arc::new(LanTlsManager::new(
                roots.data.clone(),
                lanTlsProfile,
            )))
        };

        let fileQueueOwner = uuid::Uuid::new_v4().simple().to_string();
        let mountOwner = fileQueueOwner.clone();
        let mountBundle = accountBundle.clone();
        let kernel = crate::kernel::Generation::default();
        let mountKernel = kernel.clone();
        let mountLanTls = lanTlsManager.clone();
        let legacyTool = self.toolBridge.open();
        let bridge = self.toolBridge.clone();
        let id = legacyTool.id().to_owned();
        let proxy = tauri::async_runtime::block_on(OfflineProviderProxy::startWithStore(
            native.providers.clone(),
            move |proxyToken, router| {
                let router = router.merge(storageProxy::router(
                    mountOwner,
                    proxyToken.as_str().to_owned(),
                ));
                let router = if let Some(lanTlsMgr) = mountLanTls {
                    router.merge(lanTls::router(lanTlsMgr, proxyToken.clone()))
                } else {
                    router
                };
                let router = if let Some((authority, relayAgent)) = mountBundle {
                    router.merge(accountProxy::router(
                        authority,
                        relayAgent,
                        proxyToken.clone(),
                    ))
                } else {
                    router
                };
                let privateRoutes = native.privateRouter(proxyToken.clone(), bridge, id);
                let memoryRoutes = coda_runtime::desktop::memory::router(
                    native.memory.clone(),
                    proxyToken.as_str().to_owned(),
                );
                let router = match native.mcpClients.clone() {
                    Some(mcp) => router.merge(coda_runtime::mcpClient::control::router(
                        mcp,
                        proxyToken.as_str().to_owned(),
                    )),
                    None => router,
                };
                let kernelRoutes = mountKernel.router(router.clone(), proxyToken);
                router
                    .merge(privateRoutes)
                    .merge(memoryRoutes)
                    .merge(kernelRoutes)
            },
        ))
        .map_err(|err| {
            legacyTool.revoke();
            io::Error::other(format!("無法啟動桌面憑證代發代理：{}", err.code()))
        })?;

        let proxyUrl = proxy.baseUrl();
        let proxyToken = proxy.proxyToken().to_owned();
        let (accountAuthority, relayAgent) = match accountBundle {
            Some((authority, agent)) => (Some(authority), agent),
            None => (None, None),
        };
        let mut genResources = GenerationResources::new(
            proxy,
            fileQueueOwner,
            accountAuthority,
            relayAgent,
            lanTlsManager,
        );
        let sidecarLeases = genResources.sidecarLeases();

        let mut command = Command::new(bun);
        #[cfg(debug_assertions)]
        command
            .env("HOME", roots.data.join("devHome"))
            .env("USERPROFILE", roots.data.join("devHome"))
            .env(
                "CODA_SHELL_JOB",
                std::env::current_exe()?
                    .with_file_name(format!("coda-job{}", std::env::consts::EXE_SUFFIX)),
            )
            .arg("--tsconfig-override")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tsconfig.json"))
            .arg(layout.assets.join("sidecar.ts"));
        #[cfg(not(debug_assertions))]
        command.arg(layout.assets.join("sidecar.js"));
        command
            .arg(&layout.install)
            .current_dir(&layout.root)
            .env_remove("CODA_UPDATE_TRANSACTION")
            .env("CODA_RUST_MEMORY", "1")
            .env(
                coda_runtime::mcpClient::switchVariable,
                if mcpSwitched { "1" } else { "0" },
            )
            .env(
                coda_runtime::routes::mobileLink::switchVariable,
                if nativeLinkEnabled { "1" } else { "0" },
            )
            .env(
                coda_runtime::registry::switchVariable,
                if registrySwitched { "1" } else { "0" },
            )
            .env("CODA_DATA_DIR", &roots.data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if injectBotHome {
            command.env("CODA_BOT_HOME", &roots.bots);
        } else {
            command.env_remove("CODA_BOT_HOME");
        }
        let (mut child, group) = match Group::spawn(&mut command) {
            Ok(pair) => pair,
            Err(err) => {
                legacyTool.revoke();
                genResources.shutdownSidecar(tokioHandle);
                return Err(err);
            }
        };

        let pid = child.id();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut stdin = child.stdin.take().unwrap();
        let genId = {
            let mut sup = self.supervisor.lock().unwrap();
            sup.generationId = sup.generationId.wrapping_add(1).max(1);
            sup.state = SupervisorState::Starting;
            sup.internalAuthToken = Some(internalAuthToken.clone());
            sup.heartbeat.reset();
            sup.generationId
        };
        *self.resources.lock().unwrap() = genResources;
        *self.kernel.lock().unwrap() = Some(kernel);
        *generation = Some((child, group));
        self.activePid.store(pid, Ordering::Release);
        drop(generation);

        let key = uuid::Uuid::new_v4().to_string();
        // 每代 Bun 一个工具桥代标识，经 boot 私下交付；新开一代即撤销上一代的桥接项。
        let boot = json!({
            "type": "boot",
            "key": key,
            "pluginHost": 1,
            "workspaceLease": 1,
            "fileQueue": 1,
            "providerVault": 1,
            "accountVault": if accountEnabled { 1 } else { 0 },
            "relayAgent": if accountEnabled && !nativeLinkEnabled { 1 } else { 0 },
            "lanTls": if nativeLinkEnabled { 0 } else { 1 },
            "nativeLink": if nativeLinkEnabled { 1 } else { 0 },
            "nativeMedia": if nativeMediaEnabled { 1 } else { 0 },
            "nativeBot": if nativeBotEnabled { 1 } else { 0 },
            "nativePlugins": if nativePluginsEnabled { 1 } else { 0 },
            "providerProxyUrl": proxyUrl,
            "providerProxyToken": proxyToken,
            "internalAuthToken": internalAuthToken,
            "relayControlToken": relayControlToken,
            "gatewayPort": publicPort,
            "legacyTool": legacyTool.id(),
        });
        if let Err(error) = encodeFrame(&boot).and_then(|payload| writeRaw(&mut stdin, &payload)) {
            legacyTool.revoke();
            drop(stdin);
            self.cleanupDeadGeneration(pid);
            return Err(error);
        }

        let (writerTx, mut writerRx) =
            tauri::async_runtime::channel::<Vec<u8>>(controlWriterQueueCapacity);
        let input = Arc::new(writerTx);
        // 弱參照只屬於這一代 Bun，不把晚到的回覆寫入下一代，也不阻止 stop 關閉 stdin。
        let reply = Arc::downgrade(&input);
        let bridgeReply = Arc::downgrade(&input);
        let heartbeatReply = Arc::downgrade(&input);
        legacyTool.connect(Arc::downgrade(&input));
        *self.input.lock().unwrap() = Some(input);

        thread::spawn(move || {
            while let Some(payload) = writerRx.blocking_recv() {
                if let Err(error) = writeRaw(&mut stdin, &payload) {
                    if error.kind() != io::ErrorKind::BrokenPipe {
                        eprintln!("桌面子程序寫入失敗：{}", error.kind());
                    }
                    break;
                }
            }
        });

        self.spawnStartupWatchdog(app.clone(), genId);
        self.spawnHeartbeatMonitor(app.clone(), genId, heartbeatReply);

        let handle = app.clone();
        thread::spawn(move || {
            // 子程序的 stdout 也可能收到套件輸出。只有帶啟動時經私管道交付的隨機前綴才是控制幀。
            let prefix = format!("{key} ");
            let mut line = Vec::new();
            let (mut supervisor, mut outbound) = coda_host::control::Supervisor::withBridges();
            tauri::async_runtime::spawn(async move {
                while let Some(wire) = outbound.recv().await {
                    let Ok(payload) = encodeFrame(&wire) else {
                        continue;
                    };
                    let Some(sender) = bridgeReply.upgrade() else {
                        break;
                    };
                    if sender.send(payload).await.is_err() {
                        break;
                    }
                }
            });
            let result = (|| -> io::Result<()> {
                loop {
                    line.clear();
                    if line.capacity() > controlLineRetainBytes {
                        line.shrink_to(controlLineRetainBytes);
                    }
                    let count = (&mut stdout)
                        .take(coda_host::control::controlChannelMaxLineBytes as u64)
                        .read_until(b'\n', &mut line)?;
                    if count == 0 {
                        break;
                    }
                    if !line.ends_with(b"\n") {
                        stdout.skip_until(b'\n')?;
                        continue;
                    }
                    if let Some(frame) = line.strip_prefix(prefix.as_bytes()) {
                        let frame: Value = serde_json::from_slice(frame)?;
                        if frame.get("type").and_then(Value::as_str) == Some("legacyTool") {
                            legacyTool.receive(frame);
                            continue;
                        }
                        if coda_host::control::Supervisor::isBridgeFrame(&frame) {
                            let _ = supervisor.handleBridgeReply(&frame);
                            continue;
                        }
                        match frame.get("type").and_then(Value::as_str) {
                            Some("pong") => {
                                if let Some(pongId) = frame.get("id").and_then(Value::as_u64) {
                                    handle.state::<Backend>().recordPong(genId, pongId);
                                }
                                continue;
                            }
                            Some("pluginHost") => {
                                let answer =
                                    tauri::async_runtime::block_on(supervisor.handle(&frame));
                                if let Some(sender) = reply.upgrade() {
                                    let payload = encodeFrame(&answer)?;
                                    if sender.blocking_send(payload).is_err() {
                                        break;
                                    }
                                }
                                continue;
                            }
                            Some("workspaceLease") => {
                                if let Some(answer) = handleWorkspaceLease(&frame, &sidecarLeases)
                                    && let Some(sender) = reply.upgrade()
                                {
                                    let payload = encodeFrame(&answer)?;
                                    if sender.blocking_send(payload).is_err() {
                                        break;
                                    }
                                }
                                continue;
                            }
                            Some("clipboard") => {
                                if let Some(answer) = crate::clipboard::handle(&frame)
                                    && let Some(sender) = reply.upgrade()
                                {
                                    let payload = encodeFrame(&answer)?;
                                    if sender.blocking_send(payload).is_err() {
                                        break;
                                    }
                                }
                                continue;
                            }
                            _ => {}
                        }
                        let mut event: window::Event = serde_json::from_value(frame)?;
                        match &mut event {
                            window::Event::Navigate { port, remote, .. } if *port != 0 => {
                                let publicPort = handle
                                    .state::<Backend>()
                                    .attachGatewayUpstream(genId, *port, *remote)?;
                                *port = publicPort;
                            }
                            window::Event::Update {
                                id,
                                op: crate::update::Op::Apply,
                                ..
                            } => {
                                handle.state::<Backend>().markUpdateHandoff(id);
                            }
                            _ => {}
                        }
                        window::event(&handle, event).map_err(io::Error::other)?;
                    }
                }
                Ok(())
            })();
            // Bun 的输出已关闭：该代在途的桥接调用报结果未知，不重放。
            legacyTool.revoke();
            let backend = handle.state::<Backend>();
            backend.clearGenerationInput(&reply);
            drop(supervisor);
            if let Err(error) = result {
                eprintln!("桌面子程序連線失敗：{error}");
            }
            backend.handleGenerationExit(&handle, genId, pid);
        });
        Ok(())
    }

    fn spawnStartupWatchdog(&self, app: AppHandle, genId: u64) {
        let timeout = StartupPolicy::default().timeout;
        thread::spawn(move || {
            let deadline = Instant::now() + timeout;
            loop {
                {
                    let backend = app.state::<Backend>();
                    let sup = backend.supervisor.lock().unwrap();
                    if sup.generationId != genId || sup.state != SupervisorState::Starting {
                        return;
                    }
                }
                let now = Instant::now();
                if now >= deadline {
                    eprintln!("桌面服務啟動逾時（{}s），正在終止並重試", timeout.as_secs());
                    app.state::<Backend>().terminateUnhealthyGeneration(genId);
                    return;
                }
                thread::sleep((deadline - now).min(Duration::from_millis(200)));
            }
        });
    }

    fn spawnHeartbeatMonitor(&self, app: AppHandle, genId: u64, heartbeatReply: Weak<StdinSender>) {
        let policy = HealthPolicy::default();
        thread::spawn(move || {
            let mut lastPingAt: Option<Instant> = None;
            loop {
                thread::sleep(Duration::from_millis(250));
                let now = Instant::now();
                let mut pingToSend: Option<u64> = None;
                let mut unresponsive = false;
                {
                    let backend = app.state::<Backend>();
                    let mut sup = backend.supervisor.lock().unwrap();
                    if sup.generationId != genId || sup.manualStop {
                        return;
                    }
                    if sup.state.isHealthCheckExempt() {
                        lastPingAt = None;
                        continue;
                    }
                    if sup.heartbeat.hasInFlight() {
                        match sup.heartbeat.checkTimeout(now) {
                            HeartbeatOutcome::Ok => {}
                            HeartbeatOutcome::TimedOut { consecutive } => {
                                eprintln!("桌面服務心跳逾時（連續第 {consecutive} 次）");
                                lastPingAt = None;
                            }
                            HeartbeatOutcome::Unresponsive => {
                                unresponsive = true;
                            }
                        }
                    } else if lastPingAt
                        .is_none_or(|prev| now.saturating_duration_since(prev) >= policy.interval)
                    {
                        let id = sup.heartbeat.issuePing(now);
                        lastPingAt = Some(now);
                        pingToSend = Some(id);
                    }
                }
                if unresponsive {
                    eprintln!("桌面服務心跳連續逾時，判定卡死並終止重試");
                    app.state::<Backend>().terminateUnhealthyGeneration(genId);
                    return;
                }
                if let Some(id) = pingToSend {
                    let Some(sender) = heartbeatReply.upgrade() else {
                        return;
                    };
                    let Ok(payload) = encodeFrame(&json!({ "type": "ping", "id": id })) else {
                        return;
                    };
                    if sender.blocking_send(payload).is_err() {
                        return;
                    }
                }
            }
        });
    }

    fn recordPong(&self, genId: u64, id: u64) {
        let mut sup = self.supervisor.lock().unwrap();
        if sup.generationId == genId {
            sup.heartbeat.recordPong(id);
        }
    }

    pub(crate) fn markUpdateHandoff(&self, id: &str) {
        let mut sup = self.supervisor.lock().unwrap();
        sup.updateHandoffActive = true;
        sup.pendingApplyId = Some(id.to_owned());
    }

    pub(crate) fn clearUpdateHandoff(&self, id: &str) {
        let mut sup = self.supervisor.lock().unwrap();
        if sup.pendingApplyId.is_none() || sup.pendingApplyId.as_deref() == Some(id) {
            sup.updateHandoffActive = false;
            sup.pendingApplyId = None;
        }
    }

    fn attachGatewayUpstream(&self, genId: u64, bunPort: u16, remote: bool) -> io::Result<u16> {
        let token = {
            let mut sup = self.supervisor.lock().unwrap();
            if sup.generationId != genId || sup.manualStop || sup.state == SupervisorState::Stopping
            {
                return Err(io::Error::other("桌面服務世代已變更，拒絕掛載上游"));
            }
            if sup.state == SupervisorState::Starting {
                sup.state = SupervisorState::Running;
            }
            sup.internalAuthToken.clone()
        };
        let port = self
            .gateway
            .lock()
            .unwrap()
            .attachUpstream(bunPort, token)?;
        if let Some(n) = self.native.lock().unwrap().as_ref() {
            *n.device.write() = if remote {
                coda_core::gateway::ExecutionDevice::Remote
            } else {
                coda_core::gateway::ExecutionDevice::Local
            };
            if let Some(link) = n.mobileLink.clone() {
                tauri::async_runtime::spawn(async move {
                    if remote {
                        link.suspendRuntime().await;
                    } else {
                        link.startRuntime().await;
                    }
                });
            }
        }
        Ok(port)
    }

    fn terminateUnhealthyGeneration(&self, genId: u64) {
        let shouldTerminate = {
            let sup = self.supervisor.lock().unwrap();
            sup.generationId == genId && !sup.manualStop && sup.state != SupervisorState::Stopping
        };
        if !shouldTerminate {
            return;
        }
        self.gateway.lock().unwrap().detachUpstream();
        self.input.lock().unwrap().take();
        if let Some((_, group)) = self.child.lock().unwrap().as_ref() {
            let _ = group.terminate();
        }
    }

    fn cleanupDeadGeneration(&self, expectedPid: u32) {
        self.gateway.lock().unwrap().detachUpstream();
        self.input.lock().unwrap().take();
        {
            let mut generation = self.child.lock().unwrap();
            if let Some((ref mut child, ref group)) = *generation
                && child.id() == expectedPid
            {
                self.drainKernel();
                let _ = group.terminate();
                let deadline = Instant::now() + Duration::from_secs(4);
                while Instant::now() < deadline {
                    if matches!(child.try_wait(), Ok(Some(_)))
                        && matches!(group.active(), Ok(false))
                    {
                        break;
                    }
                    thread::sleep(Duration::from_millis(40));
                }
                generation.take();
            }
        }
        let _ =
            self.activePid
                .compare_exchange(expectedPid, 0, Ordering::AcqRel, Ordering::Acquire);
        self.shutdownGenerationResources();
    }

    fn handleGenerationExit(&self, app: &AppHandle, genId: u64, pid: u32) {
        let updater = app.state::<crate::update::Updater>();
        let decision = {
            let mut sup = self.supervisor.lock().unwrap();
            if sup.generationId != genId {
                return;
            }
            if sup.manualStop || sup.state == SupervisorState::Stopping {
                return;
            }
            let inhibitRestart =
                sup.updateHandoffActive || updater.has_transaction() || updater.is_recovering();
            if inhibitRestart {
                sup.state = SupervisorState::Failed;
                None
            } else if let Some(backoff) = sup.restartTracker.recordFailure(Instant::now()) {
                sup.state = SupervisorState::Restarting;
                let layout = sup.layout.as_ref().map(cloneLayout);
                Some((backoff, layout))
            } else {
                sup.state = SupervisorState::Failed;
                None
            }
        };

        self.cleanupDeadGeneration(pid);

        if let Some((backoff, Some(layout))) = decision {
            if let Err(error) = self.showDetached(app) {
                eprintln!("无法打开原生入口：{error}");
            }
            eprintln!(
                "桌面服務異常退出，將在 {}ms 後自動重啟",
                backoff.as_millis()
            );
            self.scheduleRestart(app, genId, backoff, layout);
            return;
        }

        self.onSidecarFailure(app, &updater);
    }

    fn scheduleRestart(&self, app: &AppHandle, genId: u64, backoff: Duration, layout: Layout) {
        let appHandle = app.clone();
        thread::spawn(move || {
            let deadline = Instant::now() + backoff;
            while Instant::now() < deadline {
                {
                    let backend = appHandle.state::<Backend>();
                    let sup = backend.supervisor.lock().unwrap();
                    if sup.generationId != genId
                        || sup.manualStop
                        || sup.state != SupervisorState::Restarting
                    {
                        return;
                    }
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                thread::sleep(remaining.min(Duration::from_millis(100)));
            }
            let backend = appHandle.state::<Backend>();
            {
                let sup = backend.supervisor.lock().unwrap();
                if sup.generationId != genId
                    || sup.manualStop
                    || sup.state != SupervisorState::Restarting
                {
                    return;
                }
            }
            if let Err(error) = backend.spawnGeneration(&appHandle, &layout) {
                eprintln!("桌面服務自動重啟失敗：{error}");
                backend.handleRestartSpawnFailure(&appHandle, genId);
            }
        });
    }

    fn handleRestartSpawnFailure(&self, app: &AppHandle, genId: u64) {
        let updater = app.state::<crate::update::Updater>();
        let nextRetry = {
            let mut sup = self.supervisor.lock().unwrap();
            if sup.generationId != genId || sup.manualStop || sup.updateHandoffActive {
                return;
            }
            if let Some(backoff) = sup.restartTracker.recordFailure(Instant::now()) {
                sup.state = SupervisorState::Restarting;
                sup.layout.as_ref().map(|l| (backoff, cloneLayout(l)))
            } else {
                sup.state = SupervisorState::Failed;
                None
            }
        };
        if let Some((backoff, layout)) = nextRetry {
            eprintln!(
                "桌面服務重啟失敗，將在 {}ms 後再次重試",
                backoff.as_millis()
            );
            self.scheduleRestart(app, genId, backoff, layout);
            return;
        }
        self.onSidecarFailure(app, &updater);
    }

    fn onSidecarFailure(&self, app: &AppHandle, updater: &crate::update::Updater) {
        if updater.has_transaction()
            || updater.is_recovering()
            || self.supervisor.lock().unwrap().updateHandoffActive
        {
            updater.confirm(false);
            updater.backend_failed(app);
        } else if let Err(error) = self.showDetached(app) {
            eprintln!("无法打开原生入口：{error}");
        }
    }

    pub fn send(&self, message: Value) -> io::Result<()> {
        match message.get("type").and_then(Value::as_str) {
            Some("handoffFailed") => {
                let mut sup = self.supervisor.lock().unwrap();
                sup.updateHandoffActive = false;
                sup.pendingApplyId = None;
            }
            Some("reply") if message.get("error").is_some() => {
                if let Some(replyId) = message.get("id").and_then(Value::as_str) {
                    let mut sup = self.supervisor.lock().unwrap();
                    if sup.pendingApplyId.as_deref() == Some(replyId) {
                        sup.updateHandoffActive = false;
                        sup.pendingApplyId = None;
                    }
                }
            }
            _ => {}
        }
        let sender = self
            .input
            .lock()
            .unwrap()
            .as_ref()
            .cloned()
            .ok_or_else(|| io::Error::other("桌面子程序尚未啟動"))?;
        let payload = encodeFrame(&message)?;
        sender
            .blocking_send(payload)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "桌面子程序輸入通道已關閉"))
    }

    fn clearGenerationInput(&self, generation: &Weak<StdinSender>) {
        let mut slot = self.input.lock().unwrap();
        if let (Some(current), Some(target)) = (slot.as_ref(), generation.upgrade())
            && Arc::ptr_eq(current, &target)
        {
            slot.take();
        }
    }

    // Ok(true) 才可授權換包；Ok(false) 是已清妥但未正常退出，只可重啟原服務。
    // Err 保留該代，不能啟動第二份服務或讓等待 GUI 退出的助手回滾。
    pub fn stop(&self) -> io::Result<bool> {
        let mut generation = self.child.lock().unwrap();
        {
            let mut sup = self.supervisor.lock().unwrap();
            sup.manualStop = true;
            sup.state = SupervisorState::Stopping;
        }
        let Some((child, group)) = generation.as_mut() else {
            {
                let mut sup = self.supervisor.lock().unwrap();
                sup.generationId = sup.generationId.wrapping_add(1).max(1);
                sup.state = SupervisorState::Stopped;
            }
            drop(generation);
            self.shutdownAllResources()?;
            return Ok(false);
        };
        self.drainKernel();
        #[cfg(unix)]
        group.seal()?;
        {
            let mut sup = self.supervisor.lock().unwrap();
            sup.generationId = sup.generationId.wrapping_add(1).max(1);
        }
        self.gateway.lock().unwrap().detachUpstream();
        self.activePid.store(0, Ordering::Release);
        self.input.lock().unwrap().take(); // EOF 也處理父程序異常退出。
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = child.try_wait()?
                && !group.active()?
            {
                generation.take();
                drop(generation);
                self.shutdownAllResources()?;
                self.supervisor.lock().unwrap().state = SupervisorState::Stopped;
                return Ok(status.success());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
        if let Err(err) = group.terminate() {
            drop(generation);
            self.shutdownAllResources()?;
            self.supervisor.lock().unwrap().state = SupervisorState::Stopped;
            return Err(err);
        }
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut lastActiveErr: Option<io::Error> = None;
        loop {
            let exited = match child.try_wait() {
                Ok(Some(_)) => true,
                Ok(None) => false,
                Err(err) => {
                    drop(generation);
                    self.shutdownAllResources()?;
                    self.supervisor.lock().unwrap().state = SupervisorState::Stopped;
                    return Err(err);
                }
            };
            if exited {
                match group.active() {
                    Ok(false) => {
                        generation.take();
                        drop(generation);
                        self.shutdownAllResources()?;
                        self.supervisor.lock().unwrap().state = SupervisorState::Stopped;
                        return Ok(false);
                    }
                    Ok(true) => lastActiveErr = None,
                    Err(err) => lastActiveErr = Some(err),
                }
            }
            if Instant::now() >= deadline {
                drop(generation);
                self.shutdownAllResources()?;
                self.supervisor.lock().unwrap().state = SupervisorState::Stopped;
                return Err(
                    lastActiveErr.unwrap_or_else(|| io::Error::other("未能確認受管程序已全部退出"))
                );
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    fn drainKernel(&self) {
        if let Some(kernel) = self.kernel.lock().unwrap().as_ref() {
            tauri::async_runtime::handle()
                .inner()
                .block_on(kernel.drain());
        }
    }

    fn shutdownGenerationResources(&self) {
        let mut resources = mem::take(&mut *self.resources.lock().unwrap());
        let rtHandle = tauri::async_runtime::handle();
        if let Some(kernel) = self.kernel.lock().unwrap().take() {
            rtHandle.inner().block_on(kernel.shutdown());
        }
        resources.shutdownSidecar(rtHandle.inner());
    }

    fn shutdownGateway(&self) {
        let rtHandle = tauri::async_runtime::handle();
        self.gateway.lock().unwrap().shutdown(rtHandle.inner());
    }

    fn shutdownAllResources(&self) -> io::Result<()> {
        self.shutdownGateway();
        self.shutdownGenerationResources();
        let mut slot = self.native.lock().unwrap();
        if let Some(native) = slot.as_ref() {
            if let Some(scheduler) = &native.botScheduler {
                scheduler.stop();
            }
            tauri::async_runtime::handle()
                .inner()
                .block_on(native.routes.shutdown())
                .map_err(|e| io::Error::other(e.message))?;
            if let Some(mcp) = &native.mcpClients {
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(mcp.shutdown());
            }
            if let Some(browser) = &native.browser {
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(browser.closeAll());
            }
            tauri::async_runtime::handle()
                .inner()
                .block_on(native.dshHarness.shutdown());
            if let Some(modules) = &native.modules {
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(modules.shutdown());
            }
            if let Some(bg) = &native.backgroundPlugins {
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(bg.shutdown());
            }
            if let Some(plugins) = &native.plugins {
                // 撤销全部插件实例并等待 QuickJS worker 回收。
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(plugins.shutdown());
            }
            if let Some(link) = &native.mobileLink {
                tauri::async_runtime::handle()
                    .inner()
                    .block_on(link.shutdown());
            }
        }
        slot.take();
        Leases::releaseAll();
        Ok(())
    }

    pub fn resume_live(&self) -> bool {
        #[cfg(unix)]
        if self.pid() != 0
            && let Some((child, group)) = self.child.lock().unwrap().as_mut()
            && matches!(child.try_wait(), Ok(None))
            && group.reopen().is_ok()
        {
            if let Some(kernel) = self.kernel.lock().unwrap().as_ref() {
                kernel.resume();
            }
            let mut sup = self.supervisor.lock().unwrap();
            sup.manualStop = false;
            sup.updateHandoffActive = false;
            sup.pendingApplyId = None;
            if sup.state == SupervisorState::Stopping {
                sup.state = SupervisorState::Running;
            }
            return true;
        }
        false
    }
}
