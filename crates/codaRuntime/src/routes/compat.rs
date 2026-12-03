//! 上游模型目录的类型与名称推断，对应 TS `resolveUpstreamCompatModel`（只取 type 与 label）、
//! `parseUpstreamReasoningLevels`、`parseUpstreamSupportedProtocols` 与 `isEmbeddingModelId`。
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub struct Inferred {
    pub kind: &'static str,
    pub label: String,
}

const imageWords: &[&str] = &[
    "image",
    "imagine",
    "banana",
    "dall",
    "flux",
    "ideogram",
    "recraft",
    "midjourney",
    "seedream",
    "imagen",
    "stable-diffusion",
];
const speechWords: &[&str] = &["tts", "speech", "audio", "whisper", "voice"];
const videoWords: &[&str] = &[
    "seedance",
    "hailuo",
    "minimax-h3",
    "video",
    "sora",
    "kling",
    "veo",
    "wan",
    "runway",
    "pika",
];
// ACT: 下面两张表抄自 packages/providers/src/compat（endpoints.ts 的通用预设与 videoChannels 登记）。
// 抄录时间点之后新增的视频渠道模型需同步补到这里；以后由 SSO 的能力登记接管时删除。
const videoLabels: &[(&str, &str)] = &[
    ("MiniMax-H3-768P", "MiniMax-H3-768P"),
    ("MiniMax-H3-2K", "MiniMax-H3-2K"),
    ("MiniMax-H3", "MiniMax-H3"),
    ("seedance-2-0-pro-fast", "Seedance 2.0 Pro Fast"),
    ("minimax-hailuo-video", "海螺 Hailuo 视频"),
    ("veo-3.1-lite-aitreez", "Veo 3.1 Lite"),
    ("veo-3.1-fast-aitreez", "Veo 3.1 Fast"),
    ("veo-3.1-quality-aitreez", "Veo 3.1 Quality"),
    ("veo-3.1-lite-r2v-aitreez", "Veo 3.1 Lite 参考生视频"),
    ("veo-3.1-fast-r2v-aitreez", "Veo 3.1 Fast 参考生视频"),
    ("omni-1.1-flash-aitreez", "Omni 1.1 Flash"),
    ("seedance-cn-2.0-aitreez", "Seedance 2.0 国内"),
    ("seedance-cn-2.0-fast-aitreez", "Seedance 2.0 Fast 国内"),
    ("seedance-cn-2.0-mini-aitreez", "Seedance 2.0 Mini 国内"),
    ("seedance-cn-2.5-aitreez", "Seedance 2.5 国内"),
    ("seedance-intl-2.0-aitreez", "Seedance 2.0 国际"),
    ("seedance-intl-2.0-fast-aitreez", "Seedance 2.0 Fast 国际"),
    ("seedance-intl-2.0-mini-aitreez", "Seedance 2.0 Mini 国际"),
    ("seedance-intl-2.5-aitreez", "Seedance 2.5 国际"),
    ("minimax-h3-768p-aitreez", "MiniMax H3 768P"),
    ("seedance-cn-2.0-03-aitreez", "Seedance 2.0 国内 03"),
    (
        "seedance-cn-2.0-fast-03-aitreez",
        "Seedance 2.0 Fast 国内 03",
    ),
    (
        "seedance-cn-2.0-fast-gw-03-aitreez",
        "Seedance 2.0 Fast GW 国内 03",
    ),
    ("seedance-cn-2.0-gw-03-aitreez", "Seedance 2.0 GW 国内 03"),
    (
        "seedance-cn-2.0-mini-03-aitreez",
        "Seedance 2.0 Mini 国内 03",
    ),
    ("seedance-cn-2.5-03-aitreez", "Seedance 2.5 国内 03"),
    ("seedance-cn-2.5-gw-03-aitreez", "Seedance 2.5 GW 国内 03"),
    ("seedance-cn-2.5-pro-03-aitreez", "Seedance 2.5 Pro 国内 03"),
    ("minimax-h3-768p-03-aitreez", "MiniMax H3 768P 03"),
    ("minimax-h3-2k-03-aitreez", "MiniMax H3 2K 03"),
    ("minimax-h3-req-03-aitreez", "MiniMax H3 按次 03"),
    ("wan-3.0-pro-03-aitreez", "Wan 3.0 Pro 03"),
];
const audioLabels: &[(&str, &str)] = &[
    ("music-v6-generate", "Suno V6"),
    ("music-v6mini-generate", "Suno V6 Mini"),
    ("music-v6wild-generate", "Suno V6 Wild"),
    ("music-v6-generate-3", "Suno V6 (SunoAPI)"),
    ("music-music3", "MiniMax Music 3"),
    ("music-music3-generate", "MiniMax Music 3 (歌曲)"),
    ("music-music3-instrumental", "MiniMax Music 3 (纯音乐)"),
    ("music-minimax", "MiniMax Music"),
    ("music-minimax-generate", "MiniMax Music (歌曲)"),
    ("music-minimax-instrumental", "MiniMax Music (纯音乐)"),
    ("music-lyria3pro-generate", "Lyria 3 Pro"),
    ("music-lyria3pro-generate-2", "Lyria 3 Pro"),
    ("music-lyria35-generate", "Lyria 3.5"),
    ("music-lyria35-generate-2", "Lyria 3.5"),
];

fn lookup(table: &[(&str, &str)], id: &str) -> Option<String> {
    table
        .iter()
        .find(|(k, _)| *k == id)
        .map(|(_, v)| (*v).to_owned())
}

fn any(lower: &str, words: &[&str]) -> bool {
    words.iter().any(|w| lower.contains(w))
}

/// 分组、厂商等元数据在供应商路径里不存在，只按模型 ID 判断。
pub fn resolve(modelId: &str) -> Inferred {
    let id = modelId.trim();
    let lower = id.to_lowercase();
    let make = |kind: &'static str, label: String| Inferred { kind, label };
    if let Some(label) = lookup(videoLabels, id) {
        return make("video", label);
    }
    if lower.contains("seed-audio") || lower.contains("seedaudio") {
        let label = if id == "seed-audio-1.0" {
            "Seed Audio 1.0"
        } else {
            id
        };
        return make("audio", label.to_owned());
    }
    if lower.starts_with("music-") || any(&lower, &["suno", "chirp", "lyria"]) {
        return make(
            "audio",
            lookup(audioLabels, id).unwrap_or_else(|| id.to_owned()),
        );
    }
    if any(&lower, speechWords) {
        return make("audio", id.to_owned());
    }
    if any(&lower, videoWords) {
        return make("video", id.to_owned());
    }
    if any(&lower, imageWords) {
        return make("image", id.to_owned());
    }
    make("text", id.to_owned())
}

static embedding: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"embed|(^|[/_-])(bge|gte|e5)-").unwrap());

pub fn isEmbedding(modelId: &str) -> bool {
    let id = modelId.trim().to_lowercase();
    !id.contains("rerank") && (embedding.is_match(&id) || id.starts_with("voyage-"))
}

const levelNames: &[&str] = &[
    "off", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn levelList(value: Option<&Value>) -> Option<Vec<Option<String>>> {
    let list = value?.as_array()?;
    Some(
        list.iter()
            .map(|item| match item {
                Value::String(s) => Some(s.clone()),
                Value::Object(o) => ["effort", "level", "id"]
                    .iter()
                    .find_map(|k| o.get(*k).filter(|v| !v.is_null()))
                    .and_then(|v| v.as_str().map(str::to_owned)),
                _ => None,
            })
            .collect(),
    )
}

const maxContextWindowLimit: u64 = 10_485_760;
const maxOutputTokensLimit: u64 = 1_048_576;

fn positiveBoundedInt(value: Option<&Value>, max: u64) -> Option<u64> {
    let n = match value? {
        Value::Number(num) => num.as_u64().or_else(|| {
            let f = num.as_f64()?;
            (f.is_finite() && f >= 1.0 && f.fract() == 0.0).then_some(f as u64)
        }),
        Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }?;
    (1..=max).contains(&n).then_some(n)
}

fn findBoundedInt(item: &serde_json::Map<String, Value>, keys: &[&str], max: u64) -> Option<u64> {
    keys.iter()
        .find_map(|key| positiveBoundedInt(item.get(*key), max))
}

pub fn contextWindow(entry: &Value) -> Option<u64> {
    let item = entry.as_object()?;
    const topKeys: &[&str] = &[
        "contextWindow",
        "context_window",
        "context_length",
        "contextLength",
        "max_context_length",
        "max_context_tokens",
        "max_input_tokens",
        "input_token_limit",
        "inputTokenLimit",
        "max_model_len",
        "maxModelLen",
    ];
    if let Some(n) = findBoundedInt(item, topKeys, maxContextWindowLimit) {
        return Some(n);
    }
    for (nested, keys) in [
        ("top_provider", &["context_length", "context_window"][..]),
        ("limits", &["context", "context_length", "context_window", "max_input_tokens"][..]),
        ("limit", &["context", "context_length", "context_window", "max_input_tokens"][..]),
        ("capabilities", &["context_window", "context_length", "contextWindow"][..]),
    ] {
        if let Some(obj) = item.get(nested).and_then(Value::as_object)
            && let Some(n) = findBoundedInt(obj, keys, maxContextWindowLimit)
        {
            return Some(n);
        }
    }
    None
}

pub fn maxOutputTokens(entry: &Value) -> Option<u64> {
    let item = entry.as_object()?;
    const topKeys: &[&str] = &[
        "maxOutputTokens",
        "max_output_tokens",
        "max_completion_tokens",
        "maxCompletionTokens",
        "output_token_limit",
        "outputTokenLimit",
        "max_tokens",
    ];
    if let Some(n) = findBoundedInt(item, topKeys, maxOutputTokensLimit) {
        return Some(n);
    }
    for (nested, keys) in [
        ("top_provider", &["max_completion_tokens", "max_output_tokens"][..]),
        ("limits", &["output", "max_output_tokens", "max_completion_tokens"][..]),
        ("limit", &["output", "max_output_tokens", "max_completion_tokens"][..]),
        ("capabilities", &["max_output_tokens", "maxOutputTokens"][..]),
    ] {
        if let Some(obj) = item.get(nested).and_then(Value::as_object)
            && let Some(n) = findBoundedInt(obj, keys, maxOutputTokensLimit)
        {
            return Some(n);
        }
    }
    None
}

pub fn reasoningLevels(entry: &Value) -> Option<Vec<&'static str>> {
    let item = entry.as_object()?;
    const keys: &[&str] = &[
        "reasoning_levels",
        "reasoningLevels",
        "supported_reasoning_levels",
        "supported_reasoning_efforts",
        "reasoning_efforts",
        "thinking_levels",
    ];
    let raw = keys
        .iter()
        .filter_map(|k| levelList(item.get(*k)))
        .find(|list| !list.is_empty())
        .or_else(|| {
            ["capabilities", "thinking", "reasoning"]
                .iter()
                .filter_map(|nested| item.get(*nested).and_then(Value::as_object))
                .find_map(|obj| {
                    keys.iter()
                        .chain(["levels", "efforts"].iter())
                        .filter_map(|k| levelList(obj.get(*k)))
                        .find(|list| !list.is_empty())
                })
        });
    if let Some(raw) = raw {
        let known: Vec<String> = raw
            .into_iter()
            .flatten()
            .map(|v| {
                let name = v.trim().to_lowercase();
                match name.as_str() {
                    "none" | "disabled" => "off".to_owned(),
                    "extra-high" | "extra_high" | "x-high" => "xhigh".to_owned(),
                    _ => name,
                }
            })
            .collect();
        let levels: Vec<&'static str> = levelNames
            .iter()
            .copied()
            .filter(|l| known.iter().any(|k| k == l))
            .collect();
        if !levels.is_empty() {
            return Some(levels);
        }
    }
    (item.get("reasoning") == Some(&Value::Bool(false))).then(|| vec!["off"])
}

pub fn supportedProtocols(entry: &Value) -> Option<Vec<&'static str>> {
    let item = entry.as_object()?;
    let rawList = [
        "supported_endpoint_types",
        "supportedEndpointTypes",
        "supported_endpoints",
        "endpoints",
    ]
    .iter()
    .find_map(|k| item.get(*k).and_then(Value::as_array));
    let tokens: Vec<&str> = match rawList {
        Some(list) => list.iter().filter_map(Value::as_str).collect(),
        None => ["wire_api", "wireApi", "api"]
            .iter()
            .filter_map(|k| item.get(*k).and_then(Value::as_str))
            .collect(),
    };
    if tokens.is_empty() {
        return None;
    }
    let (mut completions, mut responses) = (false, false);
    for raw in tokens {
        let token = raw.trim().to_lowercase().replace('_', "-");
        match token.as_str() {
            "openai"
            | "openai-chat"
            | "openai-completions"
            | "chat"
            | "chat/completions"
            | "/v1/chat/completions" => completions = true,
            "openai-response" | "openai-responses" | "responses" | "response" | "/v1/responses" => {
                responses = true
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if completions {
        out.push("openai-completions");
    }
    if responses {
        out.push("openai-responses");
    }
    (!out.is_empty()).then_some(out)
}
