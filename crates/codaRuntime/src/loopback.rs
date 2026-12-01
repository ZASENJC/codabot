//! 宿主调用本机回环服务（DSH 进程、配置为回环地址的网易云歌词服务等）用的 HTTP 客户端。
//! 工作区的 reqwest 开了 `rustls-no-provider`，不显式给出密码套件时建客户端会 panic；
//! 回环调用只走明文 HTTP，这里给一个不信任任何根证书的 TLS 配置，HTTPS 一律失败。
#![allow(non_snake_case)]
use std::sync::Arc;

/// 不走系统代理、不跟随重定向；调用方再按需加超时、连接池等设置。
pub(crate) fn clientBuilder() -> anyhow::Result<reqwest::ClientBuilder> {
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(rustls::RootCertStore::empty())
    .with_no_client_auth();
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none()))
}
