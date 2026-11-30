//! 原生 DeepSeek Harness（`deepseekHarness`）宿主后端。
//!
//! 常驻桌面 Rust 宿主，不向任何插件或受限 v2 模块开放启动子进程能力。
//! 遵循 AGENTS.md 模块生命周期语义：
//! - `enable`：清除 `.disabled` 标记，允许运行；
//! - `disable`：写入 `.disabled` 标记并停止外部 `dsh` 进程与本机桥接监听，保留所有工程、会话与设置；
//! - `uninstall`：写入 `.removed` 标记、停止外部 `dsh` 进程并清理可能残留的旧 `.module.js`，
//!   完整保留 `<data>/deepseekHarness/` 下的工程清单、会话历史与设置。
#![allow(non_snake_case, non_upper_case_globals)]

mod actions;
mod bridge;
mod env;
mod mcpBridge;
mod protocol;
mod runtime;

pub use protocol::{dshViewHtml, moduleLabel, moduleName};
pub use runtime::RuntimeDeps as DshHarnessConfig;

use crate::turn::TurnError;
use axum::http::StatusCode;
use coda_core::storage::{ScopedFiles, WriteMode};
use runtime::DshRuntime;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, sync::Arc};

pub struct DshHarness {
    modulesDir: PathBuf,
    runtime: Arc<DshRuntime>,
}

impl DshHarness {
    pub fn new(config: DshHarnessConfig) -> Arc<Self> {
        let modulesDir = config.dataRoot.join("modules");
        let runtime = DshRuntime::new(config);
        Arc::new(Self {
            modulesDir,
            runtime,
        })
    }

    fn openModulesDir(&self) -> Result<ScopedFiles, TurnError> {
        if !self.modulesDir.exists() {
            fs::create_dir_all(&self.modulesDir).map_err(|_| {
                TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法创建模块目录")
            })?;
        }
        ScopedFiles::openUnleased(&self.modulesDir)
            .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "模块目录不可用"))
    }

    fn isDisabled(files: &ScopedFiles) -> bool {
        files.stat(&format!("{moduleName}.disabled")).is_ok()
    }

    fn isRemoved(files: &ScopedFiles) -> bool {
        files.stat(&format!("{moduleName}.removed")).is_ok()
    }

    /// 供 `GET /api/modules/list` 汇总原生常驻模块条目；已卸载（`.removed`）时不列出。
    pub fn listEntry(&self) -> Result<Option<Value>, TurnError> {
        let files = self.openModulesDir()?;
        if Self::isRemoved(&files) {
            return Ok(None);
        }
        let enabled = !Self::isDisabled(&files);
        Ok(Some(json!({
            "id": moduleName,
            "label": moduleLabel,
            "enabled": enabled,
        })))
    }

    pub async fn view(&self) -> Result<String, TurnError> {
        let files = self.openModulesDir()?;
        if Self::isRemoved(&files) || Self::isDisabled(&files) {
            return Err(TurnError::new(StatusCode::NOT_FOUND, "模块已停用"));
        }
        Ok(dshViewHtml.to_owned())
    }

    pub async fn run(&self, action: &str, input: Option<Value>) -> Result<Value, TurnError> {
        let files = self.openModulesDir()?;
        match action {
            "enable" => {
                if Self::isRemoved(&files) {
                    return Err(TurnError::new(StatusCode::NOT_FOUND, "模块不存在"));
                }
                let _ = files.remove(&format!("{moduleName}.disabled"), false);
                self.runtime.markDisposed(false);
                Ok(json!({}))
            }
            "disable" => {
                if Self::isRemoved(&files) {
                    return Err(TurnError::new(StatusCode::NOT_FOUND, "模块不存在"));
                }
                files
                    .write(
                        &format!("{moduleName}.disabled"),
                        b"",
                        WriteMode::Atomic,
                        None,
                    )
                    .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法停用模块"))?;
                self.runtime.markDisposed(true);
                self.runtime.stop().await;
                Ok(json!({}))
            }
            "uninstall" => {
                if Self::isRemoved(&files) {
                    return Err(TurnError::new(StatusCode::NOT_FOUND, "模块不存在"));
                }
                files
                    .write(
                        &format!("{moduleName}.removed"),
                        b"",
                        WriteMode::Atomic,
                        None,
                    )
                    .map_err(|_| TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "无法卸载模块"))?;
                self.runtime.markDisposed(true);
                self.runtime.stop().await;
                // 清理历史遗留的旧格式模块文件；工程、会话与设置（<data>/deepseekHarness/*）完整保留。
                let _ = files.remove(&format!("{moduleName}.module.js"), false);
                Ok(json!({}))
            }
            _ => {
                if Self::isRemoved(&files) || Self::isDisabled(&files) {
                    return Err(TurnError::new(StatusCode::NOT_FOUND, "模块已停用"));
                }
                self.runtime.markDisposed(false);
                self.runtime.dispatch(action, input).await
            }
        }
    }

    /// 停止运行中的外部 `dsh` 进程与本地回环桥（供工作台删除时联动调用，不修改模块启用/卸载标记，保留数据）。
    pub async fn stopProcess(&self) {
        self.runtime.stop().await;
    }

    /// 宿主退出时彻底回收 `dsh` 进程树与本地桥接监听。
    pub async fn shutdown(&self) {
        self.runtime.markDisposed(true);
        self.runtime.stop().await;
    }
}
