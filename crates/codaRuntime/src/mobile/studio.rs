//! 手机端「创作」页本地草稿与状态接口（`GET/POST /api/mobile/studio/state`）。
//!
//! 1:1 对齐原 `apps/desktop/mobile/src/server.ts`：
//! - `mobileStudioState.json` 存放在 `<dataDir>/mobileStudioState.json`（与老 APK 同路径）；
//! - 严密 Schema 校验、未知字段拒绝、1 MiB 正文上限、单次 50 条、总草稿 1000 条、版本水位 2000 条淘汰；
//! - 经 `WriteQueue` 与 `0o600` 原子临时文件落盘；磁盘文件损坏返回 409 并保留原文件。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{
    desktop::Language,
    dispatch::LocaleService,
    turn::TurnError,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;
use tokio::sync::Mutex;

const maxBodyBytes: usize = 1024 * 1024;
const maxStudioDrafts: usize = 1000;
const maxStudioRevEntries: usize = 2000;
const maxStudioDraftLength: usize = 8_000;
const maxStudioKeyLength: usize = 512;
const maxStudioModelLength: usize = 256;
const maxBatchDrafts: usize = 50;
const maxSafeRev: u64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum StudioMode {
    Image,
    Video,
    Music,
}

impl StudioMode {
    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "image" => Some(Self::Image),
            "video" => Some(Self::Video),
            "music" => Some(Self::Music),
            _ => None,
        }
    }

    fn asStr(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Music => "music",
        }
    }
}

#[derive(Clone)]
struct DraftRecord {
    text: String,
    updatedAt: u64,
}

#[derive(Default)]
struct StoredStudioState {
    noticeAccepted: bool,
    mode: Option<StudioMode>,
    modeRev: u64,
    models: BTreeMap<StudioMode, String>,
    modelRevs: BTreeMap<StudioMode, u64>,
    drafts: HashMap<String, DraftRecord>,
    draftRevs: HashMap<String, u64>,
    minDraftRev: u64,
}

pub(super) struct StudioStateStore {
    path: PathBuf,
    queue: Mutex<()>,
}

impl StudioStateStore {
    pub(super) fn new(dataDir: &Path) -> Arc<Self> {
        Arc::new(Self {
            path: dataDir.join("mobileStudioState.json"),
            queue: Mutex::new(()),
        })
    }

    pub(super) async fn handleGet(&self, acceptLang: Option<&str>) -> Response {
        let _guard = self.queue.lock().await;
        let path = self.path.clone();
        let outcome = tokio::task::spawn_blocking(move || readStoredStudioState(&path)).await;
        match outcome {
            Ok(Ok(state)) => okJson(json!({ "code": 200, "data": publicStudioState(&state) })),
            Ok(Err(err)) => errResponse(err, acceptLang),
            Err(_) => errResponse(
                TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试"),
                acceptLang,
            ),
        }
    }

    pub(super) async fn handlePost(&self, request: Request, acceptLang: Option<&str>) -> Response {
        if request
            .headers()
            .get("x-coda-workspace")
            .and_then(|v| v.to_str().ok())
            != Some("1")
        {
            return statusNoStore(StatusCode::FORBIDDEN);
        }
        let body = match readJsonBody(request.into_body()).await {
            Ok(val) => val,
            Err(err) => return errResponse(err, acceptLang),
        };
        let parsed = match parseIncomingPatch(body) {
            Ok(patch) => patch,
            Err(err) => return errResponse(err, acceptLang),
        };
        let _guard = self.queue.lock().await;
        let path = self.path.clone();
        let outcome = tokio::task::spawn_blocking(move || applyAndSave(&path, parsed)).await;
        match outcome {
            Ok(Ok(state)) => okJson(json!({ "code": 200, "data": publicStudioState(&state) })),
            Ok(Err(err)) => errResponse(err, acceptLang),
            Err(_) => errResponse(
                TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试"),
                acceptLang,
            ),
        }
    }
}

struct IncomingPatch {
    noticeAccepted: bool,
    mode: Option<(StudioMode, u64)>,
    models: Vec<(StudioMode, String, u64)>,
    drafts: Vec<(String, Option<String>, u64)>,
}

fn utf16Len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn parseSafeInt(value: &Value) -> Option<u64> {
    let num = value.as_u64()?;
    (num <= maxSafeRev).then_some(num)
}

fn conflict(message: &str) -> TurnError {
    TurnError::new(StatusCode::CONFLICT, message)
}

fn okJson(value: Value) -> Response {
    let mut resp = Json(value).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn statusNoStore(status: StatusCode) -> Response {
    let mut resp = status.into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn errResponse(err: TurnError, acceptLang: Option<&str>) -> Response {
    let locale = Language.resolve(acceptLang);
    let msg = Language.translate(&locale, &err.message);
    let mut resp = (err.status, Json(json!({ "message": msg }))).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

async fn readJsonBody(body: Body) -> Result<Value, TurnError> {
    let bytes = to_bytes(body, maxBodyBytes).await.map_err(|err| {
        if std::error::Error::source(&err)
            .is_some_and(|e| e.is::<http_body_util::LengthLimitError>())
        {
            TurnError::new(StatusCode::PAYLOAD_TOO_LARGE, "请求正文过大")
        } else {
            TurnError::bad("读取请求正文失败")
        }
    })?;
    serde_json::from_slice(&bytes).map_err(|_| TurnError::bad("创作页状态参数无效"))
}

fn parseIncomingPatch(value: Value) -> Result<IncomingPatch, TurnError> {
    let Some(body) = value.as_object() else {
        return Err(TurnError::bad("创作页状态参数无效"));
    };
    for key in body.keys() {
        if !matches!(
            key.as_str(),
            "noticeAccepted" | "mode" | "models" | "drafts"
        ) {
            return Err(TurnError::bad("创作页状态包含未知字段"));
        }
    }
    let noticeAccepted = match body.get("noticeAccepted") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err(TurnError::bad("说明确认状态无效")),
    };
    let mode = match body.get("mode") {
        None => None,
        Some(val) => {
            let obj = val
                .as_object()
                .ok_or_else(|| TurnError::bad("创作类型参数无效"))?;
            let modeVal = obj
                .get("value")
                .and_then(Value::as_str)
                .and_then(StudioMode::parse)
                .ok_or_else(|| TurnError::bad("创作类型参数无效"))?;
            let rev = obj
                .get("rev")
                .and_then(parseSafeInt)
                .ok_or_else(|| TurnError::bad("创作类型参数无效"))?;
            Some((modeVal, rev))
        }
    };
    let mut models = Vec::new();
    if let Some(rawModels) = body.get("models") {
        let map = rawModels
            .as_object()
            .ok_or_else(|| TurnError::bad("创作模型配置无效"))?;
        for (key, val) in map {
            let Some(m) = StudioMode::parse(key) else {
                return Err(TurnError::bad("创作模型参数无效"));
            };
            let item = val
                .as_object()
                .ok_or_else(|| TurnError::bad("创作模型参数无效"))?;
            let strVal = item
                .get("value")
                .and_then(Value::as_str)
                .filter(|s| utf16Len(s) <= maxStudioModelLength)
                .ok_or_else(|| TurnError::bad("创作模型参数无效"))?;
            let rev = item
                .get("rev")
                .and_then(parseSafeInt)
                .ok_or_else(|| TurnError::bad("创作模型参数无效"))?;
            models.push((m, strVal.to_owned(), rev));
        }
    }
    let mut drafts = Vec::new();
    if let Some(rawDrafts) = body.get("drafts") {
        let map = rawDrafts
            .as_object()
            .ok_or_else(|| TurnError::bad("创作草稿参数无效"))?;
        if map.len() > maxBatchDrafts {
            return Err(TurnError::bad("单次保存的草稿项过多"));
        }
        for (key, val) in map {
            if key.is_empty() || utf16Len(key) > maxStudioKeyLength {
                return Err(TurnError::bad("创作草稿内容无效"));
            }
            let item = val
                .as_object()
                .ok_or_else(|| TurnError::bad("创作草稿内容无效"))?;
            let rev = item
                .get("rev")
                .and_then(parseSafeInt)
                .ok_or_else(|| TurnError::bad("创作草稿内容无效"))?;
            let textVal = match item.get("value") {
                Some(Value::Null) => None,
                Some(Value::String(s)) if utf16Len(s) <= maxStudioDraftLength => Some(s.clone()),
                _ => return Err(TurnError::bad("创作草稿内容无效")),
            };
            drafts.push((key.clone(), textVal, rev));
        }
    }
    Ok(IncomingPatch {
        noticeAccepted,
        mode,
        models,
        drafts,
    })
}

fn parseStoredStudioState(raw: &str) -> Result<StoredStudioState, TurnError> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| conflict("本地创作页状态文件损坏，已保留原文件"))?;
    let Some(obj) = parsed.as_object() else {
        return Err(conflict("本地创作页状态格式无效，已保留原文件"));
    };
    if obj.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(conflict("本地创作页状态格式无效，已保留原文件"));
    }
    let Some(noticeAccepted) = obj.get("noticeAccepted").and_then(Value::as_bool) else {
        return Err(conflict("本地创作页状态格式无效，已保留原文件"));
    };
    let mode = match obj.get("mode") {
        None => None,
        Some(Value::String(s)) => Some(
            StudioMode::parse(s)
                .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?,
        ),
        Some(_) => return Err(conflict("本地创作页状态格式无效，已保留原文件")),
    };
    let modeRev = match obj.get("modeRev") {
        None => 0,
        Some(v) => parseSafeInt(v)
            .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?,
    };
    let modelsMap = obj
        .get("models")
        .and_then(Value::as_object)
        .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?;
    let mut models = BTreeMap::new();
    for (key, val) in modelsMap {
        let Some(m) = StudioMode::parse(key) else {
            return Err(conflict("本地创作页模型配置无效，已保留原文件"));
        };
        let Some(s) = val.as_str().filter(|s| utf16Len(s) <= maxStudioModelLength) else {
            return Err(conflict("本地创作页模型配置无效，已保留原文件"));
        };
        if !s.is_empty() {
            models.insert(m, s.to_owned());
        }
    }
    let mut modelRevs = BTreeMap::new();
    if let Some(rawModelRevs) = obj.get("modelRevs") {
        let map = rawModelRevs
            .as_object()
            .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?;
        for (key, val) in map {
            let Some(m) = StudioMode::parse(key) else {
                return Err(conflict("本地创作页模型版本记录无效，已保留原文件"));
            };
            let rev = parseSafeInt(val)
                .ok_or_else(|| conflict("本地创作页模型版本记录无效，已保留原文件"))?;
            modelRevs.insert(m, rev);
        }
    }
    let draftsMap = obj
        .get("drafts")
        .and_then(Value::as_object)
        .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?;
    if draftsMap.len() > maxStudioDrafts {
        return Err(conflict("本地创作页草稿数量超限，已保留原文件"));
    }
    let mut drafts = HashMap::new();
    for (key, val) in draftsMap {
        if key.is_empty() || utf16Len(key) > maxStudioKeyLength {
            return Err(conflict("本地创作页草稿记录无效，已保留原文件"));
        }
        let item = val
            .as_object()
            .ok_or_else(|| conflict("本地创作页草稿记录无效，已保留原文件"))?;
        let text = item
            .get("text")
            .and_then(Value::as_str)
            .filter(|s| utf16Len(s) <= maxStudioDraftLength)
            .ok_or_else(|| conflict("本地创作页草稿记录无效，已保留原文件"))?;
        let updatedAt = item
            .get("updatedAt")
            .and_then(parseSafeInt)
            .ok_or_else(|| conflict("本地创作页草稿记录无效，已保留原文件"))?;
        if !text.is_empty() {
            drafts.insert(
                key.clone(),
                DraftRecord {
                    text: text.to_owned(),
                    updatedAt,
                },
            );
        }
    }
    let mut draftRevs = HashMap::new();
    if let Some(rawDraftRevs) = obj.get("draftRevs") {
        let map = rawDraftRevs
            .as_object()
            .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?;
        if map.len() > maxStudioRevEntries {
            return Err(conflict("本地创作页草稿版本记录超限，已保留原文件"));
        }
        for (key, val) in map {
            if key.is_empty() || utf16Len(key) > maxStudioKeyLength {
                return Err(conflict("本地创作页草稿版本记录无效，已保留原文件"));
            }
            let rev = parseSafeInt(val)
                .ok_or_else(|| conflict("本地创作页草稿版本记录无效，已保留原文件"))?;
            draftRevs.insert(key.clone(), rev);
        }
    }
    let minDraftRev = match obj.get("minDraftRev") {
        None => 0,
        Some(v) => parseSafeInt(v)
            .ok_or_else(|| conflict("本地创作页状态格式无效，已保留原文件"))?,
    };
    Ok(StoredStudioState {
        noticeAccepted,
        mode,
        modeRev,
        models,
        modelRevs,
        drafts,
        draftRevs,
        minDraftRev,
    })
}

fn readStoredStudioState(path: &Path) -> Result<StoredStudioState, TurnError> {
    match fs::read_to_string(path) {
        Ok(raw) => parseStoredStudioState(&raw),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(StoredStudioState::default()),
        Err(err) => Err(TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("读取本地创作页状态失败：{err}"),
        )),
    }
}

fn serializeStoredState(state: &StoredStudioState) -> Value {
    let mut root = Map::new();
    root.insert("version".into(), json!(1));
    root.insert("noticeAccepted".into(), json!(state.noticeAccepted));
    if let Some(mode) = state.mode {
        root.insert("mode".into(), json!(mode.asStr()));
    }
    if state.modeRev > 0 {
        root.insert("modeRev".into(), json!(state.modeRev));
    }
    let mut modelsObj = Map::new();
    for (k, v) in &state.models {
        modelsObj.insert(k.asStr().into(), json!(v));
    }
    root.insert("models".into(), Value::Object(modelsObj));
    let mut modelRevsObj = Map::new();
    for (k, v) in &state.modelRevs {
        modelRevsObj.insert(k.asStr().into(), json!(v));
    }
    root.insert("modelRevs".into(), Value::Object(modelRevsObj));
    let mut draftsObj = Map::new();
    for (k, rec) in &state.drafts {
        draftsObj.insert(
            k.clone(),
            json!({ "text": rec.text, "updatedAt": rec.updatedAt }),
        );
    }
    root.insert("drafts".into(), Value::Object(draftsObj));
    let mut draftRevsObj = Map::new();
    for (k, rev) in &state.draftRevs {
        draftRevsObj.insert(k.clone(), json!(rev));
    }
    root.insert("draftRevs".into(), Value::Object(draftRevsObj));
    if state.minDraftRev > 0 {
        root.insert("minDraftRev".into(), json!(state.minDraftRev));
    }
    Value::Object(root)
}

fn publicStudioState(state: &StoredStudioState) -> Value {
    let mut root = Map::new();
    root.insert("noticeAccepted".into(), json!(state.noticeAccepted));
    if let Some(mode) = state.mode {
        root.insert("mode".into(), json!(mode.asStr()));
    }
    root.insert("modeRev".into(), json!(state.modeRev));
    let mut modelsObj = Map::new();
    for (k, v) in &state.models {
        modelsObj.insert(k.asStr().into(), json!(v));
    }
    root.insert("models".into(), Value::Object(modelsObj));
    let mut modelRevsObj = Map::new();
    for (k, v) in &state.modelRevs {
        modelRevsObj.insert(k.asStr().into(), json!(v));
    }
    root.insert("modelRevs".into(), Value::Object(modelRevsObj));
    let mut draftsObj = Map::new();
    for (k, rec) in &state.drafts {
        draftsObj.insert(k.clone(), json!(rec.text));
    }
    root.insert("drafts".into(), Value::Object(draftsObj));
    let mut draftRevsObj = Map::new();
    for (k, rev) in &state.draftRevs {
        draftRevsObj.insert(k.clone(), json!(rev));
    }
    root.insert("draftRevs".into(), Value::Object(draftRevsObj));
    root.insert("minDraftRev".into(), json!(state.minDraftRev));
    Value::Object(root)
}

fn applyAndSave(path: &Path, patch: IncomingPatch) -> Result<StoredStudioState, TurnError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            TurnError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("创建本地状态目录失败：{e}"),
            )
        })?;
    }
    let parentDir = path.parent().unwrap_or_else(|| Path::new("."));
    let fileName = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mobileStudioState.json");
    let key = PathKey::resolve(parentDir)
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .joinParts(&[fileName]);
    let _queue = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&key),
            LockKind::Write,
            false,
            None,
            Some(Duration::from_secs(10)),
        )
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let mut state = readStoredStudioState(path)?;
    if patch.noticeAccepted {
        state.noticeAccepted = true;
    }
    if let Some((mode, rev)) = patch.mode
        && rev >= state.modeRev
    {
        state.mode = Some(mode);
        state.modeRev = rev;
    }
    for (mode, val, rev) in patch.models {
        if rev < *state.modelRevs.get(&mode).unwrap_or(&0) {
            continue;
        }
        state.modelRevs.insert(mode, rev);
        let trimmed = val.trim();
        if trimmed.is_empty() {
            state.models.remove(&mode);
        } else {
            state.models.insert(mode, trimmed.to_owned());
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
        .min(maxSafeRev);
    for (key, value, rev) in patch.drafts {
        let stale = match state.draftRevs.get(&key) {
            Some(&known) => rev < known,
            None => rev <= state.minDraftRev,
        };
        if stale {
            continue;
        }
        state.draftRevs.insert(key.clone(), rev);
        match value {
            Some(text) if !text.is_empty() => {
                state.drafts.insert(
                    key,
                    DraftRecord {
                        text,
                        updatedAt: now,
                    },
                );
            }
            _ => {
                state.drafts.remove(&key);
            }
        }
    }
    if state.drafts.len() > maxStudioDrafts {
        return Err(conflict(
            "本地创作草稿数量已达上限，请先清理无用的创作会话后再试",
        ));
    }
    if state.draftRevs.len() > maxStudioRevEntries {
        let mut activeEntries = Vec::new();
        let mut deletedEntries = Vec::new();
        for (k, rev) in state.draftRevs.drain() {
            if state.drafts.contains_key(&k) {
                activeEntries.push((k, rev));
            } else {
                deletedEntries.push((k, rev));
            }
        }
        deletedEntries.sort_by_key(|a| std::cmp::Reverse(a.1));
        let keepCount = maxStudioRevEntries.saturating_sub(activeEntries.len());
        for (_, evictedRev) in deletedEntries.iter().skip(keepCount) {
            if *evictedRev > state.minDraftRev {
                state.minDraftRev = *evictedRev;
            }
        }
        for (k, rev) in activeEntries {
            state.draftRevs.insert(k, rev);
        }
        for (k, rev) in deletedEntries.into_iter().take(keepCount) {
            state.draftRevs.insert(k, rev);
        }
    }

    let mut serialized = serde_json::to_string(&serializeStoredState(&state))
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    serialized.push('\n');
    let mut temp = NamedTempFile::new_in(parentDir).map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("保存本地创作页状态失败：{e}"),
        )
    })?;
    temp.write_all(serialized.as_bytes()).map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("写入本地创作页状态失败：{e}"),
        )
    })?;
    temp.as_file().sync_all().map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("同步本地创作页状态失败：{e}"),
        )
    })?;
    temp.persist(path).map_err(|e| {
        TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("提交本地创作页状态失败：{}", e.error),
        )
    })?;
    Ok(state)
}
