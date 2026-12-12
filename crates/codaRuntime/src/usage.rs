//! 每日用量账本。模型只提交计量值，路由只读取统计结果。
#![allow(non_snake_case, non_upper_case_globals)]
use chrono::{Datelike, Duration, Local, NaiveDate};
use coda_core::storage::{LockKind, ScopedFiles, WriteMode, WriteQueue};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::LazyLock,
};
use uuid::Uuid;

const fileName: &str = "dailyUsage.json";
// 保留超过完整 53 周（371 天），供账号页近一年 Token 活跃度热力图与每日小票查询。
const keepDays: i64 = 380;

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

pub(crate) fn validDate(date: &str) -> bool {
    datePattern.is_match(date) && NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
}

pub(crate) enum LedgerError {
    Unavailable,
    Invalid,
}

// 读写共用严格解码。只有文件不存在才允许从空账本开始。
fn readLedger(files: &ScopedFiles) -> Result<Ledger, LedgerError> {
    let raw = match files.read(fileName, usize::MAX) {
        Ok(raw) => raw,
        Err(error) if error.code() == "ENOENT" => return Ok(Ledger::default()),
        Err(_) => return Err(LedgerError::Invalid),
    };
    let parsed: Ledger = serde_json::from_slice(&raw).map_err(|_| LedgerError::Invalid)?;
    if parsed.days.iter().any(|(day, entries)| {
        !datePattern.is_match(day) || !entries.values().all(validEntry)
    }) {
        return Err(LedgerError::Invalid);
    }
    Ok(parsed)
}

// 锁覆盖整个读改写。ScopedFiles 使用同一作用域重入，不能在锁内另起一条写队列。
fn withLedger<T>(
    dataDir: &Path,
    kind: LockKind,
    apply: impl FnOnce(&ScopedFiles, Ledger) -> Result<T, LedgerError>,
) -> Result<T, LedgerError> {
    let scope = Uuid::new_v4().to_string();
    let files = ScopedFiles::openUnleasedScoped(dataDir, &scope)
        .map_err(|_| LedgerError::Unavailable)?;
    let key = files.rootKey().joinParts(&[fileName]);
    let _guard = WriteQueue::global()
        .acquireLocal(&[key], kind, matches!(kind, LockKind::Read), Some(&scope), None)
        .map_err(|_| LedgerError::Unavailable)?;
    apply(&files, readLedger(&files)?)
}

fn loadLedgerSync(dataDir: &Path) -> Result<Ledger, LedgerError> {
    withLedger(dataDir, LockKind::Read, |_, ledger| Ok(ledger))
}

// 返回已计价的美元金额和未计价的 Token 数。无可用计价方式时，整次请求未计价。
fn estimateUsd(pricing: Option<&Value>, usage: TokenUsage) -> Option<(f64, f64)> {
    let pricing = pricing?.as_object()?;
    if pricing
        .get("unsupportedReason")
        .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.is_empty()))
    {
        return None;
    }
    // 文本目录允许明确的零价，缺价不能补零，也不能套用其他类别的单价。
    let rate = |value: &Value| value.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let ratio = match pricing.get("groupRatio") {
        Some(value) => rate(value).filter(|n| *n > 0.0)?,
        None => 1.0,
    };
    match pricing.get("quotaType")?.as_i64()? {
        1 => {
            let usd = rate(pricing.get("callPrice")?)? * ratio;
            return usd.is_finite().then_some((usd, 0.0));
        }
        0 => {}
        _ => return None,
    }
    let rates = pricing.get("tokenPrices")?.as_object()?;
    let mut usd = 0.0;
    let mut unpricedTokens = 0.0;
    for (key, tokens) in [
        ("input", usage.input),
        ("output", usage.output),
        ("cacheRead", usage.cacheRead),
        ("cacheWrite", usage.cacheWrite),
    ] {
        let cost = rates
            .get(key)
            .and_then(rate)
            .map(|price| tokens as f64 / 1_000_000.0 * price * ratio);
        if let Some(amount) = cost.filter(|amount| amount.is_finite()) {
            usd += amount;
        } else {
            unpricedTokens += tokens as f64;
        }
    }
    usd.is_finite().then_some((usd, unpricedTokens))
}

/// 记账在后台串行提交，按接收用量的本地日期归档，不阻塞模型回复。
pub(crate) fn recordModelUsage(dataDir: PathBuf, model: UsageModelInfo, usage: TokenUsage) {
    let total =
        usage.input as f64 + usage.output as f64 + usage.cacheRead as f64 + usage.cacheWrite as f64;
    if total == 0.0 {
        return;
    }
    let today = Local::now().date_naive();
    tokio::task::spawn_blocking(move || {
        let day = today.format("%Y-%m-%d").to_string();
        let oldest = (today - Duration::days(keepDays)).format("%Y-%m-%d").to_string();
        let result = withLedger(&dataDir, LockKind::Write, |files, mut ledger| {
            let (usd, unpricedTokens) =
                estimateUsd(model.pricing.as_ref(), usage).unwrap_or((0.0, total));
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
                usd: prev.map_or(0.0, |p| p.usd) + usd,
                unpricedTokens: prev.map_or(0.0, |p| p.unpricedTokens) + unpricedTokens,
            };
            dayMap.insert(model.modelId, next);
            ledger.days.retain(|k, _| k.as_str() >= oldest.as_str());
            let bytes = serde_json::to_vec(&ledger).map_err(|_| LedgerError::Invalid)?;
            files.write(fileName, &bytes, WriteMode::Atomic, None)
                .map_err(|_| LedgerError::Unavailable)
        });
        if result.is_err() {
            tracing::warn!("用量账本写入失败，已保留原有记录");
        }
    });
}

pub(crate) fn readDailyUsageSync(dataDir: &Path, date: &str) -> Result<Value, LedgerError> {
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

pub(crate) fn readActivitySync(dataDir: &Path, daysOpt: Option<i64>) -> Result<Value, LedgerError> {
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
