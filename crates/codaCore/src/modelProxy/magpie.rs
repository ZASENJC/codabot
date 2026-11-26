use super::{HeaderValue, ModelError, ModelProtocol, Url, Zeroizing};
use crate::offlineProviders::EmbeddedTextModel;
use serde::{Deserialize, Deserializer};
use std::sync::Arc;

/// 只通过已认证的内核命令反序列化，再经进程内请求扩展传给模型代理。
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MagpieBridge {
    pub(super) v1BaseUrl: String,
    #[serde(deserialize_with = "readKey")]
    pub(super) apiKey: Arc<Zeroizing<String>>,
    pub(super) userAgent: String,
    // 只能由本进程的钥匙串存储针对本次请求签发；旧控制通道始终是 Magpie。
    #[serde(skip)]
    provider: Option<(String, String, ModelProtocol)>,
}

impl PartialEq for MagpieBridge {
    fn eq(&self, other: &Self) -> bool {
        self.v1BaseUrl == other.v1BaseUrl
            && self.userAgent == other.userAgent
            && self.provider == other.provider
            && super::tokenMatches(&self.apiKey, &other.apiKey)
    }
}
impl Eq for MagpieBridge {}

#[path = "catalog.rs"]
mod catalog;
#[path = "provider.rs"]
mod provider;

fn readKey<'de, D: Deserializer<'de>>(input: D) -> Result<Arc<Zeroizing<String>>, D::Error> {
    String::deserialize(input).map(|key| Arc::new(Zeroizing::new(key)))
}

impl MagpieBridge {
    pub(super) fn authorize(
        &self,
        provider: &str,
        model: Option<&str>,
        protocol: ModelProtocol,
        selection: Option<&EmbeddedTextModel>,
    ) -> Result<(), ModelError> {
        if let Some((id, upstream, wire)) = &self.provider {
            return if id == provider
                && Some(upstream.as_str()) == model
                && *wire == protocol
                && selection.is_some_and(|s| Some(s.id.as_str()) == model && s.protocol == protocol)
            {
                Ok(())
            } else {
                Err(ModelError::Denied)
            };
        }
        if provider != "magpie"
            || !matches!(
                protocol,
                ModelProtocol::OpenAiCompletions
                    | ModelProtocol::OpenAiResponses
                    | ModelProtocol::AnthropicMessages
            )
            || !selection.is_some_and(|s| Some(s.id.as_str()) == model && s.protocol == protocol)
        {
            return Err(ModelError::Denied);
        }
        let url = Url::parse(&self.v1BaseUrl).map_err(|_| ModelError::Invalid)?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.path().ends_with("/v1")
            || self.apiKey.is_empty()
            || HeaderValue::from_str(&self.apiKey).is_err()
            || !self.userAgent.starts_with("CodaBot/")
            || HeaderValue::from_str(&self.userAgent).is_err()
        {
            return Err(ModelError::Invalid);
        }
        Ok(())
    }
}
