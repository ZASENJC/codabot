//! 诊断日志路由（`/api/diagnostics/*`，共 8 条，设计见 `docs/diagnosticLogDesign.md` §8–§9）。
//!
//! 只接受本机来源的应用页面；同账号接力与配对设备由 `guard.rs` 的本机限定清单拦下，
//! Android 未连接电脑时经 `mobileLocalApiAllowlist` 放行（`reveal` 除外）。
#![allow(non_snake_case, non_upper_case_globals)]

use super::{Caller, Fail, Out};
use crate::{dispatch::RequestSource, turn::TurnError};
use axum::{
    http::{HeaderValue, Method, StatusCode, header},
    response::IntoResponse,
};
use coda_core::diagnostics::{self, Level};
use serde_json::{Map, Value, json};

const maxEntries: usize = 100;
const maxMessageChars: usize = 4000;
const recentLimit: usize = 200;
const retentionDays: u32 = 7;
/// 前端汇入每分钟上限：页面刷屏（每帧一条的浏览器提示等）不能挤掉 7 天的历史与后端日志。
const webLinesPerMinute: u32 = 300;

/// （本分钟起点，本分钟已写，本分钟跳过）。
static webBudget: std::sync::Mutex<Option<(std::time::Instant, u32, u32)>> = std::sync::Mutex::new(None);

/// 按每分钟上限放行；进入新的一分钟时补记上一分钟跳过的条数。
fn takeWebBudget() -> bool {
    let mut guard = webBudget.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let (start, used, skipped) = guard.get_or_insert((now, 0, 0));
    if now.duration_since(*start) >= std::time::Duration::from_secs(60) {
        if *skipped > 0 {
            diagnostics::record(Level::Warn, "web", "limit", &format!("前端日志超出每分钟 {webLinesPerMinute} 条上限，跳过 {skipped} 条"));
        }
        (*start, *used, *skipped) = (now, 0, 0);
    }
    if *used >= webLinesPerMinute {
        *skipped += 1;
        return false;
    }
    *used += 1;
    true
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    /// 本机页面批量汇入前端日志。
    Logs,
    /// 反馈弹窗取后端最近的 error / warn。
    Recent,
    Status,
    Export,
    Clear,
    Verbose,
    Reveal,
    /// 取走「上次没有正常退出」的记录（只返回一次）。
    PreviousExit,
}

impl Op {
    pub(super) fn lookup(method: &Method, path: &str) -> Option<Self> {
        let get = matches!(*method, Method::GET | Method::HEAD);
        let post = *method == Method::POST;
        Some(match path {
            "/api/diagnostics/logs" if post => Self::Logs,
            "/api/diagnostics/recent" if get => Self::Recent,
            "/api/diagnostics/status" if get => Self::Status,
            "/api/diagnostics/export" if get => Self::Export,
            "/api/diagnostics/clear" if post => Self::Clear,
            "/api/diagnostics/verbose" if post => Self::Verbose,
            "/api/diagnostics/reveal" if post => Self::Reveal,
            // Route::lookup 传入的路径已转为小写。
            "/api/diagnostics/previousexit" if post => Self::PreviousExit,
            _ => return None,
        })
    }
}

fn unavailable() -> Fail {
    TurnError::new(StatusCode::SERVICE_UNAVAILABLE, "诊断日志不可用").into()
}

fn ioFailure(error: std::io::Error) -> Fail {
    tracing::warn!("诊断日志操作失败：{error}");
    unavailable()
}

/// 前端日志级别 → 文件级别：失败请求算 warn，提示与页面切换算 info。
fn webLevel(level: &str) -> Option<Level> {
    Some(match level {
        "error" => Level::Error,
        "warn" | "request" => Level::Warn,
        "toast" | "route" => Level::Info,
        _ => return None,
    })
}

fn ingest(input: &Map<String, Value>) -> Result<Out, Fail> {
    let Some(entries) = input.get("entries").and_then(Value::as_array) else {
        return Err(TurnError::bad("参数错误").into());
    };
    if entries.len() > maxEntries {
        return Err(TurnError::bad("单次日志条数过多").into());
    }
    for entry in entries {
        let level = entry.get("level").and_then(Value::as_str).unwrap_or_default();
        let (Some(fileLevel), Some(message)) =
            (webLevel(level), entry.get("message").and_then(Value::as_str))
        else {
            continue;
        };
        if !takeWebBudget() {
            continue;
        }
        let message: String = message.chars().take(maxMessageChars).collect();
        diagnostics::record(fileLevel, "web", level, &message);
    }
    Ok(Out::Data(Value::Null))
}

fn exportResponse() -> Result<Out, Fail> {
    let body = diagnostics::export().map_err(ioFailure)?;
    let mut response = (StatusCode::OK, body).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(Out::Raw(response))
}

fn levelName(level: Level) -> &'static str {
    match level {
        Level::Error => "error",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Debug => "debug",
    }
}

pub(super) async fn handle(op: Op, caller: &Caller, input: &Map<String, Value>) -> Result<Out, Fail> {
    if !(matches!(caller.source, RequestSource::Local) && caller.appPage && caller.localClient) {
        return Err(TurnError::forbidden("仅允许本机客户端页面访问诊断日志").into());
    }
    if diagnostics::logsDir().is_none() {
        return Err(unavailable());
    }
    let blocking = |work: fn() -> Result<Out, Fail>| async move {
        tokio::task::spawn_blocking(work)
            .await
            .unwrap_or_else(|_| Err(unavailable()))
    };
    match op {
        Op::Logs => ingest(input),
        Op::Recent => blocking(|| {
            let entries: Vec<Value> = diagnostics::recentProblems(recentLimit)
                .into_iter()
                .map(|entry| {
                    json!({
                        "at": entry.at,
                        "level": levelName(entry.level),
                        "source": entry.source,
                        "target": entry.target,
                        "message": entry.message,
                    })
                })
                .collect();
            Ok(Out::Data(json!({ "entries": entries })))
        })
        .await,
        Op::Status => {
            let status = diagnostics::status().ok_or_else(unavailable)?;
            Ok(Out::Data(json!({
                "bytes": status.bytes,
                "files": status.files,
                "verboseUntil": status.verboseUntil,
                "retentionDays": retentionDays,
                "canReveal": cfg!(not(any(target_os = "android", target_os = "ios"))),
            })))
        }
        Op::Export => blocking(exportResponse).await,
        Op::Clear => blocking(|| {
            diagnostics::clear().map_err(ioFailure)?;
            tracing::info!("已清空诊断日志");
            Ok(Out::Data(Value::Null))
        })
        .await,
        Op::Verbose => {
            let Some(enabled) = input.get("enabled").and_then(Value::as_bool) else {
                return Err(TurnError::bad("参数错误").into());
            };
            let until = diagnostics::setVerbose(enabled).map_err(ioFailure)?;
            Ok(Out::Data(json!({ "verboseUntil": until })))
        }
        Op::Reveal => {
            if cfg!(any(target_os = "android", target_os = "ios")) {
                return Err(TurnError::forbidden("移动端不支持打开日志文件夹").into());
            }
            let dir = diagnostics::logsDir().ok_or_else(unavailable)?;
            super::files::openDirectory(&dir).map_err(ioFailure)?;
            Ok(Out::Data(Value::Null))
        }
        Op::PreviousExit => Ok(Out::Data(json!({
            "previous": diagnostics::takePreviousExit().map(|run| json!({
                "version": run.version,
                "startedAt": run.startedAt,
            })),
        }))),
    }
}
