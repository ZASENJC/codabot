//! 桌面回合与模型桥共享的工程清单绑定。
use super::ProjectBinding;
use crate::{media::tasks::retiredBinding, turnError::TurnError};
use anyhow::Result;
use coda_core::storage::ScopedFiles;
use rquickjs::{Context, Function, Module, Runtime};
use serde_json::json;

/// 使用与 TS 入口完全相同的清单契约。每次授权均从同一目录句柄读当前版本，不能沿替换后的链接授权。
pub(crate) fn project(files: &ScopedFiles) -> Result<ProjectBinding> {
    let bytes = files.read(".coda.json", 16 * 1024 * 1024)?;
    let rt = Runtime::new()?;
    rt.set_memory_limit(128 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    let ctx = Context::full(&rt)?;
    ctx.with(|ctx| -> Result<ProjectBinding> {
        let module = Module::declare(
            ctx.clone(),
            "coda:manifest",
            include_str!(concat!(env!("OUT_DIR"), "/manifest.js")),
        )?;
        let (module, init) = module.eval()?;
        init.finish::<()>()?;
        let parse: Function = module.get("parseProjectManifest")?;
        let input = ctx
            .json_parse(bytes)
            .map_err(|_| TurnError::bad("工程清单 .coda.json 不是有效的 JSON"))?;
        let value: rquickjs::Object = parse
            .call((input,))
            .map_err(|_| TurnError::bad("工程清单 .coda.json 格式无效，请检查项目配置"))?;
        let site: Option<String> = value.get("siteId")?;
        let siteId = site
            .map(|site| serde_json::from_value(json!(site)))
            .transpose()?;
        if retiredBinding(siteId) {
            let projectId = value.get("projectId")?;
            return Ok(ProjectBinding { projectId, cloud: false, siteId: None, userId: None });
        }
        Ok(ProjectBinding {
            projectId: value.get("projectId")?,
            cloud: value.get::<_, String>("origin")? == "cloud",
            siteId,
            userId: value.get("userId")?,
        })
    })
}
