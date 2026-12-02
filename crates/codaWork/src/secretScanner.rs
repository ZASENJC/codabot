use crate::types::SecretScanFlag;
use regex::Regex;
use std::sync::LazyLock;

struct SecretRule {
    name: &'static str,
    severity: &'static str,
    pattern: Regex,
}

static secretRules: LazyLock<Vec<SecretRule>> = LazyLock::new(|| {
    vec![
        SecretRule {
            name: "pemPrivateKey",
            severity: "high",
            pattern: Regex::new(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----").unwrap(),
        },
        SecretRule {
            name: "anthropicApiKey",
            severity: "high",
            pattern: Regex::new(r"\bsk-ant-[A-Za-z0-9_-]{20,}\b").unwrap(),
        },
        SecretRule {
            name: "openAiApiKey",
            severity: "high",
            pattern: Regex::new(r"\bsk-(?:proj-|svcacct-)?[A-Za-z0-9_-]{20,}\b").unwrap(),
        },
        SecretRule {
            name: "awsAccessKey",
            severity: "high",
            pattern: Regex::new(r"\bAKIA[0-9A-Z]{16}\b").unwrap(),
        },
        SecretRule {
            name: "aliyunAccessKey",
            severity: "high",
            pattern: Regex::new(r"\bLTAI[0-9A-Za-z]{12,20}\b").unwrap(),
        },
        SecretRule {
            name: "googleApiKey",
            severity: "high",
            pattern: Regex::new(r"\bAIza[0-9A-Za-z_-]{35}\b").unwrap(),
        },
        SecretRule {
            name: "githubToken",
            severity: "high",
            pattern: Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{36}\b").unwrap(),
        },
        SecretRule {
            name: "slackToken",
            severity: "high",
            pattern: Regex::new(r"\bxox[baprs]-[0-9A-Za-z-]{10,}\b").unwrap(),
        },
        SecretRule {
            name: "authHeader",
            severity: "high",
            pattern: Regex::new(
                r"(?i)\bAuthorization\s*:\s*(?:Bearer|Basic)\s+[A-Za-z0-9._~+/=-]{8,}",
            )
            .unwrap(),
        },
        SecretRule {
            name: "connectionStringPassword",
            severity: "high",
            pattern: Regex::new(
                r"(?i)\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|rediss|amqp)://[^/\s:@]+:[^/\s@]+@",
            )
            .unwrap(),
        },
        SecretRule {
            name: "jwtToken",
            severity: "medium",
            pattern: Regex::new(
                r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b",
            )
            .unwrap(),
        },
    ]
});

fn maskMatch(matched: &str, rule: &str) -> String {
    if rule == "pemPrivateKey" {
        return "-----BEGIN [REDACTED] PRIVATE KEY-----".to_owned();
    }
    if rule == "connectionStringPassword"
        && let Some((schemeAndUser, _)) = matched.rsplit_once(':')
    {
        return format!("{schemeAndUser}:***@");
    }
    if rule == "authHeader" {
        if let Some((prefix, _)) = matched.split_once(':') {
            return format!("{prefix}: [REDACTED]");
        }
        return "Authorization: [REDACTED]".to_owned();
    }
    let chars: Vec<char> = matched.chars().collect();
    if chars.len() <= 10 {
        return "[REDACTED]".to_owned();
    }
    let head: String = chars.iter().take(6).collect();
    let tail: String = chars.iter().skip(chars.len() - 2).collect();
    format!("{head}***{tail}")
}

fn buildMaskedSnippet(lineText: &str, start: usize, end: usize, rule: &str) -> String {
    let masked = maskMatch(&lineText[start..end], rule);
    let prefixRaw = &lineText[..start];
    let suffixRaw = &lineText[end..];
    let prefix: String = prefixRaw
        .chars()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let suffix: String = suffixRaw.chars().take(16).collect();
    format!("{prefix}{masked}{suffix}").trim().to_owned()
}

/// 确定性脱敏规则扫描器：识别私钥、云厂商 AK、模型/平台 Token、JWT、Authorization 头及含密连接串。
/// 所有命中摘要均已做掩码脱敏，绝不回传完整敏感值。
pub fn scanSecrets(text: &str) -> Vec<SecretScanFlag> {
    let mut flags = Vec::new();
    for (idx, lineText) in text.lines().enumerate() {
        let lineNumber = idx + 1;
        let mut coveredRanges: Vec<(usize, usize)> = Vec::new();
        for rule in secretRules.iter() {
            for m in rule.pattern.find_iter(lineText) {
                let start = m.start();
                let end = m.end();
                if coveredRanges
                    .iter()
                    .any(|&(cs, ce)| start >= cs && end <= ce)
                {
                    continue;
                }
                coveredRanges.push((start, end));
                flags.push(SecretScanFlag {
                    line: lineNumber,
                    rule: rule.name.to_owned(),
                    severity: rule.severity.to_owned(),
                    snippet: buildMaskedSnippet(lineText, start, end, rule.name),
                });
            }
        }
    }
    flags
}

pub fn hasHighSeveritySecretFlags(flags: &[SecretScanFlag]) -> bool {
    flags.iter().any(|f| f.severity == "high")
}
