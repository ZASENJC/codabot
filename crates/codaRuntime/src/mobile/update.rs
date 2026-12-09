//! 手机端 APK 更新检查（`GET /api/mobile/update`）。
//!
//! 1:1 对齐原 `apps/desktop/mobile/src/server.ts`：
//! - 仅访问固定公开 HTTPS 清单与说明地址，禁止重定向、10 秒超时、64 KiB 流式上限；
//! - 使用 `rustls-platform-verifier`（Android 系统证书校验）；
//! - 严格校验版本号语法，沿用 `-dev.` -> `-0.` 映射做 SemVer 比较。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::{desktop::Language, dispatch::LocaleService};
use axum::{
    Json,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use rustls_platform_verifier::BuilderVerifierExt;
use semver::Version;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};

const latestReleaseUrl: &str = "https://codabot.app/api/latest";
const releaseBaseUrl: &str = "https://dl.codabot.app/desktop/";
const releaseTimeout: Duration = Duration::from_secs(10);
const maxReleaseBytes: usize = 64 * 1024;

fn isValidReleaseVersion(raw: &str) -> bool {
    let (core, pre) = match raw.split_once('-') {
        Some((c, p)) => (c, Some(p)),
        None => (raw, None),
    };
    let mut nums = core.split('.');
    let validCore = nums.next().is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && nums.next().is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && nums.next().is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        && nums.next().is_none();
    if !validCore {
        return false;
    }
    let Some(pre) = pre else {
        return true;
    };
    let Some((tag, iter)) = pre.split_once('.') else {
        return false;
    };
    if !matches!(tag, "dev" | "alpha" | "beta" | "rc") {
        return false;
    }
    let mut chars = iter.bytes();
    chars.next().is_some_and(|b| matches!(b, b'1'..=b'9'))
        && chars.all(|b| b.is_ascii_digit())
}

fn isNewerVersion(candidate: &str, current: &str) -> bool {
    let normalize = |v: &str| v.replacen("-dev.", "-0.", 1);
    let Ok(left) = Version::parse(&normalize(candidate)) else {
        return false;
    };
    let Ok(right) = Version::parse(&normalize(current)) else {
        return false;
    };
    left > right
}

fn buildHttpClient() -> Result<reqwest::Client, String> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_platform_verifier()
    .map_err(|e| e.to_string())?
    .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(releaseTimeout)
        .build()
        .map_err(|e| e.to_string())
}

async fn readPublicText(client: &reqwest::Client, url: &str) -> Result<Option<String>, String> {
    let response = client.get(url).send().await.map_err(|e| e.to_string())?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if response.status().is_redirection() || !response.status().is_success() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|n| n > maxReleaseBytes as u64)
    {
        return Err("响应过大".to_owned());
    }
    let mut buf = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if chunk.len() > maxReleaseBytes.saturating_sub(buf.len()) {
            return Err("响应过大".to_owned());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

pub(super) async fn handleUpdate(currentVersion: &str, acceptLang: Option<&str>) -> Response {
    let client = match buildHttpClient() {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!("检查安卓更新失败：{err}");
            let locale = Language.resolve(acceptLang);
            let msg = Language.translate(&locale, "暂时无法检查更新，请稍后再试");
            return jsonResponse(StatusCode::SERVICE_UNAVAILABLE, json!({ "message": msg }));
        }
    };
    let latestRaw = match readPublicText(&client, latestReleaseUrl).await {
        Ok(text) => text.unwrap_or_else(|| "{}".to_owned()),
        Err(err) => {
            tracing::warn!("检查安卓更新失败：{err}");
            let locale = Language.resolve(acceptLang);
            let msg = Language.translate(&locale, "暂时无法检查更新，请稍后再试");
            return jsonResponse(StatusCode::SERVICE_UNAVAILABLE, json!({ "message": msg }));
        }
    };
    let parsed: Value = match serde_json::from_str(&latestRaw) {
        Ok(val) => val,
        Err(err) => {
            tracing::warn!("检查安卓更新失败：{err}");
            let locale = Language.resolve(acceptLang);
            let msg = Language.translate(&locale, "暂时无法检查更新，请稍后再试");
            return jsonResponse(StatusCode::SERVICE_UNAVAILABLE, json!({ "message": msg }));
        }
    };
    let latest = parsed.pointer("/platforms/androidArm64");
    let version = latest
        .and_then(|v| v.get("version"))
        .and_then(Value::as_str);
    let Some(version) = version.filter(|v| {
        isValidReleaseVersion(v)
            && isValidReleaseVersion(currentVersion)
            && isNewerVersion(v, currentVersion)
    }) else {
        return jsonResponse(
            StatusCode::OK,
            json!({ "current": currentVersion, "available": false }),
        );
    };

    let notesUrl = format!("{releaseBaseUrl}coda-{version}-android-arm64.md");
    let notes = readPublicText(&client, &notesUrl)
        .await
        .ok()
        .flatten()
        .unwrap_or_default();
    let size = latest
        .and_then(|v| v.get("size"))
        .and_then(|v| v.as_u64().map(|n| json!(n)).or_else(|| v.as_f64().map(|n| json!(n))))
        .unwrap_or(Value::Null);
    let uploaded = latest
        .and_then(|v| v.get("uploaded"))
        .and_then(Value::as_str)
        .map(|s| json!(s))
        .unwrap_or(Value::Null);

    jsonResponse(
        StatusCode::OK,
        json!({
            "current": currentVersion,
            "available": true,
            "version": version,
            "size": size,
            "uploaded": uploaded,
            "url": format!("{releaseBaseUrl}coda-{version}-android-arm64.apk"),
            "notes": notes,
        }),
    )
}

fn jsonResponse(status: StatusCode, value: Value) -> Response {
    let mut resp = (status, Json(value)).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}
