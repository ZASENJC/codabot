//! 手机会话一览（`GET /api/bot/sessions`、`POST /api/bot/sessions/location`、`POST /api/bot/sessions/cached`、`POST /api/bot/sessions/file`）。
//! 合并本机与主工作机的会话，按执行端筛选；缓存电脑列表和最近会话的历史尾部。
//! 见[接力会话一览](../../../../docs/botRelaySessionsDesign.md)的 R-D3、R-D5、R-D6、R-D8。
use super::{
    MobileHost,
    companion::{Connection, Remote},
};
use crate::{
    continuity::{self, home},
    request::RequestSource,
    turn::TurnError,
};
use axum::{
    Json,
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use coda_core::storage::WriteMode;
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

/// 打开会话时取的历史尾部条数，与 iOS 首屏一致。
pub(super) const tailSize: u64 = 40;
const prefetchCount: usize = 3;
const tailSlots: usize = 8;
/// 这段时间内校验过的电脑列表直接视为在线，不再等网络。
const freshFor: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct Cache {
    list: Mutex<Option<RemoteList>>,
    tails: Mutex<VecDeque<Tail>>,
    prefetching: AtomicBool,
}

struct RemoteList {
    peer: String,
    listed: Listed,
}

/// 电脑列表的一份快照：会话卡片、会话目录、修订与最近一次校验时间。
#[derive(Clone, Default)]
struct Listed {
    bots: Vec<Value>,
    directory: String,
    revision: String,
    checked: Option<Instant>,
}

struct Tail {
    peer: String,
    file: String,
    modified: String,
    value: Value,
}

impl Cache {
    pub(super) fn clear(&self) {
        self.list.lock().take();
        self.tails.lock().clear();
    }

    fn storeTail(&self, peer: &str, file: &str, modified: String, value: Value) {
        let mut tails = self.tails.lock();
        tails.retain(|t| t.peer != peer || t.file != file);
        tails.push_front(Tail {
            peer: peer.into(),
            file: file.into(),
            modified,
            value,
        });
        tails.truncate(tailSlots);
    }

    fn tail(&self, peer: &str, file: &str) -> Option<(String, Value)> {
        self.tails
            .lock()
            .iter()
            .find(|t| t.peer == peer && t.file == file)
            .map(|t| (t.modified.clone(), t.value.clone()))
    }

    fn modifiedOf(&self, peer: &str, file: &str) -> String {
        self.list
            .lock()
            .as_ref()
            .filter(|l| l.peer == peer)
            .and_then(|l| l.listed.bots.iter().find(|b| b["file"] == file))
            .and_then(|b| b["modified"].as_str())
            .unwrap_or_default()
            .to_owned()
    }
}

fn listName(peer: &str) -> String {
    format!("relayList{peer}.json")
}

/// 解绑时一并删除电脑列表的磁盘缓存。
pub(super) fn forgetList(data: &Path, peer: &str) -> Result<(), TurnError> {
    let files = continuity::storage(data)?;
    match files.remove(&listName(peer), false) {
        Ok(()) => Ok(()),
        Err(e) if e.code() == "ENOENT" => Ok(()),
        Err(e) => Err(crate::turnError::turnError(e)),
    }
}

fn reply(value: Value) -> Response {
    Json(json!({"code":200,"data":value})).into_response()
}

fn identity(card: &Value) -> String {
    if card["isDefault"] == true {
        "default".into()
    } else {
        card["storeId"].as_str().unwrap_or_default().to_owned()
    }
}

fn external(card: &Value) -> bool {
    matches!(card["kernel"].as_str(), Some("codex" | "codexCoda" | "agy"))
}

/// 按 R-D3 决定执行端，再套用用户手动改过的位置。只能落在有副本的一端。
fn decide(key: &str, l: Option<&Value>, r: Option<&Value>, homes: &home::Homes) -> &'static str {
    let fallback = match (l, r) {
        (_, None) => home::local,
        (None, Some(_)) => home::remote,
        (Some(_), Some(card)) => {
            let synced = homes.origin.get(key).map(String::as_str) == Some(home::remote);
            if key != "default" && (external(card) || synced) {
                home::remote
            } else {
                home::local
            }
        }
    };
    match homes.location.get(key).map(String::as_str) {
        Some(home::local) if l.is_some() => home::local,
        Some(home::remote) if r.is_some() => home::remote,
        _ => fallback,
    }
}

/// 合并两端列表。同一会话只出现一次，显示内容取执行端那一份。
pub(super) fn merge(
    localBots: &[Value],
    remoteBots: &[Value],
    homes: &home::Homes,
    offline: bool,
    scope: &str,
) -> Vec<Value> {
    let mut keyed: BTreeMap<String, (Option<&Value>, Option<&Value>)> = BTreeMap::new();
    for card in localBots {
        keyed.entry(identity(card)).or_default().0 = Some(card);
    }
    for card in remoteBots {
        keyed.entry(identity(card)).or_default().1 = Some(card);
    }
    let mut sessions = keyed
        .into_iter()
        .filter(|(key, _)| !key.is_empty())
        .filter_map(|(key, (l, r))| {
            let side = decide(&key, l, r, homes);
            if scope != "all" && scope != side {
                return None;
            }
            let chosen = if side == home::remote { r } else { l }?;
            let mut item = chosen.clone();
            item["key"] = json!(key);
            item["side"] = json!(side);
            item["localFile"] = l.map_or(Value::Null, |c| c["file"].clone());
            item["remoteFile"] = r.map_or(Value::Null, |c| c["file"].clone());
            item["kernel"] = if side == home::remote {
                r.and_then(|c| c["kernel"].as_str())
                    .map_or(json!("codacli"), |k| json!(k))
            } else {
                json!("codacli")
            };
            item["offline"] = json!(side == home::remote && offline);
            Some(item)
        })
        .collect::<Vec<_>>();
    sessions.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
    sessions
}

fn query(uri: &axum::http::Uri) -> BTreeMap<String, String> {
    uri.query()
        .map(|q| {
            url::form_urlencoded::parse(q.as_bytes())
                .into_owned()
                .collect()
        })
        .unwrap_or_default()
}

async fn readInput(input: Body) -> Result<Value, TurnError> {
    let bytes = to_bytes(input, 8192)
        .await
        .map_err(|_| TurnError::bad("请求过大"))?;
    serde_json::from_slice(&bytes).map_err(|_| TurnError::bad("请求格式错误"))
}

async fn readData(response: Response, limit: usize) -> Result<Value, TurnError> {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), limit)
        .await
        .map_err(|_| TurnError::busy("会话内容过大"))?;
    let mut value: Value =
        serde_json::from_slice(&bytes).map_err(|_| TurnError::busy("返回内容无法识别"))?;
    if !status.is_success() {
        let message = value["message"].as_str().unwrap_or("请求失败").to_owned();
        return Err(TurnError::new(status, message));
    }
    Ok(value["data"].take())
}

pub(super) fn handles(path: &str) -> bool {
    matches!(
        path,
        "/api/bot/sessions"
            | "/api/bot/sessions/location"
            | "/api/bot/sessions/cached"
            | "/api/bot/sessions/file"
    )
}

impl MobileHost {
    pub(super) async fn sessionsRequest(self: &Arc<Self>, req: Request) -> Response {
        let (parts, input) = req.into_parts();
        let result = match (&parts.method, parts.uri.path()) {
            (&Method::GET, "/api/bot/sessions") => {
                let query = query(&parts.uri);
                let scope = query.get("scope").map_or("all", String::as_str);
                if !matches!(scope, "all" | home::local | home::remote) {
                    Err(TurnError::bad("筛选范围无效"))
                } else {
                    let refresh = query.get("refresh").is_some_and(|v| v == "1");
                    self.sessionList(scope, refresh, query.get("revision").map(String::as_str))
                        .await
                }
            }
            (&Method::POST, "/api/bot/sessions/location") => match readInput(input).await {
                Ok(value) => self.sessionLocation(&value).await,
                Err(e) => Err(e),
            },
            (&Method::POST, "/api/bot/sessions/file") => match readInput(input).await {
                Ok(value) => self.sessionFile(&value).await,
                Err(e) => Err(e),
            },
            (&Method::POST, "/api/bot/sessions/cached") => match readInput(input).await {
                Ok(value) => self.sessionCached(&value).await,
                Err(e) => Err(e),
            },
            _ => Err(TurnError::bad("无效的客户端请求")),
        };
        result.map_or_else(TurnError::response, reply)
    }

    async fn localBots(&self) -> Result<Vec<Value>, TurnError> {
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/bot/list")
            .header("x-coda-workspace", "1")
            .header("x-coda-desktop", "1")
            .body(Body::empty())
            .map_err(|_| TurnError::bad("无效的客户端请求"))?;
        let response = self
            .controlRoutes
            .handleVerified(req, RequestSource::Local, true)
            .await;
        let mut data = readData(response, 16 * 1024 * 1024).await?;
        Ok(match data["bots"].take() {
            Value::Array(bots) => bots,
            _ => Vec::new(),
        })
    }

    /// 内存里没有时读磁盘缓存，冷启动也能立即显示远端会话。
    fn cachedList(&self, peer: &str) -> Option<Listed> {
        let cache = &self.companion.cache;
        if let Some(list) = cache.list.lock().as_ref().filter(|l| l.peer == peer) {
            return Some(list.listed.clone());
        }
        let control = self.controlRoutes.control();
        let files = continuity::storage(control.dataDir()).ok()?;
        let saved: Value =
            serde_json::from_slice(&files.read(&listName(peer), 16 * 1024 * 1024).ok()?).ok()?;
        let listed = Listed {
            bots: saved["bots"].as_array()?.clone(),
            directory: saved["directory"].as_str().unwrap_or_default().to_owned(),
            revision: saved["revision"].as_str()?.to_owned(),
            checked: None,
        };
        *cache.list.lock() = Some(RemoteList {
            peer: peer.into(),
            listed: listed.clone(),
        });
        Some(listed)
    }

    /// 带上次的修订向电脑校验列表，未变化时电脑只回一个标记。
    async fn refreshList(
        &self,
        peer: &str,
        connection: &Connection<'_>,
    ) -> Result<Listed, TurnError> {
        let since = self.cachedList(peer).map(|listed| listed.revision);
        let response = connection
            .send("/api/bot/relay/list", json!({"since": since}))
            .await?;
        let mut data = readData(response, 16 * 1024 * 1024).await?;
        let invalid = || TurnError::busy("主工作机返回的列表无法识别");
        let revision = data["revision"].as_str().ok_or_else(invalid)?.to_owned();
        let cache = &self.companion.cache;
        if data["unchanged"] == true {
            let mut list = cache.list.lock();
            if let Some(list) = list.as_mut().filter(|l| l.peer == peer) {
                list.listed.checked = Some(Instant::now());
                return Ok(list.listed.clone());
            }
            drop(list);
            return Err(TurnError::busy("会话列表缓存已失效，请重试"));
        }
        let listed = Listed {
            bots: match data["bots"].take() {
                Value::Array(bots) => bots,
                _ => return Err(invalid()),
            },
            directory: data["directory"].as_str().unwrap_or_default().to_owned(),
            revision,
            checked: Some(Instant::now()),
        };
        let control = self.controlRoutes.control();
        let saved = serde_json::to_vec(&json!({
            "bots": listed.bots, "directory": listed.directory, "revision": listed.revision,
        }))
        .map_err(crate::turnError::turnError)?;
        continuity::storage(control.dataDir())?
            .write(&listName(peer), &saved, WriteMode::Atomic, None)
            .map_err(crate::turnError::turnError)?;
        *cache.list.lock() = Some(RemoteList {
            peer: peer.into(),
            listed: listed.clone(),
        });
        Ok(listed)
    }

    /// 读出归属记录，并为还没判断过的本机会话补记来源。只读一次，之后从记录取。
    async fn homes(&self, peer: &str, localBots: &[Value]) -> Result<home::Homes, TurnError> {
        let control = self.controlRoutes.control();
        let host = control.botHost();
        let data = control.dataDir().to_owned();
        let peer = peer.to_owned();
        let candidates = localBots
            .iter()
            .filter(|card| card["isDefault"] != true)
            .filter_map(|card| Some((identity(card), card["file"].as_str()?.to_owned())))
            .collect::<Vec<_>>();
        tokio::task::spawn_blocking(move || {
            let homes = home::read(&data, &peer)?;
            let found = candidates
                .into_iter()
                .filter(|(key, _)| !homes.origin.contains_key(key))
                .filter_map(|(key, file)| {
                    let synced = home::firstFromSync(&host, &file)?;
                    Some((key, if synced { home::remote } else { home::local }))
                })
                .collect::<Vec<_>>();
            if found.is_empty() {
                return Ok(homes);
            }
            home::update(&data, &peer, |homes| {
                for (key, side) in found {
                    homes.origin.entry(key).or_insert_with(|| side.into());
                }
            })?;
            home::read(&data, &peer)
        })
        .await
        .map_err(|_| TurnError::busy("读取会话失败，请稍后再试"))?
    }

    /// `changed` 是电脑观看流通知的新修订：与缓存不同时不受 30 秒节流，立即重取。
    async fn sessionList(
        self: &Arc<Self>,
        scope: &str,
        refresh: bool,
        changed: Option<&str>,
    ) -> Result<Value, TurnError> {
        let localBots = self.localBots().await?;
        let (state, peer, listed) = match self.companionState().await {
            Remote::Unbound => ("unbound", None, Listed::default()),
            Remote::Waiting { peer } => {
                let listed = self.cachedList(&peer).unwrap_or_default();
                ("connecting", Some(peer), listed)
            }
            Remote::Ready { peer, connection } => {
                let cached = self.cachedList(&peer).unwrap_or_default();
                let fresh = cached.checked.is_some_and(|at| at.elapsed() < freshFor)
                    && changed.is_none_or(|r| r == cached.revision);
                if fresh {
                    ("online", Some(peer), cached)
                } else if !refresh {
                    ("cached", Some(peer), cached)
                } else {
                    match self.refreshList(&peer, &connection).await {
                        Ok(listed) => ("online", Some(peer), listed),
                        Err(e) if matches!(e.status.as_u16(), 401 | 403) => {
                            ("connecting", Some(peer), cached)
                        }
                        Err(_) => ("offline", Some(peer), cached),
                    }
                }
            }
        };
        let homes = match &peer {
            Some(peer) => self.homes(peer, &localBots).await?,
            None => home::Homes::default(),
        };
        let sessions = merge(&localBots, &listed.bots, &homes, state == "offline", scope);
        if state == "online"
            && let Some(peer) = &peer
        {
            self.prefetch(peer, &sessions);
        }
        Ok(json!({
            "sessions": sessions,
            "remote": {
                "state": state,
                "revision": Some(listed.revision).filter(|r| !r.is_empty()),
                "directory": Some(listed.directory).filter(|d| !d.is_empty()),
            },
        }))
    }

    /// 前台空闲时取最近几个远端单聊的历史尾部，点开时先显示缓存。
    fn prefetch(self: &Arc<Self>, peer: &str, sessions: &[Value]) {
        let cache = &self.companion.cache;
        let wanted = sessions
            .iter()
            .filter(|s| s["side"] == home::remote && !s["members"].is_array())
            .filter_map(|s| {
                let file = s["remoteFile"].as_str()?;
                let modified = s["modified"].as_str().unwrap_or_default();
                (cache.tail(peer, file).map(|(m, _)| m).as_deref() != Some(modified))
                    .then(|| (file.to_owned(), modified.to_owned()))
            })
            .take(prefetchCount)
            .collect::<Vec<_>>();
        if wanted.is_empty() || cache.prefetching.swap(true, Ordering::AcqRel) {
            return;
        }
        let host = Arc::clone(self);
        let peer = peer.to_owned();
        let stop = self.shutdownToken.clone();
        tokio::spawn(async move {
            tokio::select! {
                () = stop.cancelled() => {}
                () = host.prefetchTails(&peer, wanted) => {}
            }
            host.companion
                .cache
                .prefetching
                .store(false, Ordering::Release);
        });
    }

    async fn prefetchTails(&self, peer: &str, wanted: Vec<(String, String)>) {
        let Remote::Ready {
            peer: current,
            connection,
        } = self.companionState().await
        else {
            return;
        };
        if current != peer {
            return;
        }
        for (file, modified) in wanted {
            let Ok(response) = connection
                .send(
                    "/api/bot/relay/snapshot",
                    json!({"sessionFile": file, "tail": tailSize}),
                )
                .await
            else {
                return;
            };
            let Ok(value) = readData(response, 32 * 1024 * 1024).await else {
                return;
            };
            self.companion.cache.storeTail(peer, &file, modified, value);
        }
    }

    /// 透传 iOS 打开会话的快照，同时存一份尾部。
    pub(super) async fn keepTail(
        &self,
        peer: &str,
        file: &str,
        response: Response,
    ) -> Result<Response, TurnError> {
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 64 * 1024 * 1024)
            .await
            .map_err(|_| TurnError::busy("会话内容过大"))?;
        if let Ok(mut value) = serde_json::from_slice::<Value>(&bytes) {
            let cache = &self.companion.cache;
            let modified = cache.modifiedOf(peer, file);
            cache.storeTail(peer, file, modified, value["data"].take());
        }
        Ok(Response::from_parts(parts, Body::from(bytes)))
    }

    async fn sessionCached(&self, input: &Value) -> Result<Value, TurnError> {
        let file = input["file"]
            .as_str()
            .filter(|f| crate::bot::registry::isValidBotFile(f))
            .ok_or_else(|| TurnError::bad("会话文件无效"))?;
        let peer = match self.companionState().await {
            Remote::Unbound => return Ok(json!({"snapshot": null})),
            Remote::Waiting { peer } | Remote::Ready { peer, .. } => peer,
        };
        Ok(match self.companion.cache.tail(&peer, file) {
            Some((modified, snapshot)) => json!({"snapshot": snapshot, "modified": modified}),
            None => json!({"snapshot": null}),
        })
    }

    /// 改执行端前先单独对齐这一个会话，两端从同一份历史继续。电脑离线时只能改到本机，用手机已有的副本。
    /// 远端会话里由这部手机生成的文件，原件只在手机上。返回它在手机会话目录里的路径。
    async fn sessionFile(&self, input: &Value) -> Result<Value, TurnError> {
        let field = |name: &str, max: usize| {
            input[name]
                .as_str()
                .filter(|v| !v.is_empty() && v.len() <= max)
                .map(str::to_owned)
                .ok_or_else(|| TurnError::bad("文件参数无效"))
        };
        let (key, path, message) = (
            field("key", 64)?,
            field("path", 1024)?,
            field("message", 64)?,
        );
        let host = self.controlRoutes.control().botHost();
        let found =
            tokio::task::spawn_blocking(move || home::madeHere(&host, &key, &path, &message))
                .await
                .map_err(|_| TurnError::busy("读取会话失败，请稍后再试"))??;
        found.map(|path| json!({ "path": path })).ok_or_else(|| {
            TurnError::new(StatusCode::NOT_FOUND, "文件不在这部手机上，请在电脑上查看")
        })
    }

    async fn sessionLocation(self: &Arc<Self>, input: &Value) -> Result<Value, TurnError> {
        let key = input["key"]
            .as_str()
            .filter(|k| k.len() <= 64)
            .ok_or_else(|| TurnError::bad("会话标识无效"))?;
        let side = input["side"]
            .as_str()
            .filter(|s| matches!(*s, home::local | home::remote))
            .ok_or_else(|| TurnError::bad("执行端无效"))?;
        let control = self.controlRoutes.control();
        let (peer, synced) = match self.companionState().await {
            Remote::Unbound => {
                return Err(TurnError::forbidden(
                    "请先绑定这台电脑并在电脑上批准 Bot 接力",
                ));
            }
            Remote::Waiting { peer } if side == home::local => (peer, false),
            Remote::Waiting { .. } => return Err(TurnError::busy("正在连接主工作机，请稍后再试")),
            Remote::Ready { peer, connection } => {
                let guard =
                    tokio::time::timeout(Duration::from_secs(30), self.companion.syncing.lock())
                        .await
                        .map_err(|_| TurnError::busy("正在同步对话，请稍后再试"))?;
                let result = continuity::synchronize(
                    control.botHost(),
                    &connection.account,
                    connection.device(),
                    &connection,
                    Some(key),
                )
                .await;
                drop(guard);
                match result {
                    Ok((summary, files)) if summary["pending"] == 0 => {
                        self.uploadFiles(files);
                        (peer, true)
                    }
                    Ok(_) => return Err(TurnError::busy("这段对话还在变化，请稍后再试")),
                    // 电脑连不上时仍可改到本机，用手机已有的副本继续，之后由完整同步合并。
                    Err(e)
                        if side == home::local
                            && matches!(
                                e.status,
                                StatusCode::BAD_GATEWAY
                                    | StatusCode::SERVICE_UNAVAILABLE
                                    | StatusCode::GATEWAY_TIMEOUT
                            ) =>
                    {
                        (peer, false)
                    }
                    Err(e) => return Err(e),
                }
            }
        };
        home::update(control.dataDir(), &peer, |homes| {
            homes.location.insert(key.to_owned(), side.to_owned());
        })?;
        // 对齐后两端的列表都变了，下次列表请求重新校验。
        if let Some(list) = self.companion.cache.list.lock().as_mut() {
            list.listed.checked = None;
        }
        Ok(json!({"key": key, "side": side, "synced": synced}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(file: &str, store: &str, modified: &str) -> Value {
        json!({"file": file, "storeId": store, "name": file, "modified": modified})
    }

    #[test]
    fn mergesBySessionAndSide() {
        let localBots = vec![
            json!({"file":"p0.jsonl","storeId":"cd-0","isDefault":true,"modified":"2026-01-05"}),
            card("p1.jsonl", "cd-1", "2026-01-04"),
            card("p2.jsonl", "cd-2", "2026-01-03"),
            card("p3.jsonl", "cd-3", "2026-01-01"),
        ];
        let mut codex = card("d3.jsonl", "cd-3", "2026-01-02");
        codex["kernel"] = json!("codex");
        let remoteBots = vec![
            json!({"file":"d0.jsonl","storeId":"cd-9","isDefault":true,"modified":"2026-01-06"}),
            card("d1.jsonl", "cd-1", "2026-01-07"),
            card("d2.jsonl", "cd-2", "2026-01-03"),
            codex,
            card("d4.jsonl", "cd-4", "2026-01-08"),
        ];
        let mut homes = home::Homes::default();
        homes.origin.insert("cd-2".into(), "remote".into());
        let all = merge(&localBots, &remoteBots, &homes, false, "all");
        let sides: Vec<_> = all
            .iter()
            .map(|s| {
                (
                    s["key"].as_str().unwrap(),
                    s["side"].as_str().unwrap(),
                    s["file"].as_str().unwrap(),
                )
            })
            .collect();
        // 只在电脑上的归远端；默认 Coda 与本机起头的归本机；同步来的、用外部内核的归远端。
        assert_eq!(
            sides,
            [
                ("cd-4", "remote", "d4.jsonl"),
                ("default", "local", "p0.jsonl"),
                ("cd-1", "local", "p1.jsonl"),
                ("cd-2", "remote", "d2.jsonl"),
                ("cd-3", "remote", "d3.jsonl"),
            ]
        );
        let codexItem = all.iter().find(|s| s["key"] == "cd-3").unwrap();
        assert_eq!(
            (codexItem["kernel"].clone(), codexItem["localFile"].clone()),
            (json!("codex"), json!("p3.jsonl"))
        );
        let local = merge(&localBots, &remoteBots, &homes, false, "local");
        assert!(local.iter().all(|s| s["side"] == "local") && local.len() == 2);
    }

    #[test]
    fn locationOverridesOnlyWhereACopyExists() {
        let localBots = vec![card("p1.jsonl", "cd-1", "1"), card("p2.jsonl", "cd-2", "2")];
        let remoteBots = vec![card("d1.jsonl", "cd-1", "1")];
        let mut homes = home::Homes::default();
        homes.location.insert("cd-1".into(), "remote".into());
        homes.location.insert("cd-2".into(), "remote".into());
        let all = merge(&localBots, &remoteBots, &homes, true, "all");
        let one = all.iter().find(|s| s["key"] == "cd-1").unwrap();
        let two = all.iter().find(|s| s["key"] == "cd-2").unwrap();
        assert_eq!(
            (one["side"].clone(), one["offline"].clone()),
            (json!("remote"), json!(true))
        );
        // 电脑上没有副本时不能改到远端。
        assert_eq!(
            (two["side"].clone(), two["offline"].clone()),
            (json!("local"), json!(false))
        );
    }

    #[test]
    fn cacheIsKeptPerAccountAndComputer() {
        let cache = Cache::default();
        for i in 0..10 {
            cache.storeTail(
                "peerA",
                &format!("f{i}.jsonl"),
                i.to_string(),
                json!({"n": i}),
            );
        }
        // 换账号或换电脑后标识不同，读不到上一方的缓存。
        assert!(cache.tail("peerB", "f9.jsonl").is_none());
        assert_eq!(cache.tail("peerA", "f9.jsonl").unwrap().1, json!({"n": 9}));
        // 只保留最近的若干条。
        assert!(cache.tail("peerA", "f0.jsonl").is_none());
        cache.storeTail("peerA", "f9.jsonl", "new".into(), json!({"n": 99}));
        assert_eq!(cache.tail("peerA", "f9.jsonl").unwrap().0, "new");
        cache.clear();
        assert!(cache.tail("peerA", "f9.jsonl").is_none());
    }

    #[test]
    fn unboundShowsOnlyLocal() {
        let localBots = vec![card("p1.jsonl", "cd-1", "1")];
        let all = merge(&localBots, &[], &home::Homes::default(), false, "remote");
        assert!(all.is_empty());
        let all = merge(&localBots, &[], &home::Homes::default(), false, "all");
        assert_eq!(all[0]["remoteFile"], Value::Null);
    }
}
