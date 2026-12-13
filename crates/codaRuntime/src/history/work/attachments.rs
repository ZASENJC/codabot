use super::{jsTrim, text, utf16Length};
use serde_json::Value;

fn bounded(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| (1..=max).contains(&utf16Length(s)))
}
fn keys(v: &Value, allowed: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|map| map.keys().all(|k| allowed.contains(&k.as_str())))
}
fn mimeToken(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.+-".contains(&c))
}

// 与 contracts/documentFormats.ts 中的显示用 MIME 归一化保持一致。
fn knownMime(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docm" => "application/vnd.ms-word.document.macroenabled.12",
        "dotx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.template",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsm" => "application/vnd.ms-excel.sheet.macroenabled.12",
        "xlsb" => "application/vnd.ms-excel.sheet.binary.macroenabled.12",
        "xltx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.template",
        "ppt" | "pps" | "pot" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptm" => "application/vnd.ms-powerpoint.presentation.macroenabled.12",
        "ppsx" => "application/vnd.openxmlformats-officedocument.presentationml.slideshow",
        "ppsm" => "application/vnd.ms-powerpoint.slideshow.macroenabled.12",
        "potx" => "application/vnd.openxmlformats-officedocument.presentationml.template",
        "odt" => "application/vnd.oasis.opendocument.text",
        "ods" => "application/vnd.oasis.opendocument.spreadsheet",
        "odp" => "application/vnd.oasis.opendocument.presentation",
        "rtf" => "application/rtf",
        "epub" => "application/epub+zip",
        "csv" => "text/csv",
        "pdf" => "application/pdf",
        "txt" | "text" => "text/plain",
        "log" => "text/x-log",
        "html" | "htm" => "text/html",
        "xhtml" => "application/xhtml+xml",
        "md" | "markdown" => "text/markdown",
        "mdx" => "text/mdx",
        "rst" => "text/x-rst",
        "adoc" => "text/asciidoc",
        "json" | "ipynb" => "application/json",
        "jsonc" => "application/jsonc",
        "json5" => "application/json5",
        "jsonl" | "ndjson" => "application/x-ndjson",
        "xml" | "xsd" => "application/xml",
        "xsl" | "xslt" => "application/xslt+xml",
        "yaml" | "yml" => "application/yaml",
        "toml" => "application/toml",
        "ini" => "text/x-ini",
        "cfg" | "conf" | "env" => "text/x-config",
        "properties" => "text/x-properties",
        "js" | "mjs" | "cjs" => "text/javascript",
        "jsx" => "text/jsx",
        "ts" | "mts" | "cts" => "text/typescript",
        "tsx" => "text/tsx",
        "vue" => "text/x-vue",
        "svelte" => "text/x-svelte",
        "astro" => "text/x-astro",
        "css" => "text/css",
        "scss" => "text/x-scss",
        "sass" => "text/x-sass",
        "less" => "text/x-less",
        "py" | "pyw" => "text/x-python",
        "java" => "text/x-java",
        "kt" | "kts" => "text/x-kotlin",
        "cs" => "text/x-csharp",
        "c" | "h" => "text/x-c",
        "cpp" | "cxx" | "cc" | "hpp" => "text/x-c++",
        "go" => "text/x-go",
        "rs" => "text/x-rust",
        "rb" => "text/x-ruby",
        "php" => "text/x-php",
        "swift" => "text/x-swift",
        "m" => "text/x-objectivec",
        "mm" => "text/x-objectivec++",
        "sh" | "bash" | "zsh" | "fish" => "text/x-shellscript",
        "ps1" | "psm1" => "text/x-powershell",
        "bat" | "cmd" => "text/x-bat",
        "sql" => "application/sql",
        "graphql" | "gql" => "application/graphql",
        "proto" => "text/x-protobuf",
        "lua" => "text/x-lua",
        "r" => "text/x-r",
        "dart" => "text/x-dart",
        "tex" => "text/x-tex",
        "bib" => "text/x-bibtex",
        "srt" => "application/x-subrip",
        "vtt" => "text/vtt",
        "tsv" => "text/tab-separated-values",
        "diff" | "patch" => "text/x-diff",
        _ => return None,
    })
}
const docs: &[&str] = &[
    "doc", "docx", "docm", "xls", "xlsx", "xlsm", "xlsb", "ppt", "pptx", "pptm", "ppsx", "ppsm",
    "odt", "ods", "odp", "rtf", "epub", "csv", "pdf",
];
fn readable(path: &str, mime: &str) -> Option<String> {
    let name = path.rsplit(['\\', '/']).next()?.to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "readme" | "license" | "licence" | "notice" | "changelog" | "authors" | "copying"
    ) {
        return Some("text/plain".into());
    }
    if matches!(
        name.as_str(),
        "dockerfile"
            | "makefile"
            | "gemfile"
            | ".gitignore"
            | ".gitattributes"
            | ".editorconfig"
            | ".npmrc"
            | ".env"
    ) || name.strip_prefix(".env.").is_some_and(|s| !s.is_empty())
    {
        return Some("text/x-config".into());
    }
    if let Some(value) = name.rsplit_once('.').and_then(|(_, e)| knownMime(e)) {
        return Some(value.into());
    }
    let raw = jsTrim(mime.split(';').next()?).to_ascii_lowercase();
    let normalized = match raw.as_str() {
        "text/rtf" => "application/rtf",
        "application/csv" => "text/csv",
        "application/javascript" | "application/x-javascript" => "text/javascript",
        "application/typescript" | "application/x-typescript" => "text/typescript",
        "application/python" | "application/x-python" => "text/x-python",
        "application/sh"
        | "application/x-sh"
        | "application/shellscript"
        | "application/x-shellscript" => "text/x-shellscript",
        "application/php" | "application/x-php" | "application/x-httpd-php" => "text/x-php",
        "text/xml" => "application/xml",
        "text/yaml" | "text/x-yaml" | "application/x-yaml" => "application/yaml",
        other => other,
    };
    if docs.iter().any(|e| knownMime(e) == Some(normalized))
        || normalized.strip_prefix("text/").is_some_and(mimeToken)
        || normalized.strip_prefix("application/").is_some_and(|sub| {
            sub.rsplit_once('+').is_some_and(|(prefix, end)| {
                !prefix.is_empty()
                    && prefix
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                    && matches!(end, "json" | "xml")
            }) || matches!(
                sub.strip_prefix("x-").unwrap_or(sub),
                "json"
                    | "jsonc"
                    | "json5"
                    | "ndjson"
                    | "xml"
                    | "yaml"
                    | "toml"
                    | "javascript"
                    | "typescript"
                    | "sql"
                    | "graphql"
                    | "sh"
                    | "shellscript"
                    | "python"
                    | "php"
                    | "subrip"
            )
        })
    {
        return Some(normalized.into());
    }
    let (kind, sub) = mime.split_once('/')?;
    (matches!(kind, "image" | "audio" | "video")
        && !sub.is_empty()
        && sub
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)))
    .then(|| mime.to_owned())
}

fn boundedValue(v: &Value) -> bool {
    let mut pending = vec![(v, 0)];
    let mut visited = 0;
    let mut size = 0;
    while let Some((item, depth)) = pending.pop() {
        visited += 1;
        if depth > 32 || visited > 10000 {
            return false;
        }
        match item {
            Value::String(s) => size += utf16Length(s),
            Value::Array(items) => {
                if pending.len() + items.len() > 10000 {
                    return false;
                }
                size += (0..items.len()).map(|i| i.to_string().len()).sum::<usize>();
                pending.extend(items.iter().map(|v| (v, depth + 1)));
            }
            Value::Object(fields) => {
                if pending.len() + fields.len() > 10000 {
                    return false;
                }
                for (k, v) in fields {
                    size += utf16Length(k);
                    pending.push((v, depth + 1));
                }
            }
            _ => (),
        }
        if size > 100000 {
            return false;
        }
    }
    utf16Length(&v.to_string()) <= 100000
}
fn validMention(m: &Value) -> bool {
    let id = text(m, "id");
    if !keys(m, &["id", "label", "source", "dataType", "value"])
        || !bounded(&m["label"], 500)
        || !bounded(&m["dataType"], 64)
        || m.get("value").is_none()
        || !boundedValue(&m["value"])
    {
        return false;
    }
    let uuid = uuid::Uuid::parse_str(id).ok();
    if !uuid.is_some_and(|v| {
        v.hyphenated().to_string().eq_ignore_ascii_case(id)
            && (v.is_nil()
                || v.as_bytes() == &[255; 16]
                || (1..=8).contains(&(v.as_bytes()[6] >> 4)) && v.as_bytes()[8] >> 6 == 2)
    }) {
        return false;
    }
    let s = &m["source"];
    let sourceValid = match text(s, "kind") {
        // 全局素材库已于 2026-12-08 移除，新消息不再产生这种来源；只为旧会话记录照常读出。
        "asset" => keys(s, &["kind", "path"]) && bounded(&s["path"], 4096),
        "canvas" => {
            keys(
                s,
                &[
                    "kind",
                    "canvasId",
                    "canvasName",
                    "nodeId",
                    "nodeName",
                    "outputId",
                    "outputName",
                ],
            ) && [
                ("canvasId", 4096),
                ("canvasName", 255),
                ("nodeId", 256),
                ("nodeName", 255),
                ("outputId", 256),
                ("outputName", 255),
            ]
            .iter()
            .all(|(k, n)| bounded(&s[k], *n))
        }
        _ => false,
    };
    let v = &m["value"];
    sourceValid
        && match text(m, "dataType") {
            kind @ ("IMAGE" | "MASK" | "VIDEO" | "AUDIO" | "FILE") => {
                keys(v, &["url", "mimeType"])
                    && bounded(&v["url"], 4096)
                    && bounded(&v["mimeType"], 128)
                    && text(v, "mimeType").split_once('/').is_some_and(|(k, sub)| {
                        mimeToken(k)
                            && mimeToken(sub)
                            && (kind == "FILE"
                                || k == if kind == "MASK" {
                                    "image".into()
                                } else {
                                    kind.to_ascii_lowercase()
                                })
                    })
            }
            "STRING" => v.is_string(),
            "INT" => v
                .as_f64()
                .is_some_and(|n| n.fract() == 0. && n.abs() <= 9_007_199_254_740_991.),
            "FLOAT" => v.is_number(),
            "BOOLEAN" => v.is_boolean(),
            _ => true,
        }
}
pub(super) fn mentions(v: &Value) -> Option<&[Value]> {
    let values = v.as_array()?;
    (values.len() <= 20
        && values.iter().all(validMention)
        && values
            .iter()
            .map(|m| utf16Length(&m.to_string()))
            .sum::<usize>()
            <= 500000)
        .then_some(values)
}

pub(super) fn userData(v: &Value) -> Option<Value> {
    v["messageId"].as_str()?;
    v["content"].as_str()?;
    if v.get("mentions").is_some_and(|m| mentions(m).is_none()) {
        return None;
    }
    let values = v["attachments"].as_array()?;
    if values.len() > 20 {
        return None;
    }
    let mut result = v.clone();
    for (index, a) in values.iter().enumerate() {
        if !keys(a, &["name", "path", "mimeType"])
            || !bounded(&a["name"], 255)
            || !bounded(&a["path"], 4096)
            || !bounded(&a["mimeType"], 128)
        {
            return None;
        }
        result["attachments"][index]["mimeType"] =
            Value::String(readable(text(a, "path"), text(a, "mimeType"))?);
    }
    Some(result)
}
