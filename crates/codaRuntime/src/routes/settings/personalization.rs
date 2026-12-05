//! 个性化文档读写（`memory.md`、`AGENTS.md`、`persona.md`）、清空本地记忆与向量模型目录。
use super::{
    super::{Caller, Control, Fail, Reply, guard, providers},
    validate::{
        DocumentKind, maxDocumentLength, validateClearMemories, validatePersonalizationGet,
        validatePersonalizationSave,
    },
};
use crate::{
    dispatch::{LocaleService, RequestSource},
    memory::MemoryError,
    tools::trimJs,
    turn::TurnError,
};
use axum::http::StatusCode;
use coda_core::{
    offlineProviders::{OfflineModelType, OfflineProviderProtocol},
    storage::{FileKind, LockKind, PathKey, ScopedFiles, StorageError, WriteMode, WriteQueue},
};
use ring::digest::{SHA256, digest};
use serde_json::{Map, Value, json};
use std::{path::Path, time::Duration};
use uuid::Uuid;

const lockWait: Duration = Duration::from_secs(10);
const staleDocMessage: &str = "文档已被其他操作更新，请重新加载后再保存，避免覆盖最新内容";
const symlinkDocMessage: &str = "不能通过符号链接访问个性化文档";
const regularDocMessage: &str = "个性化文档必须是普通文件";

fn docTooLongMessage(language: &str, locale: &dyn LocaleService) -> String {
    locale
        .translate(language, "个性化文档不能超过 {0} 个字符")
        .replacen("{0}", &maxDocumentLength.to_string(), 1)
}

fn formatDocumentError(
    action: &str,
    doc: DocumentKind,
    status: u16,
    code: Option<String>,
    rawMessage: &str,
    language: &str,
    locale: &dyn LocaleService,
) -> Fail {
    let templateKey = if action == "read" {
        "读取{0}失败：{1}"
    } else {
        "保存{0}失败：{1}"
    };
    let template = locale.translate(language, templateKey);
    let label = locale.translate(language, doc.label());
    let detail = if status >= 500 {
        locale.translate(language, "服务暂时不可用，请稍后再试")
    } else {
        locale.translate(language, rawMessage)
    };
    let message = template
        .replacen("{0}", &label, 1)
        .replacen("{1}", &detail, 1);
    TurnError {
        status: StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        message,
        code,
    }
    .into()
}

struct PlainDocError {
    status: u16,
    code: Option<String>,
    message: String,
}
impl PlainDocError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            code: None,
            message: message.into(),
        }
    }
    fn fromStorage(error: StorageError) -> Self {
        let code = error.code();
        if code == "EACCES" && matches!(error, StorageError::Forbidden) {
            return Self {
                status: 403,
                code: Some("ELOOP".into()),
                message: symlinkDocMessage.into(),
            };
        }
        if code == "EFBIG" {
            return Self::new(413, format!("个性化文档不能超过 {maxDocumentLength} 个字符"));
        }
        Self {
            status: error.status(),
            code: Some(code.into()),
            message: error.to_string(),
        }
    }
    fn fromMemory(error: MemoryError) -> Self {
        Self {
            status: error.status,
            code: None,
            message: error.message,
        }
    }
}

fn sha256Hex(content: &str) -> String {
    digest(&SHA256, content.as_bytes())
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn readPlainFromFiles(
    files: &ScopedFiles,
    fileName: &str,
) -> Result<(String, String), PlainDocError> {
    match files.stat(fileName) {
        Ok(meta) => {
            if meta.kind != FileKind::File {
                return Err(PlainDocError::new(400, regularDocMessage));
            }
            if meta.size > (maxDocumentLength * 3 + 3) as u64 {
                return Err(PlainDocError::new(
                    413,
                    format!("个性化文档不能超过 {maxDocumentLength} 个字符"),
                ));
            }
        }
        Err(error) if error.code() == "ENOENT" => {
            return Ok((String::new(), sha256Hex("")));
        }
        Err(error) => return Err(PlainDocError::fromStorage(error)),
    }
    let bytes = match files.read(fileName, maxDocumentLength * 3 + 3) {
        Ok(bytes) => bytes,
        Err(error) if error.code() == "ENOENT" => return Ok((String::new(), sha256Hex(""))),
        Err(error) => return Err(PlainDocError::fromStorage(error)),
    };
    let decoded = String::from_utf8_lossy(&bytes);
    let content = decoded
        .strip_prefix('\u{feff}')
        .unwrap_or(&decoded)
        .to_owned();
    if content.encode_utf16().count() > maxDocumentLength {
        return Err(PlainDocError::new(
            413,
            format!("个性化文档不能超过 {maxDocumentLength} 个字符"),
        ));
    }
    let rev = sha256Hex(&content);
    Ok((content, rev))
}

fn readPlainDocument(data: &Path, doc: DocumentKind) -> Result<Value, PlainDocError> {
    let files = ScopedFiles::openUnleased(data).map_err(PlainDocError::fromStorage)?;
    let (content, revision) = readPlainFromFiles(&files, doc.fileName())?;
    Ok(json!({ "content": content, "revision": revision }))
}

fn savePlainDocument(
    data: &Path,
    doc: DocumentKind,
    stripped: &str,
    revision: &str,
) -> Result<Value, PlainDocError> {
    let canonical = std::fs::canonicalize(data)
        .map_err(|e| PlainDocError::fromStorage(StorageError::Io(e)))?;
    let key = PathKey::resolve(&canonical)
        .map_err(PlainDocError::fromStorage)?
        .joinParts(&[doc.fileName()]);
    let scope = Uuid::new_v4().to_string();
    let _guard = WriteQueue::global()
        .acquireLocal(
            std::slice::from_ref(&key),
            LockKind::Write,
            false,
            Some(&scope),
            Some(lockWait),
        )
        .map_err(PlainDocError::fromStorage)?;
    let files =
        ScopedFiles::openUnleasedScoped(&canonical, &scope).map_err(PlainDocError::fromStorage)?;
    let (_, currentRevision) = readPlainFromFiles(&files, doc.fileName())?;
    if currentRevision != revision {
        return Err(PlainDocError::new(409, staleDocMessage));
    }
    files
        .write(doc.fileName(), stripped.as_bytes(), WriteMode::Atomic, None)
        .map_err(PlainDocError::fromStorage)?;
    Ok(json!({ "content": stripped, "revision": sha256Hex(stripped) }))
}

pub(super) async fn get(
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let doc = validatePersonalizationGet(input, &caller.language, locale)?;
    let memory = control.memory.clone();
    let data = control.settings.dataDir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> Result<Value, PlainDocError> {
        match doc {
            DocumentKind::Memory => {
                let mut view = memory
                    .readDocument(true)
                    .map_err(PlainDocError::fromMemory)?;
                let entries = memory.countMemories().map_err(PlainDocError::fromMemory)?;
                if let Some(obj) = view.as_object_mut() {
                    obj.insert("entries".into(), json!(entries));
                }
                Ok(view)
            }
            DocumentKind::Agents | DocumentKind::Persona => readPlainDocument(&data, doc),
        }
    })
    .await
    .map_err(|_| super::super::unavailable())?;

    match result {
        Ok(value) => Ok((value, "成功")),
        Err(err) => Err(formatDocumentError(
            "read",
            doc,
            err.status,
            err.code,
            &err.message,
            &caller.language,
            locale,
        )),
    }
}

pub(super) async fn save(
    control: &Control,
    caller: &Caller,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let (doc, content, revision) = validatePersonalizationSave(input, &caller.language, locale)?;
    let stripped = content.strip_prefix('\u{feff}').unwrap_or(content);
    if stripped.encode_utf16().count() > maxDocumentLength {
        let tooLong = docTooLongMessage(&caller.language, locale);
        return Err(formatDocumentError(
            "save",
            doc,
            413,
            None,
            &tooLong,
            &caller.language,
            locale,
        ));
    }
    let strippedOwned = stripped.to_owned();
    let revisionOwned = revision.to_owned();
    let memory = control.memory.clone();
    let data = control.settings.dataDir().to_path_buf();
    let result = tokio::task::spawn_blocking(move || -> Result<Value, PlainDocError> {
        match doc {
            DocumentKind::Memory => memory
                .saveDocument(&strippedOwned, &revisionOwned, false, true)
                .map_err(PlainDocError::fromMemory),
            DocumentKind::Agents | DocumentKind::Persona => {
                savePlainDocument(&data, doc, &strippedOwned, &revisionOwned)
            }
        }
    })
    .await
    .map_err(|_| super::super::unavailable())?;

    match result {
        Ok(value) => Ok((value, "已保存")),
        Err(err) => {
            let msg = if err.status == 413 {
                docTooLongMessage(&caller.language, locale)
            } else {
                err.message
            };
            Err(formatDocumentError(
                "save",
                doc,
                err.status,
                err.code,
                &msg,
                &caller.language,
                locale,
            ))
        }
    }
}

pub(super) async fn clearMemories(
    control: &Control,
    caller: &Caller,
    lease: Option<&str>,
    locale: &dyn LocaleService,
    input: &Map<String, Value>,
) -> Reply {
    guard::appRequest(caller)?;
    let revision = validateClearMemories(input, &caller.language, locale)?.to_owned();
    let memory = control.memory.clone();
    let saved = tokio::task::spawn_blocking(move || memory.saveDocument("", &revision, false, true))
        .await
        .map_err(|_| super::super::unavailable())?;
    let mut doc = match saved {
        Ok(value) => value,
        Err(err) => {
            return Err(formatDocumentError(
                "save",
                DocumentKind::Memory,
                err.status,
                None,
                &err.message,
                &caller.language,
                locale,
            ));
        }
    };
    let memory = control.memory.clone();
    let botsRoot = control.bots.clone();
    let leaseOwned = lease.map(str::to_owned);
    let entries = tokio::task::spawn_blocking(move || -> Result<usize, MemoryError> {
        memory.clearAllMemoriesAndArchives(Some(&botsRoot), leaseOwned.as_deref())?;
        memory.countMemories()
    })
    .await
    .map_err(|_| super::super::unavailable())?
    .map_err(|err| -> Fail {
        TurnError {
            status: StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            message: if err.status >= 500 {
                "服务暂时不可用，请稍后再试".into()
            } else {
                err.message
            },
            code: None,
        }
        .into()
    })?;
    if let Some(obj) = doc.as_object_mut() {
        obj.insert("entries".into(), json!(entries));
    }
    Ok((doc, "已删除"))
}

pub(super) async fn embeddingModels(control: &Control, caller: &Caller) -> Reply {
    guard::appRequest(caller)?;
    // 顺带触发原生单飞后台向量补齐（不阻塞响应；接力请求不触发本机离线自定义向量供应商）。
    if let Some(ref model) = control.model {
        model.spawnIndexMemories(control.memory.clone(), caller.allowLocalCustom());
    }

    let relayOnly = matches!(caller.source, RequestSource::Relay(_));
    let mut custom: Vec<Value> = Vec::new();
    if !relayOnly {
        let list = control.providers.list().await.map_err(providers::fail)?;
        for provider in list {
            if !provider.enabled || provider.protocol == OfflineProviderProtocol::Anthropic {
                continue;
            }
            for model in provider.models {
                if model.modelType == OfflineModelType::Embedding {
                    custom.push(json!({
                        "modelId": format!("custom:{}:{}", provider.id, model.id),
                        "label": model.label,
                        "providerLabel": provider.name,
                    }));
                }
            }
        }
    }

    let mut models: Vec<Value> = Vec::new();
    let mut gatewayError: Option<String> = None;
    if let Some(account) = &control.account {
        match account.listGatewayModels(None, false).await {
            Ok(result) => {
                for id in result.modelIds {
                    if crate::model::isEmbedding(&id) {
                        models.push(json!({
                            "modelId": id,
                            "label": id,
                            "providerLabel": "账号模型",
                        }));
                    }
                }
                if result.stale == Some(true) {
                    gatewayError = Some("服务暂时不可用，请稍后再试".into());
                }
            }
            Err(error) => {
                if error.status() != 401 {
                    gatewayError = Some(if error.status() >= 500 {
                        "服务暂时不可用，请稍后再试".into()
                    } else {
                        error.message().to_owned()
                    });
                }
            }
        }
    }
    models.extend(custom);

    let store = control.settings.clone();
    let selected = tokio::task::spawn_blocking(move || store.read())
        .await
        .map_err(|_| super::super::unavailable())?
        .map_err(super::storeFail)?
        .get("settings")
        .and_then(|s| s.get("personalization"))
        .and_then(|p| p.get("embeddingModelId"))
        .and_then(Value::as_str)
        .map(trimJs)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let stats = if let Some(ref modelId) = selected {
        let memory = control.memory.clone();
        let id = modelId.clone();
        let res = tokio::task::spawn_blocking(move || memory.embeddingStats(&id))
            .await
            .map_err(|_| super::super::unavailable())?
            .map_err(|err| -> Fail {
                TurnError {
                    status: StatusCode::from_u16(err.status)
                        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                    message: if err.status >= 500 {
                        "服务暂时不可用，请稍后再试".into()
                    } else {
                        err.message
                    },
                    code: None,
                }
                .into()
            })?;
        Some(res)
    } else {
        None
    };

    let mut out = Map::new();
    out.insert("models".into(), Value::Array(models));
    out.insert(
        "selected".into(),
        selected.map_or(Value::Null, Value::String),
    );
    if let Some(stats) = stats {
        out.insert("indexed".into(), json!(stats.indexed.unwrap_or(0)));
        out.insert("total".into(), json!(stats.total));
    }
    if let Some(err) = gatewayError {
        out.insert("gatewayError".into(), Value::String(err));
    }
    Ok((Value::Object(out), "成功"))
}
