use coda_core::{
    desktopAccount::{DesktopAccountAuthority, DesktopAccountError, DesktopAccountSnapshot},
    model::DeviceAccess,
    offlineProviders::{OfflineModelType, OfflineProviderProtocol, OfflineProviderStore},
};
use coda_kernel::mediaEngine::{
    MediaCredential, MediaCredentialSource, MediaEndpointConfig, MediaError, MediaErrorCode,
    validate_media_url,
};
use std::sync::Arc;
use url::Url;

/// 本机回环代理：`coda-core` 的账号代理（`/a/gateway/*`）或离线供应商代理（`/p/*`）。
/// 令牌是本次启动的代理令牌，不是账号令牌或供应商 Key。
#[derive(Clone)]
pub struct ProxyEndpoint {
    origin: Url,
    token: Arc<str>,
}
impl ProxyEndpoint {
    /// `origin` 只能是回环地址的根，例如 `http://127.0.0.1:43123`。
    pub fn new(origin: &str, token: Arc<str>) -> Result<Self, MediaError> {
        let origin = validate_media_url(origin, true)?;
        if origin.path() != "/" || token.trim().is_empty() {
            return Err(MediaError::invalid_request("媒体代理地址或令牌无效"));
        }
        Ok(Self { origin, token })
    }
    fn base(&self, segments: &[&str]) -> Result<String, MediaError> {
        let mut url = self.origin.clone();
        url.path_segments_mut()
            .map_err(|_| MediaError::invalid_request("媒体代理地址无效"))?
            .clear()
            .extend(segments);
        let base = url.as_str().trim_end_matches('/').to_owned();
        validate_media_url(&base, true)?;
        Ok(base)
    }
}

enum Source {
    Online {
        account: Arc<DesktopAccountAuthority>,
        snapshot: DesktopAccountSnapshot,
    },
    Custom {
        providers: Arc<OfflineProviderStore>,
        providerId: String,
    },
}

/// 一个媒体任务的凭据源。路由在构造时由受信宿主确定，引擎传入的 `route_id` 只能与之相同。
pub struct HostMediaCredentials {
    source: Source,
    proxy: ProxyEndpoint,
}

// ACT: 只登记 OpenAI 兼容的 `/v1` 媒体接口。网关的 Gemini 与其他渠道在嵌入代理下的路径尚未核对，
// 一律拒绝，不猜测；N4-E 按渠道核对后再加。
const openAiVendor: &str = "openai";

fn accountError(error: DesktopAccountError) -> MediaError {
    let code = match error.status() {
        401 => MediaErrorCode::AuthRejected,
        402 | 403 => MediaErrorCode::Forbidden,
        404 => MediaErrorCode::NotFound,
        409 => MediaErrorCode::Conflict,
        429 => MediaErrorCode::RateLimited,
        _ => MediaErrorCode::Transport,
    };
    MediaError::new(code, "账号媒体模型不可用").with_status(error.status())
}

fn forbidden(message: &str) -> MediaError {
    MediaError::new(MediaErrorCode::Forbidden, message)
}

impl HostMediaCredentials {
    /// 账号模型。`snapshot` 是发起任务时的账号；之后换号、退出或会话失效都按冲突拒绝。
    pub fn online(
        account: Arc<DesktopAccountAuthority>,
        snapshot: DesktopAccountSnapshot,
        proxy: ProxyEndpoint,
    ) -> Self {
        Self {
            source: Source::Online { account, snapshot },
            proxy,
        }
    }

    /// 离线自定义供应商。只有电脑本机主人、且不在接力中才能使用。
    pub fn custom(
        providers: Arc<OfflineProviderStore>,
        providerId: &str,
        device: DeviceAccess,
        relay: bool,
        proxy: ProxyEndpoint,
    ) -> Result<Self, MediaError> {
        if relay {
            return Err(forbidden("接力中不能使用离线自定义供应商"));
        }
        if device != DeviceAccess::LocalOwner {
            return Err(forbidden("仅电脑本机主人可以使用自定义供应商模型"));
        }
        if providerId.trim().is_empty()
            || providerId.trim() != providerId
            || providerId.encode_utf16().count() > 64
            || providerId.contains([':', ',', '/', '\\'])
        {
            return Err(MediaError::invalid_request("自定义供应商标识无效"));
        }
        Ok(Self {
            source: Source::Custom {
                providers,
                providerId: providerId.to_owned(),
            },
            proxy,
        })
    }

    fn routeId(&self) -> String {
        match &self.source {
            Source::Online { .. } => "online".to_owned(),
            Source::Custom { providerId, .. } => format!("custom:{providerId}"),
        }
    }

    async fn base(&self, model: &str) -> Result<String, MediaError> {
        match &self.source {
            Source::Online { account, snapshot } => {
                account
                    .assertAccountSnapshot(snapshot)
                    .await
                    .map_err(accountError)?;
                let models = account
                    .listGatewayModels(Some(snapshot.tenant), true)
                    .await
                    .map_err(accountError)?;
                if models.snapshot != *snapshot || models.stale == Some(true) {
                    return Err(MediaError::new(
                        MediaErrorCode::Conflict,
                        "登录账号已变化，请重新操作",
                    ));
                }
                if !models.modelIds.iter().any(|id| id == model) {
                    return Err(forbidden("账号没有该媒体模型的权益"));
                }
                // ACT: 账号代理只按当前登录的令牌转发。租户与纪元守卫头若放进 MediaCredential，
                // 会被当作密钥从错误信息中抹去，因此只在解析时核对快照；N4-E 给引擎加非密钥请求头后再逐请求核对。
                self.proxy.base(&["a", "gateway", "bearer", "v1"])
            }
            Source::Custom {
                providers,
                providerId,
            } => {
                let views = providers.list().await.map_err(|_| {
                    MediaError::new(MediaErrorCode::Transport, "无法读取自定义供应商")
                })?;
                let provider = views.iter().find(|p| p.id == *providerId).ok_or_else(|| {
                    MediaError::new(MediaErrorCode::NotFound, "自定义供应商不存在")
                })?;
                if !provider.enabled {
                    return Err(forbidden("目标供应商已停用"));
                }
                if provider.protocol == OfflineProviderProtocol::Anthropic {
                    return Err(MediaError::invalid_request(
                        "Anthropic 协议供应商不支持媒体接口",
                    ));
                }
                // 与向量记忆一致：自定义向量模型不经这里。只放行供应商里登记的图片、视频、音频模型。
                let declared = provider.models.iter().any(|m| {
                    m.id == model
                        && matches!(
                            m.modelType,
                            OfflineModelType::Image
                                | OfflineModelType::Video
                                | OfflineModelType::Audio
                        )
                });
                if !declared {
                    return Err(forbidden("该模型未登记为此供应商的媒体模型"));
                }
                self.proxy.base(&["p", providerId, "openai-v1"])
            }
        }
    }
}

impl MediaCredentialSource for HostMediaCredentials {
    async fn resolve_media_endpoint<'a>(
        &'a self,
        route_id: Option<&'a str>,
        vendor: &'a str,
        model: &'a str,
    ) -> Result<(MediaEndpointConfig, MediaCredential), MediaError> {
        let route = self.routeId();
        // 引擎只能沿用宿主绑定的路由；在线失败时不会换到离线供应商，反之亦然。
        if route_id.is_some_and(|id| id != route) {
            return Err(forbidden("媒体路由与任务绑定不一致"));
        }
        if vendor != openAiVendor {
            return Err(MediaError::invalid_request("该媒体渠道尚未接入宿主凭据源"));
        }
        if model.trim().is_empty() || model.trim() != model || model.encode_utf16().count() > 1024 {
            return Err(MediaError::invalid_request("媒体模型标识无效"));
        }
        let base = self.base(model).await?;
        let mut config = MediaEndpointConfig::new(vendor, base, model);
        config.route_id = Some(route);
        config.embedded_proxy = true;
        Ok((
            config,
            MediaCredential::proxy_token(self.proxy.token.to_string())?,
        ))
    }
}
