//! v2 工具包的首行清单与源码预处理。清单只是申请，是否放行由 `grant` 决定。
use coda_contracts::{PluginManifestV2, PluginManifestV2Type};
use serde_json::{Map, Value};

const headerPrefix: &str = "/*! codaTool:";
const clientPrefix: &str = "/*! codaToolClient:";

pub(crate) struct Parsed {
    pub manifest: PluginManifestV2,
    /// 送入 QuickJS 的源码：保留首行清单注释，界面组件行替换为空行以保持行号。
    pub source: String,
}

pub(crate) fn parse(id: &str, bytes: &[u8]) -> Result<Parsed, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "插件文件不是 UTF-8")?;
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim_end_matches('\r');
    let json = first
        .strip_prefix(headerPrefix)
        .and_then(|s| s.strip_suffix(" */"))
        .ok_or("插件缺少有效的文件头元数据")?;
    let manifest: PluginManifestV2 =
        serde_json::from_str(json).map_err(|_| "插件清单不是有效的 v2 清单")?;
    if manifest.schema_version != 2
        || manifest.api_version != 2
        || manifest.backend != "esm"
        || manifest.type_ != PluginManifestV2Type::Tool
    {
        return Err("插件清单版本或类型不符".into());
    }
    if manifest.name.as_str() != id {
        return Err("插件文件名与清单名称不一致".into());
    }
    let tail = if rest.starts_with(clientPrefix) {
        rest.split_once('\n').map_or("", |(_, tail)| tail)
    } else {
        rest
    };
    Ok(Parsed {
        manifest,
        source: format!("{first}\n\n{tail}"),
    })
}

/// 与 v1 `getToolConfig` 相同：清单默认值被已保存的配置逐字段覆盖。
pub(crate) fn config(manifest: &PluginManifestV2, saved: Option<&Value>) -> Map<String, Value> {
    let mut config: Map<String, Value> = manifest
        .config_rules
        .iter()
        .filter_map(|rule| {
            let field = rule.get("field")?.0.as_str()?;
            Some((field.to_owned(), rule.get("value")?.0.clone()))
        })
        .collect();
    if let Some(Value::Object(saved)) = saved {
        config.extend(saved.clone());
    }
    config
}
