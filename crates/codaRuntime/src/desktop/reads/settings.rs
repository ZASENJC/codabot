use super::*;
use anyhow::{Context as _, Result};
use coda_core::storage::FileKind;
use rquickjs::{Context, Function, Module, Runtime};
use std::path::Path;

/// 复用已安装节点的命名规则与契约序列化；GET 只投影当前设置，避免覆盖并发编辑。
pub(super) fn cleanMenu(settings: &mut Value, data: &Path) -> Result<()> {
    let Some(general) = settings.get_mut("general").and_then(Value::as_object_mut) else {
        return Ok(());
    };
    let Some(menu) = general.get("nodeMenu") else {
        return Ok(());
    };
    let files = ScopedFiles::openUnleased(data)?;
    let entries = match files.list("nodes") {
        Ok(v) => v,
        Err(e) if e.code() == "ENOENT" => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let types = entries
        .iter()
        .filter(|e| e.kind == FileKind::File)
        .filter_map(|e| e.name.strip_suffix(".umd.js"))
        .filter(|name| {
            name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && name.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .map(|name| format!("remote-{name}"))
        .collect::<Vec<_>>();
    let rt = Runtime::new()?;
    rt.set_memory_limit(64 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    let cleaned = Context::full(&rt)?.with(|ctx| -> Result<Value> {
        let module = Module::declare(
            ctx.clone(),
            "coda:nodeMenu",
            include_str!(concat!(env!("OUT_DIR"), "/nodeMenu.js")),
        )?;
        let (module, init) = module.eval()?;
        init.finish::<()>()?;
        let serialize: Function = module.get("serializeNodeMenu")?;
        let apply: Function =
            ctx.eval("(serialize,menu,types)=>JSON.stringify(serialize(menu,new Set(types)))")?;
        let text: String = apply.call((
            serialize,
            ctx.json_parse(menu.to_string())?,
            ctx.json_parse(serde_json::to_string(&types)?)?,
        ))?;
        serde_json::from_str(&text).context("节点菜单无效")
    })?;
    if cleaned.as_array().is_some_and(Vec::is_empty) {
        general.remove("nodeMenu");
    } else {
        general.insert("nodeMenu".into(), cleaned);
    }
    Ok(())
}
