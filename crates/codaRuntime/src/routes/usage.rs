//! 每日文本模型用量账本（`<data>/dailyUsage.json`）与 `GET /api/usage/{daily,activity}`。
//! 对照 `apps/desktop/server/src/utils/usage/index.ts` 与 `routes/usage/daily.ts`。
#![allow(non_snake_case, non_upper_case_globals)]
use super::{Caller, Control, Fail, Reply, invalidField, strictObject};
use crate::{
    dispatch::RequestSource,
    media::{storage::writeAtomicFile, validation::hasMediaModelPrice},
    turn::TurnError,
};
use axum::http::StatusCode;
use chrono::{Datelike, Duration, Local, NaiveDate};
use coda_core::storage::{LockKind, PathKey, WriteQueue};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::LazyLock,
};

// 保留超过完整 53 周（371 天），供账号页近一年 Token 活跃度热力图与每日小票查询。
const keepDays: i64 = 380;
const maxActivityDays: i64 = 371;

static datePattern: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("static regex"));

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageEntry {
    vendor: String,
    label: String,
    requests: f64,
    input: f64,
    output: f64,
    cacheRead: f64,
    cacheWrite: f64,
    usd: f64,
    unpricedTokens: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    days: BTreeMap<String, BTreeMap<String, UsageEntry>>,
}

#[derive(Clone, Debug)]
pub(crate) struct UsageModelInfo {
    pub modelId: String,
    pub label: String,
    pub vendor: String,
    pub pricing: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TokenUsage {
    pub input: u64,
    pub output: u64,
    pub cacheRead: u64,
    pub cacheWrite: u64,
}

fn ledgerPath(dataDir: &Path) -> PathBuf {
    dataDir.join("dailyUsage.json")
}

fn validEntry(entry: &UsageEntry) -> bool {
    [
        entry.requests,
        entry.input,
        entry.output,
        entry.cacheRead,
        entry.cacheWrite,
        entry.usd,
        entry.unpricedTokens,
    ]
    .iter()
    .all(|v| v.is_finite() && *v >= 0.0)
}

fn loadLedgerSync(dataDir: &Path) -> Result<Ledger, Fail> {
    let path = ledgerPath(dataDir);
    let key = PathKey::resolve(&path).map_err(|_| super::unavailable())?;
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], LockKind::Read, true, None, None)
        .map_err(|_| super::unavailable())?;
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Ledger::default()),
        Err(_) => {
            return Err(
                TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试")
                    .into(),
            );
        }
    };
    let parsed: Ledger = serde_json::from_str(&raw).map_err(|_| {
        TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试")
    })?;
    for (day, entries) in &parsed.days {
        if !datePattern.is_match(day) || entries.values().any(|e| !validEntry(e)) {
            return Err(
                TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, "服务暂时不可用，请稍后再试")
                    .into(),
            );
        }
    }
    Ok(parsed)
}

fn estimateUsd(pricing: Option<&Value>, usage: TokenUsage) -> Option<f64> {
    let pricing = pricing?.as_object()?;
    if pricing
        .get("unsupportedReason")
        .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
    {
        return None;
    }
    if !hasMediaModelPrice(Some(&Value::Object(pricing.clone()))) {
        return None;
    }
    let ratio = pricing
        .get("groupRatio")
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite() && *n > 0.0)
        .unwrap_or(1.0);
    if pricing.get("quotaType").and_then(Value::as_i64) == Some(1) {
        return pricing
            .get("callPrice")
            .and_then(Value::as_f64)
            .filter(|n| n.is_finite())
            .map(|c| c * ratio);
    }
    let rates = pricing.get("tokenPrices")?.as_object()?;
    let inputRate = rates.get("input")?.as_f64()?;
    let outputRate = rates.get("output").and_then(Value::as_f64).unwrap_or(0.0);
    let cacheReadRate = rates
        .get("cacheRead")
        .and_then(Value::as_f64)
        .unwrap_or(inputRate);
    let cacheWriteRate = rates
        .get("cacheWrite")
        .and_then(Value::as_f64)
        .unwrap_or(inputRate);
    let perMillion = (usage.input as f64) * inputRate
        + (usage.output as f64) * outputRate
        + (usage.cacheRead as f64) * cacheReadRate
        + (usage.cacheWrite as f64) * cacheWriteRate;
    Some(perMillion / 1_000_000.0 * ratio)
}

/// 异步记账，失败不影响模型响应（对照 `recordModelUsage`）。
pub(crate) fn recordModelUsage(dataDir: PathBuf, model: UsageModelInfo, usage: TokenUsage) {
    let total = usage.input + usage.output + usage.cacheRead + usage.cacheWrite;
    if total == 0 {
        return;
    }
    tokio::task::spawn_blocking(move || {
        let today = Local::now().date_naive();
        let day = today.format("%Y-%m-%d").to_string();
        let oldest = (today - Duration::days(keepDays))
            .format("%Y-%m-%d")
            .to_string();
        let path = ledgerPath(&dataDir);
        let Ok(key) = PathKey::resolve(&path) else {
            return;
        };
        let Ok(_guard) = WriteQueue::global().acquireLocal(&[key], LockKind::Write, true, None, None)
        else {
            return;
        };
        let mut ledger = match fs::read_to_string(&path) {
            Ok(raw) => match serde_json::from_str::<Ledger>(&raw) {
                Ok(parsed)
                    if parsed
                        .days
                        .iter()
                        .all(|(d, es)| datePattern.is_match(d) && es.values().all(validEntry)) =>
                {
                    parsed
                }
                _ => return,
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ledger::default(),
            Err(_) => return,
        };
        let usd = estimateUsd(model.pricing.as_ref(), usage);
        let dayMap = ledger.days.entry(day).or_default();
        let prev = dayMap.get(&model.modelId);
        let next = UsageEntry {
            vendor: model.vendor,
            label: model.label,
            requests: prev.map_or(0.0, |p| p.requests) + 1.0,
            input: prev.map_or(0.0, |p| p.input) + usage.input as f64,
            output: prev.map_or(0.0, |p| p.output) + usage.output as f64,
            cacheRead: prev.map_or(0.0, |p| p.cacheRead) + usage.cacheRead as f64,
            cacheWrite: prev.map_or(0.0, |p| p.cacheWrite) + usage.cacheWrite as f64,
            usd: prev.map_or(0.0, |p| p.usd) + usd.unwrap_or(0.0),
            unpricedTokens: prev.map_or(0.0, |p| p.unpricedTokens)
                + if usd.is_none() { total as f64 } else { 0.0 },
        };
        dayMap.insert(model.modelId, next);
        ledger.days.retain(|k, _| k.as_str() >= oldest.as_str());
        if let Ok(bytes) = serde_json::to_vec(&ledger) {
            let _ = writeAtomicFile(&path, &bytes, false, 0o600);
        }
    });
}

fn readDailyUsageSync(dataDir: &Path, date: &str) -> Result<Value, Fail> {
    let ledger = loadLedgerSync(dataDir)?;
    let entries = ledger.days.get(date);
    let mut models: Vec<(String, UsageEntry, f64)> = entries
        .into_iter()
        .flatten()
        .map(|(modelId, entry)| {
            let tokens = entry.input + entry.output + entry.cacheRead + entry.cacheWrite;
            (modelId.clone(), entry.clone(), tokens)
        })
        .collect();
    models.sort_by(|a, b| b.2.total_cmp(&a.2));

    let mut vendorOrder: Vec<String> = Vec::new();
    let mut byVendor: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, (_, entry, _)) in models.iter().enumerate() {
        if !byVendor.contains_key(&entry.vendor) {
            vendorOrder.push(entry.vendor.clone());
        }
        byVendor.entry(entry.vendor.clone()).or_default().push(idx);
    }

    let mut vendors: Vec<(f64, Value)> = vendorOrder
        .into_iter()
        .map(|vendor| {
            let idxs = &byVendor[&vendor];
            let tokens: f64 = idxs.iter().map(|&i| models[i].2).sum();
            let usd: f64 = idxs.iter().map(|&i| models[i].1.usd).sum();
            let vendorModels: Vec<Value> = idxs
                .iter()
                .map(|&i| {
                    let (ref modelId, ref entry, t) = models[i];
                    json!({
                        "modelId": modelId,
                        "vendor": entry.vendor,
                        "label": entry.label,
                        "requests": entry.requests,
                        "input": entry.input,
                        "output": entry.output,
                        "cacheRead": entry.cacheRead,
                        "cacheWrite": entry.cacheWrite,
                        "usd": entry.usd,
                        "unpricedTokens": entry.unpricedTokens,
                        "tokens": t,
                    })
                })
                .collect();
            (
                tokens,
                json!({
                    "vendor": vendor,
                    "tokens": tokens,
                    "usd": usd,
                    "models": vendorModels,
                }),
            )
        })
        .collect();
    vendors.sort_by(|a, b| b.0.total_cmp(&a.0));

    let totalRequests: f64 = models.iter().map(|(_, e, _)| e.requests).sum();
    let totalTokens: f64 = models.iter().map(|(_, _, t)| *t).sum();
    let totalUsd: f64 = models.iter().map(|(_, e, _)| e.usd).sum();
    let totalUnpriced: f64 = models.iter().map(|(_, e, _)| e.unpricedTokens).sum();

    Ok(json!({
        "date": date,
        "vendors": vendors.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "totals": {
            "requests": totalRequests,
            "tokens": totalTokens,
            "usd": totalUsd,
            "unpricedTokens": totalUnpriced,
        }
    }))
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
    if !datePattern.is_match(date) || NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err() {
        return Err(invalidField("date"));
    }
    let dataDir = control.data.clone();
    let dateOwned = date.to_owned();
    let result = tokio::task::spawn_blocking(move || readDailyUsageSync(&dataDir, &dateOwned))
        .await
        .map_err(|_| super::unavailable())??;
    Ok((result, "成功"))
}

fn readActivitySync(dataDir: &Path, daysOpt: Option<i64>) -> Result<Value, Fail> {
    let ledger = loadLedgerSync(dataDir)?;
    let today = Local::now().date_naive();
    let start = match daysOpt {
        Some(days) => today - Duration::days(days - 1),
        None => {
            // 默认返回覆盖近 53 周（含本周至今）的完整网格区间，起始日固定为周日。
            let weekdayFromSun = today.weekday().num_days_from_sunday() as i64;
            today - Duration::days(52 * 7 + weekdayFromSun)
        }
    };
    let startStr = start.format("%Y-%m-%d").to_string();
    let endStr = today.format("%Y-%m-%d").to_string();

    let mut days = Vec::new();
    let mut totalTokens = 0.0_f64;
    let mut totalRequests = 0.0_f64;
    let mut activeDays = 0_u64;

    for (day, entries) in ledger.days.range(startStr.clone()..=endStr.clone()) {
        let mut requests = 0.0_f64;
        let mut input = 0.0_f64;
        let mut output = 0.0_f64;
        let mut cacheRead = 0.0_f64;
        let mut cacheWrite = 0.0_f64;
        let mut usd = 0.0_f64;
        let mut unpricedTokens = 0.0_f64;
        for entry in entries.values() {
            requests += entry.requests;
            input += entry.input;
            output += entry.output;
            cacheRead += entry.cacheRead;
            cacheWrite += entry.cacheWrite;
            usd += entry.usd;
            unpricedTokens += entry.unpricedTokens;
        }
        let tokens = input + output + cacheRead + cacheWrite;
        if tokens <= 0.0 && requests <= 0.0 {
            continue;
        }
        totalTokens += tokens;
        totalRequests += requests;
        if tokens > 0.0 {
            activeDays += 1;
        }
        days.push(json!({
            "date": day,
            "tokens": tokens,
            "requests": requests,
            "input": input,
            "output": output,
            "cacheRead": cacheRead,
            "cacheWrite": cacheWrite,
            "usd": usd,
            "unpricedTokens": unpricedTokens,
        }));
    }

    Ok(json!({
        "startDate": startStr,
        "endDate": endStr,
        "totalTokens": totalTokens,
        "totalRequests": totalRequests,
        "activeDays": activeDays,
        "days": days,
    }))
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
        .map_err(|_| super::unavailable())??;
    Ok((result, "成功"))
}
