//! 局域网/公网配对直连（二维码 v2、12 位通道绑定手工码、已保存配对恢复与心跳探测）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{
    runtime::{ConnectFail, RemoteClient, formatHostHeader, nowMillis, onlineWindowMs},
    store::{
        DirectRemoteConnection, RemoteConnection, bindDirectDeviceToken, isValidDeviceToken,
        readAppVersion, readUuid, removeDirectDeviceTokenQuietly, serverUrl,
    },
};
use crate::routes::mobileLink::pairing::{
    certificatePairingBinding, constantTimeEq, deriveManualPairingProofs, hostnamePairingBinding,
    isTwelveDigits, normalizeFingerprintHex, randomBase64Url24,
};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use bytes::Bytes;
use coda_core::lanTls::{
    cert::normalizeFingerprint256,
    client::{
        DirectTlsInspection, OutboundTlsTarget, ProxyRequestBody, inspectDirectTlsEndpoint,
        readHyperBodyLimited, sendHttpsRequest,
    },
};
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use url::Url;
use zeroize::Zeroizing;

const directHeartbeatTimeout: Duration = Duration::from_secs(3);
const directProbeTimeout: Duration = Duration::from_millis(2500);
const directInspectTimeout: Duration = Duration::from_secs(5);
const directPairTimeout: Duration = Duration::from_secs(15);

enum DirectPairMode {
    Qr {
        code: String,
        fingerprint: String,
        expectedDeviceId: Option<String>,
    },
    Manual {
        code: Zeroizing<String>,
    },
}

impl RemoteClient {
    pub(crate) fn directTlsTarget(
        &self,
        target: &DirectRemoteConnection,
    ) -> Result<OutboundTlsTarget, ConnectFail> {
        if let (Some(der), Some(sha256), Some(serverName)) = (
            target.certDer.as_ref(),
            target.certSha256,
            target.certServerName.as_ref(),
        ) {
            Ok(OutboundTlsTarget::Pinned {
                certDer: der.clone(),
                expectedSha256: sha256,
                serverName: serverName.clone(),
            })
        } else {
            Ok(OutboundTlsTarget::SystemCa {
                caVerifier: Arc::clone(&self.caVerifier),
            })
        }
    }

    /// 探测直连配对设备 `/api/mobileLink/heartbeat`。
    /// `Ok(remoteAppVersion)` 表示在线且 deviceId 一致；`Err(false)` 表示远端明确拒绝/不匹配；`Err(true)` 表示网络/超时错误。
    pub(super) async fn probeDirectWithTimeout(
        &self,
        target: &DirectRemoteConnection,
        reqTimeout: Duration,
        cancel: Option<&CancellationToken>,
    ) -> Result<Option<String>, bool> {
        let Ok(url) = Url::parse(&target.url) else {
            return Err(false);
        };
        let Ok(tlsTarget) = self.directTlsTarget(target) else {
            return Err(false);
        };
        let mut headers = HeaderMap::new();
        let hostVal = formatHostHeader(&url).ok_or(false)?;
        headers.insert(
            header::HOST,
            HeaderValue::from_str(&hostVal).map_err(|_| false)?,
        );
        headers.insert(
            header::ORIGIN,
            HeaderValue::from_str(&target.url).map_err(|_| false)?,
        );
        headers.insert(
            header::REFERER,
            HeaderValue::from_str(&format!("{}/", target.url)).map_err(|_| false)?,
        );
        headers.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        headers.insert(
            HeaderName::from_static("x-coda-device-token"),
            HeaderValue::from_str(target.token.as_str()).map_err(|_| false)?,
        );
        headers.insert(
            HeaderName::from_static("x-coda-client-id"),
            HeaderValue::from_str(&self.localDeviceId).map_err(|_| false)?,
        );
        headers.insert(
            HeaderName::from_static("x-coda-app-version"),
            HeaderValue::from_str(self.appVersion.as_deref().unwrap_or("")).map_err(|_| false)?,
        );

        let fut = sendHttpsRequest(
            &url,
            tlsTarget,
            &Method::GET,
            "/api/mobileLink/heartbeat",
            headers,
            ProxyRequestBody::Buffered(Bytes::new()),
            reqTimeout,
            reqTimeout,
        );
        let upstream = match cancel {
            Some(tok) => tokio::select! {
                biased;
                _ = tok.cancelled() => return Err(true),
                res = fut => res,
            },
            None => fut.await,
        }
        .map_err(|_| true)?;

        if !upstream.status().is_success() {
            return Err(false);
        }
        let bytes = readHyperBodyLimited(upstream.into_body(), 128 * 1024, reqTimeout)
            .await
            .map_err(|_| true)?;
        let parsed: Value = serde_json::from_slice(&bytes).map_err(|_| false)?;
        if parsed.get("code").and_then(Value::as_u64) != Some(200) {
            return Err(false);
        }
        let data = parsed.get("data");
        if let Some(remoteId) = readUuid(data.and_then(|d| d.get("deviceId")))
            && remoteId != target.deviceId
        {
            return Err(false);
        }
        Ok(readAppVersion(data.and_then(|d| d.get("appVersion"))))
    }

    pub(super) async fn probeDirect(&self, target: &DirectRemoteConnection) -> bool {
        self.probeDirectWithTimeout(target, directProbeTimeout, None)
            .await
            .is_ok()
    }

    pub(super) async fn refreshDirectConnection(
        &self,
        target: DirectRemoteConnection,
        cancel: &CancellationToken,
    ) {
        let res = self
            .probeDirectWithTimeout(&target, directHeartbeatTimeout, Some(cancel))
            .await;
        if cancel.is_cancelled() {
            return;
        }
        let mut st = self.state.lock();
        if !matches!(&st.active, Some(RemoteConnection::Direct(d)) if d.deviceId == target.deviceId && d.url == target.url)
        {
            return;
        }
        match res {
            Ok(remoteVer) => {
                st.online = Some(true);
                st.lastSuccess = nowMillis();
                st.remoteAppVersion = remoteVer;
            }
            Err(false) => {
                st.online = Some(false);
            }
            Err(true) => {
                if nowMillis().saturating_sub(st.lastSuccess) > onlineWindowMs {
                    st.online = Some(false);
                }
            }
        }
    }

    pub(crate) async fn connectUseSavedDirect(self: &Arc<Self>) -> Result<Value, ConnectFail> {
        let savedDirect = self
            .state
            .lock()
            .savedDirect
            .clone()
            .ok_or_else(|| ConnectFail::bad("当前没有已保存的配对连接记录"))?;
        let (myGen, _guard) = self.beginManualChange()?;
        if !self.probeDirect(&savedDirect).await {
            return Err(ConnectFail::badGateway(
                "已保存的配对设备当前不可达，请检查网络或重新扫码配对",
            ));
        }
        let committed = self
            .saveConnection(
                Some(RemoteConnection::Direct(savedDirect.clone())),
                false,
                myGen,
            )
            .await?;
        if !committed {
            return Err(ConnectFail::conflict("正在切换连接，请稍候"));
        }
        let me = Arc::clone(self);
        tokio::spawn(async move {
            me.refreshConnection().await;
        });
        Ok(json!({
            "mode": "remote",
            "url": savedDirect.url,
            "name": savedDirect.name,
            "deviceId": savedDirect.deviceId,
            "restart": self.restartValue(),
        }))
    }

    pub(crate) async fn connectDirectQr(
        self: &Arc<Self>,
        qrCode: &str,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        if qrCode.len() > 4096 {
            return Err(ConnectFail::bad("请扫描 Coda Bot 的互联二维码"));
        }
        let parsed: Value = serde_json::from_str(qrCode)
            .map_err(|_| ConnectFail::bad("请扫描 Coda Bot 的互联二维码"))?;
        let code = parsed
            .get("code")
            .and_then(Value::as_str)
            .filter(|c| isValidDeviceToken(c))
            .ok_or_else(|| ConnectFail::bad("请扫描 Coda Bot 的互联二维码"))?;
        if parsed.get("type").and_then(Value::as_str) != Some("codaMobile") {
            return Err(ConnectFail::bad("请扫描 Coda Bot 的互联二维码"));
        }
        if parsed.get("version").and_then(Value::as_u64) != Some(2) {
            return Err(ConnectFail::bad(
                "二维码版本过旧，请把两端升级到同一版本后重新生成二维码",
            ));
        }
        let fingerprint = parsed
            .get("fingerprint")
            .and_then(Value::as_str)
            .and_then(normalizeFingerprintHex)
            .ok_or_else(|| ConnectFail::bad("二维码缺少证书指纹，请重新生成"))?;
        let expectedDeviceId = readUuid(parsed.get("deviceId"));
        if expectedDeviceId.as_deref() == Some(self.localDeviceId.as_str()) {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        let rawUrl = parsed
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| ConnectFail::bad("连接地址无效"))?;
        let url = serverUrl(rawUrl).map_err(ConnectFail::bad)?;
        self.validateTarget(&url)?;

        self.executeDirectPairing(
            url,
            DirectPairMode::Qr {
                code: code.to_owned(),
                fingerprint,
                expectedDeviceId,
            },
            acceptLang,
        )
        .await
    }

    pub(crate) async fn connectDirectManual(
        self: &Arc<Self>,
        rawUrl: &str,
        rawCode: &str,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        let code = rawCode.trim();
        if !isTwelveDigits(code) {
            return Err(ConnectFail::bad("请输入 12 位数字配对码"));
        }
        let url = serverUrl(rawUrl).map_err(ConnectFail::bad)?;
        self.validateTarget(&url)?;

        self.executeDirectPairing(
            url,
            DirectPairMode::Manual {
                code: Zeroizing::new(code.to_owned()),
            },
            acceptLang,
        )
        .await
    }

    async fn executeDirectPairing(
        self: &Arc<Self>,
        pairOrigin: String,
        mode: DirectPairMode,
        acceptLang: Option<&str>,
    ) -> Result<Value, ConnectFail> {
        let (myGen, _guard) = self.beginManualChange()?;
        let parsedUrl = Url::parse(&pairOrigin).map_err(|_| ConnectFail::bad("连接地址无效"))?;

        let expectedFp = match &mode {
            DirectPairMode::Qr { fingerprint, .. } => Some(fingerprint.as_str()),
            DirectPairMode::Manual { .. } => None,
        };
        let inspection = inspectDirectTlsEndpoint(
            &parsedUrl,
            expectedFp,
            Arc::clone(&self.caVerifier),
            directInspectTimeout,
        )
        .await
        .map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_GATEWAY),
                err.message,
            )
        })?;

        let (pairBody, expectedServerProof) = self
            .buildPairRequestBody(&parsedUrl, &inspection, &mode)
            .await?;

        let tlsTarget = match &inspection {
            DirectTlsInspection::Pinned {
                certDer,
                serverName,
                fingerprint256,
                ..
            } => {
                let sha = normalizeFingerprint256(fingerprint256)
                    .ok_or_else(|| ConnectFail::badGateway("服务器 TLS 证书指纹无效"))?;
                OutboundTlsTarget::Pinned {
                    certDer: certDer.clone(),
                    expectedSha256: sha,
                    serverName: serverName.clone(),
                }
            }
            DirectTlsInspection::SystemCa { .. } => OutboundTlsTarget::SystemCa {
                caVerifier: Arc::clone(&self.caVerifier),
            },
        };

        let mut reqHeaders = HeaderMap::new();
        let hostVal = formatHostHeader(&parsedUrl)
            .ok_or_else(|| ConnectFail::bad("连接地址无效"))?;
        reqHeaders.insert(
            header::HOST,
            HeaderValue::from_str(&hostVal).map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::ORIGIN,
            HeaderValue::from_str(&pairOrigin).map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::REFERER,
            HeaderValue::from_str(&format!("{pairOrigin}/"))
                .map_err(|_| ConnectFail::bad("连接地址无效"))?,
        );
        reqHeaders.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        reqHeaders.insert(header::ACCEPT, HeaderValue::from_static("application/json"));
        reqHeaders.insert(
            header::ACCEPT_ENCODING,
            HeaderValue::from_static("identity"),
        );
        if let Ok(lenVal) = HeaderValue::from_str(&pairBody.len().to_string()) {
            reqHeaders.insert(header::CONTENT_LENGTH, lenVal);
        }
        if let Some(lang) = acceptLang
            && let Ok(v) = HeaderValue::from_str(lang)
        {
            reqHeaders.insert(header::ACCEPT_LANGUAGE, v);
        }

        let upstream = sendHttpsRequest(
            &parsedUrl,
            tlsTarget,
            &Method::POST,
            "/api/mobileLink/pair",
            reqHeaders,
            ProxyRequestBody::Buffered(Bytes::from(pairBody)),
            directInspectTimeout,
            directPairTimeout,
        )
        .await
        .map_err(|err| {
            ConnectFail::new(
                StatusCode::from_u16(err.status).unwrap_or(StatusCode::BAD_GATEWAY),
                err.message,
            )
        })?;

        let status = upstream.status();
        let respBytes = readHyperBodyLimited(upstream.into_body(), 128 * 1024, directPairTimeout)
            .await
            .map_err(|err| ConnectFail::badGateway(err.message))?;
        let bodyData: Option<Value> = serde_json::from_slice(&respBytes).ok();

        if !status.is_success()
            || bodyData
                .as_ref()
                .and_then(|v| v.get("code"))
                .and_then(Value::as_u64)
                != Some(200)
        {
            let msg = bodyData
                .as_ref()
                .and_then(|v| v.get("message"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("连接失败，请刷新二维码重试");
            let failStatus = if status.is_success() {
                StatusCode::BAD_GATEWAY
            } else {
                status
            };
            return Err(ConnectFail::new(failStatus, msg));
        }

        let data = bodyData
            .as_ref()
            .and_then(|v| v.get("data"))
            .ok_or_else(|| ConnectFail::badGateway("对方返回的数据无效，请重试"))?;
        let invalidPeerMsg =
            "对方版本过旧或返回了无效的设备唯一标识符，请将两端升级到同一版本后重新配对";
        let remoteDeviceId =
            readUuid(data.get("deviceId")).ok_or_else(|| ConnectFail::badGateway(invalidPeerMsg))?;
        let remoteName = data
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| ConnectFail::badGateway(invalidPeerMsg))?;
        let rawToken = data
            .get("deviceToken")
            .and_then(Value::as_str)
            .filter(|t| isValidDeviceToken(t))
            .ok_or_else(|| ConnectFail::badGateway(invalidPeerMsg))?;
        let token = Zeroizing::new(rawToken.to_owned());

        if remoteDeviceId == self.localDeviceId {
            return Err(ConnectFail::bad("不能连接当前设备自己"));
        }
        if let DirectPairMode::Qr {
            expectedDeviceId: Some(ref expected),
            ..
        } = mode
            && &remoteDeviceId != expected
        {
            return Err(ConnectFail::badGateway(
                "目标设备唯一标识符与二维码不一致，配对已中止",
            ));
        }
        if let Some(ref expectedSp) = expectedServerProof {
            let actualSp = data
                .get("serverProof")
                .and_then(Value::as_str)
                .unwrap_or("");
            if actualSp.is_empty() || !constantTimeEq(actualSp.as_bytes(), expectedSp.as_bytes()) {
                return Err(ConnectFail::badGateway(
                    "对方未能证明持有当前证书对应的配对信息，配对已中止，请重新生成配对码",
                ));
            }
        }
        if let DirectTlsInspection::Pinned {
            ref fingerprint256, ..
        } = inspection
            && let Some(respFp) = data
                .get("fingerprint")
                .and_then(Value::as_str)
                .and_then(normalizeFingerprintHex)
            && &respFp != fingerprint256
        {
            return Err(ConnectFail::badGateway(
                "服务器证书在配对过程中发生变化，请重试",
            ));
        }

        self.validateTarget(&pairOrigin)?;

        // 明文令牌仅写入 OS 钥匙串，磁盘只存 43 字符不透明句柄。
        let vaultProfile = self.vaultProfile.clone();
        let devIdForBind = remoteDeviceId.clone();
        let originForBind = pairOrigin.clone();
        let tokenForBind = token.clone();
        let handleWire = tokio::task::spawn_blocking(move || {
            bindDirectDeviceToken(&vaultProfile, &devIdForBind, &originForBind, tokenForBind.as_str())
        })
        .await
        .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?
        .map_err(|_| ConnectFail::unavailable("无法在系统钥匙串保存配对凭据"))?;

        let (certificate, certDer, certSha256, certServerName, fingerprint, shortFingerprint) =
            match inspection {
                DirectTlsInspection::Pinned {
                    certPem,
                    certDer,
                    serverName,
                    fingerprint256,
                    shortFingerprint,
                } => (
                    Some(certPem),
                    Some(certDer),
                    normalizeFingerprint256(&fingerprint256),
                    Some(serverName),
                    Some(fingerprint256),
                    Some(shortFingerprint),
                ),
                DirectTlsInspection::SystemCa {
                    fingerprint256,
                    shortFingerprint,
                } => (
                    None,
                    None,
                    None,
                    None,
                    Some(fingerprint256),
                    Some(shortFingerprint),
                ),
            };

        let savedName: String = remoteName.chars().take(128).collect();
        let directConn = DirectRemoteConnection {
            deviceId: remoteDeviceId.clone(),
            url: pairOrigin.clone(),
            name: savedName.clone(),
            deviceTokenHandle: handleWire.clone(),
            token: Arc::new(token),
            certificate,
            certDer,
            certSha256,
            certServerName,
            fingerprint,
            shortFingerprint,
            appVersion: readAppVersion(data.get("appVersion")),
        };

        match self
            .saveConnection(Some(RemoteConnection::Direct(directConn)), false, myGen)
            .await
        {
            Ok(true) => {
                let me = Arc::clone(self);
                tokio::spawn(async move {
                    me.refreshConnection().await;
                });
                Ok(json!({
                    "mode": "remote",
                    "url": pairOrigin,
                    "name": savedName,
                    "deviceId": remoteDeviceId,
                    "restart": self.restartValue(),
                }))
            }
            Ok(false) => {
                self.removeTokenAsync(handleWire);
                Err(ConnectFail::conflict("正在切换连接，请稍候"))
            }
            Err(err) => {
                self.removeTokenAsync(handleWire);
                Err(err)
            }
        }
    }

    async fn buildPairRequestBody(
        &self,
        parsedUrl: &Url,
        inspection: &DirectTlsInspection,
        mode: &DirectPairMode,
    ) -> Result<(String, Option<String>), ConnectFail> {
        let deviceName = self.clientMeta().clientName;
        match mode {
            DirectPairMode::Manual { code } => {
                let binding = match inspection {
                    DirectTlsInspection::Pinned { fingerprint256, .. } => {
                        certificatePairingBinding(fingerprint256)
                    }
                    DirectTlsInspection::SystemCa { .. } => {
                        parsedUrl.host_str().and_then(hostnamePairingBinding)
                    }
                }
                .ok_or_else(|| {
                    ConnectFail::badGateway("无法确定对方的 TLS 身份，请改用二维码配对")
                })?;
                let clientNonce = randomBase64Url24()
                    .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?;
                let codeClone = code.clone();
                let bindingClone = binding.clone();
                let nonceClone = clientNonce.to_string();
                let proofs = tokio::task::spawn_blocking(move || {
                    deriveManualPairingProofs(codeClone.as_str(), &bindingClone, &nonceClone)
                })
                .await
                .map_err(|_| ConnectFail::unavailable("服务暂时不可用，请稍后再试"))?
                .map_err(ConnectFail::bad)?;
                let mut payload = json!({
                    "clientNonce": clientNonce.as_str(),
                    "clientProof": proofs.clientProof,
                    "name": deviceName,
                    "deviceId": self.localDeviceId,
                });
                if let Some(ref v) = self.appVersion {
                    payload["appVersion"] = json!(v);
                }
                Ok((payload.to_string(), Some(proofs.serverProof)))
            }
            DirectPairMode::Qr { code, .. } => {
                let mut payload = json!({
                    "code": code,
                    "name": deviceName,
                    "deviceId": self.localDeviceId,
                });
                if let Some(ref v) = self.appVersion {
                    payload["appVersion"] = json!(v);
                }
                Ok((payload.to_string(), None))
            }
        }
    }

    fn removeTokenAsync(&self, handleWire: String) {
        let vp = self.vaultProfile.clone();
        tokio::task::spawn_blocking(move || {
            removeDirectDeviceTokenQuietly(&vp, &handleWire);
        });
    }
}
