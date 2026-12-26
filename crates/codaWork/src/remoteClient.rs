use crate::{
    error::{WorkError, WorkResult},
    localStore::formatSurveyCsv,
    types::{
        AgentTokenRecord, AttachmentRecord, DocLockRecord, DocRevisionRecord, DocumentRecord,
        InviteRecord, KbProposalRecord, MemberRecord, SearchHit, SecretScanFlag, SpaceRecord,
        SurveyDeleteResult, SurveyIpExportMode, SurveyRecord, SurveyResponseRecord, SurveySummary,
        TodoRecord, WorkspaceExportSnapshot, WorkspaceMode, WorkspaceOverview, WorkspaceRole,
        WorkspaceSummary,
    },
    vaultStore::{WorkspaceVaultStore, normalizeAndValidateWorkerOrigin},
};
use coda_core::origin::resolvePublicAddresses;
use reqwest::{
    Client, Method, Response,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, USER_AGENT},
    redirect::Policy,
};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use uuid::Uuid;
use zeroize::Zeroizing;

pub const connectTimeout: Duration = Duration::from_secs(15);
pub const apiRequestTimeout: Duration = Duration::from_secs(30);
pub const deployTimeout: Duration = Duration::from_secs(60);
pub const maxApiResponseBytes: usize = 32 * 1024 * 1024;
pub const maxAttachmentResponseBytes: usize = 64 * 1024 * 1024;

const workUserAgent: &str = "CodaWork/0.1 (Desktop Workspace Client)";

fn defaultTrue() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerHealthInfo {
    #[serde(default = "defaultTrue")]
    pub ok: bool,
    #[serde(default)]
    pub initialized: bool,
    #[serde(default)]
    pub apiVersion: u32,
    #[serde(default)]
    pub schemaVersion: u32,
    #[serde(default)]
    pub syncMode: String,
    #[serde(default)]
    pub r2Enabled: bool,
    #[serde(default)]
    pub workspaceId: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug)]
pub struct BootstrapOutcome {
    pub workspaceId: String,
    pub name: String,
    pub memberId: String,
    pub role: WorkspaceRole,
    pub r2Enabled: bool,
    pub ownerToken: Zeroizing<String>,
}

#[derive(Debug)]
pub struct RedeemInviteOutcome {
    pub workspaceId: String,
    pub name: String,
    pub memberId: String,
    pub role: WorkspaceRole,
    pub r2Enabled: bool,
    pub memberToken: Zeroizing<String>,
}

#[derive(Debug)]
pub struct TokenOverviewOutcome {
    pub workspaceId: String,
    pub name: String,
    pub role: WorkspaceRole,
    pub r2Enabled: bool,
}

#[derive(Clone)]
pub struct RemoteWorkspaceClient {
    tlsConfig: Arc<rustls::ClientConfig>,
}

impl RemoteWorkspaceClient {
    pub fn new() -> WorkResult<Self> {
        let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .and_then(|builder| builder.with_platform_verifier())
        .map_err(|_| WorkError::unavailable("无法初始化安全出站 TLS 配置"))?
        .with_no_client_auth();
        Ok(Self {
            tlsConfig: Arc::new(tls),
        })
    }

    pub async fn buildPinnedClient(
        &self,
        rawUrl: &str,
        timeout: Duration,
    ) -> WorkResult<(Url, Client, Vec<SocketAddr>)> {
        self.buildPinnedClientWithPolicy(rawUrl, timeout, true).await
    }

    async fn buildPinnedClientWithPolicy(
        &self,
        rawUrl: &str,
        timeout: Duration,
        allowDebugLocalhost: bool,
    ) -> WorkResult<(Url, Client, Vec<SocketAddr>)> {
        let url = Url::parse(rawUrl)?;
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(WorkError::forbidden("出站 URL 不允许携带用户名、密码或片段"));
        }
        if !allowDebugLocalhost && (url.scheme() != "https" || url.port() == Some(0)) {
            return Err(WorkError::forbidden("仅允许通过 https:// 公网地址拉取外部资源"));
        }
        let origin = url.origin().ascii_serialization();
        let _ = normalizeAndValidateWorkerOrigin(&origin)?;

        let host = match url.host() {
            Some(Host::Domain(domain)) => domain.to_owned(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            None => return Err(WorkError::bad("URL 缺少主机名")),
        };
        let port = url
            .port_or_known_default()
            .filter(|&p| p > 0)
            .ok_or_else(|| WorkError::bad("URL 端口无效"))?;

        let addrs = if allowDebugLocalhost
            && cfg!(debug_assertions)
            && url.scheme() == "http"
            && url.host() == Some(Host::Ipv4(std::net::Ipv4Addr::LOCALHOST))
            && port >= 1024
        {
            vec![SocketAddr::new(std::net::Ipv4Addr::LOCALHOST.into(), port)]
        } else {
            resolvePublicAddresses(&host, port).await?
        };

        let client = Client::builder()
            .tls_backend_preconfigured((*self.tlsConfig).clone())
            .connect_timeout(connectTimeout)
            .timeout(timeout)
            .pool_max_idle_per_host(0)
            .no_proxy()
            .redirect(Policy::none())
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|err| WorkError::unavailable(format!("构建安全 HTTP 客户端失败：{err}")))?;

        Ok((url, client, addrs))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn sendRawDetailed(
        &self,
        method: Method,
        urlStr: &str,
        bearerSecret: Option<&Zeroizing<String>>,
        contentType: Option<&str>,
        body: Option<Vec<u8>>,
        extraHeaders: &[(&str, &str)],
        timeout: Duration,
        maxBytes: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<(u16, Vec<u8>, Option<u64>, Option<String>)> {
        self.sendRawDetailedWithPolicy(
            method,
            urlStr,
            bearerSecret,
            contentType,
            body,
            extraHeaders,
            timeout,
            maxBytes,
            cancel,
            true,
        )
        .await
    }

    pub async fn downloadPublicResource(
        &self,
        urlStr: &str,
        timeout: Duration,
        maxBytes: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<(u16, Vec<u8>, Option<String>)> {
        let (status, bytes, _, ct) = self
            .sendRawDetailedWithPolicy(
                Method::GET,
                urlStr,
                None,
                None,
                None,
                &[],
                timeout,
                maxBytes,
                cancel,
                false,
            )
            .await?;
        Ok((status, bytes, ct))
    }

    #[allow(clippy::too_many_arguments)]
    async fn sendRawDetailedWithPolicy(
        &self,
        method: Method,
        urlStr: &str,
        bearerSecret: Option<&Zeroizing<String>>,
        contentType: Option<&str>,
        body: Option<Vec<u8>>,
        extraHeaders: &[(&str, &str)],
        timeout: Duration,
        maxBytes: usize,
        cancel: &CancellationToken,
        allowDebugLocalhost: bool,
    ) -> WorkResult<(u16, Vec<u8>, Option<u64>, Option<String>)> {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let (parsed, client, addrs) = self
            .buildPinnedClientWithPolicy(urlStr, timeout, allowDebugLocalhost)
            .await?;
        let mut req = client
            .request(method, parsed)
            .header(USER_AGENT, workUserAgent)
            .header(ACCEPT, "application/json, text/csv, application/octet-stream;q=0.8");
        if let Some(secret) = bearerSecret {
            let mut val = HeaderValue::from_str(&format!("Bearer {}", secret.as_str()))
                .map_err(|_| WorkError::bad("凭据包含非法请求头字符"))?;
            val.set_sensitive(true);
            req = req.header(AUTHORIZATION, val);
        }
        if let Some(ct) = contentType {
            req = req.header(CONTENT_TYPE, ct);
        }
        for (k, v) in extraHeaders {
            req = req.header(*k, *v);
        }
        if let Some(payload) = body {
            req = req.body(payload);
        }

        let response = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(WorkError::cancelled()),
            res = req.send() => res.map_err(mapReqwestError)?,
        };
        if response
            .remote_addr()
            .is_some_and(|peer| !addrs.contains(&peer))
            || response.status().is_redirection()
        {
            return Err(WorkError::forbidden("远端连接校验失败或尝试重定向，已拦截"));
        }
        let status = response.status().as_u16();
        let retryAfterSecs = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let respContentType = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.split(';').next().unwrap_or("").trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let bytes = readBoundedBody(response, maxBytes, cancel).await?;
        if let Some(secret) = bearerSecret
            && !secret.is_empty()
            && bytes
                .windows(secret.len())
                .any(|w| w == secret.as_bytes())
        {
            return Err(WorkError::forbidden("上游响应疑似回显凭据，已安全拦截"));
        }
        Ok((status, bytes, retryAfterSecs, respContentType))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn sendRaw(
        &self,
        method: Method,
        urlStr: &str,
        bearerSecret: Option<&Zeroizing<String>>,
        contentType: Option<&str>,
        body: Option<Vec<u8>>,
        extraHeaders: &[(&str, &str)],
        timeout: Duration,
        maxBytes: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<(u16, Vec<u8>)> {
        let (status, bytes, _, _) = self
            .sendRawDetailed(
                method,
                urlStr,
                bearerSecret,
                contentType,
                body,
                extraHeaders,
                timeout,
                maxBytes,
                cancel,
            )
            .await?;
        Ok((status, bytes))
    }

    #[cfg(target_os = "linux")]
    async fn loadBoundOriginAndToken(
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<(String, Zeroizing<String>)> {
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let vaultClone = vault.clone();
        let id = workspaceId.to_owned();
        let mut task = tokio::task::spawn_blocking(move || {
            let rec = vaultClone
                .getRemoteWorkspace(&id)?
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
            let token = vaultClone.loadBoundToken(&id, &rec.workerOrigin)?;
            Ok((rec.workerOrigin, token))
        });
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err(WorkError::cancelled()),
            res = &mut task => res
                .map_err(|_| WorkError::unavailable("读取协作空间钥匙串凭据任务异常终止"))?,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn callAuthedBytes(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        method: Method,
        pathAndQuery: &str,
        contentType: Option<&str>,
        rawBody: Option<Vec<u8>>,
        maxBytes: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<u8>> {
        #[cfg(target_os = "linux")]
        let (workerOrigin, token) =
            Self::loadBoundOriginAndToken(vault, workspaceId, cancel).await?;
        #[cfg(not(target_os = "linux"))]
        let (workerOrigin, token) = {
            let rec = vault
                .getRemoteWorkspace(workspaceId)?
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
            let token = vault.loadBoundToken(workspaceId, &rec.workerOrigin)?;
            (rec.workerOrigin, token)
        };
        let fullUrl = format!("{workerOrigin}{pathAndQuery}");
        let (status, bytes) = self
            .sendRaw(
                method,
                &fullUrl,
                Some(&token),
                contentType,
                rawBody,
                &[],
                apiRequestTimeout,
                maxBytes,
                cancel,
            )
            .await?;
        drop(token);

        if (200..300).contains(&status) {
            return Ok(bytes);
        }
        Err(mapHttpErrorBody(status, &bytes))
    }

    async fn callAuthedDataValue(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        method: Method,
        pathAndQuery: &str,
        jsonBody: Option<&Value>,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        let (ct, body) = match jsonBody {
            Some(v) => (Some("application/json"), Some(serde_json::to_vec(v)?)),
            None => (None, None),
        };
        let bytes = self
            .callAuthedBytes(
                vault,
                workspaceId,
                method,
                pathAndQuery,
                ct,
                body,
                maxApiResponseBytes,
                cancel,
            )
            .await?;
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| WorkError::badGateway(format!("Worker 响应 JSON 无效：{e}")))?;
        Ok(unwrapDataEnvelope(val))
    }

    pub async fn checkHealth(
        &self,
        workerOrigin: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkerHealthInfo> {
        let origin = normalizeAndValidateWorkerOrigin(workerOrigin)?;
        let url = format!("{origin}/api/health");
        let (status, bytes) = self
            .sendRaw(
                Method::GET,
                &url,
                None,
                None,
                None,
                &[],
                apiRequestTimeout,
                1024 * 1024,
                cancel,
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(mapHttpErrorBody(status, &bytes));
        }
        let val: Value = serde_json::from_slice(&bytes)?;
        let payload = unwrapDataEnvelope(val);
        Ok(serde_json::from_value(payload)?)
    }

    pub async fn bootstrapWorker(
        &self,
        workerOrigin: &str,
        adminSecret: Zeroizing<String>,
        workspaceName: &str,
        ownerDisplayName: &str,
        rotateOwnerToken: bool,
        cancel: &CancellationToken,
    ) -> WorkResult<BootstrapOutcome> {
        let origin = normalizeAndValidateWorkerOrigin(workerOrigin)?;
        let url = format!("{origin}/api/bootstrap");
        let mut body = json!({
            "name": workspaceName.trim(),
            "ownerDisplayName": ownerDisplayName.trim(),
        });
        if rotateOwnerToken && let Some(obj) = body.as_object_mut() {
            obj.insert("rotateOwnerToken".to_owned(), Value::Bool(true));
        }
        let (status, bytes) = self
            .sendRaw(
                Method::POST,
                &url,
                Some(&adminSecret),
                Some("application/json"),
                Some(serde_json::to_vec(&body)?),
                &[],
                apiRequestTimeout,
                1024 * 1024,
                cancel,
            )
            .await?;
        drop(adminSecret);
        if !(200..300).contains(&status) {
            return Err(mapHttpErrorBody(status, &bytes));
        }
        let val: Value = serde_json::from_slice(&bytes)?;
        let data = unwrapDataEnvelope(val);
        let workspaceId = data["workspaceId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WorkError::badGateway("Worker bootstrap 未返回 workspaceId"))?
            .to_owned();
        let ownerToken = data["ownerToken"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WorkError::badGateway("Worker bootstrap 未返回 ownerToken"))?
            .to_owned();
        let name = data["name"].as_str().unwrap_or(workspaceName).to_owned();
        let memberId = data["ownerMemberId"]
            .as_str()
            .or_else(|| data["memberId"].as_str())
            .unwrap_or("owner")
            .to_owned();
        let role = data["role"]
            .as_str()
            .and_then(WorkspaceRole::parse)
            .unwrap_or(WorkspaceRole::Owner);
        let r2Enabled = data["r2Enabled"].as_bool().unwrap_or(false);

        Ok(BootstrapOutcome {
            workspaceId,
            name,
            memberId,
            role,
            r2Enabled,
            ownerToken: Zeroizing::new(ownerToken),
        })
    }

    pub async fn redeemInvite(
        &self,
        workerOrigin: &str,
        inviteCode: Zeroizing<String>,
        displayName: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<RedeemInviteOutcome> {
        let origin = normalizeAndValidateWorkerOrigin(workerOrigin)?;
        let url = format!("{origin}/api/v1/invites/accept");
        let body = json!({
            "code": inviteCode.as_str().trim(),
            "displayName": displayName.trim(),
        });
        let (status, bytes) = self
            .sendRaw(
                Method::POST,
                &url,
                None,
                Some("application/json"),
                Some(serde_json::to_vec(&body)?),
                &[],
                apiRequestTimeout,
                1024 * 1024,
                cancel,
            )
            .await?;
        drop(inviteCode);
        if !(200..300).contains(&status) {
            return Err(mapHttpErrorBody(status, &bytes));
        }
        let val: Value = serde_json::from_slice(&bytes)?;
        let data = unwrapDataEnvelope(val);
        let workspaceId = data["workspaceId"]
            .as_str()
            .ok_or_else(|| WorkError::badGateway("Worker 兑换邀请码未返回 workspaceId"))?
            .to_owned();
        let memberToken = data["token"]
            .as_str()
            .or_else(|| data["memberToken"].as_str())
            .ok_or_else(|| WorkError::badGateway("Worker 兑换邀请码未返回 token"))?
            .to_owned();
        let name = data["name"].as_str().unwrap_or("在线协作空间").to_owned();
        let memberObj = data.get("member");
        let memberId = memberObj
            .and_then(|m| m["id"].as_str())
            .or_else(|| data["memberId"].as_str())
            .unwrap_or("")
            .to_owned();
        let role = memberObj
            .and_then(|m| m["role"].as_str())
            .or_else(|| data["role"].as_str())
            .and_then(WorkspaceRole::parse)
            .unwrap_or(WorkspaceRole::Editor);
        let r2Enabled = data["r2Enabled"].as_bool().unwrap_or(false);
        Ok(RedeemInviteOutcome {
            workspaceId,
            name,
            memberId,
            role,
            r2Enabled,
            memberToken: Zeroizing::new(memberToken),
        })
    }

    pub async fn inspectOverviewWithToken(
        &self,
        workerOrigin: &str,
        memberToken: &Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<TokenOverviewOutcome> {
        let origin = normalizeAndValidateWorkerOrigin(workerOrigin)?;
        let url = format!("{origin}/api/v1/overview");
        let (status, bytes) = self
            .sendRaw(
                Method::GET,
                &url,
                Some(memberToken),
                None,
                None,
                &[],
                apiRequestTimeout,
                maxApiResponseBytes,
                cancel,
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(mapHttpErrorBody(status, &bytes));
        }
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| WorkError::badGateway(format!("Worker 响应 JSON 无效：{e}")))?;
        let data = unwrapDataEnvelope(val);
        let workspaceId = data["workspaceId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WorkError::badGateway("Worker overview 未返回 workspaceId"))?
            .to_owned();
        let name = data["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("在线协作空间")
            .to_owned();
        let role = data["currentMember"]["role"]
            .as_str()
            .and_then(WorkspaceRole::parse)
            .unwrap_or(WorkspaceRole::Editor);
        let r2Enabled = data["r2Enabled"].as_bool().unwrap_or(false);
        Ok(TokenOverviewOutcome {
            workspaceId,
            name,
            role,
            r2Enabled,
        })
    }

    pub async fn getOverview(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceOverview> {
        #[cfg(target_os = "linux")]
        let rec = {
            let vaultClone = vault.clone();
            let id = workspaceId.to_owned();
            tokio::task::spawn_blocking(move || vaultClone.getRemoteWorkspace(&id))
                .await
                .map_err(|_| WorkError::unavailable("读取协作空间配置任务异常终止"))??
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?
        };
        #[cfg(not(target_os = "linux"))]
        let rec = vault
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, "/api/v1/overview", None, cancel)
            .await?;

        let name = data["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&rec.name)
            .to_owned();
        let r2Enabled = data["r2Enabled"].as_bool().unwrap_or(rec.r2Enabled);
        let role = data["currentMember"]["role"]
            .as_str()
            .and_then(WorkspaceRole::parse)
            .unwrap_or(rec.role);
        #[cfg(target_os = "linux")]
        {
            let vaultClone = vault.clone();
            let id = workspaceId.to_owned();
            let nextName = name.clone();
            let _ = tokio::task::spawn_blocking(move || {
                vaultClone.updateMetadata(&id, Some(&nextName), Some(role), Some(r2Enabled))
            })
            .await;
        }
        #[cfg(not(target_os = "linux"))]
        let _ = vault.updateMetadata(workspaceId, Some(&name), Some(role), Some(r2Enabled));

        let spaces: Vec<SpaceRecord> = match data.get("spaces") {
            Some(Value::Array(arr)) => arr
                .iter()
                .map(normalizeSpaceValue)
                .collect::<WorkResult<Vec<_>>>()?,
            _ => Vec::new(),
        };

        let counts = &data["counts"];
        let pendingKbCount = counts["pendingProposals"].as_u64().unwrap_or(0) as usize;
        let todoOpenCount = counts["openTodos"].as_u64().unwrap_or(0) as usize;
        let docCount = (counts["docs"].as_u64().unwrap_or(0)
            + counts["runbooks"].as_u64().unwrap_or(0)) as usize;
        let surveyCount = counts["surveys"].as_u64().unwrap_or(0) as usize;

        Ok(WorkspaceOverview {
            workspace: WorkspaceSummary {
                workspaceId: data["workspaceId"]
                    .as_str()
                    .unwrap_or(&rec.workspaceId)
                    .to_owned(),
                name,
                mode: WorkspaceMode::Online,
                role,
                localDirectory: None,
                workerOrigin: Some(rec.workerOrigin),
                r2Enabled,
                pendingKbCount,
                todoOpenCount,
                docCount,
                surveyCount,
                offlineCacheReady: false,
                offlineReadOnly: false,
                createdAt: rec.createdAt,
                updatedAt: rec.updatedAt,
            },
            spaces,
            offlineReadOnly: false,
        })
    }

    pub async fn listSpaces(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SpaceRecord>> {
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, "/api/v1/spaces", None, cancel)
            .await?;
        let arr = extractArrayField(&data, "spaces")?;
        arr.iter().map(normalizeSpaceValue).collect()
    }

    pub async fn upsertSpace(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<SpaceRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/spaces/upsert",
                Some(body),
                cancel,
            )
            .await?;
        normalizeSpaceValue(unwrapFieldOrSelf(&data, "space"))
    }

    pub async fn listDocs(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        spaceId: Option<&str>,
        docType: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocumentRecord>> {
        let path = buildQueryPath("/api/v1/docs", &[("spaceId", spaceId), ("docType", docType)]);
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "docs")?;
        arr.iter()
            .map(|item| normalizeDocumentValue(item, None))
            .collect()
    }

    pub async fn getDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let lockOverride = data
            .get("lock")
            .and_then(|v| (!v.is_null()).then(|| serde_json::from_value::<DocLockRecord>(v.clone()).ok()).flatten());
        normalizeDocumentValue(unwrapFieldOrSelf(&data, "doc"), lockOverride)
    }

    pub async fn createDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/docs/create",
                Some(body),
                cancel,
            )
            .await?;
        normalizeDocumentValue(unwrapFieldOrSelf(&data, "doc"), None)
    }

    pub async fn updateDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}/save", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await?;
        normalizeDocumentValue(unwrapFieldOrSelf(&data, "doc"), None)
    }

    pub async fn verifyDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}/verify", encodePathSegment(docId));
        let body = match expectedRevision {
            Some(rev) => json!({ "expectedRevision": rev }),
            None => json!({}),
        };
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(&body), cancel)
            .await?;
        let val = unwrapFieldOrSelf(&data, "doc");
        if val.get("title").is_none() {
            return self.getDoc(vault, workspaceId, docId, cancel).await;
        }
        normalizeDocumentValue(val, None)
    }

    pub async fn deleteDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        expectedRevision: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!("/api/v1/docs/{}/delete", encodePathSegment(docId));
        let _ = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                &path,
                Some(&json!({ "expectedRevision": expectedRevision })),
                cancel,
            )
            .await?;
        Ok(())
    }

    pub async fn listDocRevisions(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocRevisionRecord>> {
        let path = format!("/api/v1/docs/{}/revisions", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "revisions")?;
        arr.iter()
            .map(|v| serde_json::from_value(stripNullObjectFields(v)).map_err(Into::into))
            .collect()
    }

    pub async fn restoreDocRevision(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}/restore", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await?;
        normalizeDocumentValue(unwrapFieldOrSelf(&data, "doc"), None)
    }

    pub async fn acquireDocLock(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocLockRecord> {
        // 旧 Worker 忽略代次参数。续期和释放走新路径，避免误改新锁。
        let action = if body["acquiredAt"].is_null() { "lock" } else { "renewLock" };
        let path = format!("/api/v1/docs/{}/{action}", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await?;
        serde_json::from_value(unwrapFieldOrSelf(&data, "lock").clone()).map_err(Into::into)
    }

    pub async fn releaseDocLock(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        acquiredAt: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<bool> {
        let path = format!("/api/v1/docs/{}/releaseLock", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(&json!({ "acquiredAt": acquiredAt })), cancel)
            .await?;
        Ok(data["unlocked"].as_bool().unwrap_or(false))
    }

    pub async fn shareDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}/share", encodePathSegment(docId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await?;
        let val = unwrapFieldOrSelf(&data, "doc");
        if val.get("title").is_some() {
            return normalizeDocumentValue(val, None);
        }
        let mut doc = self.getDoc(vault, workspaceId, docId, cancel).await?;
        if let Some(slug) = data.get("publicSlug").and_then(Value::as_str) {
            doc.publicSlug = Some(slug.to_owned());
        } else if data.get("publicSlug").is_some_and(Value::is_null) {
            doc.publicSlug = None;
        }
        if let Some(cfg) = data.get("publicConfig") {
            doc.publicConfig = if cfg.is_null() { None } else { Some(cfg.clone()) };
        }
        Ok(doc)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn search(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        query: &str,
        spaceId: Option<&str>,
        docType: Option<&str>,
        limit: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SearchHit>> {
        let limitStr = limit.to_string();
        let path = buildQueryPath(
            "/api/v1/search",
            &[
                ("q", Some(query)),
                ("spaceId", spaceId),
                ("docType", docType),
                ("limit", Some(limitStr.as_str())),
            ],
        );
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        if let Some(arr) = data.as_array() {
            return arr
                .iter()
                .map(|v| serde_json::from_value(v.clone()).map_err(Into::into))
                .collect();
        }
        let mut hits = Vec::new();
        if let Some(docs) = data.get("docs").and_then(Value::as_array) {
            for item in docs {
                if let Ok(doc) = normalizeDocumentValue(item, None) {
                    let snippet = item["snippet"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| doc.contentMd.chars().take(240).collect());
                    hits.push(SearchHit {
                        kind: "document".to_owned(),
                        id: doc.id,
                        spaceId: doc.spaceId,
                        docType: Some(doc.docType),
                        title: doc.title,
                        snippet,
                        revision: doc.revision,
                        updatedAt: doc.updatedAt,
                        score: item["score"].as_f64().unwrap_or(1.0),
                    });
                }
            }
        }
        if docType.is_none()
            && let Some(todos) = data.get("todos").and_then(Value::as_array)
        {
            for item in todos {
                if let Ok(todo) = normalizeTodoValue(item) {
                    let snippet = todo.bodyMd.chars().take(240).collect();
                    hits.push(SearchHit {
                        kind: "todo".to_owned(),
                        id: todo.id,
                        spaceId: todo.spaceId,
                        docType: None,
                        title: todo.title,
                        snippet,
                        revision: todo.revision,
                        updatedAt: todo.updatedAt,
                        score: item["score"].as_f64().unwrap_or(0.5),
                    });
                }
            }
        }
        hits.truncate(limit.clamp(1, 50));
        Ok(hits)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn kbSearch(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        query: Option<&str>,
        serviceName: Option<&str>,
        environment: Option<&str>,
        tag: Option<&str>,
        limit: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<DocumentRecord>> {
        let limitStr = limit.to_string();
        let path = buildQueryPath(
            "/api/v1/kb/search",
            &[
                ("q", query),
                ("serviceName", serviceName),
                ("environment", environment),
                ("tag", tag),
                ("limit", Some(limitStr.as_str())),
            ],
        );
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "runbooks")?;
        arr.iter()
            .map(|item| normalizeDocumentValue(item, None))
            .collect()
    }

    pub async fn kbListProposals(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        spaceId: Option<&str>,
        status: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<KbProposalRecord>> {
        let path = buildQueryPath(
            "/api/v1/kb/proposals",
            &[("spaceId", spaceId), ("status", status)],
        );
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "proposals")?;
        arr.iter().map(normalizeProposalValue).collect()
    }

    pub async fn kbPropose(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<KbProposalRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/kb/propose",
                Some(body),
                cancel,
            )
            .await?;
        let mut prop = normalizeProposalValue(unwrapFieldOrSelf(&data, "proposal"))?;
        if prop.secretScanFlags.is_empty()
            && let Some(flagsVal) = data.get("secretScanFlags")
            && let Ok(flags) = serde_json::from_value::<Vec<SecretScanFlag>>(flagsVal.clone())
        {
            prop.secretScanFlags = flags;
        }
        Ok(prop)
    }

    pub async fn kbReview(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        proposalId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        let path = format!("/api/v1/kb/proposals/{}/review", encodePathSegment(proposalId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await?;
        let proposal = data
            .get("proposal")
            .map(normalizeProposalValue)
            .transpose()?;
        let document = data
            .get("document")
            .filter(|v| !v.is_null())
            .map(|v| normalizeDocumentValue(v, None))
            .transpose()?;
        if let Some(p) = proposal {
            return Ok(json!({ "proposal": p, "document": document }));
        }
        Ok(data)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn listTodos(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        spaceId: Option<&str>,
        status: Option<&str>,
        assigneeId: Option<&str>,
        tag: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<TodoRecord>> {
        let path = buildQueryPath(
            "/api/v1/todos",
            &[
                ("spaceId", spaceId),
                ("status", status),
                ("assigneeId", assigneeId),
                ("tag", tag),
            ],
        );
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "todos")?;
        arr.iter().map(normalizeTodoValue).collect()
    }

    pub async fn upsertTodo(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/todos/upsert",
                Some(body),
                cancel,
            )
            .await?;
        normalizeTodoValue(unwrapFieldOrSelf(&data, "todo"))
    }

    pub async fn deleteTodo(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        todoId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!("/api/v1/todos/{}/delete", encodePathSegment(todoId));
        let body = match expectedRevision {
            Some(rev) => json!({ "expectedRevision": rev }),
            None => json!({}),
        };
        let _ = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(&body), cancel)
            .await?;
        Ok(())
    }

    pub async fn listSurveys(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        spaceId: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SurveyRecord>> {
        let path = buildQueryPath("/api/v1/surveys", &[("spaceId", spaceId)]);
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "surveys")?;
        arr.iter().map(normalizeSurveyValue).collect()
    }

    pub async fn getSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        let path = format!("/api/v1/surveys/{}", encodePathSegment(surveyId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        normalizeSurveyValue(unwrapFieldOrSelf(&data, "survey"))
    }

    pub async fn upsertSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/surveys/upsert",
                Some(body),
                cancel,
            )
            .await?;
        normalizeSurveyValue(unwrapFieldOrSelf(&data, "survey"))
    }

    pub async fn deleteSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        expectedRevision: Option<i64>,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyDeleteResult> {
        let path = format!("/api/v1/surveys/{}/delete", encodePathSegment(surveyId));
        let body = match expectedRevision {
            Some(rev) => json!({ "expectedRevision": rev }),
            None => json!({}),
        };
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::POST, &path, Some(&body), cancel)
            .await
            .map_err(|err| {
                // 还没更新到带删除接口的 Worker 会回「未知接口路径」，换成能照着做的提示。
                // 用 426 而不是 409：前端把 409 当版本冲突，会吞掉这条提示改说「已在其他端更新」。
                if err.status == 404 && err.message.contains("未知接口路径") {
                    WorkError::new(426, "WORKER_OUTDATED", "在线空间的 Worker 版本过旧，不支持删除调研：请先在协作空间设置里更新 Worker")
                } else {
                    err
                }
            })?;
        let count = |key: &str| data.get(key).and_then(Value::as_u64).unwrap_or(0) as usize;
        Ok(SurveyDeleteResult {
            deleted: data.get("deleted").and_then(Value::as_bool).unwrap_or(true),
            responsesDeleted: count("responsesDeleted"),
            attachmentsDeleted: count("attachmentsDeleted"),
        })
    }

    pub async fn listSurveyResponses(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        limit: usize,
        offset: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SurveyResponseRecord>> {
        // Worker 的 REST 路由不认 limit / offset，固定按提交时间倒序返回最新 1000 条；这里在本地按同样语义截取，
        // 与本地空间的分页一致（超过 1000 条的更早样本远端暂取不到）。
        let path = format!("/api/v1/surveys/{}/responses", encodePathSegment(surveyId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let arr = extractArrayField(&data, "responses")?;
        arr.iter().skip(offset).take(limit).map(normalizeSurveyResponseValue).collect()
    }

    pub async fn setSurveyResponseValidity(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        responseId: &str,
        isInvalid: bool,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyResponseRecord> {
        let path = format!(
            "/api/v1/surveys/{}/responses/{}/validity",
            encodePathSegment(surveyId),
            encodePathSegment(responseId)
        );
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                &path,
                Some(&json!({ "isInvalid": isInvalid })),
                cancel,
            )
            .await?;
        let candidate = unwrapFieldOrSelf(&data, "response");
        if candidate.get("id").is_some() && candidate.get("submittedAt").is_some() {
            return normalizeSurveyResponseValue(candidate);
        }
        Ok(SurveyResponseRecord {
            id: responseId.to_owned(),
            surveyId: surveyId.to_owned(),
            answers: json!({}),
            submitterIp: None,
            submitterIpHash: None,
            submitterCountry: None,
            userAgent: None,
            flaggedInvalid: parseBoolish(
                data.get("flaggedInvalid").or_else(|| data.get("isInvalid")),
                isInvalid,
            ),
            submittedAt: 0,
        })
    }

    pub async fn getSurveySummary(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveySummary> {
        let path = format!("/api/v1/surveys/{}/summary", encodePathSegment(surveyId));
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, &path, None, cancel)
            .await?;
        let survey = if data.get("survey").is_some_and(Value::is_object) {
            normalizeSurveyValue(&data["survey"])?
        } else {
            self.getSurvey(vault, workspaceId, surveyId, cancel).await?
        };
        let validOpt = data["validResponses"]
            .as_u64()
            .or_else(|| data["totalValidResponses"].as_u64())
            .map(|n| n as usize);
        let totalResponses = data["totalResponses"]
            .as_u64()
            .map(|n| n as usize)
            .or(validOpt)
            .unwrap_or(0);
        let validResponses = validOpt.unwrap_or(totalResponses);
        let fieldStats = data
            .get("fieldStats")
            .or_else(|| data.get("fields"))
            .filter(|v| !v.is_null())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let sampleAnswers = data
            .get("sampleAnswers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(SurveySummary {
            survey,
            totalResponses,
            validResponses,
            fieldStats,
            sampleAnswers,
        })
    }

    pub async fn exportSurveyCsv(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        ipMode: SurveyIpExportMode,
        cancel: &CancellationToken,
    ) -> WorkResult<String> {
        let survey = self.getSurvey(vault, workspaceId, surveyId, cancel).await?;
        let responses = self
            .listSurveyResponses(vault, workspaceId, surveyId, 5000, 0, cancel)
            .await?;
        Ok(formatSurveyCsv(&survey, &responses, ipMode))
    }

    pub async fn listMembers(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<MemberRecord>> {
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, "/api/v1/members", None, cancel)
            .await?;
        let arr = extractArrayField(&data, "members")?;
        arr.iter()
            .map(|v| serde_json::from_value(stripNullObjectFields(v)).map_err(Into::into))
            .collect()
    }

    pub async fn updateMember(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<MemberRecord> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/members/update",
                Some(body),
                cancel,
            )
            .await?;
        serde_json::from_value(stripNullObjectFields(unwrapFieldOrSelf(&data, "member")))
            .map_err(Into::into)
    }

    pub async fn listInvites(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<InviteRecord>> {
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, "/api/v1/invites", None, cancel)
            .await?;
        let arr = extractArrayField(&data, "invites")?;
        arr.iter()
            .map(|v| serde_json::from_value(stripNullObjectFields(v)).map_err(Into::into))
            .collect()
    }

    pub async fn createInvite(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        self.callAuthedDataValue(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/invites/create",
            Some(body),
            cancel,
        )
        .await
    }

    pub async fn revokeInvite(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        inviteId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let _ = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/invites/revoke",
                Some(&json!({ "id": inviteId })),
                cancel,
            )
            .await?;
        Ok(())
    }

    pub async fn listAgentTokens(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<AgentTokenRecord>> {
        let data = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::GET,
                "/api/v1/agentTokens",
                None,
                cancel,
            )
            .await?;
        let arr = extractArrayField(&data, "agentTokens")?;
        arr.iter().map(normalizeAgentTokenValue).collect()
    }

    pub async fn createAgentToken(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        self.callAuthedDataValue(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/agentTokens/create",
            Some(body),
            cancel,
        )
        .await
    }

    pub async fn revokeAgentToken(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        tokenId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let _ = self
            .callAuthedDataValue(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/agentTokens/revoke",
                Some(&json!({ "id": tokenId })),
                cancel,
            )
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn uploadAttachment(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        spaceId: &str,
        ownerType: &str,
        ownerId: &str,
        fileName: &str,
        mime: &str,
        bytes: &[u8],
        cancel: &CancellationToken,
    ) -> WorkResult<AttachmentRecord> {
        let safeFileName = fileName.replace(['"', '\r', '\n'], "_");
        let safeMime = if mime.trim().is_empty() || mime.contains(['\r', '\n']) {
            "application/octet-stream"
        } else {
            mime.trim()
        };
        let boundary = format!("----CodaWorkAtt{}", Uuid::new_v4().simple());
        let mut body = Vec::with_capacity(bytes.len() + 512);
        for (fieldName, fieldVal) in [
            ("spaceId", spaceId),
            ("ownerType", ownerType),
            ("ownerId", ownerId),
        ] {
            body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
            body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{fieldName}\"\r\n\r\n{fieldVal}\r\n")
                    .as_bytes(),
            );
        }
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"file\"; filename=\"{safeFileName}\"\r\nContent-Type: {safeMime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let ct = format!("multipart/form-data; boundary={boundary}");
        let respBytes = self
            .callAuthedBytes(
                vault,
                workspaceId,
                Method::POST,
                "/api/v1/attachments/upload",
                Some(&ct),
                Some(body),
                maxApiResponseBytes,
                cancel,
            )
            .await?;
        let val: Value = serde_json::from_slice(&respBytes)
            .map_err(|e| WorkError::badGateway(format!("Worker 附件上传响应无效：{e}")))?;
        let data = unwrapDataEnvelope(val);
        serde_json::from_value(stripNullObjectFields(unwrapFieldOrSelf(&data, "attachment")))
            .map_err(Into::into)
    }

    pub async fn downloadAttachmentWithMeta(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        attachmentId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<(Option<String>, Vec<u8>)> {
        #[cfg(target_os = "linux")]
        let (workerOrigin, token) =
            Self::loadBoundOriginAndToken(vault, workspaceId, cancel).await?;
        #[cfg(not(target_os = "linux"))]
        let (workerOrigin, token) = {
            let rec = vault
                .getRemoteWorkspace(workspaceId)?
                .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
            let token = vault.loadBoundToken(workspaceId, &rec.workerOrigin)?;
            (rec.workerOrigin, token)
        };
        let fullUrl = format!(
            "{workerOrigin}/api/v1/attachments/{}",
            encodePathSegment(attachmentId)
        );
        let (status, bytes, _, respContentType) = self
            .sendRawDetailed(
                Method::GET,
                &fullUrl,
                Some(&token),
                None,
                None,
                &[],
                apiRequestTimeout,
                maxAttachmentResponseBytes,
                cancel,
            )
            .await?;
        drop(token);
        if (200..300).contains(&status) {
            return Ok((respContentType, bytes));
        }
        Err(mapHttpErrorBody(status, &bytes))
    }

    pub async fn downloadAttachment(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        attachmentId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<u8>> {
        let path = format!("/api/v1/attachments/{}", encodePathSegment(attachmentId));
        self.callAuthedBytes(
            vault,
            workspaceId,
            Method::GET,
            &path,
            None,
            None,
            maxAttachmentResponseBytes,
            cancel,
        )
        .await
    }

    pub async fn exportSnapshot(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceExportSnapshot> {
        let data = self
            .callAuthedDataValue(vault, workspaceId, Method::GET, "/api/v1/export", None, cancel)
            .await?;
        normalizeExportSnapshotValue(&data)
    }

    pub async fn importSnapshot(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        snapshot: &WorkspaceExportSnapshot,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        let body = serde_json::to_value(snapshot)?;
        self.callAuthedDataValue(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/import",
            Some(&body),
            cancel,
        )
        .await
    }
}

fn unwrapDataEnvelope(val: Value) -> Value {
    if let Some(obj) = val.as_object()
        && obj.contains_key("code")
        && let Some(data) = obj.get("data")
    {
        return data.clone();
    }
    val
}

fn unwrapFieldOrSelf<'a>(data: &'a Value, key: &str) -> &'a Value {
    if let Some(obj) = data.as_object()
        && let Some(inner) = obj.get(key)
        && !inner.is_null()
    {
        return inner;
    }
    data
}

fn extractArrayField<'a>(data: &'a Value, key: &str) -> WorkResult<&'a Vec<Value>> {
    if let Some(arr) = data.as_array() {
        return Ok(arr);
    }
    if let Some(arr) = data.get(key).and_then(Value::as_array) {
        return Ok(arr);
    }
    Err(WorkError::badGateway(format!(
        "Worker 响应缺少列表字段 {key}"
    )))
}

fn matchesDefaultShape(candidate: &Value, defaultVal: &Value) -> bool {
    match defaultVal {
        Value::Array(_) => candidate.is_array(),
        Value::Object(_) => candidate.is_object(),
        _ => !candidate.is_null(),
    }
}

fn coerceJsonCandidate(val: &Value, defaultVal: &Value) -> Option<Value> {
    if val.is_null() {
        return None;
    }
    if let Some(raw) = val.as_str() {
        let parsed = serde_json::from_str::<Value>(raw).ok()?;
        return matchesDefaultShape(&parsed, defaultVal).then_some(parsed);
    }
    matchesDefaultShape(val, defaultVal).then(|| val.clone())
}

fn parseJsonField(obj: &Map<String, Value>, primaryKey: &str, jsonStrKey: &str, defaultVal: Value) -> Value {
    if let Some(v) = obj.get(primaryKey)
        && let Some(coerced) = coerceJsonCandidate(v, &defaultVal)
    {
        return coerced;
    }
    if primaryKey != jsonStrKey
        && let Some(v) = obj.get(jsonStrKey)
        && let Some(coerced) = coerceJsonCandidate(v, &defaultVal)
    {
        return coerced;
    }
    defaultVal
}

fn parseStringArrayField(obj: &Map<String, Value>, primaryKey: &str, jsonStrKey: &str) -> Value {
    let parsed = parseJsonField(obj, primaryKey, jsonStrKey, json!([]));
    match parsed {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .filter_map(|v| v.as_str().map(|s| Value::String(s.to_owned())))
                .collect(),
        ),
        _ => json!([]),
    }
}

fn parseOptionalJsonField(obj: &Map<String, Value>, primaryKey: &str, jsonStrKey: &str) -> Option<Value> {
    if let Some(v) = obj.get(primaryKey) {
        if v.is_null() {
            return None;
        }
        if let Some(raw) = v.as_str() {
            return serde_json::from_str::<Value>(raw)
                .ok()
                .filter(|parsed| !parsed.is_null());
        }
        return Some(v.clone());
    }
    if let Some(raw) = obj.get(jsonStrKey).and_then(Value::as_str) {
        return serde_json::from_str::<Value>(raw)
            .ok()
            .filter(|parsed| !parsed.is_null());
    }
    None
}

fn stripNullObjectFields(val: &Value) -> Value {
    match val.as_object() {
        Some(obj) => {
            let mut cleaned = obj.clone();
            cleaned.retain(|_, v| !v.is_null());
            Value::Object(cleaned)
        }
        None => val.clone(),
    }
}

fn parseBoolish(val: Option<&Value>, defaultVal: bool) -> bool {
    match val {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0) != 0,
        _ => defaultVal,
    }
}

fn normalizeSpaceValue(val: &Value) -> WorkResult<SpaceRecord> {
    serde_json::from_value(stripNullObjectFields(val))
        .map_err(|e| WorkError::badGateway(format!("Space 记录格式无效：{e}")))
}

fn normalizeDocumentValue(val: &Value, lockOverride: Option<DocLockRecord>) -> WorkResult<DocumentRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("Document 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "meta".to_owned(),
        parseJsonField(obj, "meta", "metaJson", json!({})),
    );
    match parseOptionalJsonField(obj, "contentJson", "contentJson") {
        Some(cj) => {
            normalized.insert("contentJson".to_owned(), cj);
        }
        None => {
            normalized.remove("contentJson");
        }
    }
    match parseOptionalJsonField(obj, "publicConfig", "publicConfigJson") {
        Some(pc) => {
            normalized.insert("publicConfig".to_owned(), pc);
        }
        None => {
            normalized.remove("publicConfig");
        }
    }
    if let Some(lock) = lockOverride {
        normalized.insert("lock".to_owned(), serde_json::to_value(lock)?);
    }
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("Document 反序列化失败：{e}")))
}

fn normalizeProposalValue(val: &Value) -> WorkResult<KbProposalRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("KbProposal 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "meta".to_owned(),
        parseJsonField(obj, "meta", "metaJson", json!({})),
    );
    let rawFlags = parseJsonField(obj, "secretScanFlags", "secretScanFlagsJson", json!([]));
    let cleanFlags = match rawFlags {
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .filter(|item| serde_json::from_value::<SecretScanFlag>(item.clone()).is_ok())
                .collect(),
        ),
        _ => json!([]),
    };
    normalized.insert("secretScanFlags".to_owned(), cleanFlags);
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("KbProposal 反序列化失败：{e}")))
}

fn normalizeTodoValue(val: &Value) -> WorkResult<TodoRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("Todo 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "tags".to_owned(),
        parseStringArrayField(obj, "tags", "tagsJson"),
    );
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("Todo 反序列化失败：{e}")))
}

fn normalizeSurveyValue(val: &Value) -> WorkResult<SurveyRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("Survey 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "introJson".to_owned(),
        parseJsonField(obj, "introJson", "introJson", json!({})),
    );
    let fieldsVal = if obj.get("fields").is_some_and(|v| !v.is_null()) {
        parseJsonField(obj, "fields", "schemaJson", json!([]))
    } else {
        parseJsonField(obj, "schema", "schemaJson", json!([]))
    };
    normalized.insert("fields".to_owned(), fieldsVal);
    normalized.remove("schema");
    normalized.remove("schemaJson");
    normalized.insert(
        "isOpen".to_owned(),
        Value::Bool(parseBoolish(obj.get("isOpen"), true)),
    );
    normalized.insert(
        "allowAttachment".to_owned(),
        Value::Bool(parseBoolish(obj.get("allowAttachment"), false)),
    );
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("Survey 反序列化失败：{e}")))
}

fn normalizeSurveyResponseValue(val: &Value) -> WorkResult<SurveyResponseRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("SurveyResponse 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "answers".to_owned(),
        parseJsonField(obj, "answers", "answersJson", json!({})),
    );
    normalized.remove("answersJson");
    let invalid = parseBoolish(
        obj.get("flaggedInvalid").or_else(|| obj.get("isInvalid")),
        false,
    );
    normalized.insert("flaggedInvalid".to_owned(), Value::Bool(invalid));
    normalized.remove("isInvalid");
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("SurveyResponse 反序列化失败：{e}")))
}

fn normalizeAgentTokenValue(val: &Value) -> WorkResult<AgentTokenRecord> {
    let obj = val
        .as_object()
        .ok_or_else(|| WorkError::badGateway("AgentToken 记录格式无效"))?;
    let mut normalized = obj.clone();
    normalized.retain(|_, v| !v.is_null());
    normalized.insert(
        "scopes".to_owned(),
        parseStringArrayField(obj, "scopes", "scopesJson"),
    );
    serde_json::from_value(Value::Object(normalized))
        .map_err(|e| WorkError::badGateway(format!("AgentToken 反序列化失败：{e}")))
}

fn normalizeExportSnapshotValue(data: &Value) -> WorkResult<WorkspaceExportSnapshot> {
    let obj = data
        .as_object()
        .ok_or_else(|| WorkError::badGateway("导出快照格式无效"))?;
    let spaces: Vec<SpaceRecord> = obj
        .get("spaces")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(normalizeSpaceValue).collect())
        .transpose()?
        .unwrap_or_default();
    let documents: Vec<DocumentRecord> = obj
        .get("documents")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(|v| normalizeDocumentValue(v, None)).collect())
        .transpose()?
        .unwrap_or_default();
    let docRevisions: Vec<DocRevisionRecord> = obj
        .get("docRevisions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| serde_json::from_value(stripNullObjectFields(v)).map_err(Into::into))
                .collect::<WorkResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();
    let kbProposals: Vec<KbProposalRecord> = obj
        .get("kbProposals")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(normalizeProposalValue).collect())
        .transpose()?
        .unwrap_or_default();
    let todos: Vec<TodoRecord> = obj
        .get("todos")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(normalizeTodoValue).collect())
        .transpose()?
        .unwrap_or_default();
    let surveys: Vec<SurveyRecord> = obj
        .get("surveys")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(normalizeSurveyValue).collect())
        .transpose()?
        .unwrap_or_default();
    let surveyResponses: Vec<SurveyResponseRecord> = obj
        .get("surveyResponses")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(normalizeSurveyResponseValue).collect())
        .transpose()?
        .unwrap_or_default();
    let attachments: Vec<AttachmentRecord> = obj
        .get("attachments")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| serde_json::from_value(stripNullObjectFields(v)).map_err(Into::into))
                .collect::<WorkResult<Vec<_>>>()
        })
        .transpose()?
        .unwrap_or_default();

    Ok(WorkspaceExportSnapshot {
        schemaVersion: obj
            .get("schemaVersion")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32,
        workspaceId: obj
            .get("workspaceId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        name: obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        exportedAt: obj
            .get("exportedAt")
            .and_then(Value::as_i64)
            .unwrap_or_else(crate::localStore::nowEpochMs),
        spaces,
        documents,
        docRevisions,
        kbProposals,
        todos,
        surveys,
        surveyResponses,
        attachments,
    })
}

fn normalizeConflictLatestValue(latest: &Value) -> Option<Value> {
    let obj = latest.as_object()?;
    if obj.contains_key("tagsJson") || (obj.contains_key("priority") && obj.contains_key("status")) {
        return normalizeTodoValue(latest)
            .ok()
            .and_then(|v| serde_json::to_value(v).ok());
    }
    if obj.contains_key("docType") {
        return normalizeDocumentValue(latest, None)
            .ok()
            .and_then(|v| serde_json::to_value(v).ok());
    }
    if obj.contains_key("schemaJson") || obj.contains_key("limitPerIp") {
        return normalizeSurveyValue(latest)
            .ok()
            .and_then(|v| serde_json::to_value(v).ok());
    }
    None
}

fn normalizeConflictData(mut data: Value) -> Value {
    if let Some(obj) = data.as_object_mut()
        && let Some(latest) = obj.get("latest")
        && let Some(normalized) = normalizeConflictLatestValue(latest)
    {
        obj.insert("latest".to_owned(), normalized);
    }
    data
}

fn mapHttpErrorBody(status: u16, bytes: &[u8]) -> WorkError {
    let parsed: Option<Value> = serde_json::from_slice(bytes).ok();
    let msg = parsed
        .as_ref()
        .and_then(|v| {
            v.get("message")
                .or_else(|| v.get("error"))
                .and_then(Value::as_str)
        })
        .unwrap_or("Worker 请求失败")
        .to_owned();
    match status {
        400 => WorkError::bad(msg),
        401 => WorkError::unauthorized(msg),
        403 => WorkError::forbidden(msg),
        404 => WorkError::notFound(msg),
        409 => {
            let data = parsed
                .as_ref()
                .and_then(|v| v.get("data").cloned().or_else(|| Some(v.clone())))
                .map(normalizeConflictData)
                .unwrap_or(Value::Null);
            WorkError::conflictWithData("VERSION_CONFLICT", msg, data)
        }
        413 => WorkError::tooLarge(msg),
        429 => WorkError::rateLimited(msg),
        500..=599 => {
            WorkError::unavailable(format!("远端 Worker 服务不可用（HTTP {status}）：{msg}"))
        }
        _ => WorkError::badGateway(format!("远端 Worker 返回异常状态码 HTTP {status}：{msg}")),
    }
}

async fn readBoundedBody(
    mut response: Response,
    limit: usize,
    cancel: &CancellationToken,
) -> WorkResult<Vec<u8>> {
    if let Some(len) = response.content_length()
        && len > limit as u64
    {
        return Err(WorkError::tooLarge(format!(
            "响应体积（{len} B）超过安全上限（{limit} B）"
        )));
    }
    let mut buf = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err(WorkError::cancelled()),
            c = response.chunk() => c.map_err(mapReqwestError)?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(WorkError::tooLarge("响应体超过允许的最大字节限制"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

fn mapReqwestError(err: reqwest::Error) -> WorkError {
    if err.is_timeout() {
        WorkError::timeout("请求远端 Worker 超时")
    } else if err.is_connect() {
        WorkError::unavailable(format!("连接远端 Worker 失败：{err}"))
    } else {
        WorkError::badGateway(format!("远端 Worker 网络请求失败：{err}"))
    }
}

fn encodePathSegment(raw: &str) -> String {
    url::form_urlencoded::byte_serialize(raw.as_bytes()).collect()
}

fn buildQueryPath(base: &str, pairs: &[(&str, Option<&str>)]) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    let mut any = false;
    for (k, v) in pairs {
        if let Some(val) = v.filter(|s| !s.is_empty()) {
            ser.append_pair(k, val);
            any = true;
        }
    }
    if any {
        format!("{base}?{}", ser.finish())
    } else {
        base.to_owned()
    }
}
