//! 桌面单 Rust 宿主生命周期管理器（N5-B：已移除 Bun sidecar 启动、控制通道、心跳与重启）。
//!
//! 持有 `GatewayHost` 与全部原生资源组合根 `Native`：
//! - 启动时初始化 `Native` 与稳定回环网关，并通知主窗口打开公开回环地址；
//! - 退出与更新交接排空时按依赖顺序幂等释放网关、调度器、A2A 任务、活跃回合、DSH、外部 MCP、
//!   浏览器、模块、后台插件、QuickJS 插件池、LAN TLS / 云端接力、对外 MCP 监听与工作区租约。
#![allow(non_snake_case, non_upper_case_globals)]
use crate::{layout::Layout, native::Native, window};
use coda_core::{lease::Leases, supervisor::runtime::GatewayHost};
use std::{
    io,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use tauri::AppHandle;

pub struct Backend {
    native: Mutex<Option<Native>>,
    gateway: Mutex<GatewayHost>,
    running: AtomicBool,
    generationId: AtomicU64,
    pendingApplyId: Mutex<Option<String>>,
}

impl Backend {
    pub fn new() -> Self {
        Self {
            native: Mutex::default(),
            gateway: Mutex::new(GatewayHost::new()),
            running: AtomicBool::new(false),
            generationId: AtomicU64::new(0),
            pendingApplyId: Mutex::new(None),
        }
    }

    pub fn isRunning(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn generation(&self) -> u64 {
        self.generationId.load(Ordering::Acquire)
    }

    pub(crate) fn markUpdateHandoff(&self, id: &str) {
        *self.pendingApplyId.lock().unwrap() = Some(id.to_owned());
    }

    pub(crate) fn clearUpdateHandoff(&self, id: &str) {
        let mut slot = self.pendingApplyId.lock().unwrap();
        if slot.is_none() || slot.as_deref() == Some(id) {
            *slot = None;
        }
    }

    pub fn start(&self, app: &AppHandle, layout: Layout) -> io::Result<()> {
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
        if let Err(err) = window::event(
            app,
            window::Event::Navigate {
                port,
                remote,
                open: "打开 Coda Bot".into(),
                quit: "退出 Coda Bot".into(),
            },
        ) {
            if let Err(stopErr) = self.stop() {
                eprintln!("导航失败后停止桌面宿主出错：{stopErr}");
            }
            return Err(io::Error::other(err));
        }
        Ok(())
    }

    /// 幂等排空并释放全部原生宿主资源；返回 `Ok(true)` 表示已安全排空，可授权更新换包。
    pub fn stop(&self) -> io::Result<bool> {
        let rtHandle = tauri::async_runtime::handle();
        let runtime = rtHandle.inner();

        // 1. 先停公开回环网关，阻止新请求并断开既有长连接/SSE。
        self.gateway.lock().unwrap().shutdown(runtime);

        // 2. 先借用并按依赖逆序排空全部原生后台服务与子进程监管对象，全部停妥后再 take/drop；
        //    routes.shutdown() 报错时仅先记下错误，不得提前返回，确保后续全部子系统与租约都完成回收。
        let mut shutdownErr: Option<io::Error> = None;
        {
            let mut slot = self.native.lock().unwrap();
            if let Some(native) = slot.as_ref() {
                if let Some(scheduler) = &native.botScheduler {
                    scheduler.stop();
                }
                native.control.control().shutdownA2a();
                if let Err(err) = runtime.block_on(native.routes.shutdown()) {
                    shutdownErr = Some(io::Error::other(err.message));
                }
                // DSH 先于外部 MCP 客户端停服（避免 DSH 在关闭途中依赖 MCP）。
                runtime.block_on(native.dshHarness.shutdown());
                if let Some(mcp) = &native.mcpClients {
                    runtime.block_on(mcp.shutdown());
                }
                if let Some(browser) = &native.browser {
                    runtime.block_on(browser.closeAll());
                }
                if let Some(modules) = &native.modules {
                    runtime.block_on(modules.shutdown());
                }
                if let Some(bg) = &native.backgroundPlugins {
                    runtime.block_on(bg.shutdown());
                }
                if let Some(plugins) = &native.plugins {
                    // 撤销全部插件实例并等待 QuickJS worker 回收。
                    runtime.block_on(plugins.shutdown());
                }
                native.remoteClient.shutdown();
                if let Some(link) = &native.mobileLink {
                    // 内部依次停止 LanTlsManager::shutdownAll 与 RelayAgent::stop。
                    runtime.block_on(link.shutdown());
                }
            }
            // drop(taken) 同步触发 McpHost::drop（删运行信息文件、停独立监听），
            // 并释放 DesktopAccountAuthority、OfflineProviderStore 与 MemoryStore。
            drop(slot.take());
        }

        // 3. 释放本进程持有的全部工作区租约并复位运行状态。
        Leases::releaseAll();
        self.running.store(false, Ordering::Release);
        if let Some(err) = shutdownErr {
            return Err(err);
        }
        Ok(true)
    }
}
