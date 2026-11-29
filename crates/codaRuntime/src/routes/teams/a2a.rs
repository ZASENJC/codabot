//! A2A 服务配置（`GET/PUT /api/agents/a2a/{get,save}`）与远端团队连接（`POST /api/agents/connect`）。
//!
//! 安全不变量：
//! - A2A 本机访问令牌与远端团队连接令牌只存入既有 OS 钥匙串（`coda_core::credentials::Vault::a2a`），
//!   `settings.json` 只留非机密配置与 43 字符 opaque handle，接口响应绝不回传明文凭据；
//! - 钥匙串故障直接返回 503，不静默降级回明文文件；
//! - 远端团队连接强制公网 HTTPS（无内嵌账号密码与 fragment）、DNS 钉 IP 禁私网/loopback SSRF、
//!   禁止重定向，且校验 Agent Card 中声明的接口地址与同源凭据边界。
use super::{
    super::{
        Caller, Control, Fail, Reply,
        files::{
            fsPath::{badRequest, fail, forbidden},
            outbound::{self, DownloadError},
        },
        invalidField, strictObject, text,
    },
    a2aBaseUrl, mapTeamError, requireLocal,
};
use crate::registry::teams::{self, validTeamName};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use coda_core::credentials::{CredentialHandle, Vault, VaultError};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Map, Value, json};
use std::{fs, path::Path, time::Duration};
use url::{Host, Url};
use zeroize::Zeroizing;

const a2aServerScope: &str = "server";
const a2aServerBinding: &str = "coda.a2a.server.v1";
const connectTimeout: Duration = Duration::from_secs(20);
const maxCardBytes: usize = 2 * 1024 * 1024;
const thinkingLevels: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn vaultFail(err: VaultError) -> Fail {
    let status = StatusCode::from_u16(err.status()).unwrap_or(StatusCode::SERVICE_UNAVAILABLE);
    let message = match err {
        VaultError::Invalid => "A2A 凭证参数无效",
        VaultError::Forbidden => "A2A 凭证绑定不匹配",
        VaultError::Missing => "A2A 凭证不存在",
        VaultError::TooLarge => "A2A 凭证超过长度上限",
        VaultError::Busy => "安全存储正忙，请稍后重试",
        VaultError::Timeout => "安全存储超时，请稍后重试",
        VaultError::Unavailable => "系统安全存储不可用",
    };
    fail(status, message)
}

fn generateHexToken() -> Result<Zeroizing<String>, Fail> {
    let mut bytes = [0u8; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "无法生成安全访问令牌"))?;
    let mut hex = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(Zeroizing::new(hex))
}

struct StoredA2a {
    enabled: bool,
    directory: String,
    modelId: String,
    thinkingLevel: Option<String>,
    tokenHandle: Option<String>,
    legacyToken: Option<String>,
}

fn parseStoredA2a(map: &Map<String, Value>) -> StoredA2a {
    let obj = map.get("a2a").and_then(Value::as_object);
    let enabled = obj
        .and_then(|v| v.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let directory = obj
        .and_then(|v| v.get("directory"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let modelId = obj
        .and_then(|v| v.get("modelId"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let thinkingLevel = obj
        .and_then(|v| v.get("thinkingLevel"))
        .and_then(Value::as_str)
        .filter(|level| thinkingLevels.contains(level))
        .map(str::to_owned);
    let tokenHandle = obj
        .and_then(|v| v.get("tokenHandle"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let legacyToken = obj
        .and_then(|v| v.get("token"))
        .and_then(Value::as_str)
        .filter(|s| s.len() >= 32)
        .map(str::to_owned);
    StoredA2a {
        enabled,
        directory,
        modelId,
        thinkingLevel,
        tokenHandle,
        legacyToken,
    }
}

fn buildA2aResponse(
    enabled: bool,
    directory: &str,
    modelId: &str,
    thinkingLevel: Option<&str>,
    hasToken: bool,
    url: &str,
) -> Value {
    let mut out = Map::new();
    out.insert("enabled".into(), Value::Bool(enabled));
    out.insert("directory".into(), Value::String(directory.to_owned()));
    out.insert("modelId".into(), Value::String(modelId.to_owned()));
    if let Some(level) = thinkingLevel {
        out.insert("thinkingLevel".into(), Value::String(level.to_owned()));
    }
    // 响应绝不回传明文 token，仅告知前端是否已配置凭据。
    out.insert("hasToken".into(), Value::Bool(hasToken));
    out.insert("url".into(), Value::String(url.to_owned()));
    Value::Object(out)
}

fn resolveA2aWorkspace(raw: &str) -> Result<String, Fail> {
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(badRequest("请配置 A2A 工作目录的绝对路径"));
    }
    let resolved = dunce::canonicalize(path).map_err(|err| {
        if matches!(
            err.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ) {
            fail(StatusCode::NOT_FOUND, "A2A 工作目录不存在，请重新选择")
        } else {
            fail(StatusCode::INTERNAL_SERVER_ERROR, "无法解析 A2A 工作目录")
        }
    })?;
    let meta = fs::metadata(&resolved)
        .map_err(|_| fail(StatusCode::NOT_FOUND, "A2A 工作目录不存在，请重新选择"))?;
    if !meta.is_dir() {
        return Err(badRequest("A2A 工作目录必须是文件夹"));
    }
    Ok(resolved.to_string_lossy().into_owned())
}

pub(super) async fn handleGet(
    control: &Control,
    caller: &Caller,
    headers: &HeaderMap,
) -> Reply {
    requireLocal(caller, "请在桌面端或服务器本机读取 A2A 设置")?;
    let settings = control.settings.clone();
    let vaultProfile = control.vaultProfile().to_owned();
    let url = a2aBaseUrl(headers);
    let data = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        let map = settings.read().map_err(|e| {
            fail(
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                e.message,
            )
        })?;
        let stored = parseStoredA2a(&map);
        let hasToken = if let Some(ref rawHandle) = stored.tokenHandle {
            let handle = CredentialHandle::fromWire(rawHandle).map_err(vaultFail)?;
            let vault = Vault::a2a(&vaultProfile, a2aServerScope).map_err(vaultFail)?;
            vault
                .hasA2aSecret(&handle, a2aServerBinding)
                .map_err(vaultFail)?
        } else {
            stored.legacyToken.is_some()
        };
        Ok(buildA2aResponse(
            stored.enabled,
            &stored.directory,
            &stored.modelId,
            stored.thinkingLevel.as_deref(),
            hasToken,
            &url,
        ))
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "读取 A2A 设置失败"))??;
    Ok((data, "成功"))
}

pub(super) async fn handleSave(
    control: &Control,
    caller: &Caller,
    headers: &HeaderMap,
    input: &Map<String, Value>,
) -> Reply {
    strictObject(input, &["enabled", "directory", "modelId", "thinkingLevel"])?;
    let Some(enabled) = input.get("enabled").and_then(Value::as_bool) else {
        return Err(invalidField("enabled"));
    };
    let rawDirectory = text(input, "directory", 0, 4096)?.to_owned();
    let modelId = text(input, "modelId", 0, 256)?.to_owned();
    let thinkingLevel = match input.get("thinkingLevel") {
        None | Some(Value::Null) => None,
        Some(Value::String(level)) if thinkingLevels.contains(&level.as_str()) => {
            Some(level.clone())
        }
        Some(_) => return Err(invalidField("thinkingLevel")),
    };
    requireLocal(caller, "请在桌面端或服务器本机管理 A2A 设置")?;
    let settings = control.settings.clone();
    let vaultProfile = control.vaultProfile().to_owned();
    let url = a2aBaseUrl(headers);

    let data = tokio::task::spawn_blocking(move || -> Result<Value, Fail> {
        // ACT: 关闭入口不依赖旧目录或模型仍存在；重新开启时再次严格校验。
        let directory = if enabled {
            if modelId.is_empty() {
                return Err(badRequest("请选择当前站点开放的文本模型"));
            }
            resolveA2aWorkspace(&rawDirectory)?
        } else {
            rawDirectory
        };

        let existingMap = settings.read().map_err(|e| {
            fail(
                StatusCode::from_u16(e.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                e.message,
            )
        })?;
        let previous = parseStoredA2a(&existingMap);
        let vault = Vault::a2a(&vaultProfile, a2aServerScope).map_err(vaultFail)?;

        let existingValidHandle = match previous.tokenHandle {
            Some(ref rawHandle) => {
                let handle = CredentialHandle::fromWire(rawHandle).map_err(vaultFail)?;
                if vault
                    .hasA2aSecret(&handle, a2aServerBinding)
                    .map_err(vaultFail)?
                {
                    Some(rawHandle.clone())
                } else {
                    None
                }
            }
            None => None,
        };

        let mut newlyCreatedHandle: Option<CredentialHandle> = None;
        let finalHandle = if let Some(valid) = existingValidHandle {
            Some(valid)
        } else if let Some(ref legacy) = previous.legacyToken {
            let handle = vault
                .bindA2aSecret(a2aServerBinding, legacy)
                .map_err(vaultFail)?;
            let wire = handle.toWire();
            newlyCreatedHandle = Some(handle);
            Some(wire)
        } else if enabled {
            let secret = generateHexToken()?;
            let handle = vault
                .bindA2aSecret(a2aServerBinding, &secret)
                .map_err(vaultFail)?;
            let wire = handle.toWire();
            newlyCreatedHandle = Some(handle);
            Some(wire)
        } else {
            None
        };

        let mut nextA2a = Map::new();
        nextA2a.insert("enabled".into(), Value::Bool(enabled));
        nextA2a.insert("directory".into(), Value::String(directory.clone()));
        nextA2a.insert("modelId".into(), Value::String(modelId.clone()));
        if let Some(ref level) = thinkingLevel {
            nextA2a.insert("thinkingLevel".into(), Value::String(level.clone()));
        }
        if let Some(ref handle) = finalHandle {
            nextA2a.insert("tokenHandle".into(), Value::String(handle.clone()));
        }

        let writeRes = settings.update(|map| {
            map.insert("a2a".into(), Value::Object(nextA2a));
            Ok(())
        });
        if let Err(err) = writeRes {
            if let Some(ref handle) = newlyCreatedHandle {
                let _ = vault.removeA2aSecret(handle);
            }
            return Err(fail(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
                err.message,
            ));
        }

        Ok(buildA2aResponse(
            enabled,
            &directory,
            &modelId,
            thinkingLevel.as_deref(),
            finalHandle.is_some(),
            &url,
        ))
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存 A2A 设置失败"))??;
    Ok((data, "成功"))
}

fn validatePublicHttpsUrl(raw: &str, message: &'static str) -> Result<Url, Fail> {
    if raw.contains('#') {
        return Err(badRequest(message));
    }
    let parsed = outbound::remoteAddress(raw, true).map_err(|err| {
        if err.turnError().status == StatusCode::FORBIDDEN {
            err
        } else {
            badRequest(message)
        }
    })?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(badRequest(message));
    }
    Ok(parsed)
}

fn validateRemoteAgentCard(
    cardValue: &Value,
    cardOrigin: &str,
    hasToken: bool,
) -> Result<Value, Fail> {
    let Some(obj) = cardValue.as_object() else {
        return Err(fail(StatusCode::BAD_GATEWAY, "远端 Agent Card 格式无效"));
    };
    let checkStr = |field: &str, maxLen: usize| -> Result<&str, Fail> {
        obj.get(field)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= maxLen)
            .ok_or_else(|| fail(StatusCode::BAD_GATEWAY, format!("远端 Agent Card 缺少有效字段 {field}")))
    };
    let _ = checkStr("name", 256)?;
    let _ = checkStr("description", 4000)?;
    let _ = checkStr("version", 128)?;

    let checkEndpoint = |rawEndpoint: &str| -> Result<(), Fail> {
        let parsed = validatePublicHttpsUrl(
            rawEndpoint,
            "Agent Card 中的接口地址必须是无内嵌凭据的公网 HTTPS 地址",
        )?;
        if hasToken && parsed.origin().ascii_serialization() != cardOrigin {
            return Err(forbidden("不能将 A2A 密钥转发给 Agent Card 中的其他来源"));
        }
        Ok(())
    };

    if let Some(topUrl) = obj.get("url") {
        let Some(urlStr) = topUrl.as_str() else {
            return Err(fail(StatusCode::BAD_GATEWAY, "远端 Agent Card 接口地址格式无效"));
        };
        checkEndpoint(urlStr)?;
    }

    if let Some(interfaces) = obj.get("supportedInterfaces") {
        let Some(arr) = interfaces.as_array() else {
            return Err(fail(StatusCode::BAD_GATEWAY, "远端 Agent Card supportedInterfaces 无效"));
        };
        if arr.len() > 32 {
            return Err(fail(StatusCode::BAD_GATEWAY, "远端 Agent Card 声明的接口数量过多"));
        }
        for item in arr {
            let Some(urlStr) = item.get("url").and_then(Value::as_str) else {
                return Err(fail(StatusCode::BAD_GATEWAY, "远端 Agent Card 接口缺少有效 url"));
            };
            checkEndpoint(urlStr)?;
        }
    }

    Ok(cardValue.clone())
}

async fn fetchRemoteAgentCard(cardUrl: &Url, token: Option<&str>) -> Result<Value, Fail> {
    let pinned = match cardUrl.host() {
        Some(Host::Domain(domain)) => {
            let port = cardUrl.port_or_known_default().unwrap_or(443);
            let addrs = outbound::addresses(domain, port)
                .await
                .map_err(|err| match err {
                    DownloadError::Rejected(f) => f,
                    DownloadError::Network => {
                        fail(StatusCode::BAD_GATEWAY, "无法解析远端 Agent Card 域名")
                    }
                })?;
            Some((domain.to_owned(), addrs))
        }
        Some(Host::Ipv4(_) | Host::Ipv6(_)) => None,
        None => return Err(badRequest("Agent Card 地址无效")),
    };
    let client = outbound::client(
        pinned
            .as_ref()
            .map(|(host, list)| (host.as_str(), list.as_slice())),
    )
    .map_err(|_| fail(StatusCode::SERVICE_UNAVAILABLE, "无法初始化出站 HTTPS 客户端"))?;

    let mut req = client
        .get(cardUrl.as_str())
        .header(header::ACCEPT, "application/json");
    if let Some(secret) = token.filter(|s| !s.is_empty()) {
        let headerVal = HeaderValue::from_str(&format!("Bearer {secret}"))
            .map_err(|_| badRequest("访问令牌包含无效字符"))?;
        req = req.header(header::AUTHORIZATION, headerVal);
    }

    let mut resp = tokio::time::timeout(connectTimeout, req.send())
        .await
        .map_err(|_| fail(StatusCode::GATEWAY_TIMEOUT, "连接远端团队超时（20 秒）"))?
        .map_err(|_| fail(StatusCode::BAD_GATEWAY, "无法连接远端 Agent Card 地址"))?;

    if resp.status().is_redirection() {
        return Err(forbidden("远端团队连接不允许重定向"));
    }
    if !resp.status().is_success() {
        return Err(fail(
            StatusCode::BAD_GATEWAY,
            format!("获取远端 Agent Card 失败（HTTP {}）", resp.status().as_u16()),
        ));
    }
    if resp
        .content_length()
        .is_some_and(|len| len > maxCardBytes as u64)
    {
        return Err(fail(StatusCode::PAYLOAD_TOO_LARGE, "远端 Agent Card 体积超过 2 MB 上限"));
    }

    let bytes = tokio::time::timeout(connectTimeout, async {
        let mut out = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|_| fail(StatusCode::BAD_GATEWAY, "读取远端 Agent Card 失败"))?
        {
            if out.len() + chunk.len() > maxCardBytes {
                return Err(fail(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "远端 Agent Card 体积超过 2 MB 上限",
                ));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    })
    .await
    .map_err(|_| fail(StatusCode::GATEWAY_TIMEOUT, "读取远端 Agent Card 超时（20 秒）"))??;

    let cardJson: Value = serde_json::from_slice(&bytes)
        .map_err(|_| fail(StatusCode::BAD_GATEWAY, "远端 Agent Card 不是有效的 JSON"))?;
    let cardOrigin = cardUrl.origin().ascii_serialization();
    validateRemoteAgentCard(&cardJson, &cardOrigin, token.is_some_and(|s| !s.is_empty()))
}

pub(super) async fn handleConnect(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    strictObject(input, &["name", "cardUrl", "token"])?;
    let name = text(input, "name", 1, 96)?.to_owned();
    if !validTeamName(&name) {
        return Err(invalidField("name"));
    }
    let rawCardUrl = text(input, "cardUrl", 1, 4096)?.to_owned();
    let token = match input.get("token") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let s = text(input, "token", 0, 8192)?;
            if s.contains(['\r', '\n', '\0']) {
                return Err(invalidField("token"));
            }
            Some(Zeroizing::new(s.to_owned()))
        }
    };
    let cardUrl = validatePublicHttpsUrl(
        &rawCardUrl,
        "Agent Card 地址必须是无内嵌凭据、无锚点的公网 HTTPS 地址",
    )?;
    requireLocal(caller, "请在桌面端或服务器本机连接远端团队")?;

    let card = fetchRemoteAgentCard(&cardUrl, token.as_deref().map(String::as_str)).await?;
    let cardOrigin = cardUrl.origin().ascii_serialization();
    let normalizedCardUrl = cardUrl.to_string();

    let data = control.data.clone();
    let settings = control.settings.clone();
    let vaultProfile = control.vaultProfile().to_owned();
    let bundleTools = control.bundleTools().map(std::path::Path::to_path_buf);
    let protectedRoots = control.protectedRoots().to_vec();
    let agentOperation = caller.agentOperation;
    let savedName = name.clone();
    tokio::task::spawn_blocking(move || {
        teams::saveRemoteTeam(
            &data,
            &settings,
            &vaultProfile,
            bundleTools.as_deref(),
            &protectedRoots,
            &savedName,
            &normalizedCardUrl,
            &cardOrigin,
            token.as_deref().map(String::as_str),
            card,
            agentOperation,
        )
    })
    .await
    .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "保存远端团队失败"))?
    .map_err(mapTeamError)?;

    Ok((json!({ "name": name }), "远端团队已连接"))
}
