use crate::{
    adapter::WorkspaceAdapter,
    error::{WorkError, WorkResult},
    remoteClient::{RemoteWorkspaceClient, deployTimeout},
    types::WorkspaceRole,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use parking_lot::Mutex;
use reqwest::Method;
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

const cfApiBase: &str = "https://api.cloudflare.com/client/v4";
const sessionTtl: Duration = Duration::from_secs(600);
const maxCfResponseBytes: usize = 8 * 1024 * 1024;
const redactedSentinel: &str = "[REDACTED]";

struct EphemeralCfSession {
    token: Zeroizing<String>,
    accountId: String,
    subdomain: Option<String>,
    r2Available: bool,
    expiresAt: Instant,
}

impl Drop for EphemeralCfSession {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfAccountInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfPreflightResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sessionId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accountId: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accountName: Option<String>,
    #[serde(default)]
    pub accounts: Vec<CfAccountInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subdomain: Option<String>,
    pub subdomainReady: bool,
    pub d1Available: bool,
    pub r2Available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errorCode: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfDeployParams {
    pub workspaceName: String,
    pub workerName: String,
    #[serde(default)]
    pub enableR2: bool,
    #[serde(default)]
    pub ownerDisplayName: Option<String>,
    #[serde(default)]
    pub d1DatabaseName: Option<String>,
    #[serde(default)]
    pub r2BucketName: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfDeployResult {
    pub workspaceId: String,
    pub workspaceName: String,
    pub workerOrigin: String,
    pub workerName: String,
    pub d1DatabaseId: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r2BucketName: Option<String>,
    pub r2Enabled: bool,
    pub role: WorkspaceRole,
}

pub struct CfDeployer {
    remote: RemoteWorkspaceClient,
    sessions: Mutex<HashMap<String, EphemeralCfSession>>,
}

impl CfDeployer {
    pub fn new(remote: RemoteWorkspaceClient) -> Self {
        Self {
            remote,
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn purgeExpired(&self) {
        let now = Instant::now();
        let mut guard = self.sessions.lock();
        guard.retain(|_, s| s.expiresAt > now);
    }

    pub fn hasActiveSession(&self, sessionId: &str) -> bool {
        self.purgeExpired();
        self.sessions.lock().contains_key(sessionId)
    }

    pub fn abortSession(&self, sessionId: &str) -> bool {
        let removed = self.sessions.lock().remove(sessionId);
        removed.is_some()
    }

    async fn cfJson(
        &self,
        method: Method,
        path: &str,
        token: &Zeroizing<String>,
        body: Option<&Value>,
        cancel: &CancellationToken,
    ) -> WorkResult<(u16, Value)> {
        let url = format!("{cfApiBase}{path}");
        let (ct, payload) = match body {
            Some(v) => (Some("application/json"), Some(serde_json::to_vec(v)?)),
            None => (None, None),
        };
        let (status, bytes) = self
            .remote
            .sendRaw(
                method,
                &url,
                Some(token),
                ct,
                payload,
                &[],
                deployTimeout,
                maxCfResponseBytes,
                cancel,
            )
            .await?;
        let val: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        Ok((status, val))
    }

    pub async fn preflight(
        &self,
        cfApiToken: Zeroizing<String>,
        optionalAccountId: Option<&str>,
        cancel: &CancellationToken,
    ) -> WorkResult<CfPreflightResult> {
        self.purgeExpired();
        let trimmedToken = cfApiToken.trim();
        if trimmedToken == redactedSentinel {
            return Err(WorkError::bad("Cloudflare API Token 不能为 [REDACTED]"));
        }
        if trimmedToken.len() < 16
            || trimmedToken.len() > 2048
            || trimmedToken.bytes().any(|b| b <= 0x20 || b >= 0x7f)
        {
            return Err(WorkError::bad("Cloudflare API Token 格式无效"));
        }
        let cleanToken = Zeroizing::new(trimmedToken.to_owned());
        drop(cfApiToken);

        let (accStatus, accBody) = self
            .cfJson(Method::GET, "/accounts?per_page=50", &cleanToken, None, cancel)
            .await?;
        if accStatus == 401 || accStatus == 403 {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: None,
                accountName: None,
                accounts: Vec::new(),
                subdomain: None,
                subdomainReady: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some("CF_TOKEN_UNAUTHORIZED".to_owned()),
                message: "Cloudflare API Token 无效或缺少 Account: Account Settings (Read) 权限".to_owned(),
            });
        }
        if !(200..300).contains(&accStatus) {
            return Err(WorkError::badGateway(format!(
                "查询 Cloudflare 账号列表失败（HTTP {accStatus}）"
            )));
        }

        let accounts: Vec<CfAccountInfo> = accBody["result"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        Some(CfAccountInfo {
                            id: item["id"].as_str()?.to_owned(),
                            name: item["name"].as_str().unwrap_or("Cloudflare Account").to_owned(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        if accounts.is_empty() {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: None,
                accountName: None,
                accounts: Vec::new(),
                subdomain: None,
                subdomainReady: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some("CF_NO_ACCOUNTS".to_owned()),
                message: "未检测到任何可用的 Cloudflare 账号，请确认 Token 授权范围".to_owned(),
            });
        }

        let chosen = if let Some(wanted) = optionalAccountId.map(str::trim).filter(|s| !s.is_empty()) {
            accounts
                .iter()
                .find(|a| a.id == wanted)
                .cloned()
                .ok_or_else(|| WorkError::bad(format!("指定的 Cloudflare Account ID 不可访问：{wanted}")))?
        } else {
            accounts[0].clone()
        };

        // 检查 workers.dev 子域激活态
        let subPath = format!("/accounts/{}/workers/subdomain", chosen.id);
        let (subStatus, subBody) = self
            .cfJson(Method::GET, &subPath, &cleanToken, None, cancel)
            .await?;
        let subdomain = subBody["result"]["subdomain"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let subdomainReady = (200..300).contains(&subStatus) && subdomain.is_some();

        // 检查 D1 读写权限
        let d1Path = format!("/accounts/{}/d1/database?per_page=10", chosen.id);
        let (d1Status, _) = self
            .cfJson(Method::GET, &d1Path, &cleanToken, None, cancel)
            .await?;
        let d1Available = (200..300).contains(&d1Status);

        // 检查 R2 开通与权限状态（不可用时不阻塞整体预检）
        let r2Path = format!("/accounts/{}/r2/buckets", chosen.id);
        let (r2Status, _) = self
            .cfJson(Method::GET, &r2Path, &cleanToken, None, cancel)
            .await?;
        let r2Available = (200..300).contains(&r2Status);

        if !subdomainReady {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: Some(chosen.id),
                accountName: Some(chosen.name),
                accounts,
                subdomain: None,
                subdomainReady: false,
                d1Available,
                r2Available,
                errorCode: Some("CF_SUBDOMAIN_NOT_REGISTERED".to_owned()),
                message: "当前账号尚未注册 workers.dev 子域，请先在 Cloudflare 控制台 Workers & Pages 页面激活子域后再重试".to_owned(),
            });
        }

        if !d1Available {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: Some(chosen.id),
                accountName: Some(chosen.name),
                accounts,
                subdomain,
                subdomainReady: true,
                d1Available: false,
                r2Available,
                errorCode: Some("CF_D1_PERMISSION_MISSING".to_owned()),
                message: "当前 Token 缺少 Account: D1 (Edit) 权限".to_owned(),
            });
        }

        let sessionId = format!("cf_{}", Uuid::new_v4().simple());
        self.sessions.lock().insert(
            sessionId.clone(),
            EphemeralCfSession {
                token: cleanToken,
                accountId: chosen.id.clone(),
                subdomain: subdomain.clone(),
                r2Available,
                expiresAt: Instant::now() + sessionTtl,
            },
        );

        let message = if r2Available {
            "Cloudflare 预检通过（Workers 子域、D1 与 R2 均已就绪）".to_owned()
        } else {
            "Cloudflare 预检通过（Workers 子域与 D1 已就绪；R2 未开通或无权限，将自动以纯文本模式部署）".to_owned()
        };

        Ok(CfPreflightResult {
            ok: true,
            sessionId: Some(sessionId),
            accountId: Some(chosen.id),
            accountName: Some(chosen.name),
            accounts,
            subdomain,
            subdomainReady: true,
            d1Available: true,
            r2Available,
            errorCode: None,
            message,
        })
    }

    pub async fn deploy(
        &self,
        adapter: &WorkspaceAdapter,
        sessionId: &str,
        params: CfDeployParams,
        cancel: &CancellationToken,
    ) -> WorkResult<CfDeployResult> {
        self.purgeExpired();
        let session = self
            .sessions
            .lock()
            .remove(sessionId)
            .ok_or_else(|| WorkError::unauthorized("Cloudflare 部署会话不存在或已过期，请重新提交预检"))?;

        let workspaceName = params.workspaceName.trim();
        if workspaceName.is_empty() || workspaceName.encode_utf16().count() > 120 {
            return Err(WorkError::bad("协作空间名称必须在 1-120 字符之间"));
        }
        let workerName = params.workerName.trim().to_ascii_lowercase();
        if !isValidWorkerSlug(&workerName) {
            return Err(WorkError::bad(
                "Worker 名称仅允许小写字母、数字与连字符（3-54 字符，且不以连字符开头或结尾）",
            ));
        }
        let subdomain = session
            .subdomain
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WorkError::bad("缺少有效的 workers.dev 子域"))?
            .to_owned();

        let d1Name = params
            .d1DatabaseName
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{workerName}-db"));
        let d1Id = self
            .ensureD1Database(&session.accountId, &d1Name, &session.token, cancel)
            .await?;

        let useR2 = params.enableR2 && session.r2Available;
        let r2BucketName = if useR2 {
            let bucketName = params
                .r2BucketName
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{workerName}-assets"));
            self.ensureR2Bucket(&session.accountId, &bucketName, &session.token, cancel)
                .await?;
            Some(bucketName)
        } else {
            None
        };

        let adminSecret = generateRandomSecret()?;
        self.uploadWorkerScript(
            &session.accountId,
            &workerName,
            &d1Id,
            r2BucketName.as_deref(),
            &adminSecret,
            &session.token,
            cancel,
        )
        .await?;

        self.enableWorkerSubdomain(&session.accountId, &workerName, &session.token, cancel)
            .await?;

        // 部署阶段结束，立即销毁内存态 CF API Token
        drop(session);

        let workerOrigin = format!("https://{workerName}.{subdomain}.workers.dev");
        let ownerDisplayName = params
            .ownerDisplayName
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Owner");

        let summary = adapter
            .bootstrapAndSaveRemote(&workerOrigin, adminSecret, workspaceName, ownerDisplayName, cancel)
            .await?;

        Ok(CfDeployResult {
            workspaceId: summary.workspaceId,
            workspaceName: summary.name,
            workerOrigin,
            workerName,
            d1DatabaseId: d1Id,
            r2BucketName,
            r2Enabled: summary.r2Enabled,
            role: summary.role,
        })
    }

    async fn ensureD1Database(
        &self,
        accountId: &str,
        dbName: &str,
        token: &Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<String> {
        let listPath = format!(
            "/accounts/{accountId}/d1/database?name={}",
            url::form_urlencoded::byte_serialize(dbName.as_bytes()).collect::<String>()
        );
        let (listStatus, listBody) = self
            .cfJson(Method::GET, &listPath, token, None, cancel)
            .await?;
        if (200..300).contains(&listStatus)
            && let Some(found) = listBody["result"].as_array().and_then(|arr| {
                arr.iter().find(|item| item["name"].as_str() == Some(dbName))
            })
            && let Some(uuid) = found["uuid"].as_str()
        {
            return Ok(uuid.to_owned());
        }

        let createPath = format!("/accounts/{accountId}/d1/database");
        let (createStatus, createBody) = self
            .cfJson(
                Method::POST,
                &createPath,
                token,
                Some(&json!({ "name": dbName })),
                cancel,
            )
            .await?;
        if !(200..300).contains(&createStatus) {
            return Err(WorkError::badGateway(format!(
                "创建 D1 数据库失败（HTTP {createStatus}）：{}",
                extractCfErrorMessage(&createBody)
            )));
        }
        createBody["result"]["uuid"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| WorkError::badGateway("Cloudflare 创建 D1 未返回 uuid"))
    }

    async fn ensureR2Bucket(
        &self,
        accountId: &str,
        bucketName: &str,
        token: &Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let getPath = format!("/accounts/{accountId}/r2/buckets/{bucketName}");
        let (getStatus, _) = self
            .cfJson(Method::GET, &getPath, token, None, cancel)
            .await?;
        if (200..300).contains(&getStatus) {
            return Ok(());
        }
        let createPath = format!("/accounts/{accountId}/r2/buckets");
        let (createStatus, createBody) = self
            .cfJson(
                Method::POST,
                &createPath,
                token,
                Some(&json!({ "name": bucketName })),
                cancel,
            )
            .await?;
        if !(200..300).contains(&createStatus) {
            return Err(WorkError::badGateway(format!(
                "创建私有 R2 存储桶失败（HTTP {createStatus}）：{}",
                extractCfErrorMessage(&createBody)
            )));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn uploadWorkerScript(
        &self,
        accountId: &str,
        workerName: &str,
        d1DatabaseId: &str,
        r2BucketName: Option<&str>,
        adminSecret: &Zeroizing<String>,
        token: &Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let mut bindings = vec![
            json!({
                "type": "d1",
                "name": "DB",
                "id": d1DatabaseId,
            }),
            json!({
                "type": "secret_text",
                "name": "ADMIN_SECRET",
                "text": adminSecret.as_str(),
            }),
        ];
        if let Some(bucket) = r2BucketName {
            bindings.push(json!({
                "type": "r2_bucket",
                "name": "BUCKET",
                "bucket_name": bucket,
            }));
        }

        let metadata = Zeroizing::new(serde_json::to_string(&json!({
            "main_module": "worker.mjs",
            "compatibility_date": "2026-12-02",
            "observability": {
                "enabled": true,
                "traces": { "enabled": true },
            },
            "bindings": bindings,
        }))?);

        let boundary = format!("----CodaWorkBoundary{}", Uuid::new_v4().simple());
        let workerCode = crate::embeddedWorkerBundle();
        let mut body = Zeroizing::new(Vec::with_capacity(workerCode.len() + metadata.len() + 512));

        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n",
        );
        body.extend_from_slice(metadata.as_bytes());
        body.extend_from_slice(b"\r\n");

        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            b"Content-Disposition: form-data; name=\"worker.mjs\"; filename=\"worker.mjs\"\r\nContent-Type: application/javascript+module\r\n\r\n",
        );
        body.extend_from_slice(workerCode.as_bytes());
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let url = format!("{cfApiBase}/accounts/{accountId}/workers/scripts/{workerName}");
        let contentType = format!("multipart/form-data; boundary={boundary}");
        let payload = std::mem::take(&mut *body);
        let (status, respBytes) = self
            .remote
            .sendRaw(
                Method::PUT,
                &url,
                Some(token),
                Some(&contentType),
                Some(payload),
                &[],
                deployTimeout,
                maxCfResponseBytes,
                cancel,
            )
            .await?;
        if !(200..300).contains(&status) {
            let errBody: Value = serde_json::from_slice(&respBytes).unwrap_or_else(|_| json!({}));
            return Err(WorkError::badGateway(format!(
                "上传 Worker 脚本失败（HTTP {status}）：{}",
                extractCfErrorMessage(&errBody)
            )));
        }
        Ok(())
    }

    async fn enableWorkerSubdomain(
        &self,
        accountId: &str,
        workerName: &str,
        token: &Zeroizing<String>,
        cancel: &CancellationToken,
    ) -> WorkResult<()> {
        let path = format!("/accounts/{accountId}/workers/scripts/{workerName}/subdomain");
        let (status, body) = self
            .cfJson(
                Method::POST,
                &path,
                token,
                Some(&json!({ "enabled": true })),
                cancel,
            )
            .await?;
        if !(200..300).contains(&status) {
            return Err(WorkError::badGateway(format!(
                "启用 Worker workers.dev 路由失败（HTTP {status}）：{}",
                extractCfErrorMessage(&body)
            )));
        }
        Ok(())
    }
}

fn generateRandomSecret() -> WorkResult<Zeroizing<String>> {
    let mut bytes = Zeroizing::new([0u8; 48]);
    SystemRandom::new()
        .fill(&mut *bytes)
        .map_err(|_| WorkError::unavailable("无法生成安全随机密钥"))?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(*bytes)))
}

fn isValidWorkerSlug(name: &str) -> bool {
    let len = name.len();
    (3..=54).contains(&len)
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn extractCfErrorMessage(val: &Value) -> String {
    if let Some(arr) = val["errors"].as_array() {
        let msgs: Vec<&str> = arr
            .iter()
            .filter_map(|e| e["message"].as_str())
            .collect();
        if !msgs.is_empty() {
            return msgs.join("; ");
        }
    }
    val["message"]
        .as_str()
        .unwrap_or("Cloudflare API 返回未知错误")
        .to_owned()
}
