//! 桌面单 Rust 宿主生命周期管理器（N5-B：已移除 Bun sidecar 启动、控制通道、心跳与重启）。
//!
//! 持有 `GatewayHost` 与全部原生资源组合根 `Native`：
//! - 启动时初始化 `Native` 与稳定回环网关，并通知主窗口打开公开回环地址；
//! - 退出与更新交接排空时按依赖顺序幂等释放网关、调度器、A2A 任务、活跃回合、外部 MCP、
//!   浏览器、后台插件、QuickJS 插件池、LAN TLS / 云端接力、对外 MCP 监听与工作区租约。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{layout::Layout, native::Native, window};
use coda_core::{lease::Leases, supervisor::runtime::GatewayHost};
use std::{
    io,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    },
    time::Instant,
};
use tauri::AppHandle;

const stopSteps: &[&str] = &[
    "idle",
    "gateway",
    "nativeLock",
    "botScheduler",
    "a2a",
    "harness",
    "remoteDesktop",
    "routesDrain",
    "mcpClients",
    "browser",
    "backgroundPlugins",
    "plugins",
    "remoteClient",
    "mobileLink",
    "dropNative",
    "leases",
    "done",
];

pub struct Backend {
    native: Mutex<Option<Native>>,
    gateway: Mutex<GatewayHost>,
    running: AtomicBool,
    generationId: AtomicU64,
    /// 串行化 `stop()`：普通退出与更新恢复可能同时排空，后来的一次等前一次结束再走，
    /// 使 `stopStep` 只反映正在执行的那一次。
    stopping: Mutex<()>,
    stopStep: AtomicU8,
}

impl Backend {
    pub fn new() -> Self {
        Self {
            native: Mutex::default(),
            gateway: Mutex::new(GatewayHost::new()),
            running: AtomicBool::new(false),
            generationId: AtomicU64::new(0),
            stopping: Mutex::default(),
            stopStep: AtomicU8::new(0),
        }
    }

    pub fn isRunning(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn generation(&self) -> u64 {
        self.generationId.load(Ordering::Acquire)
    }

    /// 返回最近一次 `stop()` 正在执行或停驻的步骤名称，供退出超时日志定位。
    pub fn currentStopStep(&self) -> &'static str {
        let index = usize::from(self.stopStep.load(Ordering::Acquire));
        stopSteps.get(index).copied().unwrap_or("unknown")
    }

    pub fn start(&self, app: &AppHandle, layout: Layout) -> io::Result<()> {
        self.startWithHidden(app, layout, false)
    }

    pub fn startWithHidden(
        &self,
        app: &AppHandle,
        layout: Layout,
        startHidden: bool,
    ) -> io::Result<()> {
        let mut gateway = self.gateway.lock().unwrap();
        let native = Native::start(app, &layout, &mut gateway)?;
        let remote = native.isRemote();
        let port = gateway
            .port()
            .ok_or_else(|| io::Error::other("桌面入口未启动"))?;
        drop(gateway);
        *self.native.lock().unwrap() = Some(native);
        self.generationId.fetch_add(1, Ordering::AcqRel);
        self.running.store(true, Ordering::Release);
        let appName = crate::native::currentAppName();
        if let Err(err) = window::event(
            app,
            window::Event::Navigate {
                port,
                remote,
                open: format!("打开 {appName}"),
                quit: format!("退出 {appName}"),
                startHidden,
            },
        ) {
            if let Err(stopErr) = self.stop() {
                tracing::warn!("导航失败后停止桌面宿主出错：{stopErr}");
            }
            return Err(io::Error::other(err));
        }
        Ok(())
    }

    /// 幂等排空并释放全部原生宿主资源；返回 `Ok(true)` 表示已安全排空，可授权更新换包。
    pub fn stop(&self) -> io::Result<bool> {
        let _serial = self.stopping.lock().unwrap_or_else(PoisonError::into_inner);
        let started = Instant::now();
        let rtHandle = tauri::async_runtime::handle();
        let runtime = rtHandle.inner();

        // 1. 先停公开回环网关，阻止新请求并断开既有长连接/SSE。
        self.stopStep.store(1, Ordering::Release);
        self.gateway.lock().unwrap().shutdown(runtime);

        // 2. 先借用并按依赖逆序排空全部原生后台服务与子进程监管对象，全部停妥后再 take/drop；
        //    routes.shutdown() 报错时仅先记下错误，不得提前返回，确保后续全部子系统与租约都完成回收。
        let mut shutdownErr: Option<io::Error> = None;
        {
            self.stopStep.store(2, Ordering::Release);
            let mut slot = self.native.lock().unwrap();
            if let Some(native) = slot.as_ref() {
                native.routes.closeAdmission();
                self.stopStep.store(3, Ordering::Release);
                if let Some(scheduler) = &native.botScheduler {
                    scheduler.stop();
                }
                self.stopStep.store(4, Ordering::Release);
                native.control.control().shutdownA2a();
                runtime.block_on(native.control.control().shutdownMedia());
                self.stopStep.store(5, Ordering::Release);
                runtime.block_on(native.control.control().shutdownHarness());
                runtime.block_on(native.control.control().shutdownDocs());
                self.stopStep.store(6, Ordering::Release);
                runtime.block_on(native.control.control().shutdownDeviceScreen());
                runtime.block_on(native.control.control().shutdownRemoteDesktop());
                self.stopStep.store(7, Ordering::Release);
                if let Err(err) = runtime.block_on(native.routes.shutdown()) {
                    shutdownErr = Some(io::Error::other(err.message));
                }
                self.stopStep.store(8, Ordering::Release);
                if let Some(mcp) = &native.mcpClients {
                    runtime.block_on(mcp.shutdown());
                }
                self.stopStep.store(9, Ordering::Release);
                if let Some(browser) = &native.browser {
                    runtime.block_on(browser.closeAll());
                }
                self.stopStep.store(10, Ordering::Release);
                #[cfg(feature = "product-bot")]
                if let Some(bg) = &native.backgroundPlugins {
                    runtime.block_on(bg.shutdown());
                }
                self.stopStep.store(11, Ordering::Release);
                if let Some(plugins) = &native.plugins {
                    // 撤销全部插件实例并等待 QuickJS worker 回收。
                    runtime.block_on(plugins.shutdown());
                }
                self.stopStep.store(12, Ordering::Release);
                native.remoteClient.shutdown();
                self.stopStep.store(13, Ordering::Release);
                if let Some(link) = &native.mobileLink {
                    // 内部依次停止 LanTlsManager::shutdownAll 与 RelayAgent::stop。
                    runtime.block_on(link.shutdown());
                }
            }
            // drop(taken) 同步触发 McpHost::drop（删运行信息文件、停独立监听），
            // 并释放 DesktopAccountAuthority、OfflineProviderStore 与 MemoryStore。
            self.stopStep.store(14, Ordering::Release);
            drop(slot.take());
        }

        // 3. 释放本进程持有的全部工作区租约并复位运行状态。
        self.stopStep.store(15, Ordering::Release);
        Leases::releaseAll();
        self.running.store(false, Ordering::Release);
        self.stopStep.store(16, Ordering::Release);
        let elapsedMs = started.elapsed().as_millis() as u64;
        if let Some(err) = shutdownErr {
            tracing::warn!(elapsedMs, "桌面宿主排空返回错误：{err}");
            return Err(err);
        }
        tracing::info!(elapsedMs, "桌面宿主排空完成");
        Ok(true)
    }
}
