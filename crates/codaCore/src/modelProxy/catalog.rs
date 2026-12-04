use super::{HeaderValue, MagpieBridge, ModelError, ModelProtocol, Url, Zeroizing};
use serde::Deserialize;
use std::sync::Arc;

#[derive(Deserialize)]
struct Connection {
    url: Option<String>,
    baseUrl: Option<String>,
    apiKey: Option<String>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(key) = &mut self.apiKey {
            zeroize::Zeroize::zeroize(key);
        }
    }
}
#[derive(Deserialize)]
struct File {
    #[serde(flatten)]
    connection: Connection,
    gateway: Gateway,
}
#[derive(Deserialize)]
struct Gateway {
    version: u32,
    #[serde(flatten)]
    connection: Connection,
    models: Vec<CatalogModel>,
}

/// 只有此公开部分可用于构造能力描述；连接凭据由私有的桥接对象持有。
#[derive(Deserialize)]
pub struct CatalogModel {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub vision: Option<bool>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    nativeEndpoints: Vec<String>,
    pub contextWindow: Option<usize>,
    pub maxOutputTokens: Option<usize>,
}
impl CatalogModel {
    pub fn protocol(&self, preferred: ModelProtocol) -> Result<ModelProtocol, ModelError> {
        let has = |path| {
            self.nativeEndpoints
                .iter()
                .any(|s| s.trim().trim_end_matches('/') == path)
        };
        if has("/v1/messages") {
            return Ok(ModelProtocol::AnthropicMessages);
        }
        let responses = has("/v1/responses");
        let chat = has("/v1/chat/completions");
        match (responses, chat) {
            (true, true) => Ok(preferred),
            (true, false) => Ok(ModelProtocol::OpenAiResponses),
            (false, true) => Ok(ModelProtocol::OpenAiCompletions),
            (false, false) if self.nativeEndpoints.is_empty() => Ok(preferred),
            _ => Err(ModelError::Denied),
        }
    }
    pub fn declaresBothOpenAi(&self) -> bool {
        ["/v1/responses", "/v1/chat/completions"].iter().all(|p| {
            self.nativeEndpoints
                .iter()
                .any(|s| s.trim().trim_end_matches('/') == *p)
        })
    }
}
fn base(raw: &str) -> Result<String, ModelError> {
    let url = Url::parse(raw.trim()).map_err(|_| ModelError::Invalid)?;
    if !matches!(url.scheme(), "http" | "https")
        || !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.query().is_some()
    {
        return Err(ModelError::Denied);
    }
    let path = url.path().trim_end_matches('/');
    let root = path.strip_suffix("/v1").unwrap_or(path);
    Ok(format!("{}{root}/v1", url.origin().ascii_serialization()))
}

#[cfg(feature = "storage")]
pub struct CatalogSelection {
    pub bridge: MagpieBridge,
    pub model: CatalogModel,
    pub directoryId: (u64, u64),
}

#[cfg(feature = "storage")]
fn readHomeFile(
    path: &std::path::Path,
) -> Result<((u64, u64), Vec<u8>), crate::storage::StorageError> {
    use crate::storage::{ScopedFiles, StorageError, components, descend, directoryId, joinPartsToPath};
    use std::path::Component;
    if !path.is_absolute() {
        return Err(StorageError::Invalid);
    }
    let anchor = path.ancestors().last().ok_or(StorageError::Invalid)?;
    let root = ScopedFiles::openUnleased(anchor)?;
    let mut parts = Vec::new();
    for component in path
        .strip_prefix(anchor)
        .map_err(|_| StorageError::Invalid)?
        .components()
    {
        let Component::Normal(part) = component else {
            return Err(StorageError::Invalid);
        };
        parts.extend(components(part.to_str().ok_or(StorageError::Invalid)?)?);
    }
    if parts.is_empty() {
        return Err(StorageError::Invalid);
    }
    // 从卷根逐段 nofollow，目录身份与文件读取使用同一个新打开的目录句柄。
    let dir = descend(&root.dir, &parts)?;
    let id = directoryId(&dir)?;
    let canonPath = Arc::from(joinPartsToPath(&root.canonPath, &parts));
    let scope = ScopedFiles {
        dir: Arc::new(dir),
        canonPath,
        rootKey: root.rootKey.joinParts(&parts),
        lease: None,
        sessionQueueScope: None,
    };
    Ok((id, scope.read("magpie.json", 2 * 1024 * 1024)?))
}

impl MagpieBridge {
    #[cfg(feature = "storage")]
    pub fn readHome(
        path: &std::path::Path,
        upstream: &str,
        appVersion: &str,
    ) -> Result<Option<CatalogSelection>, ModelError> {
        let (directoryId, bytes) = match readHomeFile(path) {
            Ok(file) => file,
            Err(e) if e.code() == "ENOENT" => return Ok(None),
            Err(e) => {
                return Err(match e.status() {
                    400 => ModelError::Invalid,
                    403 => ModelError::Denied,
                    413 => ModelError::TooLarge,
                    _ => ModelError::Http(e.status()),
                });
            }
        };
        let (bridge, model) = Self::fromCatalog(bytes, upstream, appVersion)?;
        Ok(Some(CatalogSelection {
            bridge,
            model,
            directoryId,
        }))
    }

    /// 经大小校验的本机同步目录，只选原模型及本机回环。
    pub fn fromCatalog(
        bytes: Vec<u8>,
        upstream: &str,
        appVersion: &str,
    ) -> Result<(Self, CatalogModel), ModelError> {
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(ModelError::TooLarge);
        }
        let file: File =
            serde_json::from_slice(&Zeroizing::new(bytes)).map_err(|_| ModelError::Invalid)?;
        if file.gateway.version != 1
            || upstream.is_empty()
            || upstream.encode_utf16().count() > 240
            || upstream.contains(',')
            || upstream.chars().any(char::is_whitespace)
        {
            return Err(ModelError::Invalid);
        }
        let top = &file.connection;
        let inner = &file.gateway.connection;
        let key = top
            .apiKey
            .as_deref()
            .or(inner.apiKey.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(ModelError::Denied)?;
        if inner.apiKey.as_deref().is_some_and(|k| k.trim() != key)
            || HeaderValue::from_str(key).is_err()
        {
            return Err(ModelError::Invalid);
        }
        let mut urls = [&top.url, &top.baseUrl, &inner.url, &inner.baseUrl]
            .into_iter()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .map(|s| base(s));
        let url = urls.next().ok_or(ModelError::Invalid)??;
        for candidate in urls {
            if candidate? != url {
                return Err(ModelError::Denied);
            }
        }
        let version: String = appVersion
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
            .collect();
        let userAgent = format!(
            "CodaBot/{}",
            if version.is_empty() {
                "1.0.0"
            } else {
                &version
            }
        );
        if file
            .gateway
            .models
            .iter()
            .any(|m| m.contextWindow == Some(0) || m.maxOutputTokens == Some(0))
        {
            return Err(ModelError::Invalid);
        }
        let model = file
            .gateway
            .models
            .into_iter()
            .find(|m| m.id.trim() == upstream)
            .ok_or(ModelError::Conflict)?;
        Ok((
            Self {
                v1BaseUrl: url,
                apiKey: Arc::new(Zeroizing::new(key.to_owned())),
                userAgent,
                provider: None,
            },
            model,
        ))
    }
}
