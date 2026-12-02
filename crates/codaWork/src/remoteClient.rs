use crate::{
    error::{WorkError, WorkResult},
    types::{
        AgentTokenRecord, AttachmentRecord, DocLockRecord, DocRevisionRecord, DocumentRecord,
        InviteRecord, KbProposalRecord, MemberRecord, SearchHit, SpaceRecord, SurveyIpExportMode,
        SurveyRecord, SurveyResponseRecord, SurveySummary, TodoRecord, WorkspaceExportSnapshot,
        WorkspaceOverview, WorkspaceRole,
    },
    vaultStore::{WorkspaceVaultStore, normalizeAndValidateWorkerOrigin},
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64_STD};
use coda_core::origin::resolvePublicAddresses;
use reqwest::{
    Client, Method, Response,
    header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue, USER_AGENT},
    redirect::Policy,
};
use rustls_platform_verifier::BuilderVerifierExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    net::SocketAddr,
    sync::Arc,
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
use zeroize::Zeroizing;

pub const connectTimeout: Duration = Duration::from_secs(15);
pub const apiRequestTimeout: Duration = Duration::from_secs(30);
pub const deployTimeout: Duration = Duration::from_secs(60);
pub const maxApiResponseBytes: usize = 32 * 1024 * 1024;
pub const maxAttachmentResponseBytes: usize = 64 * 1024 * 1024;

const workUserAgent: &str = "CodaWork/0.1 (Desktop Workspace Client)";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerHealthInfo {
    pub ok: bool,
    #[serde(default)]
    pub apiVersion: u32,
    #[serde(default)]
    pub schemaVersion: u32,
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
        let url = Url::parse(rawUrl)?;
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err(WorkError::forbidden("出站 URL 不允许携带用户名、密码或片段"));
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

        let addrs = if cfg!(debug_assertions)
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
        if cancel.is_cancelled() {
            return Err(WorkError::cancelled());
        }
        let (parsed, client, addrs) = self.buildPinnedClient(urlStr, timeout).await?;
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
        let bytes = readBoundedBody(response, maxBytes, cancel).await?;
        if let Some(secret) = bearerSecret
            && !secret.is_empty()
            && bytes
                .windows(secret.len())
                .any(|w| w == secret.as_bytes())
        {
            return Err(WorkError::forbidden("上游响应疑似回显凭据，已安全拦截"));
        }
        Ok((status, bytes))
    }

    #[allow(clippy::too_many_arguments)]
    async fn callAuthedBytes(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        method: Method,
        pathAndQuery: &str,
        jsonBody: Option<&Value>,
        maxBytes: usize,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<u8>> {
        let rec = vault
            .getRemoteWorkspace(workspaceId)?
            .ok_or_else(|| WorkError::notFound("找不到目标在线协作空间"))?;
        let token = vault.loadBoundToken(workspaceId, &rec.workerOrigin)?;
        let fullUrl = format!("{}{}", rec.workerOrigin, pathAndQuery);
        let (ct, body) = match jsonBody {
            Some(v) => (Some("application/json"), Some(serde_json::to_vec(v)?)),
            None => (None, None),
        };
        let (status, bytes) = self
            .sendRaw(
                method,
                &fullUrl,
                Some(&token),
                ct,
                body,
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

    async fn callAuthedJson<T: for<'de> Deserialize<'de>>(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        method: Method,
        pathAndQuery: &str,
        jsonBody: Option<&Value>,
        cancel: &CancellationToken,
    ) -> WorkResult<T> {
        let bytes = self
            .callAuthedBytes(
                vault,
                workspaceId,
                method,
                pathAndQuery,
                jsonBody,
                maxApiResponseBytes,
                cancel,
            )
            .await?;
        let val: Value = serde_json::from_slice(&bytes)
            .map_err(|e| WorkError::badGateway(format!("Worker 响应 JSON 无效：{e}")))?;
        let payload = unwrapDataEnvelope(val);
        serde_json::from_value(payload)
            .map_err(|e| WorkError::badGateway(format!("Worker 响应字段格式不匹配：{e}")))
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
        cancel: &CancellationToken,
    ) -> WorkResult<BootstrapOutcome> {
        let origin = normalizeAndValidateWorkerOrigin(workerOrigin)?;
        let url = format!("{origin}/api/bootstrap");
        let body = json!({
            "name": workspaceName.trim(),
            "ownerDisplayName": ownerDisplayName.trim(),
        });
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
        let name = data["name"]
            .as_str()
            .unwrap_or(workspaceName)
            .to_owned();
        let memberId = data["memberId"]
            .as_str()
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
        let url = format!("{origin}/api/invites/redeem");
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
        let memberToken = data["memberToken"]
            .as_str()
            .ok_or_else(|| WorkError::badGateway("Worker 兑换邀请码未返回 memberToken"))?
            .to_owned();
        let name = data["name"].as_str().unwrap_or("在线协作空间").to_owned();
        let memberId = data["memberId"].as_str().unwrap_or("").to_owned();
        let role = data["role"]
            .as_str()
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

    pub async fn getOverview(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<WorkspaceOverview> {
        self.callAuthedJson(vault, workspaceId, Method::GET, "/api/v1/overview", None, cancel)
            .await
    }

    pub async fn listSpaces(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<SpaceRecord>> {
        self.callAuthedJson(vault, workspaceId, Method::GET, "/api/v1/spaces", None, cancel)
            .await
    }

    pub async fn createSpace(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<SpaceRecord> {
        self.callAuthedJson(vault, workspaceId, Method::POST, "/api/v1/spaces", Some(body), cancel)
            .await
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn getDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}", encodePathSegment(docId));
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn createDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        self.callAuthedJson(vault, workspaceId, Method::POST, "/api/v1/docs", Some(body), cancel)
            .await
    }

    pub async fn updateDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocumentRecord> {
        let path = format!("/api/v1/docs/{}", encodePathSegment(docId));
        self.callAuthedJson(vault, workspaceId, Method::PUT, &path, Some(body), cancel)
            .await
    }

    pub async fn deleteDoc(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        expectedRevision: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!(
            "/api/v1/docs/{}?expectedRevision={expectedRevision}",
            encodePathSegment(docId)
        );
        let _: Value = self
            .callAuthedJson(vault, workspaceId, Method::DELETE, &path, None, cancel)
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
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
        self.callAuthedJson(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await
    }

    pub async fn acquireDocLock(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<DocLockRecord> {
        let path = format!("/api/v1/docs/{}/lock", encodePathSegment(docId));
        self.callAuthedJson(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await
    }

    pub async fn releaseDocLock(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        docId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!("/api/v1/docs/{}/lock", encodePathSegment(docId));
        let _: Value = self
            .callAuthedJson(vault, workspaceId, Method::DELETE, &path, None, cancel)
            .await?;
        Ok(())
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
        self.callAuthedJson(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn kbSearch(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        query: Option<&str>,
        service: Option<&str>,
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
                ("service", service),
                ("environment", environment),
                ("tag", tag),
                ("limit", Some(limitStr.as_str())),
            ],
        );
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn kbPropose(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<KbProposalRecord> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/kb/proposals",
            Some(body),
            cancel,
        )
        .await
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
        self.callAuthedJson(vault, workspaceId, Method::POST, &path, Some(body), cancel)
            .await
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn createTodo(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/todos",
            Some(body),
            cancel,
        )
        .await
    }

    pub async fn updateTodo(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        todoId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<TodoRecord> {
        let path = format!("/api/v1/todos/{}", encodePathSegment(todoId));
        self.callAuthedJson(vault, workspaceId, Method::PATCH, &path, Some(body), cancel)
            .await
    }

    pub async fn deleteTodo(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        todoId: &str,
        expectedRevision: i64,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!(
            "/api/v1/todos/{}?expectedRevision={expectedRevision}",
            encodePathSegment(todoId)
        );
        let _: Value = self
            .callAuthedJson(vault, workspaceId, Method::DELETE, &path, None, cancel)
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
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn getSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        let path = format!("/api/v1/surveys/{}", encodePathSegment(surveyId));
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn createSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/surveys",
            Some(body),
            cancel,
        )
        .await
    }

    pub async fn updateSurvey(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveyRecord> {
        let path = format!("/api/v1/surveys/{}", encodePathSegment(surveyId));
        self.callAuthedJson(vault, workspaceId, Method::PUT, &path, Some(body), cancel)
            .await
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
        let path = format!(
            "/api/v1/surveys/{}/responses?limit={limit}&offset={offset}",
            encodePathSegment(surveyId)
        );
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn getSurveySummary(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<SurveySummary> {
        let path = format!("/api/v1/surveys/{}/summary", encodePathSegment(surveyId));
        self.callAuthedJson(vault, workspaceId, Method::GET, &path, None, cancel)
            .await
    }

    pub async fn exportSurveyCsv(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        surveyId: &str,
        ipMode: SurveyIpExportMode,
        cancel: &CancellationToken,
    ) -> WorkResult<String> {
        let modeStr = match ipMode {
            SurveyIpExportMode::Raw => "raw",
            SurveyIpExportMode::Hash => "hash",
            SurveyIpExportMode::None => "none",
        };
        let path = format!(
            "/api/v1/surveys/{}/export?ipMode={modeStr}",
            encodePathSegment(surveyId)
        );
        let bytes = self
            .callAuthedBytes(
                vault,
                workspaceId,
                Method::GET,
                &path,
                None,
                maxApiResponseBytes,
                cancel,
            )
            .await?;
        String::from_utf8(bytes)
            .map_err(|_| WorkError::badGateway("Worker CSV 导出结果不是有效 UTF-8"))
    }

    pub async fn listMembers(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<MemberRecord>> {
        self.callAuthedJson(vault, workspaceId, Method::GET, "/api/v1/members", None, cancel)
            .await
    }

    pub async fn listInvites(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<InviteRecord>> {
        self.callAuthedJson(vault, workspaceId, Method::GET, "/api/v1/invites", None, cancel)
            .await
    }

    pub async fn createInvite(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/invites",
            Some(body),
            cancel,
        )
        .await
    }

    pub async fn listAgentTokens(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        cancel: &CancellationToken,
    ) -> WorkResult<Vec<AgentTokenRecord>> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::GET,
            "/api/v1/agentTokens",
            None,
            cancel,
        )
        .await
    }

    pub async fn createAgentToken(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        body: &Value,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/agentTokens",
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
        let path = format!("/api/v1/agentTokens/{}", encodePathSegment(tokenId));
        let _: Value = self
            .callAuthedJson(vault, workspaceId, Method::DELETE, &path, None, cancel)
            .await?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn uploadAttachment(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        ownerType: &str,
        ownerId: &str,
        fileName: &str,
        mime: &str,
        bytes: &[u8],
        cancel: &CancellationToken,
    ) -> WorkResult<AttachmentRecord> {
        let body = json!({
            "ownerType": ownerType,
            "ownerId": ownerId,
            "fileName": fileName,
            "mime": mime,
            "dataBase64": BASE64_STD.encode(bytes),
        });
        self.callAuthedJson(
            vault,
            workspaceId,
            Method::POST,
            "/api/v1/attachments",
            Some(&body),
            cancel,
        )
        .await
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
        self.callAuthedJson(vault, workspaceId, Method::GET, "/api/v1/export", None, cancel)
            .await
    }

    pub async fn importSnapshot(
        &self,
        vault: &WorkspaceVaultStore,
        workspaceId: &str,
        snapshot: &WorkspaceExportSnapshot,
        cancel: &CancellationToken,
    ) -> WorkResult<Value> {
        let body = serde_json::to_value(snapshot)?;
        self.callAuthedJson(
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
                .unwrap_or(Value::Null);
            WorkError::conflictWithData("VERSION_CONFLICT", msg, data)
        }
        413 => WorkError::tooLarge(msg),
        429 => WorkError::rateLimited(msg),
        500..=599 => WorkError::unavailable(format!("远端 Worker 服务不可用（HTTP {status}）：{msg}")),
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteErrorMarker {
    pub offlineReadOnly: bool,
}
