//! 本机主人用量查询的准入、参数与错误映射。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Caller, Control, Fail, Reply, invalidField, strictObject};
use crate::{
    request::RequestSource,
    turn::TurnError,
    usage::{LedgerError, readActivitySync, readDailyUsageSync, validDate},
};
use axum::http::StatusCode;
use serde_json::{Map, Value};

const maxActivityDays: i64 = 371;

fn ledgerFailure(error: LedgerError) -> Fail {
    match error {
        LedgerError::Unavailable => super::unavailable(),
        LedgerError::Invalid => TurnError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "服务暂时不可用，请稍后再试",
        ).into(),
    }
}

/// `GET /api/usage/daily?date=YYYY-MM-DD`。只允许电脑本机主人查看。
pub(super) async fn handleDaily(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    if !matches!(caller.source, RequestSource::Local) || !caller.localOwner {
        return Err(TurnError::forbidden("请在桌面端或服务器本机查看模型用量").into());
    }
    let Some(date) = input.get("date").and_then(Value::as_str) else {
        return Err(invalidField("date"));
    };
    if !validDate(date) {
        return Err(invalidField("date"));
    }
    let dataDir = control.data.clone();
    let dateOwned = date.to_owned();
    let result = tokio::task::spawn_blocking(move || readDailyUsageSync(&dataDir, &dateOwned))
        .await
        .map_err(|_| super::unavailable())?
        .map_err(ledgerFailure)?;
    Ok((result, "成功"))
}

/// `GET /api/usage/activity[?days=N]`。只允许本机主人查看近一年每日 Token 活跃度汇总。
pub(super) async fn handleActivity(
    control: &Control,
    caller: &Caller,
    input: &Map<String, Value>,
) -> Reply {
    if !matches!(caller.source, RequestSource::Local) || !caller.localOwner {
        return Err(TurnError::forbidden("请在桌面端或服务器本机查看模型用量").into());
    }
    strictObject(input, &["days"])?;
    let daysOpt = match input.get("days") {
        None => None,
        Some(Value::String(raw)) => Some(
            raw.parse::<i64>()
                .ok()
                .filter(|n| (1..=maxActivityDays).contains(n))
                .ok_or_else(|| invalidField("days"))?,
        ),
        Some(Value::Number(n)) => Some(
            n.as_i64()
                .filter(|n| (1..=maxActivityDays).contains(n))
                .ok_or_else(|| invalidField("days"))?,
        ),
        Some(_) => return Err(invalidField("days")),
    };
    let dataDir = control.data.clone();
    let result = tokio::task::spawn_blocking(move || readActivitySync(&dataDir, daysOpt))
        .await
        .map_err(|_| super::unavailable())?
        .map_err(ledgerFailure)?;
    Ok((result, "成功"))
}
