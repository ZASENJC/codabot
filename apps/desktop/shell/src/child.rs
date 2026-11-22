use crate::{group::Group, layout::Layout, window};
use coda_core::{
    desktopAccount::{
        DesktopAccountAuthority, DesktopAccountConfig, RelayAgent, proxy as account_proxy,
    },
    lanTls::{self as lan_tls, LanTlsManager},
    lease::{LeaseOutcome, Leases},
    offlineProviders::{OfflineProviderProxy, ProxyConfig},
    storage::{StorageError, WriteQueue},
    storageProxy,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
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

const CONTROL_WRITER_QUEUE_CAPACITY: usize = 256;
const CONTROL_LINE_RETAIN_BYTES: usize = 64 * 1024;

type StdinSender = tauri::async_runtime::Sender<Vec<u8>>;

fn encode_frame<T: Serialize>(message: &T) -> io::Result<Vec<u8>> {
    let mut payload = serde_json::to_vec(message)?;
    payload.push(b'\n');
    Ok(payload)
}

fn write_raw(stdin: &mut ChildStdin, payload: &[u8]) -> io::Result<()> {
    stdin.write_all(payload)?;
    stdin.flush()
}

fn lease_error(id: &str, err: &StorageError) -> Value {
    json!({
        "type": "workspaceLease",
        "id": id,
        "ok": false,
        "status": err.status(),
        "code": err.code(),
    })
}

fn lease_outcome(id: &str, outcome: LeaseOutcome) -> Value {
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

fn handle_workspace_lease(frame: &Value) -> Option<Value> {
    let id = frame.get("id").and_then(Value::as_str)?;
    let op = frame.get("op").and_then(Value::as_str);
    let directory = frame.get("directory").and_then(Value::as_str);
    let (Some(op), Some(directory)) = (op, directory) else {
        return Some(lease_error(id, &StorageError::Invalid));
    };
    let path = Path::new(directory);
    let answer = match op {
        "claim" => {
            let client_id = frame.get("clientId").and_then(Value::as_str);
            let label = frame.get("label").and_then(Value::as_str);
            let force = frame.get("force").and_then(Value::as_bool);
            match (client_id, label, force) {
                (Some(client_id), Some(label), Some(force)) => {
                    match Leases::openWithLabel(path, client_id, label) {
                        Ok(lease) => lease_outcome(id, lease.claimDetailed(force)),
                        Err(err) => lease_error(id, &err),
                    }
                }
                _ => lease_error(id, &StorageError::Invalid),
            }
        }
        "renew" => match frame.get("clientId").and_then(Value::as_str) {
            Some(client_id) => match Leases::open(path, client_id) {
                Ok(lease) => lease_outcome(id, lease.renewDetailed()),
                Err(err) => lease_error(id, &err),
            },
            None => lease_error(id, &StorageError::Invalid),
        },
        "assert" => {
            let client_id = match frame.get("clientId") {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(s)) => Ok(Some(s.as_str())),
                Some(_) => Err(StorageError::Invalid),
            };
            match client_id.and_then(|cid| Leases::assertWrite(path, cid)) {
                Ok(()) => json!({ "type": "workspaceLease", "id": id, "ok": true, "value": {} }),
                Err(err) => lease_error(id, &err),
            }
        }
        "release" => match frame.get("clientId").and_then(Value::as_str) {
            Some(client_id) => match Leases::open(path, client_id) {
                Ok(lease) => {
                    lease.release();
                    json!({
                        "type": "workspaceLease",
                        "id": id,
                        "ok": true,
                        "value": { "released": true },
                    })
                }
                Err(err) => lease_error(id, &err),
            },
            None => lease_error(id, &StorageError::Invalid),
        },
        _ => lease_error(id, &StorageError::Invalid),
    };
    Some(answer)
}

const DEFAULT_ACCOUNT_ORIGIN: &str = "https://auth.codabot.app";
const DEFAULT_GATEWAY_ORIGIN: &str = "https://gateway.codabot.app";
const DEFAULT_WORKBENCH_ORIGIN: &str = "https://web.codabot.app";

fn resolve_service_origin(env_name: &str, baked: Option<&str>, fallback: &str) -> Option<String> {
    if let Ok(runtime_val) = std::env::var(env_name) {
        let trimmed = runtime_val.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    if let Some(baked_val) = baked {
        let trimmed = baked_val.trim();
        return if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }
    Some(fallback.to_owned())
}

pub struct Backend {
    child: Mutex<Option<(Child, Group)>>,
    input: Mutex<Option<Arc<StdinSender>>>,
    provider_proxy: Mutex<Option<OfflineProviderProxy>>,
    file_queue_owner: Mutex<Option<String>>,
    account_authority: Mutex<Option<Arc<DesktopAccountAuthority>>>,
    relay_agent: Mutex<Option<Arc<RelayAgent>>>,
    lan_tls_manager: Mutex<Option<Arc<LanTlsManager>>>,
    active_pid: AtomicU32,
}

impl Backend {
    pub fn pid(&self) -> u32 {
        self.active_pid.load(Ordering::Acquire)
    }

    pub fn new() -> Self {
        Self {
            child: Mutex::new(None),
            input: Mutex::new(None),
            provider_proxy: Mutex::new(None),
            file_queue_owner: Mutex::new(None),
            account_authority: Mutex::new(None),
            relay_agent: Mutex::new(None),
            lan_tls_manager: Mutex::new(None),
            active_pid: AtomicU32::new(0),
        }
    }

    pub fn start(&self, app: &AppHandle, layout: Layout) -> io::Result<()> {
        let mut generation = self.child.lock().unwrap();
        if generation.is_some() {
            return Err(io::Error::other("先前的桌面服務尚未退出"));
        }
        let (roots, inject_bot_home, isolated_vault_profile) = layout.resolve_data_roots()?;
        let sso_origin = resolve_service_origin(
            "CODA_DESKTOP_ACCOUNT_ORIGIN",
            option_env!("CODA_DESKTOP_ACCOUNT_ORIGIN"),
            DEFAULT_ACCOUNT_ORIGIN,
        );
        let gateway_origin = resolve_service_origin(
            "CODA_DESKTOP_GATEWAY_ORIGIN",
            option_env!("CODA_DESKTOP_GATEWAY_ORIGIN"),
            DEFAULT_GATEWAY_ORIGIN,
        );
        let workbench_origin = resolve_service_origin(
            "CODA_DESKTOP_WORKBENCH_ORIGIN",
            option_env!("CODA_DESKTOP_WORKBENCH_ORIGIN"),
            DEFAULT_WORKBENCH_ORIGIN,
        );

        let account_bundle = match sso_origin {
            Some(sso) => {
                let authority = DesktopAccountAuthority::new(DesktopAccountConfig {
                    dataDir: roots.data.clone(),
                    isolatedDataDir: isolated_vault_profile,
                    ssoOrigin: sso,
                    gatewayOrigin: gateway_origin,
                    workbenchOrigin: workbench_origin,
                })
                .map_err(|err| {
                    io::Error::other(format!("無法初始化桌面帳號權威：{}", err.code()))
                })?;
                let relay_agent = RelayAgent::new(Arc::clone(&authority));
                Some((authority, relay_agent))
            }
            None => None,
        };
        let account_enabled = account_bundle.is_some();

        let lan_tls_profile = lan_tls::deriveVaultProfile(&roots.data, isolated_vault_profile)
            .map_err(|err| io::Error::other(format!("無法初始化區網 TLS 權威：{}", err.code())))?;
        let lan_tls_manager = Arc::new(LanTlsManager::new(roots.data.clone(), lan_tls_profile));

        let file_queue_owner = uuid::Uuid::new_v4().simple().to_string();
        let mount_owner = file_queue_owner.clone();
        let mount_bundle = account_bundle.clone();
        let mount_lan_tls = Arc::clone(&lan_tls_manager);
        let proxy = tauri::async_runtime::block_on(OfflineProviderProxy::startWithExtensions(
            ProxyConfig {
                dataDir: roots.data.clone(),
                isolatedProfile: isolated_vault_profile,
            },
            move |proxy_token, router| {
                let router = router
                    .merge(storageProxy::router(
                        mount_owner,
                        proxy_token.as_str().to_owned(),
                    ))
                    .merge(lan_tls::router(mount_lan_tls, proxy_token.clone()));
                if let Some((authority, relay_agent)) = mount_bundle {
                    router.merge(account_proxy::router(authority, relay_agent, proxy_token))
                } else {
                    router
                }
            },
        ))
        .map_err(|err| io::Error::other(format!("無法啟動桌面憑證代發代理：{}", err.code())))?;
        let proxy_url = proxy.baseUrl();
        let proxy_token = proxy.proxyToken().to_owned();
        let mut command = Command::new(&layout.bun);
        command
            .arg(layout.assets.join("sidecar.js"))
            .arg(&layout.install)
            .current_dir(&layout.root)
            .env_remove("CODA_UPDATE_TRANSACTION")
            .env("CODA_DATA_DIR", &roots.data)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if inject_bot_home {
            command.env("CODA_BOT_HOME", &roots.bots);
        } else {
            command.env_remove("CODA_BOT_HOME");
        }
        let (mut child, group) = match Group::spawn(&mut command) {
            Ok(pair) => pair,
            Err(err) => {
                drop(proxy);
                tauri::async_runtime::block_on(lan_tls_manager.shutdownAll());
                WriteQueue::global().releaseOwner(&file_queue_owner);
                if let Some((_, agent)) = account_bundle {
                    tauri::async_runtime::block_on(agent.stop());
                }
                return Err(err);
            }
        };
        let pid = child.id();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut stdin = child.stdin.take().unwrap();
        if let Some((authority, relay_agent)) = account_bundle {
            *self.account_authority.lock().unwrap() = Some(authority);
            *self.relay_agent.lock().unwrap() = Some(relay_agent);
        }
        *self.lan_tls_manager.lock().unwrap() = Some(lan_tls_manager);
        *self.file_queue_owner.lock().unwrap() = Some(file_queue_owner);
        *self.provider_proxy.lock().unwrap() = Some(proxy);
        *generation = Some((child, group));
        self.active_pid.store(pid, Ordering::Release);
        drop(generation);
        let key = uuid::Uuid::new_v4().to_string();
        if let Err(error) = encode_frame(&json!({
            "type": "boot",
            "key": key,
            "pluginHost": 1,
            "workspaceLease": 1,
            "fileQueue": 1,
            "providerVault": 1,
            "accountVault": if account_enabled { 1 } else { 0 },
            "relayAgent": if account_enabled { 1 } else { 0 },
            "lanTls": 1,
            "providerProxyUrl": proxy_url,
            "providerProxyToken": proxy_token,
        }))
        .and_then(|payload| write_raw(&mut stdin, &payload))
        {
            drop(stdin);
            let _ = self.stop();
            return Err(error);
        }
        let (writer_tx, mut writer_rx) =
            tauri::async_runtime::channel::<Vec<u8>>(CONTROL_WRITER_QUEUE_CAPACITY);
        let input = Arc::new(writer_tx);
        // 弱參照只屬於這一代 Bun，不把晚到的回覆寫入下一代，也不阻止 stop 關閉 stdin。
        let reply = Arc::downgrade(&input);
        let bridge_reply = Arc::downgrade(&input);
        *self.input.lock().unwrap() = Some(input);
        thread::spawn(move || {
            while let Some(payload) = writer_rx.blocking_recv() {
                if let Err(error) = write_raw(&mut stdin, &payload) {
                    if error.kind() != io::ErrorKind::BrokenPipe {
                        eprintln!("桌面子程序寫入失敗：{}", error.kind());
                    }
                    break;
                }
            }
        });
        let handle = app.clone();
        thread::spawn(move || {
            // 子程序的 stdout 也可能收到套件輸出。只有帶啟動時經私管道交付的隨機前綴才是控制幀。
            let prefix = format!("{key} ");
            let mut line = Vec::new();
            let (mut supervisor, mut outbound) = coda_host::control::Supervisor::withBridges();
            tauri::async_runtime::spawn(async move {
                while let Some(wire) = outbound.recv().await {
                    let Ok(payload) = encode_frame(&wire) else {
                        continue;
                    };
                    let Some(sender) = bridge_reply.upgrade() else {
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
                    if line.capacity() > CONTROL_LINE_RETAIN_BYTES {
                        line.shrink_to(CONTROL_LINE_RETAIN_BYTES);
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
                        if coda_host::control::Supervisor::isBridgeFrame(&frame) {
                            let _ = supervisor.handleBridgeReply(&frame);
                            continue;
                        }
                        if frame.get("type").and_then(Value::as_str) == Some("pluginHost") {
                            let answer = tauri::async_runtime::block_on(supervisor.handle(&frame));
                            if let Some(sender) = reply.upgrade() {
                                let payload = encode_frame(&answer)?;
                                if sender.blocking_send(payload).is_err() {
                                    break;
                                }
                            }
                            continue;
                        }
                        if frame.get("type").and_then(Value::as_str) == Some("workspaceLease") {
                            if let Some(answer) = handle_workspace_lease(&frame)
                                && let Some(sender) = reply.upgrade()
                            {
                                let payload = encode_frame(&answer)?;
                                if sender.blocking_send(payload).is_err() {
                                    break;
                                }
                            }
                            continue;
                        }
                        let event = serde_json::from_value(frame)?;
                        window::event(&handle, event).map_err(io::Error::other)?;
                    }
                }
                Ok(())
            })();
            handle.state::<Backend>().clear_generation_input(&reply);
            drop(supervisor);
            if let Err(error) = result {
                eprintln!("桌面子程序連線失敗：{error}");
            }
            if handle.state::<Backend>().pid() == pid {
                let updater = handle.state::<crate::update::Updater>();
                updater.confirm(false);
                updater.backend_failed(&handle);
            }
        });
        Ok(())
    }

    pub fn send(&self, message: Value) -> io::Result<()> {
        let sender = self
            .input
            .lock()
            .unwrap()
            .as_ref()
            .cloned()
            .ok_or_else(|| io::Error::other("桌面子程序尚未啟動"))?;
        let payload = encode_frame(&message)?;
        sender
            .blocking_send(payload)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "桌面子程序輸入通道已關閉"))
    }

    fn clear_generation_input(&self, generation: &Weak<StdinSender>) {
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
        let Some((child, group)) = generation.as_mut() else {
            return Ok(false);
        };
        #[cfg(unix)]
        group.seal()?;
        self.active_pid.store(0, Ordering::Release);
        self.input.lock().unwrap().take(); // EOF 也處理父程序異常退出。
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if let Some(status) = child.try_wait()?
                && !group.active()?
            {
                generation.take();
                self.shutdown_vault_services();
                return Ok(status.success());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(40));
        }
        group.terminate()?;
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if child.try_wait()?.is_some() && !group.active()? {
                generation.take();
                self.shutdown_vault_services();
                return Ok(false);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other("未能確認受管程序已全部退出"));
            }
            thread::sleep(Duration::from_millis(40));
        }
    }

    fn shutdown_vault_services(&self) {
        if let Some(manager) = self.lan_tls_manager.lock().unwrap().take() {
            tauri::async_runtime::block_on(manager.shutdownAll());
        }
        if let Some(agent) = self.relay_agent.lock().unwrap().take() {
            tauri::async_runtime::block_on(agent.stop());
        }
        self.provider_proxy.lock().unwrap().take();
        if let Some(owner) = self.file_queue_owner.lock().unwrap().take() {
            WriteQueue::global().releaseOwner(&owner);
        }
        self.account_authority.lock().unwrap().take();
    }

    pub fn resume_live(&self) -> bool {
        #[cfg(unix)]
        if self.pid() != 0
            && let Some((child, group)) = self.child.lock().unwrap().as_mut()
        {
            return matches!(child.try_wait(), Ok(None)) && group.reopen().is_ok();
        }
        false
    }
}
