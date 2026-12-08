//! 设备保密与受限设置保护、Magpie 临时选择清理、节点菜单清理。
//! 行为对齐 `apps/desktop/server/src/lib/restrictedSettings.ts`、`utils/desktop/magpieBridge.ts` 与 `utils/conf/index.ts`。
use super::store::StoreError;
use crate::{
    approval::{redactSecrets, secretKey, truthy},
    tools::trimJs,
};
use coda_core::storage::{FileKind, ScopedFiles};
use rquickjs::{Context, Function, Module, Runtime};
use serde_json::{Map, Value};
use std::{collections::HashSet, path::Path};

const secretDenied: &str = "本机凭据只能在电脑本机上修改";

/// 受配对设备保护的顶层设置键；顺序与 `lib/restrictedSettings.ts` 完全一致。
const protectedSettings: &[(&str, &str)] = &[
    ("mcp", "MCP 配置只能在电脑本机上修改"),
    ("agentSystemPrompt", "系统提示词只能在电脑本机上修改"),
    ("agent", "对话内核只能在电脑本机上切换"),
    ("botPermissionMode", "权限模式只能在电脑本机上切换"),
    ("desktopUpdateSource", "更新源只能在电脑本机上修改"),
    ("desktopUpdateCustomUrl", "更新源只能在电脑本机上修改"),
    ("personalization", "全局个性化配置只能在电脑本机上修改"),
    ("memory", "全局记忆配置只能在电脑本机上修改"),
    ("ffmpeg", "FFmpeg 运行环境只能在电脑本机上修改"),
    ("workbench", "工作台开关只能在电脑本机上修改"),
    ("deviceLink", "后台常驻与自启设置只能在电脑本机上修改"),
    ("news", "资讯配置只能在电脑本机上修改"),
];

/// 与 Node `isDeepStrictEqual` 对 JSON 值的语义一致：数字按 IEEE 754 数值比较，对象键顺序无关。
fn deepEq(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a == b,
        (Some(Value::String(a)), Some(Value::String(b))) => a == b,
        (Some(Value::Number(a)), Some(Value::Number(b))) => {
            a == b || (a.as_f64().is_some() && a.as_f64() == b.as_f64())
        }
        (Some(Value::Array(a)), Some(Value::Array(b))) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(x, y)| deepEq(Some(x), Some(y)))
        }
        (Some(Value::Object(a)), Some(Value::Object(b))) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(k, v)| b.get(k).is_some_and(|bv| deepEq(Some(v), Some(bv))))
        }
        _ => false,
    }
}

fn redactOpt(value: Option<&Value>) -> Option<Value> {
    value.map(redactSecrets)
}

fn restoreSecrets(
    incoming: Option<&Value>,
    current: Option<&Value>,
) -> Result<Option<Value>, StoreError> {
    let redactedCurrent = redactOpt(current);
    if deepEq(incoming, redactedCurrent.as_ref()) {
        return Ok(current.cloned());
    }
    let currentHasSecret = !deepEq(redactedCurrent.as_ref(), current);
    let inArray = matches!(incoming, Some(Value::Array(_)));
    let curArray = matches!(current, Some(Value::Array(_)));
    let inObj = matches!(incoming, Some(Value::Object(_)));
    let curObj = matches!(current, Some(Value::Object(_)));
    if currentHasSecret && (inArray != curArray || inObj != curObj) {
        return Err(StoreError::forbidden(secretDenied));
    }
    if let Some(Value::Array(arr)) = incoming {
        let previous = current.and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        for old in previous.iter().skip(arr.len()) {
            restoreSecrets(None, Some(old))?;
        }
        let mut out = Vec::with_capacity(arr.len());
        for (index, item) in arr.iter().enumerate() {
            let restored = restoreSecrets(Some(item), previous.get(index))?;
            out.push(restored.unwrap_or(Value::Null));
        }
        return Ok(Some(Value::Array(out)));
    }
    let Some(Value::Object(record)) = incoming else {
        if currentHasSecret && !deepEq(incoming, current) {
            return Err(StoreError::forbidden(secretDenied));
        }
        return Ok(incoming.cloned());
    };
    let previous = current.and_then(Value::as_object);
    let mut keys: Vec<&str> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for k in record.keys() {
        if seen.insert(k.as_str()) {
            keys.push(k.as_str());
        }
    }
    if let Some(prev) = previous {
        for k in prev.keys() {
            if seen.insert(k.as_str()) {
                keys.push(k.as_str());
            }
        }
    }
    let mut out = Map::new();
    for key in keys {
        let value = record.get(key);
        let old = previous.and_then(|p| p.get(key));
        if secretKey(key) {
            let masked = Value::String(if old.is_some_and(truthy) {
                "[REDACTED]".into()
            } else {
                String::new()
            });
            if !deepEq(value, old) && !deepEq(value, Some(&masked)) {
                return Err(StoreError::forbidden(secretDenied));
            }
            if let Some(oldVal) = old {
                out.insert(key.to_owned(), oldVal.clone());
            }
        } else {
            let restored = restoreSecrets(value, old)?;
            if record.contains_key(key)
                && let Some(val) = restored
            {
                out.insert(key.to_owned(), val);
            }
        }
    }
    Ok(Some(Value::Object(out)))
}

/// 同账号接力回存时保留脱敏凭据的原值；不允许通过接力修改或删除通用设置里的凭据占位。
pub(super) fn keepDeviceSecrets(
    incoming: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Result<Map<String, Value>, StoreError> {
    let incomingVal = Value::Object(incoming.clone());
    let currentVal = Value::Object(current.clone());
    match restoreSecrets(Some(&incomingVal), Some(&currentVal))? {
        Some(Value::Object(map)) => Ok(map),
        _ => Ok(Map::new()),
    }
}

/// 同账号接力禁止修改本机后台常驻与自启设置；原样带回旧值时正常放行。
pub(super) fn protectRelayLocalSettings(
    incoming: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Result<(), StoreError> {
    if !deepEq(incoming.get("deviceLink"), current.get("deviceLink")) {
        return Err(StoreError::forbidden(
            "后台常驻与自启设置只能在电脑本机上修改",
        ));
    }
    Ok(())
}

/// 本地配对设备保护：不允许改受保护顶层键，并保留脱敏凭据原值。
pub(super) fn protectDeviceSettings(
    incoming: &Map<String, Value>,
    current: &Map<String, Value>,
) -> Result<Map<String, Value>, StoreError> {
    let currentVal = Value::Object(current.clone());
    let visibleVal = redactSecrets(&currentVal);
    let visible = visibleVal.as_object();
    for &(key, message) in protectedSettings {
        let inField = incoming.get(key);
        let visField = visible.and_then(|m| m.get(key));
        let curField = current.get(key);
        if !deepEq(inField, visField) && !deepEq(inField, curField) {
            return Err(StoreError::forbidden(message));
        }
    }
    let restored = keepDeviceSecrets(incoming, current)?;
    let mut out = Map::new();
    for (key, value) in restored {
        if protectedSettings.iter().any(|(k, _)| *k == key) {
            if let Some(cur) = current.get(&key) {
                out.insert(key, cur.clone());
            }
        } else {
            out.insert(key, value);
        }
    }
    Ok(out)
}

/// 与 `packages/contracts/src/customModel.ts` + `utils/desktop/magpieBridge.ts` 的 `isMagpieModelId` 一致。
pub(super) fn isMagpieModelId(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .and_then(|s| trimJs(s).strip_prefix("custom:magpie:"))
        .is_some_and(|rest| {
            !rest.is_empty() && !rest.contains(',') && !rest.chars().any(char::is_whitespace)
        })
}

/// 保护磁盘 `settings.botLastModel` 不被临时选用的 `custom:magpie:*` 覆盖。
pub(super) fn sanitizePersistedBotLastModel(
    incoming: &mut Map<String, Value>,
    previous: &Map<String, Value>,
) {
    let incomingModelId = incoming
        .get("botLastModel")
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("modelId"));
    if !isMagpieModelId(incomingModelId) {
        return;
    }
    let prevPick = previous.get("botLastModel");
    let prevModelId = prevPick
        .and_then(Value::as_object)
        .and_then(|obj| obj.get("modelId"));
    let keepPrevious = prevModelId
        .and_then(Value::as_str)
        .is_some_and(|s| !trimJs(s).is_empty())
        && !isMagpieModelId(prevModelId);
    if keepPrevious && let Some(prev) = prevPick {
        incoming.insert("botLastModel".into(), prev.clone());
    } else {
        incoming.remove("botLastModel");
    }
}

/// 清理 `settings.general.nodeMenu`，返回是否发生改动；逻辑与 `utils/conf/index.ts` 一致。
pub(super) fn cleanNodeMenu(
    settings: &mut Map<String, Value>,
    data: &Path,
) -> Result<bool, StoreError> {
    let Some(general) = settings.get_mut("general").and_then(Value::as_object_mut) else {
        return Ok(false);
    };
    let Some(existing) = general.get("nodeMenu") else {
        return Ok(false);
    };
    let files = ScopedFiles::openUnleased(data)?;
    let entries = match files.list("nodes") {
        Ok(list) => list,
        Err(error) if error.code() == "ENOENT" => Vec::new(),
        Err(error) => return Err(error.into()),
    };
    let types: Vec<String> = entries
        .iter()
        .filter(|e| e.kind == FileKind::File)
        .filter_map(|e| e.name.strip_suffix(".umd.js"))
        .filter(|name| {
            name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                && name.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        .map(|name| format!("remote-{name}"))
        .collect();

    let existingJson = serde_json::to_string(existing).map_err(|_| StoreError {
        status: 500,
        code: None,
        message: "节点菜单无效".into(),
    })?;
    let typesJson = serde_json::to_string(&types).map_err(|_| StoreError {
        status: 500,
        code: None,
        message: "节点菜单无效".into(),
    })?;

    let cleanedJson = runNodeMenuSerializer(&existingJson, &typesJson).map_err(|_| StoreError {
        status: 500,
        code: None,
        message: "节点菜单无效".into(),
    })?;
    let cleaned: Value = serde_json::from_str(&cleanedJson).map_err(|_| StoreError {
        status: 500,
        code: None,
        message: "节点菜单无效".into(),
    })?;

    if cleaned.as_array().is_some_and(Vec::is_empty) {
        general.remove("nodeMenu");
        return Ok(true);
    }
    if existingJson == cleanedJson {
        return Ok(false);
    }
    general.insert("nodeMenu".into(), cleaned);
    Ok(true)
}

fn runNodeMenuSerializer(menuJson: &str, typesJson: &str) -> anyhow::Result<String> {
    let rt = Runtime::new()?;
    rt.set_memory_limit(64 * 1024 * 1024);
    rt.set_max_stack_size(512 * 1024);
    Context::full(&rt)?.with(|ctx| {
        let module = Module::declare(
            ctx.clone(),
            "coda:nodeMenu",
            include_str!(concat!(env!("OUT_DIR"), "/nodeMenu.js")),
        )?;
        let (module, init) = module.eval()?;
        init.finish::<()>()?;
        let serialize: Function = module.get("serializeNodeMenu")?;
        let apply: Function = ctx.eval(
            "(serialize,menu,types)=>JSON.stringify(serialize(menu,new Set(types)))",
        )?;
        let text: String = apply.call((
            serialize,
            ctx.json_parse(menuJson)?,
            ctx.json_parse(typesJson)?,
        ))?;
        Ok(text)
    })
}
