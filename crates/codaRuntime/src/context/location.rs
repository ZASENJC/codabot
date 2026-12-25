//! 手机给出的精确坐标只供当轮使用。下一轮起，模型只看到街道级地址，原始行仍在会话文件里。
//! 以当前位置查到的附近地点和路线也去掉坐标与距离，几处合在一起能推算出用户的位置。
use serde_json::{Value, json};
use std::collections::HashSet;

/// 当前分支上需要补写的编辑行。`pending` 是同一批将写入的其他编辑，已处理的行不再改。
pub(crate) fn locationEdits(branch: &[&Value], pending: &[Value]) -> Vec<Value> {
    let edited: HashSet<&str> = branch
        .iter()
        .copied()
        .chain(pending)
        .filter(|r| r["type"] == "context_edit")
        .filter_map(|r| r["targetId"].as_str())
        .collect();
    branch
        .iter()
        .filter(|r| {
            let message = &r["message"];
            r["type"] == "message"
                && message["role"] == "toolResult"
                && match message["toolName"].as_str() {
                    Some("currentLocation") => !message["details"]["location"].is_null(),
                    // 指定了地点时带有 near，与用户的位置无关。
                    Some("nearbyPlaces") => {
                        message["details"]["near"].is_null()
                            && message["details"]["pois"].as_array().is_some_and(|p| !p.is_empty())
                    }
                    // 起终点可能是模型用读到的位置填的，分不清时一律去掉。
                    Some("planRoute") => message["details"]["routes"].is_array(),
                    _ => false,
                }
        })
        .filter_map(|r| {
            let id = r["id"].as_str().filter(|id| !edited.contains(id))?;
            let mut kept = r["message"]["details"].as_object()?.clone();
            kept.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "country"
                        | "province"
                        | "city"
                        | "district"
                        | "street"
                        | "pois"
                        | "origin"
                        | "destination"
                )
            });
            for place in kept.get_mut("pois").and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(place) = place.as_object_mut() {
                    place.remove("location");
                    place.remove("distance");
                }
            }
            for end in ["origin", "destination"] {
                if let Some(place) = kept.get_mut(end).and_then(Value::as_object_mut) {
                    place.remove("location");
                }
            }
            kept.insert(
                "note".into(),
                json!("Earlier reading; coordinates removed. Query again if they are needed."),
            );
            let text = Value::Object(kept).to_string();
            Some(json!({"type":"context_edit","targetId":id,
                "replacement":{"content":[{"type":"text","text":text}]}}))
        })
        .collect()
}
