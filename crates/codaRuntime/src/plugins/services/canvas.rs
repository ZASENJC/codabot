//! `canvas` 服务的参数表，对齐 `@coda/tool-canvas/runtime` 的 `canvasSchemas`。
use super::schema::{
    Field, Shape, defaulted, int, list, optional, parse, required, text, trimmed, unique,
};
use serde_json::{Map, Value, json};

const projection: &[&str] = &["label", "type", "position", "ports", "data", "outputs"];
const unbounded: usize = usize::MAX;

fn nodeId() -> Shape {
    text(1, 256)
}

fn position() -> Shape {
    Shape::Object(vec![
        required("x", Shape::Number),
        required("y", Shape::Number),
    ])
}

fn canvasId() -> Field {
    optional("canvasId", nodeId())
}

fn cursor() -> Field {
    optional("cursor", text(1, 4096))
}

fn limit(max: i64, value: i64) -> Field {
    defaulted("limit", int(1, max), json!(value))
}

fn batch(item: Vec<Field>) -> Shape {
    list(Shape::Object(item), 1, 64)
}

fn fields(action: &str) -> Option<Vec<Field>> {
    Some(match action {
        "getCanvas" => vec![
            canvasId(),
            optional(
                "include",
                list(Shape::Choice(&["canvases", "nodeTypes"]), 0, 2),
            ),
            cursor(),
            limit(100, 30),
        ],
        "findCanvasNodes" => vec![
            canvasId(),
            optional("query", text(0, 200)),
            optional("types", list(nodeId(), 0, 20)),
            optional("selectedOnly", Shape::Flag),
            cursor(),
            limit(100, 30),
        ],
        "getCanvasNodes" => vec![
            canvasId(),
            required("nodeIds", list(nodeId(), 1, 20)),
            defaulted(
                "fields",
                list(Shape::Choice(projection), 0, 6),
                json!(["label", "type", "position"]),
            ),
            optional("dataKeys", list(nodeId(), 1, 20)),
            optional("path", list(text(0, 256), 1, 64)),
            defaulted("valueOffset", int(0, i64::MAX), json!(0)),
            defaulted("valueLimit", int(1, 100), json!(30)),
            defaulted("textOffset", int(0, i64::MAX), json!(0)),
            defaulted("textLimit", int(1, 4000), json!(1000)),
            cursor(),
        ],
        "getCanvasEdges" => vec![
            canvasId(),
            optional("nodeIds", list(nodeId(), 1, 20)),
            defaulted(
                "direction",
                Shape::Choice(&["incoming", "outgoing", "both"]),
                json!("both"),
            ),
            cursor(),
            limit(200, 100),
        ],
        "getNodeTools" => vec![
            canvasId(),
            required("nodeIds", list(nodeId(), 1, 20)),
            optional("names", list(nodeId(), 1, 20)),
            cursor(),
            limit(50, 20),
        ],
        "addCanvas" => vec![optional("name", trimmed(1, 120))],
        "switchCanvas" => vec![required("canvasId", nodeId())],
        "renameCanvas" => vec![canvasId(), required("name", trimmed(1, 120))],
        "addNode" => vec![
            required("type", text(1, unbounded)),
            required("position", position()),
            optional("label", trimmed(1, 200)),
        ],
        "deleteNodes" => vec![required("nodeIds", list(nodeId(), 1, 64))],
        "moveNodes" => vec![required(
            "moves",
            batch(vec![
                required("nodeId", nodeId()),
                required("position", position()),
            ]),
        )],
        "renameNodes" => vec![required(
            "renames",
            batch(vec![
                required("nodeId", nodeId()),
                required("label", trimmed(1, 200)),
            ]),
        )],
        "connectNodes" => vec![required(
            "connections",
            batch(vec![
                required("source", nodeId()),
                required("sourceHandle", text(1, unbounded)),
                required("target", nodeId()),
                required("targetHandle", text(1, unbounded)),
            ]),
        )],
        "deleteEdges" => vec![required("edgeIds", list(text(1, 256), 1, 64))],
        "selectNodes" => vec![required("nodeIds", list(nodeId(), 0, unbounded))],
        "arrangeCanvas" => vec![],
        "fitCanvas" => vec![optional("nodeIds", list(nodeId(), 0, unbounded))],
        "nodeTools" => vec![
            required("nodeId", nodeId()),
            required("name", text(1, 69)),
            required("args", Shape::Record),
        ],
        _ => return None,
    })
}

fn nodeFunction(name: &str) -> bool {
    name.strip_prefix("node:").is_some_and(|rest| {
        rest.len() <= 64
            && rest.starts_with(|c: char| c.is_ascii_lowercase())
            && rest.chars().all(|c| c.is_ascii_alphanumeric())
    })
}

/// 返回页面要收到的参数（含默认值）；未知操作返回 None。
pub(crate) fn arguments(action: &str, args: Map<String, Value>) -> Option<Result<Value, String>> {
    let fields = fields(action)?;
    Some(parse(fields, args).and_then(|out| {
        match action {
            "getCanvasNodes" | "getNodeTools" if !unique(out.get("nodeIds")) => {
                return Err("nodeIds 不能重复，请先去重".into());
            }
            "nodeTools" if !out["name"].as_str().is_some_and(nodeFunction) => {
                return Err("服务参数无效：name".into());
            }
            _ => {}
        }
        if action == "getCanvasNodes" {
            match out.get("path") {
                Some(path) => {
                    if !path[0].as_str().is_some_and(|s| projection.contains(&s)) {
                        return Err("path 必须从节点投影字段开始".into());
                    }
                    if path.to_string().len() > 2048 {
                        return Err("path 的 JSON UTF-8 长度不能超过 2048 字节".into());
                    }
                }
                None if out["textOffset"] != 0 || out["valueOffset"] != 0 => {
                    return Err("textOffset 或 valueOffset 大于 0 时必须提供 path".into());
                }
                None => {}
            }
        }
        Ok(out)
    }))
}
