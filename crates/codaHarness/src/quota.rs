//! Harness 外部账号额度数据模型与解析器（本地 ACP `agy`、远程 `agy` 与远程 Claude Code 共用）。
//!
//! 严格遵守零凭据原则（`C-3`、`harnessTermViewDesign` §1.3）：
//! - `agy` 仅解析官方公开子命令 `agy usage --json` 的标准输出；
//! - Claude Code 仅解析 `claude auth status --json` 的非隐私订阅字段（绝不读取邮箱、组织 ID 或凭据）
//!   以及空闲终端内 `/usage` 面板的屏幕文本。

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

/// 单个时间窗或额度桶（如 5 小时限额、周限额、额外用量）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuotaBucket {
    pub id: String,
    pub name: String,
    /// `"5h"` | `"weekly"` | `"extra"` | `"other"`
    pub window: String,
    /// 剩余比例 `0.0..=1.0`（停用时为 `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remainingFraction: Option<f64>,
    /// 已用百分比 `0.0..=100.0`（停用时为 `None`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usedPercent: Option<f64>,
    /// ISO 8601 重置时间戳（`agy usage --json` 提供）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resetTime: Option<String>,
    /// 人类可读的重置文案（Claude Code `/usage` 面板提供）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resetText: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
}

/// 一组共享额度池的模型分组（如 Gemini Models、Claude and GPT models、Claude 订阅额度）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuotaGroup {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub buckets: Vec<QuotaBucket>,
}

/// 统一账号额度快照（仅驻留内存，不落盘）。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AccountQuota {
    /// `"acp:agy"` | `"tui:agy"` | `"tui:claudeCode"`
    pub source: String,
    /// 订阅或账号档位（如 `Google AI Pro`、`Claude Pro`、`Claude Max`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    /// 非机密认证方式标识（如 `claude.ai`、`apiKey`）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authMethod: Option<String>,
    /// 上游返回的整体说明文案。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 限流、未登录、终端忙碌退回缓存或版本提示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    pub groups: Vec<QuotaGroup>,
    /// 结构化解析为空时的清洗后原文兜底（已脱敏与截断）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rawLines: Vec<String>,
    /// 获取时间戳（Unix 毫秒）。
    pub fetchedAt: i64,
    /// 是否返回内存缓存快照。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cached: bool,
}

/// `claude auth status --json` 中只提取非隐私的登录态与订阅档位（显式丢弃邮箱、组织 ID 与名称）。
#[derive(Clone, Debug, Default)]
pub struct ClaudeAuthMeta {
    pub loggedIn: Option<bool>,
    pub authMethod: Option<String>,
    pub tier: Option<String>,
}

/// 识别 Claude Code `/usage` 面板的当前屏幕状态。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaudeUsageScreenState {
    Closed,
    Loading,
    Ready,
}

pub fn nowMs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn nonEmpty(s: Option<&str>) -> Option<String> {
    let trimmed = s?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn normalizeWindow(raw: &str, name: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "5h" || lower.contains("5-hour") || lower.contains("five hour") || lower.contains("session") {
        return "5h".to_owned();
    }
    if lower == "weekly" || lower == "7d" || lower.contains("week") || lower.contains("7-day") {
        return "weekly".to_owned();
    }
    if lower.contains("extra") || lower.contains("overage") {
        return "extra".to_owned();
    }
    let nameLower = name.to_ascii_lowercase();
    if nameLower.contains("five hour") || nameLower.contains("5-hour") || nameLower.contains("5 hour") || nameLower.contains("session") {
        return "5h".to_owned();
    }
    if nameLower.contains("week") || nameLower.contains("7-day") || nameLower.contains("7 day") {
        return "weekly".to_owned();
    }
    if nameLower.contains("extra") || nameLower.contains("overage") {
        return "extra".to_owned();
    }
    "other".to_owned()
}

/// 尝试从标准输出截取顶层 JSON 对象（容忍登录 shell 偶发前缀噪声）。
fn extractJsonObject(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed)
        && v.is_object()
    {
        return Some(v);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    serde_json::from_str::<Value>(&trimmed[start..=end])
        .ok()
        .filter(Value::is_object)
}

/// 解析官方 `agy usage --json` 输出。
pub fn parseAgyUsageJson(
    stdout: &str,
    source: &str,
    tier: Option<String>,
) -> Result<AccountQuota, String> {
    let root = extractJsonObject(stdout).ok_or_else(|| "agy usage 返回内容不是有效 JSON".to_owned())?;
    let status = root.get("status").and_then(Value::as_str).unwrap_or("");
    let commandData = root.pointer("/command/data");

    let mut groups = Vec::new();
    let mut description = None;

    if let Some(data) = commandData {
        description = nonEmpty(data.get("description").and_then(Value::as_str));
        if let Some(arr) = data.get("groups").and_then(Value::as_array) {
            for (gIdx, item) in arr.iter().enumerate() {
                let Some(obj) = item.as_object() else { continue };
                let groupName = nonEmpty(obj.get("name").and_then(Value::as_str))
                    .unwrap_or_else(|| format!("Group {}", gIdx + 1));
                let groupDesc = nonEmpty(obj.get("description").and_then(Value::as_str));
                let mut buckets = Vec::new();
                if let Some(bArr) = obj.get("buckets").and_then(Value::as_array) {
                    for (bIdx, bItem) in bArr.iter().enumerate() {
                        let Some(bObj) = bItem.as_object() else { continue };
                        let bName = nonEmpty(bObj.get("name").and_then(Value::as_str))
                            .unwrap_or_else(|| format!("Limit {}", bIdx + 1));
                        let bId = nonEmpty(bObj.get("id").and_then(Value::as_str))
                            .unwrap_or_else(|| format!("g{gIdx}-b{bIdx}"));
                        let rawWindow = bObj.get("window").and_then(Value::as_str).unwrap_or("");
                        let window = normalizeWindow(rawWindow, &bName);
                        let disabled = bObj.get("disabled").and_then(Value::as_bool).unwrap_or(false);
                        let rem = bObj
                            .get("remaining_fraction")
                            .or_else(|| bObj.get("remainingFraction"))
                            .and_then(Value::as_f64)
                            .map(|v| v.clamp(0.0, 1.0));
                        let (remainingFraction, usedPercent) = if disabled {
                            (None, None)
                        } else if let Some(r) = rem {
                            (Some(r), Some(((1.0 - r) * 100.0).clamp(0.0, 100.0)))
                        } else {
                            (None, None)
                        };
                        let resetTime = nonEmpty(
                            bObj.get("reset_time")
                                .or_else(|| bObj.get("resetTime"))
                                .and_then(Value::as_str),
                        );
                        let bDesc = nonEmpty(bObj.get("description").and_then(Value::as_str));
                        buckets.push(QuotaBucket {
                            id: bId,
                            name: bName,
                            window,
                            remainingFraction,
                            usedPercent,
                            resetTime,
                            resetText: None,
                            description: bDesc,
                            disabled,
                        });
                    }
                }
                if !buckets.is_empty() {
                    groups.push(QuotaGroup {
                        name: groupName,
                        description: groupDesc,
                        buckets,
                    });
                }
            }
        }
    }

    // 兼容旧格式或仅返回 TSV `response` 字段的情形
    if groups.is_empty()
        && let Some(resp) = root.get("response").and_then(Value::as_str)
    {
        groups = parseAgyUsageTsv(resp);
    }

    if groups.is_empty() && !status.eq_ignore_ascii_case("SUCCESS") && !status.is_empty() {
        let msg = nonEmpty(root.get("error").and_then(Value::as_str))
            .or_else(|| nonEmpty(root.get("message").and_then(Value::as_str)))
            .or_else(|| nonEmpty(root.get("response").and_then(Value::as_str)))
            .unwrap_or_else(|| format!("agy usage 返回失败状态（{status}）"));
        return Err(msg);
    }

    let notice = if groups.is_empty() {
        nonEmpty(root.get("response").and_then(Value::as_str))
            .or_else(|| Some("暂未获取到可用额度分段".to_owned()))
    } else {
        None
    };

    Ok(AccountQuota {
        source: source.to_owned(),
        tier,
        authMethod: None,
        description,
        notice,
        groups,
        rawLines: Vec::new(),
        fetchedAt: nowMs(),
        cached: false,
    })
}

fn parseAgyUsageTsv(text: &str) -> Vec<QuotaGroup> {
    let mut groups: Vec<QuotaGroup> = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() < 3 {
            continue;
        }
        let gName = cols[0].trim();
        let bName = cols[1].trim();
        let rawVal = cols[2].trim();
        let resetTime = cols.get(3).and_then(|s| nonEmpty(Some(s)));
        if gName.is_empty() || bName.is_empty() {
            continue;
        }
        let disabled = rawVal.eq_ignore_ascii_case("disabled");
        let pct = rawVal
            .strip_suffix('%')
            .and_then(|n| n.trim().parse::<f64>().ok())
            .map(|p| (p / 100.0).clamp(0.0, 1.0));
        let (remainingFraction, usedPercent) = if disabled {
            (None, None)
        } else if let Some(r) = pct {
            (Some(r), Some(((1.0 - r) * 100.0).clamp(0.0, 100.0)))
        } else {
            (None, None)
        };
        let bucket = QuotaBucket {
            id: format!("tsv-{idx}"),
            name: bName.to_owned(),
            window: normalizeWindow("", bName),
            remainingFraction,
            usedPercent,
            resetTime,
            resetText: None,
            description: None,
            disabled,
        };
        if let Some(existing) = groups.iter_mut().find(|g| g.name == gName) {
            existing.buckets.push(bucket);
        } else {
            groups.push(QuotaGroup {
                name: gName.to_owned(),
                description: None,
                buckets: vec![bucket],
            });
        }
    }
    groups
}

/// 识别 `agy usage` 失败输出是否属于未登录或旧版本不支持。
pub fn classifyAgyUsageError(stderr: &str, stdout: &str) -> (&'static str, String) {
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    if combined.contains("not signed in")
        || combined.contains("authentication required")
        || combined.contains("not logged in")
        || combined.contains("please log in")
        || combined.contains("agy --login")
        || combined.contains("unauthenticated")
    {
        return ("ACP_AUTH_REQUIRED", "尚未登录官方 Antigravity 账号，请先完成登录".to_owned());
    }
    if combined.contains("unknown command")
        || combined.contains("unknown subcommand")
        || combined.contains("flag provided but not defined")
        || combined.contains("usage of agy:")
    {
        return (
            "AGY_USAGE_UNSUPPORTED",
            "当前 agy 版本不支持 usage 子命令，请升级 Antigravity CLI（1.5.22+）".to_owned(),
        );
    }
    let detail = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('{'))
        .map(|s| clipChars(s, 180));
    let message = match detail {
        Some(text) => format!("读取 Antigravity 额度失败：{text}"),
        None => "读取 Antigravity 额度失败".to_owned(),
    };
    ("ACP_USAGE_FAILED", message)
}

/// 解析 `claude auth status --json`：只读取登录态、认证方式与订阅档位，绝不保留邮箱或组织信息。
pub fn parseClaudeAuthStatus(stdout: &str) -> ClaudeAuthMeta {
    let Some(root) = extractJsonObject(stdout) else {
        return ClaudeAuthMeta::default();
    };
    let loggedIn = root.get("loggedIn").and_then(Value::as_bool);
    let authMethod = nonEmpty(root.get("authMethod").and_then(Value::as_str))
        .map(|s| clipChars(&s, 48));
    let sub = nonEmpty(root.get("subscriptionType").and_then(Value::as_str));
    let plan = nonEmpty(root.get("planTier").and_then(Value::as_str));
    let tier = formatClaudeTier(sub.as_deref(), plan.as_deref(), authMethod.as_deref());
    ClaudeAuthMeta {
        loggedIn,
        authMethod,
        tier,
    }
}

fn formatClaudeTier(sub: Option<&str>, plan: Option<&str>, authMethod: Option<&str>) -> Option<String> {
    let subLower = sub.unwrap_or("").to_ascii_lowercase();
    let planLower = plan.unwrap_or("").to_ascii_lowercase();
    if subLower == "max" || planLower.contains("max") {
        if planLower.contains("20x") {
            return Some("Claude Max 20x".to_owned());
        }
        if planLower.contains("5x") {
            return Some("Claude Max 5x".to_owned());
        }
        return Some("Claude Max".to_owned());
    }
    if subLower == "pro" || planLower.contains("pro") {
        return Some("Claude Pro".to_owned());
    }
    if subLower == "team" || planLower.contains("team") {
        return Some("Claude Team".to_owned());
    }
    if subLower == "enterprise" || planLower.contains("enterprise") {
        return Some("Claude Enterprise".to_owned());
    }
    if subLower == "free" {
        return Some("Claude Free".to_owned());
    }
    if let Some(s) = sub {
        return Some(format!("Claude {}", clipChars(s, 32)));
    }
    if let Some(p) = plan {
        return Some(clipChars(p, 40));
    }
    if authMethod.is_some_and(|m| m.eq_ignore_ascii_case("apikey") || m.eq_ignore_ascii_case("api_key")) {
        return Some("API Key".to_owned());
    }
    None
}

// ---- Claude Code `/usage` 屏幕解析 ----

fn isTabHeaderLine(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if !lower.contains("usage") {
        return false;
    }
    let others = ["status", "config", "stats", "settings"];
    others.iter().filter(|w| lower.contains(**w)).count() >= 1
}

fn isUsageFooterLine(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    lower.contains("esc to close")
        || lower.contains("esc to cancel")
        || (lower.contains("to switch") && lower.contains("esc"))
}

fn isLoadingLine(line: &str) -> bool {
    let trimmed = line
        .trim()
        .trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("loading usage")
        || lower.contains("fetching usage")
        || lower.contains("loading rate limit")
        || lower == "loading..."
        || lower == "loading…"
        || lower == "fetching..."
        || lower == "fetching…"
}

fn isNoticeLine(line: &str) -> bool {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.starts_with('✘') || trimmed.starts_with('✗') || trimmed.starts_with('✕') || trimmed.starts_with('⚠') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("rate limited")
        || lower.contains("failed to load")
        || lower.contains("unable to load")
        || lower.contains("could not load")
        || lower.contains("could not fetch")
        || lower.contains("only available for")
        || lower.contains("usage is not available")
        || lower.contains("usage data unavailable")
        || lower.contains("not available on")
        || lower.contains("not available for")
        || lower.contains("subscription required")
        || lower.contains("sign in to view")
}

fn isSessionStatsHeader(lines: &[&str], idx: usize) -> bool {
    let trimmed = lines[idx].trim();
    if !trimmed.eq_ignore_ascii_case("session") {
        return false;
    }
    lines
        .get(idx + 1..lines.len().min(idx + 4))
        .unwrap_or_default()
        .iter()
        .any(|next| {
            let l = next.to_ascii_lowercase();
            l.contains("estimated cost") || l.contains("total duration") || l.contains("total code changes")
        })
}

fn isDividerLine(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| matches!(c, '─' | '━' | '═' | '▔' | '▁' | '-' | '=' | '·'))
}

fn isBarGlyph(c: char) -> bool {
    matches!(
        c,
        '\u{2500}'..='\u{257F}'
            | '\u{2580}'..='\u{259F}'
            | '\u{2800}'..='\u{28FF}'
            | '\u{1FB00}'..='\u{1FB9F}'
            | '|'
            | '｜'
            | '¦'
            | '‖'
            | '■'
            | '□'
            | '▪'
            | '▫'
            | '▬'
            | '▭'
            | '▮'
            | '▯'
            | '▰'
            | '▱'
            | '●'
            | '○'
            | '◉'
            | '◎'
            | '•'
            | '◦'
            | '·'
            | '∙'
            | '⋅'
            | '◆'
            | '◇'
            | '▲'
            | '△'
            | '▴'
            | '▸'
            | '▼'
            | '▽'
            | '▾'
            | '⬛'
            | '⬜'
    )
}

fn hasLabelText(text: &str) -> bool {
    text.chars().any(char::is_alphanumeric)
}

fn isBarOnlyLine(line: &str) -> bool {
    let trimmed = line.trim();
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| isBarGlyph(c) || c.is_whitespace() || matches!(c, '[' | ']'))
}

fn cleanInlineLabel(raw: &str) -> Option<String> {
    let mut s = raw.trim_matches(|c: char| c.is_whitespace() || isBarGlyph(c));
    // 剥离尾部可能包裹进度条的方括号片段（如 `Current session [████|███]`）
    loop {
        let trimmedEnd = s.trim_end_matches(|c: char| c.is_whitespace() || isBarGlyph(c));
        if let Some(beforeClose) = trimmedEnd.strip_suffix(']')
            && let Some(openIdx) = beforeClose.rfind('[')
            && !hasLabelText(&beforeClose[openIdx + 1..])
        {
            s = beforeClose[..openIdx].trim_matches(|c: char| c.is_whitespace() || isBarGlyph(c));
            continue;
        }
        s = trimmedEnd;
        break;
    }
    hasLabelText(s).then(|| clipChars(&redactEmails(s), 80))
}

fn matchKeywordPrefix<'a>(text: &'a str, keyword: &str) -> Option<&'a str> {
    let head = text.get(..keyword.len())?;
    if !head.eq_ignore_ascii_case(keyword) {
        return None;
    }
    let rest = &text[keyword.len()..];
    if rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(rest)
}

struct ParsedPercentLine<'a> {
    inlineLabel: Option<String>,
    percent: f64,
    isRemaining: bool,
    inlineTail: &'a str,
}

/// 解析一行里的百分比表达：`24% used`、`67% remaining`、`67% left`（可前导进度条字符或标签，尾部可附重置说明）。
fn parsePercentLine(line: &str) -> Option<ParsedPercentLine<'_>> {
    let bytes = line.as_bytes();
    let mut pos = 0;
    while let Some(rel) = line[pos..].find('%') {
        let pctIdx = pos + rel;
        let before = &line[..pctIdx];
        let trimmedBefore = before.trim_end();
        let numStart = trimmedBefore
            .rfind(|c: char| !(c.is_ascii_digit() || c == '.'))
            .map_or(0, |i| i + trimmedBefore[i..].chars().next().map_or(1, char::len_utf8));
        let numStr = &trimmedBefore[numStart..];
        let after = line[pctIdx + 1..].trim_start();
        let matched = matchKeywordPrefix(after, "used")
            .map(|rest| (false, rest))
            .or_else(|| matchKeywordPrefix(after, "left").map(|rest| (true, rest)))
            .or_else(|| matchKeywordPrefix(after, "remaining").map(|rest| (true, rest)));
        if let (Some((isRemaining, rest)), Ok(val)) = (matched, numStr.parse::<f64>())
            && (0.0..=100.0).contains(&val)
        {
            return Some(ParsedPercentLine {
                inlineLabel: cleanInlineLabel(&trimmedBefore[..numStart]),
                percent: val,
                isRemaining,
                inlineTail: rest,
            });
        }
        pos = pctIdx + 1;
        if pos >= bytes.len() {
            break;
        }
    }
    None
}

fn isResetPhrase(lower: &str) -> bool {
    lower.contains("reset") || lower.starts_with("refreshes ") || lower.starts_with("renews ")
}

fn applySubLine(sub: &str, resetText: &mut Option<String>, description: &mut Option<String>) -> bool {
    let mut cleaned = sub
        .trim_start_matches(|c: char| {
            c.is_whitespace() || isBarGlyph(c) || matches!(c, '-' | '–' | '—' | ',' | ';' | ':')
        })
        .trim_end_matches(|c: char| c.is_whitespace() || isBarGlyph(c));
    if let Some(inner) = cleaned.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        cleaned = inner.trim();
    }
    if cleaned.is_empty() {
        return false;
    }
    let lower = cleaned.to_ascii_lowercase();
    if !(isResetPhrase(&lower) || lower.contains("spent") || cleaned.contains('$')) {
        return false;
    }
    if let Some((left, right)) = cleaned.split_once('·') {
        let left = left.trim();
        let right = right.trim();
        let leftLower = left.to_ascii_lowercase();
        let rightLower = right.to_ascii_lowercase();
        if isResetPhrase(&rightLower) {
            if !left.is_empty() {
                *description = Some(redactEmails(left));
            }
            *resetText = Some(redactEmails(right));
        } else if isResetPhrase(&leftLower) {
            *resetText = Some(redactEmails(left));
            if !right.is_empty() {
                *description = Some(redactEmails(right));
            }
        } else {
            *resetText = Some(redactEmails(cleaned));
        }
    } else if isResetPhrase(&lower) {
        *resetText = Some(redactEmails(cleaned));
    } else {
        *description = Some(redactEmails(cleaned));
    }
    true
}

fn isUsageMarker(line: &str) -> bool {
    let trimmed = line.trim_start_matches(|c: char| c.is_whitespace() || isBarGlyph(c));
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("current session")
        || lower.starts_with("current week")
        || lower.starts_with("extra usage")
        || lower.contains("the usage page")
        || lower.contains("loading usage")
        || lower.contains("fetching usage")
        || lower.contains("loading rate limit")
}

/// 就绪判定和额度解析共用同一段正文，排除底部 Session 费用汇总。
fn extractUsageBody(contents: &str) -> Option<Vec<&str>> {
    let lines: Vec<_> = contents.lines().collect();
    let edge = lines
        .iter()
        .rposition(|line| isUsageFooterLine(line) || isTabHeaderLine(line))?;
    let hasFooter = isUsageFooterLine(lines[edge]);
    let mut panel = if hasFooter {
        lines[..edge].rsplit(|line| isUsageFooterLine(line)).next()?
    } else {
        &lines[edge..]
    };
    let lastMarker = panel.iter().rposition(|line| isUsageMarker(line)).unwrap_or(0);
    if let Some(stats) = (lastMarker..panel.len()).find(|&i| isSessionStatsHeader(panel, i)) {
        panel = &panel[..stats];
    }
    // 先跳过底框，再从底部确定正文的上边界。旧对话中也可能出现类似标题的 Usage status。
    let last = panel.iter().rposition(|line| !line.trim().is_empty() && !isDividerLine(line))?;
    let start = panel[..last]
        .iter()
        .rposition(|line| isDividerLine(line))
        .map_or(0, |i| i + 1);
    let section = &panel[start..=last];
    if let Some(title) = section.iter().rposition(|line| isTabHeaderLine(line)) {
        return Some(section[title + 1..].to_vec());
    }
    // 标题与正文之间也可能有横线。只接受紧邻的标题，不跨过其他文字。
    let preceding = panel[..start].iter().rfind(|line| !line.trim().is_empty() && !isDividerLine(line));
    if preceding.is_some_and(|line| isTabHeaderLine(line)) {
        return Some(section.to_vec());
    }
    if !hasFooter {
        return None;
    }
    let marker = section.iter().position(|line| isUsageMarker(line))?;
    Some(section[marker..].to_vec())
}

/// 判断当前屏幕上的 Claude Code `/usage` 面板是否已打开、加载中或已稳定。
/// 先裁掉底部的本地单会话费用区（`Session / Estimated cost`），避免额度接口还在加载时被费用区误判为已就绪。
pub fn inspectClaudeUsageScreen(contents: &str) -> ClaudeUsageScreenState {
    let Some(body) = extractUsageBody(contents) else {
        return ClaudeUsageScreenState::Closed;
    };
    if body
        .iter()
        .any(|line| parsePercentLine(line).is_some() || isNoticeLine(line))
    {
        return ClaudeUsageScreenState::Ready;
    }
    ClaudeUsageScreenState::Loading
}

/// 从已打开并加载完成的 Claude Code `/usage` 屏幕提取结构化账号额度。
pub fn parseClaudeUsageScreen(
    contents: &str,
    tier: Option<String>,
    authMethod: Option<String>,
) -> AccountQuota {
    let body = extractUsageBody(contents).unwrap_or_default();
    let mut noticeParts: Vec<String> = Vec::new();
    let mut buckets: Vec<QuotaBucket> = Vec::new();
    let mut rawLines: Vec<String> = Vec::new();

    let slice = body.as_slice();

    for line in slice {
        let trimmed = line.trim();
        if trimmed.is_empty() || isDividerLine(trimmed) || isLoadingLine(trimmed) {
            continue;
        }
        if isNoticeLine(trimmed) {
            let cleaned = trimmed
                .trim_start_matches(['✘', '✗', '✕', '⚠', ' '])
                .trim();
            if !cleaned.is_empty() && !noticeParts.iter().any(|p| p == cleaned) {
                noticeParts.push(redactEmails(cleaned));
            }
        }
    }

    let mut i = 0;
    while i < slice.len() {
        let line = slice[i];
        if let Some(parsed) = parsePercentLine(line) {
            let label = findBucketLabel(&slice[..i], parsed.inlineLabel)
                .unwrap_or_else(|| format!("额度窗口 {}", buckets.len() + 1));
            let (remainingFraction, usedPercent) = if parsed.isRemaining {
                let rem = (parsed.percent / 100.0).clamp(0.0, 1.0);
                (Some(rem), Some(((1.0 - rem) * 100.0).clamp(0.0, 100.0)))
            } else {
                let used = parsed.percent.clamp(0.0, 100.0);
                (Some((1.0 - used / 100.0).clamp(0.0, 1.0)), Some(used))
            };
            let window = normalizeWindow("", &label);

            let mut resetText: Option<String> = None;
            let mut description: Option<String> = None;
            applySubLine(parsed.inlineTail, &mut resetText, &mut description);
            let mut nextIdx = i + 1;
            while nextIdx < slice.len() && nextIdx <= i + 3 {
                let sub = slice[nextIdx].trim();
                if sub.is_empty() || isDividerLine(sub) || isNoticeLine(sub) || parsePercentLine(sub).is_some() {
                    break;
                }
                if isBarOnlyLine(sub) || !hasLabelText(sub) {
                    nextIdx += 1;
                    continue;
                }
                if applySubLine(sub, &mut resetText, &mut description) {
                    nextIdx += 1;
                } else if let Some(existing) = resetText.as_mut()
                    && sub.starts_with('(')
                    && sub.ends_with(')')
                    && !sub.contains('%')
                {
                    existing.push(' ');
                    existing.push_str(&redactEmails(sub));
                    nextIdx += 1;
                } else {
                    break;
                }
            }

            let id = format!("cc-{window}-{}", buckets.len());
            buckets.push(QuotaBucket {
                id,
                name: label,
                window,
                remainingFraction,
                usedPercent,
                resetTime: None,
                resetText,
                description,
                disabled: false,
            });
            i = nextIdx;
            continue;
        }
        i += 1;
    }

    let notice = (!noticeParts.is_empty()).then(|| noticeParts.join("；"));
    let groups = if buckets.is_empty() {
        Vec::new()
    } else {
        vec![QuotaGroup {
            name: tier.clone().unwrap_or_else(|| "Claude 订阅额度".to_owned()),
            description: None,
            buckets,
        }]
    };

    if groups.is_empty() && notice.is_none() {
        for line in slice {
            let trimmed = line.trim();
            if trimmed.is_empty() || isDividerLine(trimmed) || isBarOnlyLine(trimmed) {
                continue;
            }
            rawLines.push(clipChars(&redactEmails(trimmed), 160));
            if rawLines.len() >= 20 {
                break;
            }
        }
    }

    AccountQuota {
        source: "tui:claudeCode".to_owned(),
        tier,
        authMethod,
        description: None,
        notice,
        groups,
        rawLines,
        fetchedAt: nowMs(),
        cached: false,
    }
}

fn findBucketLabel(lines: &[&str], inlineLabel: Option<String>) -> Option<String> {
    // 百分比同行与独占一行的标签走同一条折行路径，不跨过上一个额度窗口。
    let mut above = lines
        .iter()
        .rev()
        .take(6)
        .filter(|line| hasLabelText(line))
        .map_while(|line| {
            let lower = line.trim().to_ascii_lowercase();
            if isTabHeaderLine(line)
                || isNoticeLine(line)
                || isResetPhrase(&lower)
                || lower.contains("spent")
                || parsePercentLine(line).is_some()
            {
                return None;
            }
            cleanInlineLabel(line)
        });
    let label = inlineLabel.or_else(|| above.next())?;
    if label.ends_with(')')
        && let Some(prev) = above.next()
    {
        // Current week / (all models) 或 Current week (all / models)
        let splitBefore = label.starts_with('(') && prev.eq_ignore_ascii_case("current week");
        let splitInside = !label.contains('(') && prev.contains('(') && !prev.contains(')');
        if splitBefore || splitInside {
            let space = if prev.ends_with('(') { "" } else { " " };
            return Some(clipChars(&format!("{prev}{space}{label}"), 80));
        }
    }
    Some(label)
}

fn redactEmails(text: &str) -> String {
    text.split_whitespace()
        .map(|tok| {
            if let Some(at) = tok.find('@')
                && at > 0
                && tok[at + 1..].contains('.')
            {
                "<account>"
            } else {
                tok
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn clipChars(text: &str, maxChars: usize) -> String {
    let mut iter = text.chars();
    let collected: String = iter.by_ref().take(maxChars).collect();
    if iter.next().is_some() {
        format!("{collected}…")
    } else {
        collected
    }
}
