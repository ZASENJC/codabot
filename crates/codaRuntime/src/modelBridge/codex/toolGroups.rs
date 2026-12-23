//! 只在模型侧合并超量工具定义。Codex 仍收到逐个原始调用，负责校验、授权和执行。
use super::{
    Block, Failure, HashMap, HashSet, Map, ModelReply, ToolCollector, ToolDefinition, Value, json,
};

#[derive(Default)]
pub(super) struct ToolGroups {
    direct: HashSet<String>,
    groupOf: HashMap<String, String>,
}

impl ToolGroups {
    pub(super) fn pack(collector: &mut ToolCollector, input: &Value) -> Result<Self, Failure> {
        let mut groups = Self::default();
        let count = collector.out.len();
        if count <= 256 {
            return Ok(groups);
        }

        // 本机内核提示词会点名调用 Coda 的入口。兼容命名空间和已展平的 MCP 名称。
        let codaEntry = |name: &str| {
            matches!(
                name.rsplit("__").next(),
                Some("findCodaTools" | "callCodaTool" | "readConversation" | "recallMemory")
            )
        };
        // 其余按注册顺序分组，连同独立工具最多 128 项。
        collector.out.sort_by_key(|tool| !codaEntry(&tool.name));
        let mut members = Vec::new();
        for tool in std::mem::take(&mut collector.out) {
            let origin = &collector.toolOrigins[&tool.name];
            let native = origin.namespace.is_none() && !tool.name.starts_with("mcp__");
            if groups.direct.len() < 64
                && (native || codaEntry(&tool.name) || collector.customTools.contains(&tool.name))
            {
                groups.direct.insert(tool.name.clone());
                collector.out.push(tool);
            } else {
                members.push(tool);
            }
        }

        // 不能与真实工具或本轮已不再提供的历史调用同名。
        let history: HashSet<_> = input
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| item["name"].as_str())
            .collect();
        // 对整个请求累计新增字节，防止大量短引用各自展开为很长的工具名。
        let mut remaining = super::responsesBodyLimit;
        let mut serial = 0;
        let width = members.len().div_ceil(64).max(8);
        let mut members = members.into_iter().peekable();
        while members.peek().is_some() {
            let name = loop {
                serial += 1;
                let name = format!("coda_tool_group_{serial}");
                if !collector.toolOrigins.contains_key(&name) && !history.contains(name.as_str()) {
                    break name;
                }
            };
            let mut properties = Map::new();
            for tool in members.by_ref().take(width) {
                groups.groupOf.insert(tool.name.clone(), name.clone());
                let mut schema = Value::Object(tool.parameters);
                let key = tool.name.replace('~', "~0").replace('/', "~1");
                rebaseRefs(&mut schema, &format!("#/properties/{key}"), &mut remaining)?;
                if !tool.description.is_empty() {
                    let mut description = tool.description;
                    if let Some(extra) = schema["description"]
                        .as_str()
                        .filter(|s| !s.is_empty() && *s != description)
                    {
                        description.push('\n');
                        description.push_str(extra);
                    }
                    schema["description"] = Value::String(description);
                }
                properties.insert(tool.name, schema);
            }
            collector.out.push(ToolDefinition {
                name,
                description: "Call exactly one tool. Pass its name as the only key and its arguments as the value.".into(),
                parameters: Map::from_iter([
                    ("type".into(), json!("object")),
                    ("properties".into(), Value::Object(properties)),
                    ("minProperties".into(), json!(1)),
                    ("maxProperties".into(), json!(1)),
                    ("additionalProperties".into(), json!(false)),
                ]),
            });
        }

        tracing::info!(
            count,
            sent = collector.out.len(),
            "Codex 模型桥已合并工具定义"
        );
        Ok(groups)
    }

    pub(super) fn historyName(&self, wire: &str, args: &mut Map<String, Value>) -> String {
        let Some(group) = self.groupOf.get(wire) else {
            return wire.to_owned();
        };
        let original = std::mem::take(args);
        args.insert(wire.to_owned(), Value::Object(original));
        group.clone()
    }

    pub(super) fn unpack(&self, reply: &mut ModelReply) -> Result<(), Failure> {
        if self.groupOf.is_empty() {
            return Ok(());
        }
        let invalid = || {
            Failure::new(
                422,
                "INVALID_RESPONSE",
                "模型返回了无效的工具组调用，请每次只选组内的一个工具",
            )
        };
        for block in &mut reply.blocks {
            let Block::ToolCall { call } = block else {
                continue;
            };
            // 有些模型直接用成员名发起调用。只接受本轮唯一的线名，不猜测命名空间或别名。
            if self.direct.contains(&call.name) || self.groupOf.contains_key(&call.name) {
                continue;
            }
            let mut entries = std::mem::take(&mut call.args).into_iter();
            let Some((member, Value::Object(args))) = entries.next() else {
                return Err(invalid());
            };
            if entries.next().is_some() || self.groupOf.get(&member) != Some(&call.name) {
                return Err(invalid());
            }
            call.name = member;
            call.args = args;
        }
        Ok(())
    }
}

// 子树原先是独立的参数 Schema。带自己标识的子 Schema 仍有独立的引用基址。
fn rebaseRefs(value: &mut Value, base: &str, remaining: &mut usize) -> Result<(), Failure> {
    match value {
        Value::Object(fields) if !fields.get("$id").is_some_and(Value::is_string) => {
            for (key, child) in fields {
                if key == "$ref"
                    && let Value::String(reference) = child
                {
                    if reference == "#" || reference.starts_with("#/") {
                        *remaining = remaining.checked_sub(base.len() - 1).ok_or_else(|| {
                            Failure::invalid("工具参数的引用展开过大，请减少启用的工具或缩短工具名")
                        })?;
                        reference.replace_range(..1, base);
                    }
                } else if matches!(
                    key.as_str(),
                    "properties"
                        | "patternProperties"
                        | "$defs"
                        | "definitions"
                        | "dependentSchemas"
                ) {
                    if let Some(entries) = child.as_object_mut() {
                        for item in entries.values_mut() {
                            rebaseRefs(item, base, remaining)?;
                        }
                    }
                } else if !matches!(key.as_str(), "examples" | "enum" | "default" | "const") {
                    rebaseRefs(child, base, remaining)?;
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                rebaseRefs(item, base, remaining)?;
            }
        }
        _ => {}
    }
    Ok(())
}
