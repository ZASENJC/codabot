//! `GET /api/agent/mentionSource`：提及素材与离线工作台索引，对照 `routes/agent/mentionSource.ts`、
//! `agent/mentionFiles.ts` 与 `@coda/contracts/agent/mentionSources`。
use super::{
    super::{
        Caller, Control, Fail, Out,
        files::{
            assets::{assetsRoot, compareNames, maxAssetBytes, mentionAssetType, queryAssets},
            fsPath::{self, badRequest, fail, ioFail},
        },
        invalidField, queryMap, text, unavailable,
    },
    resolveAgentWorkspace,
};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::http::{StatusCode, request::Parts};
use parking_lot::Mutex;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::UNIX_EPOCH,
};
use uuid::Uuid;

const maxCanvasBytes: u64 = 256 * 1024 * 1024;
const maxCanvasCacheEntries: usize = 2;
const maxMentionTextBytes: usize = 400_000;
const maxMentionTextUnits: usize = 100_000;
const maxNodeScanPerPage: usize = 2000;
const maxSafeInteger: i64 = 9_007_199_254_740_991;

static canvasHeaderRe: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""codaCanvas"\s*:\s*true\s*[,}]"#).unwrap());

struct StoredCanvas {
    revision: String,
    nodes: Vec<Value>,
    byId: HashMap<String, usize>,
}

struct CachedCanvas {
    path: PathBuf,
    revision: String,
    bytes: u64,
    value: Arc<StoredCanvas>,
}

// ACT: 离线工作台仅在服务端解析；最多缓存两份、源文件合计 256 MB，每次查询重新核对 mtime/size。
static canvasCache: LazyLock<Mutex<Vec<CachedCanvas>>> = LazyLock::new(Default::default);

struct CancelOnDrop(Arc<AtomicBool>);
impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

fn checkCancelled(cancelled: &AtomicBool) -> Result<(), Fail> {
    if cancelled.load(Ordering::Relaxed) {
        Err(fail(StatusCode::REQUEST_TIMEOUT, "查询已取消"))
    } else {
        Ok(())
    }
}

fn optionalText(map: &Map<String, Value>, key: &str, min: usize, max: usize) -> Result<Option<String>, Fail> {
    if !map.contains_key(key) {
        return Ok(None);
    }
    Ok(Some(text(map, key, min, max)?.to_owned()))
}

fn parseLimit(map: &Map<String, Value>) -> Result<Option<usize>, Fail> {
    let Some(raw) = map.get("limit") else {
        return Ok(None);
    };
    let Some(s) = raw.as_str() else {
        return Err(invalidField("limit"));
    };
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return Err(invalidField("limit"));
    }
    let parsed: i64 = trimmed.parse().map_err(|_| invalidField("limit"))?;
    if !(1..=50).contains(&parsed) {
        return Err(invalidField("limit"));
    }
    Ok(Some(parsed as usize))
}

fn sliceUtf16Prefix(input: &str, maxUnits: usize) -> String {
    let mut out = String::new();
    let mut used = 0usize;
    for ch in input.chars() {
        let len = ch.len_utf16();
        if used + len > maxUnits {
            break;
        }
        out.push(ch);
        used += len;
    }
    out
}

fn sliceUtf16Suffix(input: &str, maxUnits: usize) -> String {
    let total = input.encode_utf16().count();
    if total <= maxUnits {
        return input.to_owned();
    }
    let skip = total - maxUnits;
    let mut skipped = 0usize;
    let mut startByte = input.len();
    for (idx, ch) in input.char_indices() {
        if skipped >= skip {
            startByte = idx;
            break;
        }
        skipped += ch.len_utf16();
    }
    input[startByte..].to_owned()
}

fn decodeMentionText(bytes: &[u8]) -> Result<String, Fail> {
    let decodeUtf16 = |rest: &[u8], read: fn([u8; 2]) -> u16| -> Option<String> {
        let (pairs, trailing) = rest.as_chunks::<2>();
        if !trailing.is_empty() {
            return None;
        }
        String::from_utf16(&pairs.iter().map(|&p| read(p)).collect::<Vec<_>>()).ok()
    };
    let decoded = match bytes {
        [0xff, 0xfe, rest @ ..] => decodeUtf16(rest, u16::from_le_bytes),
        [0xfe, 0xff, rest @ ..] => decodeUtf16(rest, u16::from_be_bytes),
        [0xef, 0xbb, 0xbf, rest @ ..] => std::str::from_utf8(rest).ok().map(str::to_owned),
        _ => std::str::from_utf8(bytes).ok().map(str::to_owned),
    };
    match decoded.filter(|text| !text.contains('\0')) {
        Some(text) => Ok(text),
        None => Err(badRequest(
            "文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先转换编码后重试",
        )),
    }
}

fn readMentionText(root: &Path, relativePath: &str) -> Result<String, Fail> {
    let target = fsPath::resolve(root, relativePath, false)?;
    let info = fs::metadata(&target).map_err(ioFail)?;
    if !info.is_file() || info.len() > maxMentionTextBytes as u64 {
        return Err(badRequest("文本引用最多支持 100000 个字符，请缩小内容后重试"));
    }
    let bytes = fs::read(&target).map_err(ioFail)?;
    if bytes.len() > maxMentionTextBytes {
        return Err(badRequest("文本引用最多支持 100000 个字符，请缩小内容后重试"));
    }
    let text = decodeMentionText(&bytes)?;
    if text.encode_utf16().count() > maxMentionTextUnits {
        return Err(badRequest("文本引用最多支持 100000 个字符，请缩小内容后重试"));
    }
    Ok(text)
}

fn fileRevision(meta: &fs::Metadata) -> String {
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{mtime}:{}", meta.len())
}

fn readCanvas(directory: &Path, canvasId: &str) -> Result<Arc<StoredCanvas>, Fail> {
    let target = fsPath::resolve(directory, canvasId, false)?;
    let info = fs::metadata(&target).map_err(ioFail)?;
    if !info.is_file() || info.len() > maxCanvasBytes {
        return Err(badRequest("工作台文件无效或超过 256 MB 的读取上限"));
    }
    let revision = fileRevision(&info);
    {
        let mut cache = canvasCache.lock();
        if let Some(pos) = cache
            .iter()
            .position(|entry| entry.path == target && entry.revision == revision)
        {
            let entry = cache.remove(pos);
            let value = entry.value.clone();
            cache.push(entry);
            return Ok(value);
        }
    }

    let bytes = fs::read(&target).map_err(ioFail)?;
    let canvas: Value = serde_json::from_slice(&bytes)
        .map_err(|_| badRequest("文件不是有效工作台"))?;
    let latest = fs::metadata(&target).map_err(ioFail)?;
    if fileRevision(&latest) != revision {
        return Err(fail(StatusCode::CONFLICT, "工作台正在保存，请重试"));
    }
    let Some(obj) = canvas.as_object() else {
        return Err(badRequest("文件不是有效工作台"));
    };
    if obj.get("codaCanvas") != Some(&Value::Bool(true)) {
        return Err(badRequest("文件不是有效工作台"));
    }
    let Some(rawNodes) = obj.get("nodes").and_then(Value::as_array) else {
        return Err(badRequest("文件不是有效工作台"));
    };
    let mut nodes = Vec::new();
    let mut byId = HashMap::new();
    for node in rawNodes {
        if let Some(id) = node.as_object().and_then(|n| n.get("id")).and_then(Value::as_str) {
            let idx = nodes.len();
            nodes.push(node.clone());
            byId.insert(id.to_owned(), idx);
        }
    }
    let stored = Arc::new(StoredCanvas {
        revision: revision.clone(),
        nodes,
        byId,
    });
    {
        let mut cache = canvasCache.lock();
        cache.retain(|entry| entry.path != target);
        cache.push(CachedCanvas {
            path: target,
            revision,
            bytes: info.len(),
            value: stored.clone(),
        });
        while cache.len() > maxCanvasCacheEntries
            || cache.iter().map(|entry| entry.bytes).sum::<u64>() > maxCanvasBytes
        {
            cache.remove(0);
        }
    }
    Ok(stored)
}

fn nodeData(node: &Value) -> Option<&Map<String, Value>> {
    node.as_object()?.get("data")?.as_object()
}

fn mentionNodeName(node: &Value) -> String {
    let label = nodeData(node)
        .and_then(|d| d.get("label"))
        .or_else(|| node.get("label"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| node["id"].as_str().unwrap_or_default());
    sliceUtf16Prefix(label, 255)
}

enum OutputContent {
    Value(Value),
    TextPath(String),
}

struct OutputValue {
    dataType: String,
    content: OutputContent,
}

fn isSafeInteger(value: &Value) -> bool {
    if let Some(n) = value.as_i64() {
        return n.unsigned_abs() <= maxSafeInteger as u64;
    }
    if let Some(n) = value.as_u64() {
        return n <= maxSafeInteger as u64;
    }
    value
        .as_f64()
        .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= maxSafeInteger as f64)
}

fn mentionOutputValue(node: &Value, outputId: &str) -> Option<OutputValue> {
    let data = nodeData(node);
    if let Some(output) = data
        .and_then(|d| d.get("outputs"))
        .and_then(Value::as_object)
        .and_then(|outputs| outputs.get(outputId))
        .and_then(Value::as_object)
        && let Some(dataType) = output.get("dataType").and_then(Value::as_str)
        && let Some(val) = output.get("value")
    {
        match dataType {
            "STRING" if val.is_string() => {
                return Some(OutputValue {
                    dataType: "STRING".into(),
                    content: OutputContent::Value(val.clone()),
                });
            }
            "BOOLEAN" if val.is_boolean() => {
                return Some(OutputValue {
                    dataType: "BOOLEAN".into(),
                    content: OutputContent::Value(val.clone()),
                });
            }
            "INT" if isSafeInteger(val) => {
                return Some(OutputValue {
                    dataType: "INT".into(),
                    content: OutputContent::Value(val.clone()),
                });
            }
            "FLOAT" if val.is_number() => {
                return Some(OutputValue {
                    dataType: "FLOAT".into(),
                    content: OutputContent::Value(val.clone()),
                });
            }
            "IMAGE" | "MASK" | "VIDEO" | "AUDIO" | "FILE" => {
                if let Some(media) = val.as_object()
                    && let Some(url) = media.get("url").and_then(Value::as_str)
                    && !url.trim().is_empty()
                    && let Some(mimeType) = media.get("mimeType").and_then(Value::as_str)
                {
                    return Some(OutputValue {
                        dataType: dataType.into(),
                        content: OutputContent::Value(json!({
                            "url": url,
                            "mimeType": mimeType,
                        })),
                    });
                }
            }
            _ => {}
        }
    }

    let handles = data
        .and_then(|d| d.get("handles"))
        .and_then(Value::as_array);
    let isTextHandle = handles
        .and_then(|list| {
            list.iter().find(|h| {
                h.as_object().is_some_and(|obj| {
                    obj.get("id").and_then(Value::as_str) == Some(outputId)
                        && obj.get("type").and_then(Value::as_str) == Some("source")
                })
            })
        })
        .is_some_and(|handle| match handle.get("dataType") {
            Some(Value::Array(arr)) => arr.iter().any(|v| v.as_str() == Some("STRING")),
            Some(Value::String(s)) => s == "STRING",
            _ => false,
        });
    let isRemoteText =
        node.get("type").and_then(Value::as_str) == Some("remote-textNode") && outputId == "text";
    if isTextHandle || isRemoteText {
        if let Some(snapshot) = data.and_then(|d| d.get("textSnapshot")).and_then(Value::as_str) {
            return Some(OutputValue {
                dataType: "STRING".into(),
                content: OutputContent::Value(Value::String(snapshot.to_owned())),
            });
        }
        if let Some(textPath) = data
            .and_then(|d| d.get("textPath"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some(OutputValue {
                dataType: "STRING".into(),
                content: OutputContent::TextPath(textPath.to_owned()),
            });
        }
    }
    None
}

fn valueToString(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

struct NodeOutput {
    id: String,
    name: String,
    dataType: String,
    preview: String,
    available: bool,
    thumbnail: Option<(String, String)>,
}

impl NodeOutput {
    fn toJson(&self) -> Value {
        let mut obj = json!({
            "id": self.id,
            "name": self.name,
            "dataType": self.dataType,
            "preview": self.preview,
            "available": self.available,
        });
        if let Some((url, mimeType)) = &self.thumbnail {
            obj["thumbnail"] = json!({ "url": url, "mimeType": mimeType });
        }
        obj
    }
}

fn isJsTruthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|v| v != 0.0 && !v.is_nan()),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

fn mentionNodeOutputs(node: &Value) -> Vec<NodeOutput> {
    let data = nodeData(node);
    // 保持插入顺序，与 JS Map 一致。
    let mut order: Vec<String> = Vec::new();
    let mut names: HashMap<String, (String, String)> = HashMap::new();
    fn upsert(
        order: &mut Vec<String>,
        names: &mut HashMap<String, (String, String)>,
        id: String,
        name: String,
        dataType: String,
        overwrite: bool,
    ) {
        if let std::collections::hash_map::Entry::Occupied(mut e) = names.entry(id.clone()) {
            if overwrite {
                e.insert((name, dataType));
            }
        } else {
            order.push(id.clone());
            names.insert(id, (name, dataType));
        }
    }

    if let Some(handles) = data.and_then(|d| d.get("handles")).and_then(Value::as_array) {
        for handle in handles {
            let Some(obj) = handle.as_object() else {
                continue;
            };
            if obj.get("type").and_then(Value::as_str) != Some("source") {
                continue;
            }
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            let name = obj
                .get("label")
                .and_then(Value::as_str)
                .map(|s| sliceUtf16Prefix(s, 160))
                .unwrap_or_else(|| id.to_owned());
            let dt = match obj.get("dataType") {
                Some(Value::Array(arr)) => arr.first().map(valueToString).unwrap_or_default(),
                Some(Value::Null) | None => String::new(),
                Some(other) => valueToString(other),
            };
            upsert(&mut order, &mut names, id.to_owned(), name, dt, true);
        }
    }
    if let Some(outputs) = data.and_then(|d| d.get("outputs")).and_then(Value::as_object) {
        for (id, output) in outputs {
            if id == "toJSON" || names.contains_key(id) {
                continue;
            }
            if let Some(obj) = output.as_object() {
                let dt = match obj.get("dataType") {
                    Some(Value::Null) | None => String::new(),
                    Some(other) => valueToString(other),
                };
                upsert(&mut order, &mut names, id.clone(), id.clone(), dt, false);
            }
        }
    }
    if names.is_empty()
        && node.get("type").and_then(Value::as_str) == Some("remote-textNode")
        && (isJsTruthy(data.and_then(|d| d.get("textPath")))
            || isJsTruthy(data.and_then(|d| d.get("textSnapshot"))))
    {
        upsert(
            &mut order,
            &mut names,
            "text".into(),
            "文本输出".into(),
            "STRING".into(),
            true,
        );
    }

    order
        .into_iter()
        .filter_map(|id| {
            let (name, fallbackType) = names.remove(&id)?;
            let output = mentionOutputValue(node, &id);
            let available = match &output {
                None => false,
                Some(o) => match &o.content {
                    OutputContent::TextPath(_) => true,
                    OutputContent::Value(Value::String(s)) => !s.is_empty(),
                    OutputContent::Value(_) => true,
                },
            };
            let preview = match &output {
                None => "暂无输出".to_owned(),
                Some(o) => match &o.content {
                    OutputContent::TextPath(_) => "文本内容".to_owned(),
                    OutputContent::Value(Value::Object(media)) => {
                        let url = media
                            .get("url")
                            .map(valueToString)
                            .unwrap_or_default();
                        let tail = sliceUtf16Suffix(&url, 160);
                        tail.rsplit(['/', '\\']).next().unwrap_or_default().to_owned()
                    }
                    OutputContent::Value(val) => sliceUtf16Prefix(&valueToString(val), 160),
                },
            };
            let thumbnail = output.as_ref().and_then(|o| {
                if !matches!(o.dataType.as_str(), "IMAGE" | "MASK" | "VIDEO") {
                    return None;
                }
                let OutputContent::Value(Value::Object(media)) = &o.content else {
                    return None;
                };
                let url = media.get("url").and_then(Value::as_str)?;
                let mimeType = media.get("mimeType").and_then(Value::as_str)?;
                (url.encode_utf16().count() <= 4096 && mimeType.encode_utf16().count() <= 128)
                    .then(|| (url.to_owned(), mimeType.to_owned()))
            });
            let dataType = output.map_or(fallbackType, |o| o.dataType);
            Some(NodeOutput {
                id,
                name,
                dataType,
                preview,
                available,
                thumbnail,
            })
        })
        .collect()
}

fn listMentionCanvases(directory: &Path, cancelled: &AtomicBool) -> Result<Value, Fail> {
    let mut canvases: Vec<(String, String)> = Vec::new();
    let mut folders = VecDeque::new();
    folders.push_back(String::new());
    while let Some(folder) = folders.pop_front() {
        checkCancelled(cancelled)?;
        let resolved = fsPath::resolve(directory, &folder, false)?;
        for entry in fs::read_dir(&resolved).map_err(ioFail)? {
            checkCancelled(cancelled)?;
            let entry = entry.map_err(ioFail)?;
            let kind = entry.file_type().map_err(ioFail)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let relativePath = if folder.is_empty() {
                name.clone()
            } else {
                format!("{folder}/{name}")
            };
            if kind.is_dir() {
                if !name.eq_ignore_ascii_case("assets") {
                    folders.push_back(relativePath);
                }
                continue;
            }
            if !kind.is_file() || !name.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            let target = fsPath::resolve(directory, &relativePath, false)?;
            let mut file = File::open(&target).map_err(ioFail)?;
            let mut header = [0u8; 4096];
            let read = file.read(&mut header).map_err(ioFail)?;
            let snippet = String::from_utf8_lossy(&header[..read]);
            if snippet.trim_start().starts_with('{') && canvasHeaderRe.is_match(&snippet) {
                let displayName = relativePath[..relativePath.len() - 5].to_owned();
                canvases.push((relativePath, displayName));
            }
        }
    }
    canvases.sort_by(|a, b| compareNames(&a.1, &b.1));
    Ok(Value::Array(
        canvases
            .into_iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect(),
    ))
}

fn queryStoredMentionNodes(
    directory: &Path,
    canvasId: &str,
    query: Option<&str>,
    cursor: Option<&str>,
    limit: Option<usize>,
    cancelled: &AtomicBool,
) -> Result<Value, Fail> {
    checkCancelled(cancelled)?;
    let canvas = readCanvas(directory, canvasId)?;
    checkCancelled(cancelled)?;
    let normalizedQuery = query.unwrap_or("").trim().to_lowercase();
    let pageLimit = limit.unwrap_or(20).clamp(1, 50);
    let expectedRevision = format!("{canvasId}:{}", canvas.revision);
    let mut offset = 0usize;
    if let Some(rawCursor) = cursor {
        let parsed: Value = serde_json::from_str(rawCursor)
            .map_err(|_| fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"))?;
        let Some(arr) = parsed.as_array() else {
            return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
        };
        if arr.len() < 3
            || arr[0].as_str() != Some(expectedRevision.as_str())
            || arr[1].as_str() != Some(normalizedQuery.as_str())
        {
            return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
        }
        let Some(pos) = arr[2].as_u64() else {
            return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
        };
        if pos > maxSafeInteger as u64 {
            return Err(fail(StatusCode::CONFLICT, "分页已失效，请重新搜索"));
        }
        offset = pos as usize;
    }

    let mut items = Vec::new();
    let end = canvas.nodes.len().min(offset.saturating_add(maxNodeScanPerPage));
    // ACT: 名称搜索每页最多扫描 2000 节点；不复制工作台，不读输出正文，不为所有节点建立深响应对象。
    while offset < end && items.len() < pageLimit {
        checkCancelled(cancelled)?;
        let node = &canvas.nodes[offset];
        offset += 1;
        let Some(id) = node.get("id").and_then(Value::as_str) else {
            continue;
        };
        let name = mentionNodeName(node);
        if !normalizedQuery.is_empty()
            && !format!("{id} {name}").to_lowercase().contains(&normalizedQuery)
        {
            continue;
        }
        let outputs = mentionNodeOutputs(node);
        let available = outputs.iter().find(|o| o.available);
        let media = outputs.iter().find(|o| o.thumbnail.is_some());
        let dataType = media
            .or(available)
            .or_else(|| outputs.first())
            .map(|o| o.dataType.as_str());
        let mut item = json!({
            "id": id,
            "name": name,
            "outputCount": outputs.len(),
            "available": available.is_some(),
        });
        if let Some(dt) = dataType {
            item["dataType"] = json!(dt);
        }
        if let Some((url, mimeType)) = media.and_then(|o| o.thumbnail.as_ref()) {
            item["thumbnail"] = json!({ "url": url, "mimeType": mimeType });
        }
        items.push(item);
    }

    let mut page = json!({ "items": items });
    if offset < canvas.nodes.len() {
        page["nextCursor"] = json!(json!([expectedRevision, normalizedQuery, offset]).to_string());
    }
    Ok(page)
}

fn storedMentionOutput(
    directory: &Path,
    canvasId: &str,
    nodeId: &str,
    outputId: Option<&str>,
) -> Result<Value, Fail> {
    let canvas = readCanvas(directory, canvasId)?;
    let Some(&idx) = canvas.byId.get(nodeId) else {
        return Err(fail(StatusCode::NOT_FOUND, "节点已删除，请重新选择"));
    };
    let node = &canvas.nodes[idx];
    let Some(outputId) = outputId else {
        let outputs = mentionNodeOutputs(node);
        return Ok(Value::Array(outputs.iter().map(NodeOutput::toJson).collect()));
    };

    let outputs = mentionNodeOutputs(node);
    let output = outputs.iter().find(|o| o.id == outputId);
    let selected = mentionOutputValue(node, outputId);
    let (Some(output), Some(selected)) = (output.filter(|o| o.available), selected) else {
        return Err(badRequest("这个输出暂无内容，请重新选择"));
    };
    let value = match selected.content {
        OutputContent::Value(v) => v,
        OutputContent::TextPath(path) => Value::String(readMentionText(directory, &path)?),
    };
    if let Value::String(text) = &value {
        if text.encode_utf16().count() > maxMentionTextUnits {
            return Err(badRequest("文本引用最多支持 100000 个字符，请缩小内容后重试"));
        }
        if text.trim().is_empty() {
            return Err(badRequest("这个输出暂无内容，请重新选择"));
        }
    }
    // 按字节判断后缀，避免多字节文件名在切片处落到字符中间而 panic。
    let stripped = canvasId
        .len()
        .checked_sub(5)
        .filter(|&end| {
            canvasId.is_char_boundary(end) && canvasId[end..].eq_ignore_ascii_case(".json")
        })
        .map_or(canvasId, |end| &canvasId[..end]);
    let canvasName = sliceUtf16Prefix(stripped, 255);
    let nodeName = mentionNodeName(node);
    let label = sliceUtf16Prefix(&format!("{nodeName} · {}", output.name), 500);
    Ok(json!({
        "id": Uuid::new_v4().to_string(),
        "label": label,
        "source": {
            "kind": "canvas",
            "canvasId": canvasId,
            "canvasName": canvasName,
            "nodeId": nodeId,
            "nodeName": nodeName,
            "outputId": outputId,
            "outputName": output.name,
        },
        "dataType": selected.dataType,
        "value": value,
    }))
}

fn selectMentionAsset(data: &Path, relativePath: &str) -> Result<Value, Fail> {
    let root = assetsRoot(data)?;
    let target = fsPath::resolve(&root, relativePath, false)?;
    let info = fs::metadata(&target).map_err(ioFail)?;
    if !info.is_file() || info.len() == 0 || info.len() > maxAssetBytes as u64 {
        return Err(badRequest("请选择非空且不超过 100 MB 的素材文件"));
    }
    let (mimeType, dataType) = mentionAssetType(relativePath);
    let value = if dataType == "STRING" {
        Value::String(readMentionText(&root, relativePath)?)
    } else {
        json!({ "url": relativePath, "mimeType": mimeType })
    };
    let label = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(relativePath);
    Ok(json!({
        "id": Uuid::new_v4().to_string(),
        "label": label,
        "source": { "kind": "asset", "path": relativePath },
        "dataType": dataType,
        "value": value,
    }))
}

pub(super) async fn handle(
    control: &Control,
    caller: &Caller,
    parts: &Parts,
) -> Result<Out, Fail> {
    let query = queryMap(parts);
    let operation = match query.get("operation").and_then(Value::as_str) {
        Some(
            op @ ("canvases" | "nodes" | "outputs" | "selectCanvas" | "assets" | "selectAsset"),
        ) => op.to_owned(),
        _ => return Err(invalidField("operation")),
    };
    let directory = text(&query, "directory", 1, 4096)?.to_owned();
    let canvasId = optionalText(&query, "canvasId", 1, 4096)?;
    let nodeId = optionalText(&query, "nodeId", 1, 256)?;
    let outputId = optionalText(&query, "outputId", 1, 256)?;
    let path = optionalText(&query, "path", 0, 4096)?;
    let searchQuery = optionalText(&query, "query", 0, 200)?;
    let cursor = optionalText(&query, "cursor", 0, 4096)?;
    let limit = parseLimit(&query)?;

    if matches!(caller.source, RequestSource::Paired(_))
        && matches!(operation.as_str(), "assets" | "selectAsset")
    {
        return Err(TurnError::forbidden("共享连接不能访问本机管理接口").into());
    }
    let cwd = resolveAgentWorkspace(control, caller, &directory)?;

    let cancelled = Arc::new(AtomicBool::new(false));
    let _dropCancel = CancelOnDrop(cancelled.clone());
    let data = control.data.clone();

    let result = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let out = match operation.as_str() {
            "canvases" => listMentionCanvases(&cwd, &cancelled)?,
            "assets" => {
                checkCancelled(&cancelled)?;
                let page = queryAssets(
                    &data,
                    path.as_deref(),
                    searchQuery.as_deref(),
                    cursor.as_deref(),
                    limit,
                )?;
                let mut body = json!({ "items": page.items });
                if let Some(nextCursor) = page.nextCursor {
                    body["nextCursor"] = json!(nextCursor);
                }
                body
            }
            "selectAsset" => {
                let Some(relPath) = path.as_deref().filter(|p| !p.is_empty()) else {
                    return Err(badRequest("请选择素材"));
                };
                selectMentionAsset(&data, relPath)?
            }
            "nodes" => {
                let Some(cid) = canvasId.as_deref().filter(|s| !s.is_empty()) else {
                    return Err(badRequest("请选择工作台"));
                };
                queryStoredMentionNodes(
                    &cwd,
                    cid,
                    searchQuery.as_deref(),
                    cursor.as_deref(),
                    limit,
                    &cancelled,
                )?
            }
            "outputs" | "selectCanvas" => {
                let Some(cid) = canvasId.as_deref().filter(|s| !s.is_empty()) else {
                    return Err(badRequest("请选择工作台"));
                };
                let Some(nid) = nodeId.as_deref().filter(|s| !s.is_empty()) else {
                    return Err(badRequest("请选择节点输出"));
                };
                let oid = if operation == "selectCanvas" {
                    let Some(id) = outputId.as_deref().filter(|s| !s.is_empty()) else {
                        return Err(badRequest("请选择节点输出"));
                    };
                    Some(id)
                } else {
                    None
                };
                storedMentionOutput(&cwd, cid, nid, oid)?
            }
            _ => unreachable!(),
        };
        checkCancelled(&cancelled)?;
        Ok(out)
    })
    .await
    .map_err(|_| unavailable())??;

    Ok(Out::Data(result))
}
