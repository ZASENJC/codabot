//! Private inherited control pipe. One supervisor belongs to exactly one trusted Bun child.
use crate::{
    AsrContext, AsrWireIn, AsrWireOut, BrowserContext, BrowserWireIn, BrowserWireOut, BunAsrBridge,
    BunBrowserBridge, BunFfmpegBridge, BunServiceBridge, FfmpegContext, FfmpegWireIn,
    FfmpegWireOut, Invocation, ServiceContext, ServiceWireIn, ServiceWireOut, fetch,
    socket::PendingSocket,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_contracts::{
    HostCapabilities, HostCapabilitiesBrowserItem, HostCapabilitiesServicesItem, HttpsOrigin,
};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use tokio::{sync::mpsc, task::JoinHandle};

/// Maximum control channel line length (3 MiB + 64 KiB) to cover `maxWireBytes` (3 MiB)
/// and `maxBrowserScreenshotWireBytes` (2.2 MiB) plus envelope overhead.
pub const controlChannelMaxLineBytes: usize = 3 * 1024 * 1024 + 64 * 1024;
pub const hostEnvelopeType: &str = "pluginHost";
pub const serviceEnvelopeType: &str = "pluginService";
pub const browserEnvelopeType: &str = "pluginBrowser";
pub const ffmpegEnvelopeType: &str = "pluginFfmpeg";
pub const asrEnvelopeType: &str = "pluginAsr";

const defaultBridgeQueueCapacity: usize = 128;

fn validId(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.trim() == value
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "frame", rename_all = "camelCase")]
pub enum BridgeWireOut {
    PluginService(ServiceWireOut),
    PluginBrowser(BrowserWireOut),
    PluginFfmpeg(FfmpegWireOut),
    PluginAsr(AsrWireOut),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", content = "frame", rename_all = "camelCase")]
pub enum BridgeWireIn {
    PluginService(ServiceWireIn),
    PluginBrowser(BrowserWireIn),
    PluginFfmpeg(FfmpegWireIn),
    PluginAsr(AsrWireIn),
}

async fn recvOptional<T>(rx: &mut Option<mpsc::Receiver<T>>) -> Option<T> {
    match rx {
        Some(channel) => channel.recv().await,
        None => std::future::pending().await,
    }
}

pub struct BridgeOutbound {
    serviceRx: Option<mpsc::Receiver<ServiceWireOut>>,
    browserRx: Option<mpsc::Receiver<BrowserWireOut>>,
    ffmpegRx: Option<mpsc::Receiver<FfmpegWireOut>>,
    asrRx: Option<mpsc::Receiver<AsrWireOut>>,
}

impl BridgeOutbound {
    pub async fn recv(&mut self) -> Option<BridgeWireOut> {
        loop {
            if self.serviceRx.is_none()
                && self.browserRx.is_none()
                && self.ffmpegRx.is_none()
                && self.asrRx.is_none()
            {
                return None;
            }
            tokio::select! {
                frame = recvOptional(&mut self.serviceRx) => match frame {
                    Some(out) => return Some(BridgeWireOut::PluginService(out)),
                    None => self.serviceRx = None,
                },
                frame = recvOptional(&mut self.browserRx) => match frame {
                    Some(out) => return Some(BridgeWireOut::PluginBrowser(out)),
                    None => self.browserRx = None,
                },
                frame = recvOptional(&mut self.ffmpegRx) => match frame {
                    Some(out) => return Some(BridgeWireOut::PluginFfmpeg(out)),
                    None => self.ffmpegRx = None,
                },
                frame = recvOptional(&mut self.asrRx) => match frame {
                    Some(out) => return Some(BridgeWireOut::PluginAsr(out)),
                    None => self.asrRx = None,
                },
            }
        }
    }
}

struct Session {
    task: JoinHandle<()>,
    extra: Arc<OnceLock<String>>,
    mayAsk: bool,
    challenge: Option<(String, String)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Supervisor {
    sessions: HashMap<String, Session>,
    serviceBridge: Option<Arc<BunServiceBridge>>,
    browserBridge: Option<Arc<BunBrowserBridge>>,
    ffmpegBridge: Option<Arc<BunFfmpegBridge>>,
    asrBridge: Option<Arc<BunAsrBridge>>,
}

impl Drop for Supervisor {
    fn drop(&mut self) {
        self.closeBridges();
    }
}

impl Supervisor {
    pub fn withBridges() -> (Self, BridgeOutbound) {
        Self::withBridgesCapacity(defaultBridgeQueueCapacity)
    }

    pub fn withBridgesCapacity(queueCapacity: usize) -> (Self, BridgeOutbound) {
        let (serviceBridge, serviceRx) = BunServiceBridge::channel(queueCapacity);
        let (browserBridge, browserRx) = BunBrowserBridge::channel(queueCapacity);
        let (ffmpegBridge, ffmpegRx) = BunFfmpegBridge::channel(queueCapacity);
        let (asrBridge, asrRx) = BunAsrBridge::channel(queueCapacity);
        let supervisor = Self {
            sessions: HashMap::new(),
            serviceBridge: Some(Arc::new(serviceBridge)),
            browserBridge: Some(Arc::new(browserBridge)),
            ffmpegBridge: Some(Arc::new(ffmpegBridge)),
            asrBridge: Some(Arc::new(asrBridge)),
        };
        let outbound = BridgeOutbound {
            serviceRx: Some(serviceRx),
            browserRx: Some(browserRx),
            ffmpegRx: Some(ffmpegRx),
            asrRx: Some(asrRx),
        };
        (supervisor, outbound)
    }

    pub fn serviceBridge(&self) -> Option<Arc<BunServiceBridge>> {
        self.serviceBridge.clone()
    }

    pub fn browserBridge(&self) -> Option<Arc<BunBrowserBridge>> {
        self.browserBridge.clone()
    }

    pub fn ffmpegBridge(&self) -> Option<Arc<BunFfmpegBridge>> {
        self.ffmpegBridge.clone()
    }

    pub fn asrBridge(&self) -> Option<Arc<BunAsrBridge>> {
        self.asrBridge.clone()
    }

    pub fn isBridgeFrame(frame: &Value) -> bool {
        matches!(
            frame.get("type").and_then(Value::as_str),
            Some(serviceEnvelopeType | browserEnvelopeType | ffmpegEnvelopeType | asrEnvelopeType)
        )
    }

    pub fn handleBridgeReply(&self, frame: &Value) -> bool {
        match serde_json::from_value::<BridgeWireIn>(frame.clone()) {
            Ok(BridgeWireIn::PluginService(reply)) => self
                .serviceBridge
                .as_ref()
                .is_some_and(|bridge| bridge.complete(reply)),
            Ok(BridgeWireIn::PluginBrowser(reply)) => self
                .browserBridge
                .as_ref()
                .is_some_and(|bridge| bridge.complete(reply)),
            Ok(BridgeWireIn::PluginFfmpeg(reply)) => self
                .ffmpegBridge
                .as_ref()
                .is_some_and(|bridge| bridge.complete(reply)),
            Ok(BridgeWireIn::PluginAsr(reply)) => self
                .asrBridge
                .as_ref()
                .is_some_and(|bridge| bridge.complete(reply)),
            Err(_) => false,
        }
    }

    pub fn closeBridges(&self) {
        if let Some(bridge) = &self.serviceBridge {
            bridge.close();
        }
        if let Some(bridge) = &self.browserBridge {
            bridge.close();
        }
        if let Some(bridge) = &self.ffmpegBridge {
            bridge.close();
        }
        if let Some(bridge) = &self.asrBridge {
            bridge.close();
        }
    }

    pub async fn handle(&mut self, frame: &Value) -> Value {
        let id = frame["id"].as_str().filter(|s| s.len() <= 64).unwrap_or("");
        let value = if id.is_empty() {
            None
        } else {
            self.dispatch(frame).await
        };
        json!({"type": hostEnvelopeType, "id": id, "ok": value.is_some(), "value": value})
    }

    async fn dispatch(&mut self, f: &Value) -> Option<Value> {
        if f["type"] != hostEnvelopeType {
            return None;
        }
        let session = f["session"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 64)?;
        self.sessions.retain(|_, s| !s.task.is_finished());
        match f["op"].as_str()? {
            "open" => {
                if self.sessions.len() >= 16
                    || self.sessions.contains_key(session)
                    || f["restricted"] != false
                {
                    return None;
                }
                let declared: HostCapabilities =
                    serde_json::from_value(f["declared"].clone()).ok()?;
                // D1b has no stored owner origin grants. A manifest is never a network grant.
                let mut policy = HostCapabilities {
                    log: Some(true),
                    events: Some(true),
                    ..Default::default()
                };

                let serviceContextVal = f.get("serviceContext").filter(|v| !v.is_null());
                let grantedServicesVal = f.get("grantedServices").filter(|v| !v.is_null());
                let serviceAttachment = match (serviceContextVal, grantedServicesVal) {
                    (None, None) => None,
                    (Some(ctxVal), Some(grantedVal)) => {
                        let bridge = self.serviceBridge.clone()?;
                        let context: ServiceContext =
                            serde_json::from_value(ctxVal.clone()).ok()?;
                        if context.restricted
                            || !validId(&context.callId)
                            || !validId(&context.pluginId)
                            || !validId(&context.instanceId)
                        {
                            return None;
                        }
                        let granted: Vec<HostCapabilitiesServicesItem> =
                            serde_json::from_value(grantedVal.clone()).ok()?;
                        policy.services = granted;
                        Some((context, bridge))
                    }
                    _ => return None,
                };

                let browserContextVal = f.get("browserContext").filter(|v| !v.is_null());
                let grantedBrowserVal = f.get("grantedBrowser").filter(|v| !v.is_null());
                let browserAttachment = match (browserContextVal, grantedBrowserVal) {
                    (None, None) => None,
                    (Some(ctxVal), Some(grantedVal)) => {
                        let bridge = self.browserBridge.clone()?;
                        let context: BrowserContext =
                            serde_json::from_value(ctxVal.clone()).ok()?;
                        if context.restricted
                            || context.mobile
                            || !validId(&context.callId)
                            || !validId(&context.pluginId)
                            || !validId(&context.instanceId)
                            || !validId(&context.ownerSessionId)
                        {
                            return None;
                        }
                        let granted: Vec<HostCapabilitiesBrowserItem> =
                            serde_json::from_value(grantedVal.clone()).ok()?;
                        policy.browser = granted;
                        Some((context, bridge))
                    }
                    _ => return None,
                };

                let ffmpegContextVal = f.get("ffmpegContext").filter(|v| !v.is_null());
                let grantedFfmpegVal = f.get("grantedFfmpeg").filter(|v| !v.is_null());
                let ffmpegAttachment = match (ffmpegContextVal, grantedFfmpegVal) {
                    (None, None) => None,
                    (Some(ctxVal), Some(grantedVal)) => {
                        let bridge = self.ffmpegBridge.clone()?;
                        let context: FfmpegContext = serde_json::from_value(ctxVal.clone()).ok()?;
                        if context.restricted
                            || !validId(&context.callId)
                            || !validId(&context.pluginId)
                            || !validId(&context.instanceId)
                        {
                            return None;
                        }
                        let granted: bool = serde_json::from_value(grantedVal.clone()).ok()?;
                        policy.ffmpeg = Some(granted);
                        Some((context, bridge))
                    }
                    _ => return None,
                };

                let asrContextVal = f.get("asrContext").filter(|v| !v.is_null());
                let grantedAsrVal = f.get("grantedAsr").filter(|v| !v.is_null());
                let asrAttachment = match (asrContextVal, grantedAsrVal) {
                    (None, None) => None,
                    (Some(ctxVal), Some(grantedVal)) => {
                        let bridge = self.asrBridge.clone()?;
                        let context: AsrContext = serde_json::from_value(ctxVal.clone()).ok()?;
                        if context.restricted
                            || !validId(&context.callId)
                            || !validId(&context.pluginId)
                            || !validId(&context.instanceId)
                        {
                            return None;
                        }
                        let granted: bool = serde_json::from_value(grantedVal.clone()).ok()?;
                        policy.asr = Some(granted);
                        Some((context, bridge))
                    }
                    _ => return None,
                };

                let identities = [
                    serviceAttachment.as_ref().map(|(c, _)| {
                        (
                            c.callId.as_str(),
                            c.pluginId.as_str(),
                            c.instanceId.as_str(),
                            c.workspaceId.as_deref(),
                            c.isOwner,
                        )
                    }),
                    browserAttachment.as_ref().map(|(c, _)| {
                        (
                            c.callId.as_str(),
                            c.pluginId.as_str(),
                            c.instanceId.as_str(),
                            c.workspaceId.as_deref(),
                            c.isOwner,
                        )
                    }),
                    ffmpegAttachment.as_ref().map(|(c, _)| {
                        (
                            c.callId.as_str(),
                            c.pluginId.as_str(),
                            c.instanceId.as_str(),
                            c.workspaceId.as_deref(),
                            c.isOwner,
                        )
                    }),
                    asrAttachment.as_ref().map(|(c, _)| {
                        (
                            c.callId.as_str(),
                            c.pluginId.as_str(),
                            c.instanceId.as_str(),
                            c.workspaceId.as_deref(),
                            c.isOwner,
                        )
                    }),
                ];
                let mut expected = None;
                for current in identities.into_iter().flatten() {
                    if let Some(prev) = expected {
                        if prev != current {
                            return None;
                        }
                    } else {
                        expected = Some(current);
                    }
                }

                let mut invocation = Invocation::new(&declared, &policy);
                if let Some((serviceContext, bridge)) = serviceAttachment {
                    invocation =
                        invocation.attachServices(&declared, &policy, serviceContext, bridge);
                }
                if let Some((browserContext, bridge)) = browserAttachment {
                    invocation =
                        invocation.attachBrowser(&declared, &policy, browserContext, bridge);
                }
                if let Some((ffmpegContext, bridge)) = ffmpegAttachment {
                    invocation = invocation.attachFfmpeg(&declared, &policy, ffmpegContext, bridge);
                }
                if let Some((asrContext, bridge)) = asrAttachment {
                    invocation = invocation.attachAsr(&declared, &policy, asrContext, bridge);
                }
                let extra = invocation.extra.clone();
                let mayAsk = f["ownerCard"] == true
                    && declared
                        .network
                        .is_some_and(|n| n.request_origin == Some(true));
                let (socket, ticket) = PendingSocket::open().await.ok()?;
                let task = tokio::spawn(async move {
                    let _ = socket.serve(invocation).await;
                });
                self.sessions.insert(
                    session.into(),
                    Session {
                        task,
                        extra,
                        mayAsk,
                        challenge: None,
                    },
                );
                Some(json!(ticket))
            }
            "challenge" => {
                let s = self.sessions.get_mut(session)?;
                let origin = f["origin"].as_str()?;
                if !s.mayAsk
                    || origin.len() > 2048
                    || HttpsOrigin::try_from(origin).is_err()
                    || !fetch::validOrigin(origin)
                {
                    return None;
                }
                s.mayAsk = false;
                let mut bytes = [0; 32];
                SystemRandom::new().fill(&mut bytes).ok()?;
                let nonce = URL_SAFE_NO_PAD.encode(bytes);
                s.challenge = Some((origin.into(), nonce.clone()));
                Some(json!({"origin":origin,"nonce":nonce}))
            }
            "answer" => {
                let s = self.sessions.get_mut(session)?;
                let (origin, nonce) = s.challenge.take()?;
                if f["nonce"] != nonce || f["origin"] != origin || f["allowed"] != true {
                    return None;
                }
                s.extra.set(origin).ok()?;
                Some(Value::Null)
            }
            "close" => {
                self.sessions.remove(session);
                Some(Value::Null)
            }
            _ => None,
        }
    }
}
