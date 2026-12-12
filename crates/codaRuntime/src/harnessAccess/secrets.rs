//! 外部来源的外传闸门（设计 harnessRemoteToolkitDesign §7「密钥特征扫描」、`T-D8`）：Coda 看不到外部 Agent 读过本机什么，
//! 发往远端的文字（消息、原始输入、斜杠命令、远端命令）按密钥特征扫描，命中即弹外传卡；接管与「本会话都允许」不豁免。
//! 只报命中的特征类别，不回显命中的原文。
#![allow(non_snake_case, non_upper_case_globals)]

use regex::Regex;
use std::sync::LazyLock;

struct Pattern {
    label: &'static str,
    regex: Regex,
}

fn pattern(label: &'static str, source: &str) -> Pattern {
    Pattern { label, regex: Regex::new(source).expect("固定的密钥特征") }
}

static patterns: LazyLock<Vec<Pattern>> = LazyLock::new(|| {
    vec![
        pattern("私钥块", r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY( BLOCK)?-----"),
        pattern("AWS 访问密钥", r"\b(AKIA|ASIA)[0-9A-Z]{16}\b"),
        pattern("GitHub 令牌", r"\b(gh[pousr]_[A-Za-z0-9]{30,}|github_pat_[A-Za-z0-9_]{40,})\b"),
        pattern("GitLab 令牌", r"\bglpat-[A-Za-z0-9_\-]{20,}\b"),
        pattern("Slack 令牌", r"\bxox[abposr]-[A-Za-z0-9\-]{10,}\b"),
        pattern("Google API 密钥", r"\bAIza[0-9A-Za-z_\-]{35}\b"),
        pattern("Stripe 密钥", r"\b(sk|rk)_live_[0-9A-Za-z]{20,}\b"),
        pattern("模型服务 API 密钥", r"\bsk-(ant-|proj-)?[A-Za-z0-9_\-]{32,}\b"),
        pattern("Hugging Face 令牌", r"\bhf_[A-Za-z0-9]{30,}\b"),
        pattern("npm 令牌", r"\bnpm_[A-Za-z0-9]{36}\b"),
        pattern("JWT", r"\beyJ[A-Za-z0-9_\-]{10,}\.eyJ[A-Za-z0-9_\-]{10,}\.[A-Za-z0-9_\-]{10,}"),
        pattern("Coda 授权令牌", r"\bcoda_hrt_[A-Za-z0-9_\-]{20,}"),
        pattern("带凭据的连接串", r"(?i)\b[a-z][a-z0-9+.\-]*://[^\s:/@]+:[^\s/@]{6,}@"),
        pattern(
            "密码或密钥赋值",
            r#"(?i)\b(password|passwd|pwd|secret|api[_\-]?key|access[_\-]?token|auth[_\-]?token|client[_\-]?secret|private[_\-]?key)\b["']?\s*[:=]\s*["']?[^\s"'<>]{8,}"#,
        ),
    ]
});

/// 返回命中的特征类别（去重，按特征表顺序）。
pub(crate) fn secretHits<'t>(texts: impl IntoIterator<Item = &'t str>) -> Vec<String> {
    let texts: Vec<&str> = texts.into_iter().collect();
    patterns
        .iter()
        .filter(|p| texts.iter().any(|t| p.regex.is_match(t)))
        .map(|p| format!("疑似{}", p.label))
        .collect()
}
