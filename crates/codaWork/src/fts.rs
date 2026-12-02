use icu_normalizer::ComposingNormalizer;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

const cjkPattern: &str = r"[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]";

static cjkRegex: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(cjkPattern).expect("static CJK regex"));
static tokenRegex: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"{cjkPattern}+|[a-z0-9_]+")).expect("static token regex")
});

#[derive(Debug, Clone)]
struct ExtractedToken {
    text: String,
    isCjk: bool,
    isSingleCjk: bool,
}

fn extractTokens(raw: &str) -> Vec<ExtractedToken> {
    let normalized = ComposingNormalizer::new_nfkc()
        .normalize(raw)
        .to_lowercase();
    let mut tokens = Vec::new();
    for m in tokenRegex.find_iter(&normalized) {
        let slice = m.as_str();
        if cjkRegex.is_match(slice) {
            let chars: Vec<char> = slice.chars().collect();
            if chars.len() == 1 {
                tokens.push(ExtractedToken {
                    text: chars[0].to_string(),
                    isCjk: true,
                    isSingleCjk: true,
                });
            } else {
                for pair in chars.windows(2) {
                    let mut s = String::with_capacity(8);
                    s.push(pair[0]);
                    s.push(pair[1]);
                    tokens.push(ExtractedToken {
                        text: s,
                        isCjk: true,
                        isSingleCjk: false,
                    });
                }
            }
        } else {
            tokens.push(ExtractedToken {
                text: slice.to_owned(),
                isCjk: false,
                isSingleCjk: false,
            });
        }
    }
    tokens
}

/// 将任意中英文混排文本做 NFKC 归一化 + CJK 二元组 + ASCII 词元分词，供 FTS5 索引列写入。
pub fn tokenizeForFts(text: &str) -> String {
    let tokens = extractTokens(text);
    let mut out = String::with_capacity(text.len());
    for (idx, tok) in tokens.into_iter().enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        out.push_str(&tok.text);
    }
    out
}

/// 将用户检索输入转换为安全的 FTS5 `MATCH` 查询串（自动屏蔽所有 FTS5 特殊符号与保留字）。
/// 支持中英文混排与前缀匹配；无有效词元时返回 `None`。
pub fn buildFtsMatchQuery(raw: &str) -> Option<String> {
    let tokens = extractTokens(raw);
    if tokens.is_empty() {
        return None;
    }
    let mut clauses = Vec::with_capacity(tokens.len().min(32));
    for tok in tokens.into_iter().take(32) {
        let escaped = tok.text.replace('"', "\"\"");
        if tok.isSingleCjk || (!tok.isCjk && tok.text.len() >= 2) {
            clauses.push(format!("\"{escaped}\"*"));
        } else {
            clauses.push(format!("\"{escaped}\""));
        }
    }
    Some(clauses.join(" "))
}

/// 将文档的 `metaJson` 提取为适合全文检索的可读文本。
pub fn extractMetaText(meta: &Value) -> String {
    fn collect(val: &Value, out: &mut Vec<String>) {
        match val {
            Value::String(s) => {
                let t = s.trim();
                if !t.is_empty() {
                    out.push(t.to_owned());
                }
            }
            Value::Number(n) => out.push(n.to_string()),
            Value::Array(items) => {
                for item in items {
                    collect(item, out);
                }
            }
            Value::Object(map) => {
                for (k, v) in map {
                    out.push(k.clone());
                    collect(v, out);
                }
            }
            _ => {}
        }
    }
    let mut parts = Vec::new();
    collect(meta, &mut parts);
    parts.join(" ")
}
