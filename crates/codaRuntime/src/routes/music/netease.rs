//! 网易云歌词搜索与准备，对照 `apps/desktop/server/src/utils/music/netease.ts` 与 `packages/musicServer/src/netease.ts`。
//! 出站禁止重定向、公网地址校验并固定解析后的 IP、响应体限 1 MiB、带每用户隔离的曲名缓存。
use super::{
    super::{
        Caller, Control, Fail, invalidField,
        files::{
            fsPath::{self, fail, forbidden},
            outbound,
        },
        strictObject, text,
    },
    Op,
    manifest::{
        ProjectOrigin, accountFail, authority, conflict, neteaseApiBase, readManifestAllowOffline,
        safeInt, sifengEnabled,
    },
};
use axum::http::StatusCode;
use coda_host::{publicIp, publicName};
use parking_lot::Mutex;
use regex::Regex;
use reqwest::Client;
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::OnceLock,
    time::Duration,
};
use url::{Host, Url};

const maxBodyBytes: usize = 1024 * 1024;
const maxLyricChars: usize = 100_000;
const maxUserScopes: usize = 200;
const maxBasesPerScope: usize = 4;
const maxSongsPerBase: usize = 200;

/// 按账号（租户 + 用户）与上游根地址隔离的曲名缓存，供 `prepare` 补齐 `song.name`。
#[derive(Default)]
pub(crate) struct NeteaseCache {
    inner: Mutex<CacheState>,
}

#[derive(Default)]
struct CacheState {
    order: VecDeque<(String, String)>,
    scopes: HashMap<(String, String), HashMap<String, HashMap<String, String>>>,
}

impl NeteaseCache {
    fn putSongs(&self, tenant: &str, userId: &str, base: &str, songs: &[(String, String)]) {
        let mut guard = self.inner.lock();
        let key = (tenant.to_owned(), userId.to_owned());
        if !guard.scopes.contains_key(&key) {
            if guard.scopes.len() >= maxUserScopes
                && let Some(oldest) = guard.order.pop_front()
            {
                guard.scopes.remove(&oldest);
            }
            guard.order.push_back(key.clone());
            guard.scopes.insert(key.clone(), HashMap::new());
        }
        let bases = guard.scopes.get_mut(&key).expect("inserted");
        if !bases.contains_key(base) {
            if bases.len() >= maxBasesPerScope {
                bases.clear();
            }
            bases.insert(base.to_owned(), HashMap::new());
        }
        let names = bases.get_mut(base).expect("inserted");
        for (id, name) in songs {
            if names.len() >= maxSongsPerBase && !names.contains_key(id) {
                names.clear();
            }
            names.insert(id.clone(), name.clone());
        }
    }

    fn getSongName(&self, tenant: &str, userId: &str, base: &str, songId: &str) -> Option<String> {
        let guard = self.inner.lock();
        guard
            .scopes
            .get(&(tenant.to_owned(), userId.to_owned()))
            .and_then(|bases| bases.get(base))
            .and_then(|names| names.get(songId))
            .cloned()
    }
}

fn neteaseFail(status: StatusCode, message: &str) -> Fail {
    fail(status, message)
}

fn isLoopbackHost(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(ip)) => ip == Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(ip)) => ip == Ipv6Addr::LOCALHOST,
        _ => false,
    }
}

fn canonicalIp(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
        v4 => v4,
    }
}

fn buildEndpoint(baseUrl: &str, path: &str, params: &[(&str, &str)]) -> Result<(Url, String), Fail> {
    let unavailable = || neteaseFail(StatusCode::BAD_GATEWAY, "歌词服务暂时不可用");
    let mut base = Url::parse(baseUrl).map_err(|_| unavailable())?;
    let loopback = isLoopbackHost(&base);
    let schemeOk = base.scheme() == "https" || (base.scheme() == "http" && loopback);
    if !schemeOk
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(unavailable());
    }
    if !loopback {
        match base.host().ok_or_else(unavailable)? {
            Host::Ipv4(ip) if !publicIp(ip.into()) => return Err(unavailable()),
            Host::Ipv6(ip) if !publicIp(canonicalIp(ip.into())) => return Err(unavailable()),
            Host::Domain(domain) => {
                let name = domain.trim_end_matches('.').to_ascii_lowercase();
                if !publicName(&name) {
                    return Err(unavailable());
                }
                base.set_host(Some(&name)).map_err(|_| unavailable())?;
            }
            _ => {}
        }
    }
    let normalizedPath = format!("{}/", base.path().trim_end_matches('/'));
    base.set_path(&normalizedPath);
    let baseKey = base.as_str().to_owned();
    let mut url = base.join(path).map_err(|_| unavailable())?;
    if !params.is_empty() {
        let mut pairs = url.query_pairs_mut();
        for (k, v) in params {
            pairs.append_pair(k, v);
        }
    }
    Ok((url, baseKey))
}

async fn neteaseClient(url: &Url) -> Result<Client, Fail> {
    let unavailable = || neteaseFail(StatusCode::BAD_GATEWAY, "歌词服务暂时不可用");
    let port = url.port_or_known_default().ok_or_else(unavailable)?;
    if isLoopbackHost(url) {
        let local4 = SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port);
        let local6 = SocketAddr::new(Ipv6Addr::LOCALHOST.into(), port);
        let addrs: Vec<SocketAddr> = match url.host() {
            Some(Host::Ipv4(_)) => vec![local4],
            Some(Host::Ipv6(_)) => vec![local6],
            Some(Host::Domain(_)) => vec![local4, local6],
            None => return Err(unavailable()),
        };
        if url.scheme() == "http" {
            let mut builder = crate::loopback::clientBuilder().map_err(|_| unavailable())?;
            if let Some(host) = url.host_str() {
                builder = builder.resolve_to_addrs(host, &addrs);
            }
            return builder.build().map_err(|_| unavailable());
        }
        let host = url.host_str().ok_or_else(unavailable)?;
        return outbound::client(Some((host, &addrs))).map_err(|_| unavailable());
    }
    let pinned = match url.host() {
        Some(Host::Domain(domain)) => {
            let addrs = outbound::addresses(domain, port)
                .await
                .map_err(|_| unavailable())?;
            Some((domain.to_owned(), addrs))
        }
        _ => None,
    };
    outbound::client(
        pinned
            .as_ref()
            .map(|(host, list)| (host.as_str(), list.as_slice())),
    )
    .map_err(|_| unavailable())
}

async fn getJson(
    baseUrl: &str,
    path: &str,
    params: &[(&str, &str)],
    timeout: Duration,
) -> Result<(Value, String), Fail> {
    let unavailable = || neteaseFail(StatusCode::BAD_GATEWAY, "歌词服务暂时不可用");
    let deadline = tokio::time::Instant::now() + timeout;
    let (url, baseKey) = buildEndpoint(baseUrl, path, params)?;
    let client = tokio::time::timeout_at(deadline, neteaseClient(&url))
        .await
        .map_err(|_| unavailable())??;
    let mut response = tokio::time::timeout_at(deadline, client.get(url).send())
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?;
    if !response.status().is_success() {
        return Err(unavailable());
    }
    if let Some(raw) = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
    {
        let valid = !raw.is_empty()
            && raw.bytes().all(|b| b.is_ascii_digit())
            && raw.parse::<usize>().is_ok_and(|n| n <= maxBodyBytes);
        if !valid {
            return Err(unavailable());
        }
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::time::timeout_at(deadline, response.chunk())
        .await
        .map_err(|_| unavailable())?
        .map_err(|_| unavailable())?
    {
        if bytes.len().saturating_add(chunk.len()) > maxBodyBytes {
            return Err(unavailable());
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| unavailable())?;
    let value: Value = serde_json::from_str(text).map_err(|_| unavailable())?;
    Ok((value, baseKey))
}

fn validSongId(raw: &str) -> bool {
    let bytes = raw.as_bytes();
    (1..=20).contains(&bytes.len())
        && bytes.iter().all(u8::is_ascii_digit)
        && raw.parse::<u64>().is_ok_and(|id| id > 0)
}

fn truncateChars(value: &str, maxChars: usize) -> String {
    value.chars().take(maxChars).collect()
}

fn plainLrc(raw: &str) -> String {
    static metaTag: OnceLock<Regex> = OnceLock::new();
    static timePrefix: OnceLock<Regex> = OnceLock::new();
    let meta = metaTag.get_or_init(|| {
        Regex::new(r"(?i)^\[\s*(?:ti|ar|al|by|offset|re|ve)\s*:[^\]]*\]\s*$").expect("valid regex")
    });
    let time = timePrefix
        .get_or_init(|| Regex::new(r"^\[[0-9:.]*:[0-9:.]*\]\s*").expect("valid regex"));
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines = Vec::new();
    for line in normalized.split('\n') {
        let mut row = line.trim();
        if meta.is_match(row) {
            continue;
        }
        while let Some(matched) = time.find(row) {
            row = &row[matched.end()..];
        }
        lines.push(row.trim_end());
    }
    lines.join("\n").trim().to_owned()
}

pub(super) async fn handle(
    op: Op,
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Result<Value, Fail> {
    let (directory, arg) = match op {
        Op::Search => {
            strictObject(input, &["directory", "q"])?;
            let directory = text(input, "directory", 1, 4096)?;
            let Some(Value::String(q)) = input.get("q") else {
                return Err(invalidField("q"));
            };
            (directory, q.as_str())
        }
        Op::Prepare => {
            strictObject(input, &["directory", "songId"])?;
            let directory = text(input, "directory", 1, 4096)?;
            let Some(Value::String(songId)) = input.get("songId") else {
                return Err(invalidField("songId"));
            };
            (directory, songId.as_str())
        }
        _ => return Err(super::super::unavailable()),
    };

    if !caller.localOwner {
        return Err(forbidden("仅允许本机工作区访问"));
    }
    let root = fsPath::workspaceRoot(&control.data, &control.bots, caller, directory)?;
    let project = readManifestAllowOffline(&root).await?;
    if project.origin == ProjectOrigin::Cloud
        && (project.boundSiteId.is_none() || project.userId.is_none())
    {
        return Err(conflict("工程尚未完成站点绑定，不能进行联网生产"));
    }
    let account = authority(control)?;
    let user = account.me().await.map_err(accountFail)?;
    if project.origin == ProjectOrigin::Cloud && project.userId.as_deref() != Some(user.id.as_str())
    {
        return Err(conflict("工程绑定的用户与当前账号不一致"));
    }
    let Some(baseUrl) = sifengEnabled().then(neteaseApiBase).flatten() else {
        return Err(neteaseFail(StatusCode::NOT_IMPLEMENTED, "网易云取词暂未开放"));
    };

    match op {
        Op::Search => search(control, user.tenant.asStr(), &user.id, &baseUrl, arg).await,
        Op::Prepare => prepare(control, user.tenant.asStr(), &user.id, &baseUrl, arg).await,
        _ => Err(super::super::unavailable()),
    }
}

async fn search(
    control: &Control,
    tenant: &str,
    userId: &str,
    baseUrl: &str,
    rawQuery: &str,
) -> Result<Value, Fail> {
    let query = rawQuery.trim();
    let chars = query.chars().count();
    if chars == 0 || chars > 80 {
        return Err(neteaseFail(StatusCode::BAD_REQUEST, "请求参数无效"));
    }
    let (value, baseKey) = getJson(
        baseUrl,
        "api/search/get",
        &[("s", query), ("type", "1"), ("limit", "20"), ("offset", "0")],
        Duration::from_secs(10),
    )
    .await?;
    let Some(rawSongs) = value
        .get("result")
        .and_then(|r| r.get("songs"))
        .and_then(Value::as_array)
    else {
        return Err(neteaseFail(StatusCode::BAD_GATEWAY, "歌词服务暂时不可用"));
    };

    let mut songs = Vec::new();
    let mut cached = Vec::new();
    for item in rawSongs.iter().take(20) {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(id) = obj.get("id").and_then(safeInt).filter(|&n| n > 0) else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(Value::as_str).map(str::trim) else {
            continue;
        };
        let nameChars = name.chars().count();
        if nameChars == 0 || nameChars > 200 {
            continue;
        }
        let artists = match obj.get("artists") {
            None => String::new(),
            Some(Value::Array(list)) => {
                let mut names = Vec::new();
                let mut ok = true;
                for artist in list {
                    match artist
                        .as_object()
                        .and_then(|a| a.get("name"))
                        .and_then(Value::as_str)
                    {
                        Some(n) => {
                            let trimmed = n.trim();
                            if !trimmed.is_empty() {
                                names.push(trimmed);
                            }
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    continue;
                }
                truncateChars(&names.join(" / "), 400)
            }
            Some(_) => continue,
        };
        let album = match obj.get("album") {
            None => String::new(),
            Some(Value::Object(a)) => match a.get("name") {
                None => String::new(),
                Some(Value::String(s)) => truncateChars(s.trim(), 200),
                Some(_) => continue,
            },
            Some(_) => continue,
        };
        let duration = match obj.get("duration") {
            None => 0,
            Some(v) => match safeInt(v).filter(|&n| n >= 0) {
                Some(n) => n,
                None => continue,
            },
        };
        let idStr = id.to_string();
        cached.push((idStr.clone(), name.to_owned()));
        songs.push(json!({
            "id": idStr,
            "name": name,
            "artists": artists,
            "album": album,
            "durationMilliseconds": duration,
        }));
    }
    control.netease.putSongs(tenant, userId, &baseKey, &cached);
    Ok(json!({ "songs": songs }))
}

async fn prepare(
    control: &Control,
    tenant: &str,
    userId: &str,
    baseUrl: &str,
    rawSongId: &str,
) -> Result<Value, Fail> {
    let songId = rawSongId.trim();
    if !validSongId(songId) {
        return Err(neteaseFail(StatusCode::BAD_REQUEST, "请求参数无效"));
    }
    let (value, baseKey) = getJson(
        baseUrl,
        "api/song/lyric",
        &[("id", songId), ("lv", "-1"), ("kv", "-1"), ("tv", "-1")],
        Duration::from_secs(15),
    )
    .await?;
    let bad = || neteaseFail(StatusCode::BAD_GATEWAY, "歌词服务暂时不可用");
    let obj = value.as_object().ok_or_else(bad)?;
    if let Some(code) = obj.get("code")
        && safeInt(code) != Some(200)
    {
        return Err(bad());
    }
    let nolyric = match obj.get("nolyric") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad()),
    };
    let readLyricField = |key: &str| -> Result<Option<&str>, Fail> {
        match obj.get(key) {
            None => Ok(None),
            Some(Value::Object(inner)) => match inner.get("lyric").and_then(Value::as_str) {
                Some(text) => Ok(Some(text)),
                None => Err(bad()),
            },
            Some(_) => Err(bad()),
        }
    };
    let lrc = readLyricField("lrc")?;
    let tlyric = readLyricField("tlyric")?;
    if nolyric != Some(true) && lrc.is_none() && tlyric.is_none() {
        return Err(bad());
    }
    let rawLrc = lrc.unwrap_or_default().trim();
    let rawTranslationLrc = tlyric.unwrap_or_default().trim();
    if rawLrc.chars().count() > maxLyricChars || rawTranslationLrc.chars().count() > maxLyricChars {
        return Err(bad());
    }
    let lyrics = plainLrc(rawLrc);
    let translationLyrics = plainLrc(rawTranslationLrc);
    if rawLrc.is_empty()
        && rawTranslationLrc.is_empty()
        && lyrics.is_empty()
        && translationLyrics.is_empty()
    {
        return Err(neteaseFail(StatusCode::NOT_FOUND, "这首歌曲没有可用歌词"));
    }
    let name = control
        .netease
        .getSongName(tenant, userId, &baseKey, songId)
        .unwrap_or_default();
    Ok(json!({
        "song": { "name": name },
        "lyrics": lyrics,
        "translationLyrics": translationLyrics,
        "rawLrc": rawLrc,
        "rawTranslationLrc": rawTranslationLrc,
    }))
}
