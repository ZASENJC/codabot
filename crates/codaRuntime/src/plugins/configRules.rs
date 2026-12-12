//! 插件配置表单的共享遍历顺序。先处理父项，再访问 children，最后按声明顺序访问 control 各分支。
//! 原生默认值和 v2 安装预检会忽略无效的叶子，构建器和节点校验仍按各自的契约报错。
use coda_contracts::PluginManifestV2;
use serde_json::{Map, Value};
use std::collections::BTreeSet;

/// 每个返回项表示一层子规则和它是否来自条件分支。调用方决定如何处理非对象子项。
pub(super) fn branches<'a>(
    children: Option<&'a Value>,
    controls: Option<&'a Value>,
) -> impl Iterator<Item = (&'a [Value], bool)> {
    let direct = children
        .and_then(Value::as_array)
        .map(|items| (items.as_slice(), false));
    let conditional = controls
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|branch| branch.get("rule").and_then(Value::as_array))
        .map(|items| (items.as_slice(), true));
    direct.into_iter().chain(conditional)
}

/// v2 清单的根项使用契约包装的 JSON，子项和原生表单是普通 JSON。借用节点，避免克隆整棵规则树。
fn visitFields<'a>(
    get: &dyn Fn(&str) -> Option<&'a Value>,
    record: &mut impl FnMut(&str, Option<&Value>),
) {
    if let Some(name) = get("field").and_then(Value::as_str) {
        record(name, get("value"));
    }
    for (items, _) in branches(get("children"), get("control")) {
        for item in items.iter().filter_map(Value::as_object) {
            visitFields(&|name| item.get(name), record);
        }
    }
}

/// 原生工具允许已保存的键覆盖声明默认值，也保留历史配置中额外的键。
pub fn mergeRuleDefaults(rules: &[Value], saved: Option<&Value>) -> Map<String, Value> {
    let mut merged = Map::new();
    for rule in rules.iter().filter_map(Value::as_object) {
        visitFields(&|name| rule.get(name), &mut |name, value| {
            if let Some(value) = value {
                merged.insert(name.to_owned(), value.clone());
            }
        });
    }
    if let Some(Value::Object(saved)) = saved {
        merged.extend(saved.clone());
    }
    merged
}

/// v2 预检还需要没有默认值的字段名。运行时读取既有清单的规则留在 manifest::config。
pub(super) fn installationDefaults(
    manifest: &PluginManifestV2,
) -> (Map<String, Value>, BTreeSet<String>) {
    let mut defaults = Map::new();
    let mut fields = BTreeSet::new();
    for rule in &manifest.config_rules {
        visitFields(
            &|name| rule.get(name).map(|value| &value.0),
            &mut |name, value| {
                fields.insert(name.to_owned());
                if let Some(value) = value {
                    defaults.insert(name.to_owned(), value.clone());
                }
            },
        );
    }
    (defaults, fields)
}
