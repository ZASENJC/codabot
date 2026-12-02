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
const sessionTtl: Duration = Duration::from_secs(900);
const maxCfResponseBytes: usize = 8 * 1024 * 1024;
const redactedSentinel: &str = "[REDACTED]";
const bootstrapRetryDelaysMs: [u64; 5] = [2000, 3000, 4000, 5000, 6000];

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
    #[serde(default)]
    pub workersAvailable: bool,
    pub d1Available: bool,
    pub r2Available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub errorCode: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CfDeployProgress {
    pub step: u8,
    pub totalSteps: u8,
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
        self.purgeExpired();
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
        if trimmedToken.starts_with("http://")
            || trimmedToken.starts_with("https://")
            || trimmedToken.contains('@')
        {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: None,
                accountName: None,
                accounts: Vec::new(),
                subdomain: None,
                subdomainReady: false,
                workersAvailable: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some("CF_TOKEN_FORMAT_INVALID".to_owned()),
                message: "这里需要粘贴 Cloudflare 生成的约 40 位 API 令牌字符串，而不是网址或邮箱地址".to_owned(),
            });
        }
        if trimmedToken.len() < 16
            || trimmedToken.len() > 2048
            || trimmedToken.bytes().any(|b| b <= 0x20 || b >= 0x7f)
        {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: None,
                accountName: None,
                accounts: Vec::new(),
                subdomain: None,
                subdomainReady: false,
                workersAvailable: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some("CF_TOKEN_FORMAT_INVALID".to_owned()),
                message: "API 令牌格式不正确（不能包含空格、换行或中文字符），请重新复制完整的令牌字符串".to_owned(),
            });
        }
        let looksLikeGlobalKey = isLikelyGlobalApiKey(trimmedToken);
        let cleanToken = Zeroizing::new(trimmedToken.to_owned());
        drop(cfApiToken);

        let (accStatus, accBody) = self
            .cfJson(Method::GET, "/accounts?per_page=50", &cleanToken, None, cancel)
            .await?;
        if accStatus == 401 || accStatus == 403 {
            let (errorCode, message) = if looksLikeGlobalKey {
                (
                    "CF_GLOBAL_API_KEY_NOT_SUPPORTED",
                    "检测到你粘贴的是 37 位「Global API Key（全局 API 密钥）」。为了账号安全，请改用页面上方「创建令牌 (Create Token)」生成的 API 令牌（约 40 位含大小写字母的字符串）。",
                )
            } else {
                (
                    "CF_TOKEN_UNAUTHORIZED",
                    "API 令牌无效，或缺少「账户 (Account) → 账户设置 (Account Settings) → 读取 (Read)」权限。请核对令牌是否复制完整，以及是否选对了「API 令牌」而非「API 密钥」。",
                )
            };
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: None,
                accountName: None,
                accounts: Vec::new(),
                subdomain: None,
                subdomainReady: false,
                workersAvailable: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some(errorCode.to_owned()),
                message: message.to_owned(),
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
                workersAvailable: false,
                d1Available: false,
                r2Available: false,
                errorCode: Some("CF_NO_ACCOUNTS".to_owned()),
                message: "该令牌名下未检测到可访问的 Cloudflare 账户，请确认创建令牌时「账户资源 (Account Resources)」已包含你的账户".to_owned(),
            });
        }

        let chosen = if let Some(wanted) = optionalAccountId.map(str::trim).filter(|s| !s.is_empty()) {
            match accounts.iter().find(|a| a.id == wanted).cloned() {
                Some(acc) => acc,
                None => {
                    return Ok(CfPreflightResult {
                        ok: false,
                        sessionId: None,
                        accountId: None,
                        accountName: None,
                        accounts,
                        subdomain: None,
                        subdomainReady: false,
                        workersAvailable: false,
                        d1Available: false,
                        r2Available: false,
                        errorCode: Some("CF_ACCOUNT_NOT_FOUND".to_owned()),
                        message: format!(
                            "当前令牌无权访问你填写的 Account ID（{wanted}），可留空让系统自动识别默认账户"
                        ),
                    });
                }
            }
        } else {
            accounts[0].clone()
        };

        // 检查 Workers 脚本访问权限
        let scriptsPath = format!("/accounts/{}/workers/scripts", chosen.id);
        let (scriptsStatus, _) = self
            .cfJson(Method::GET, &scriptsPath, &cleanToken, None, cancel)
            .await?;
        let workersAvailable = (200..300).contains(&scriptsStatus);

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

        // 检查 D1 访问权限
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

        if !workersAvailable {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: Some(chosen.id),
                accountName: Some(chosen.name),
                accounts,
                subdomain,
                subdomainReady,
                workersAvailable: false,
                d1Available,
                r2Available,
                errorCode: Some("CF_WORKERS_PERMISSION_MISSING".to_owned()),
                message: "当前令牌缺少「账户 (Account) → Workers 脚本 (Workers Scripts) → 编辑 (Edit)」权限，请在 Cloudflare 令牌设置中补齐后重试".to_owned(),
            });
        }

        if !subdomainReady {
            return Ok(CfPreflightResult {
                ok: false,
                sessionId: None,
                accountId: Some(chosen.id),
                accountName: Some(chosen.name),
                accounts,
                subdomain: None,
                subdomainReady: false,
                workersAvailable: true,
                d1Available,
                r2Available,
                errorCode: Some("CF_SUBDOMAIN_NOT_REGISTERED".to_owned()),
                message: "你的 Cloudflare 账号还未首次激活免费的 *.workers.dev 网址后缀：请点开 Cloudflare 控制台左侧「Workers 和 Pages」，按页面提示设置一个子域名，保存后回到这里点「重试预检」即可".to_owned(),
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
                workersAvailable: true,
                d1Available: false,
                r2Available,
                errorCode: Some("CF_D1_PERMISSION_MISSING".to_owned()),
                message: "当前令牌缺少「账户 (Account) → D1 → 编辑 (Edit)」权限（注意 Cloudflare 默认的 Workers 模板不含 D1，需要手动添加这一行）".to_owned(),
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
            "用户已在安全卡完成提交并通过 Cloudflare 预检（Workers 子域、D1 与 R2 均已就绪），可立即执行部署".to_owned()
        } else {
            "用户已在安全卡完成提交并通过 Cloudflare 预检（Workers 子域与 D1 已就绪；R2 未开通或未授权，将自动以免费纯文本模式部署）".to_owned()
        };

        Ok(CfPreflightResult {
            ok: true,
            sessionId: Some(sessionId),
            accountId: Some(chosen.id),
            accountName: Some(chosen.name),
            accounts,
            subdomain,
            subdomainReady: true,
            workersAvailable: true,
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
        self.deployWithProgress(adapter, sessionId, params, cancel, |_| {})
            .await
    }

    pub async fn deployWithProgress<F>(
        &self,
        adapter: &WorkspaceAdapter,
        sessionId: &str,
        params: CfDeployParams,
        cancel: &CancellationToken,
        mut onProgress: F,
    ) -> WorkResult<CfDeployResult>
    where
        F: FnMut(CfDeployProgress),
    {
        self.purgeExpired();
        let session = self
            .sessions
            .lock()
            .remove(sessionId)
            .ok_or_else(|| {
                WorkError::unauthorized(
                    "Cloudflare 预检凭证已过期或上次部署已结束，请重新验证 API 令牌后再部署",
                )
            })?;

        let workspaceName = params.workspaceName.trim();
        if workspaceName.is_empty() || workspaceName.encode_utf16().count() > 120 {
            return Err(WorkError::bad("协作空间名称必须在 1–120 个字符之间"));
        }
        let workerName = params.workerName.trim().to_ascii_lowercase();
        if !isValidWorkerSlug(&workerName) {
            return Err(WorkError::bad(
                "访问网址前缀（Worker 名称）只能包含英文小写字母、数字和连字符 -（长度 3–54 位，且不能以 - 开头或结尾，例如 my-team-space）",
            ));
        }
        let subdomain = session
            .subdomain
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| WorkError::bad("缺少有效的 workers.dev 子域"))?
            .to_owned();

        let useR2 = params.enableR2 && session.r2Available;
        let totalSteps: u8 = if useR2 { 5 } else { 4 };
        let mut currentStep: u8 = 1;

        let d1Name = params
            .d1DatabaseName
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{workerName}-db"));
        onProgress(CfDeployProgress {
            step: currentStep,
            totalSteps,
            message: format!("正在准备 D1 云数据库（{d1Name}）…"),
        });
        let d1Id = self
            .ensureD1Database(&session.accountId, &d1Name, &session.token, cancel)
            .await?;

        let r2BucketName = if useR2 {
            currentStep += 1;
            let bucketName = params
                .r2BucketName
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("{workerName}-assets"));
            onProgress(CfDeployProgress {
                step: currentStep,
                totalSteps,
                message: format!("正在准备 R2 附件存储桶（{bucketName}）…"),
            });
            self.ensureR2Bucket(&session.accountId, &bucketName, &session.token, cancel)
                .await?;
            Some(bucketName)
        } else {
            None
        };

        currentStep += 1;
        onProgress(CfDeployProgress {
            step: currentStep,
            totalSteps,
            message: format!("正在上传协作空间服务程序（{workerName}）…"),
        });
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

        currentStep += 1;
        onProgress(CfDeployProgress {
            step: currentStep,
            totalSteps,
            message: format!("正在启用访问域名 {workerName}.{subdomain}.workers.dev…"),
        });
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

        currentStep += 1;
        onProgress(CfDeployProgress {
            step: currentStep,
            totalSteps,
            message: "正在等待 Cloudflare 全球节点生效并初始化空间数据（首次约需 5–15 秒）…".to_owned(),
        });
        let summary = bootstrapAfterDeploy(
            adapter,
            &workerOrigin,
            &workerName,
            adminSecret,
            workspaceName,
            ownerDisplayName,
            &mut |attempt, maxAttempts| {
                onProgress(CfDeployProgress {
                    step: currentStep,
                    totalSteps,
                    message: format!(
                        "新域名全球路由正在生效，正在自动重试连接（第 {attempt}/{maxAttempts} 次）…"
                    ),
                });
            },
            cancel,
        )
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
        if createStatus == 401 || createStatus == 403 {
            return Err(WorkError::forbidden(
                "API 令牌缺少「账户 (Account) → D1 → 编辑 (Edit)」写入权限（可能只勾了“读取 Read”，或使用了默认 Workers 模板漏加 D1）。请在 Cloudflare API 令牌页将 D1 权限改为「编辑 (Edit)」后重新预检。",
            ));
        }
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
        if createStatus == 401 || createStatus == 403 {
            return Err(WorkError::forbidden(
                "API 令牌缺少「账户 (Account) → Workers R2 存储 (Workers R2 Storage) → 编辑 (Edit)」写入权限，或该账号尚未在 Cloudflare 后台开通 R2。请将 R2 权限改为「编辑 (Edit)」，或取消勾选 R2 附件存储改用免费纯文本模式。",
            ));
        }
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
            "compatibility_date": "2026-11-01",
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
        if status == 401 || status == 403 {
            return Err(WorkError::forbidden(
                "API 令牌缺少「账户 (Account) → Workers 脚本 (Workers Scripts) → 编辑 (Edit)」写入权限（可能只勾了“读取 Read”）。请在 Cloudflare API 令牌页将其改为「编辑 (Edit)」后重新预检。",
            ));
        }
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
        if status == 401 || status == 403 {
            return Err(WorkError::forbidden(
                "API 令牌缺少「账户 (Account) → Workers 脚本 (Workers Scripts) → 编辑 (Edit)」权限，无法开启 workers.dev 访问路由。",
            ));
        }
        if !(200..300).contains(&status) {
            return Err(WorkError::badGateway(format!(
                "启用 Worker workers.dev 路由失败（HTTP {status}）：{}",
                extractCfErrorMessage(&body)
            )));
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn bootstrapAfterDeploy<F>(
    adapter: &WorkspaceAdapter,
    workerOrigin: &str,
    workerName: &str,
    adminSecret: Zeroizing<String>,
    workspaceName: &str,
    ownerDisplayName: &str,
    onRetry: &mut F,
    cancel: &CancellationToken,
) -> WorkResult<crate::types::WorkspaceSummary>
where
    F: FnMut(usize, usize),
{
    let totalAttempts = bootstrapRetryDelaysMs.len() + 1;
    let mut lastErr: Option<WorkError> = None;

    for attempt in 0..totalAttempts {
        if cancel.is_cancelled() {
            drop(adminSecret);
            return Err(WorkError::cancelled());
        }
        if attempt > 0 {
            onRetry(attempt + 1, totalAttempts);
            let waitDur = Duration::from_millis(bootstrapRetryDelaysMs[attempt - 1]);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    drop(adminSecret);
                    return Err(WorkError::cancelled());
                }
                _ = tokio::time::sleep(waitDur) => {}
            }
        }
        let secretCopy = Zeroizing::new(adminSecret.as_str().to_owned());
        match adapter
            .bootstrapAndSaveRemoteWithRotate(
                workerOrigin,
                secretCopy,
                workspaceName,
                ownerDisplayName,
                true,
                cancel,
            )
            .await
        {
            Ok(summary) => {
                drop(adminSecret);
                return Ok(summary);
            }
            Err(err) => {
                let retryable = matches!(err.status, 404 | 502 | 503 | 504);
                lastErr = Some(err);
                if !retryable {
                    break;
                }
            }
        }
    }

    drop(adminSecret);
    let err = lastErr.unwrap_or_else(|| WorkError::unavailable("初始化在线协作空间失败"));
    if matches!(err.status, 403 | 404 | 502 | 503 | 504) {
        return Err(WorkError::unavailable(format!(
            "云端资源（Worker「{workerName}」与 D1 数据库）已在你的 Cloudflare 账号创建成功，但本机暂时无法连接默认域名 {workerOrigin} 完成最后一步初始化（原因：{}）。国内网络下 *.workers.dev 常受 DNS 污染或连接拦截——请开启网络代理（TUN 模式）后使用相同名称「{workerName}」重新执行一次部署（会自动复用已建好的数据库，不会产生重复资源），或在 Cloudflare 控制台为该 Worker 绑定自有自定义域名。",
            err.message
        )));
    }
    Err(err)
}

fn isLikelyGlobalApiKey(token: &str) -> bool {
    token.len() == 37 && token.bytes().all(|b| b.is_ascii_hexdigit())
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
