// 生成媒体前的模型选择卡（参数选项与改写、modelOptions、chooseModel 与审查中的模型选择分支），对齐：
// - packages/bot/src/index.ts 的 modelChoiceTools、requestedModelId、withModelId
// - packages/providers/src/compat/endpoints.ts 的 resolveModelVendor（只判断是否为 seedAudio）
// 目录字段按 MediaModel 类型读取：数组字段不是数组时按未声明处理（TS 会抛 TypeError）。
use anyhow::{Result, anyhow};
use coda_core::modelId::splitModelId;
use serde_json::{Map, Value, json};

use crate::context::jsJson;
use crate::media::imagePresets::{imageShape, imageTier};

// ---------- JS 语义工具 ----------

/// JS 对象：保留插入顺序，值为 None 表示键存在但为 undefined。
type Obj = Vec<(String, Option<Value>)>;

const unset: &str = "默认";

fn get<'a>(obj: &'a Obj, key: &str) -> Option<&'a Value> {
    obj.iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| v.as_ref())
}

// 赋值：已有键保留位置，新键追加到末尾。
fn set(obj: &mut Obj, key: &str, value: Option<Value>) {
    match obj.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = value,
        None => obj.push((key.to_string(), value)),
    }
}

fn indexKey(key: &str) -> Option<u32> {
    let index = key.parse::<u32>().ok()?;
    (index < u32::MAX && index.to_string() == key).then_some(index)
}

// Object.keys 顺序：数组索引键升序在前，其余按插入顺序。
fn jsKeys(obj: &Obj) -> Vec<String> {
    let mut keys: Vec<&String> = obj.iter().map(|(k, _)| k).collect();
    keys.sort_by_key(|key| indexKey(key).unwrap_or(u32::MAX));
    keys.into_iter().cloned().collect()
}

// 转成 JSON 对象：按 JS 键顺序，去掉 undefined（与 JSON.stringify 一致）。
fn toValue(obj: &Obj) -> Value {
    let mut map = Map::new();
    for key in jsKeys(obj) {
        if let Some(value) = get(obj, &key) {
            map.insert(key, value.clone());
        }
    }
    Value::Object(map)
}

// `{ ...value }`：对象按 JS 键顺序复制，数组按下标展开，其余为空对象。
fn spread(value: Option<&Value>) -> Obj {
    let obj: Obj = match value {
        Some(Value::Object(map)) => map
            .iter()
            .map(|(k, v)| (k.clone(), Some(v.clone())))
            .collect(),
        Some(Value::Array(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), Some(v.clone())))
            .collect(),
        _ => return Vec::new(),
    };
    jsKeys(&obj)
        .into_iter()
        .map(|key| {
            let value = get(&obj, &key).cloned();
            (key, value)
        })
        .collect()
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

// `??` 的左值：null 与 undefined 都视为缺省。
fn nullish(value: Option<&Value>) -> Option<&Value> {
    value.filter(|v| !v.is_null())
}

// `===`：数字按数值比较，对象与数组按引用（来源不同，恒不等）。
fn strictEq(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(Value::Null), Some(Value::Null)) => true,
        (Some(Value::Bool(a)), Some(Value::Bool(b))) => a == b,
        (Some(Value::Number(a)), Some(Value::Number(b))) => a.as_f64() == b.as_f64(),
        (Some(Value::String(a)), Some(Value::String(b))) => a == b,
        _ => false,
    }
}

// `String(value)`。
fn jsString(value: Option<&Value>) -> String {
    match value {
        None => "undefined".into(),
        Some(Value::Null) => "null".into(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => ryu_js::Buffer::new()
            .format_finite(n.as_f64().unwrap_or(0.0))
            .to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    jsString(Some(item))
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(Value::Object(_)) => "[object Object]".into(),
    }
}

fn list(value: Option<&Value>) -> Option<&Vec<Value>> {
    value.and_then(Value::as_array)
}

fn listValues(value: Option<&Value>) -> Option<Vec<Option<Value>>> {
    list(value).map(|items| items.iter().cloned().map(Some).collect())
}

// ---------- packages/bot ----------

/// modelChoiceTools：生成媒体的工具 → 卡上的动作。
pub fn action(name: &str) -> Option<&'static str> {
    match name {
        "generateImage" => Some("生成图片"),
        "generateVideo" => Some("生成视频"),
        "generateAudio" => Some("生成音频"),
        "generateMusic" => Some("生成音乐"),
        _ => None,
    }
}

/// 音乐操作的客户友好分类与名称，与 `packages/music/src/operations.ts` 保持一致。
fn musicOpMeta(op: &str) -> Option<(&'static str, &'static str)> {
    match op {
        "generate" => Some(("音乐与音频创作", "歌曲创作")),
        "sounds" => Some(("音乐与音频创作", "音效采样")),
        "speech" => Some(("音乐与音频创作", "自然语音")),
        "lyrics" => Some(("词曲辅助", "自动写歌词")),
        "boost_style" => Some(("词曲辅助", "优化风格")),
        "cover" => Some(("改编与续写", "翻唱改编")),
        "extend" => Some(("改编与续写", "音乐续写")),
        "add_vocals" => Some(("改编与续写", "添加人声")),
        "add_instrumental" => Some(("改编与续写", "添加伴奏")),
        "mashup" => Some(("改编与续写", "双曲混搭")),
        "replace_section" => Some(("改编与续写", "片段替换")),
        "inspire" => Some(("改编与续写", "参考创作")),
        "vocal_separation" => Some(("人声与分轨", "人声分离")),
        "stem_separation" => Some(("人声与分轨", "全部分轨")),
        "stem_extract" => Some(("人声与分轨", "提取指定乐器")),
        _ => None,
    }
}

fn musicOp(params: &Value) -> Option<&str> {
    params
        .get("input")
        .and_then(|input| input.get("op"))
        .and_then(Value::as_str)
        .filter(|op| !op.is_empty())
}

fn musicOpSupported(model: &Value, op: &str) -> bool {
    let Some(operations) = model
        .get("music")
        .and_then(|music| music.get("operations"))
        .and_then(Value::as_array)
    else {
        return true;
    };
    operations.iter().any(|item| item.as_str() == Some(op))
}

fn musicVersionTierShort(modelId: &str) -> Option<&'static str> {
    let lower = splitModelId(modelId).0.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("music-v6")
        .or_else(|| lower.strip_prefix("suno-v6"))?;
    if rest.is_empty() || rest.starts_with('-') {
        if rest.starts_with("-mini") && rest[5..].chars().next().is_none_or(|c| c == '-') {
            return Some("轻量快速");
        }
        if rest.starts_with("-wild") && rest[5..].chars().next().is_none_or(|c| c == '-') {
            return Some("创意实验");
        }
        return Some("标准版");
    }
    if let Some(tail) = rest.strip_prefix("mini") {
        if tail.is_empty() || tail.starts_with('-') {
            return Some("轻量快速");
        }
    }
    if let Some(tail) = rest.strip_prefix("wild") {
        if tail.is_empty() || tail.starts_with('-') {
            return Some("创意实验");
        }
    }
    None
}

/// 本轮已选模型缓存键：音乐按操作类型区分，避免歌曲创作与人声分离互相跳过选卡。
pub fn chosenKey(name: &str, params: &Value) -> String {
    if name == "generateMusic" {
        if let Some(op) = musicOp(params) {
            return format!("generateMusic:{op}");
        }
    }
    name.to_string()
}

/// requestedModelId：音乐的模型在 input 里，其他生成工具在顶层。
pub fn requested(name: &str, params: &Value) -> Option<String> {
    let id = if name == "generateMusic" {
        params.get("input").and_then(|input| input.get("modelId"))
    } else {
        params.get("modelId")
    };
    id.and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
}

pub fn withModelId(name: &str, params: &Value, modelId: &str) -> Value {
    let mut args = spread(Some(params));
    if name != "generateMusic" {
        set(&mut args, "modelId", Some(Value::String(modelId.into())));
        return toValue(&args);
    }
    let mut input = spread(get(&args, "input"));
    set(&mut input, "modelId", Some(Value::String(modelId.into())));
    set(&mut args, "input", Some(toValue(&input)));
    toValue(&args)
}

// ---------- mediaChoice.ts ----------

struct Choice {
    label: String,
    value: Obj,
}

struct Spec {
    field: &'static str,
    title: &'static str,
    choices: Vec<Choice>,
    current: String,
}

// 单个参数：主人选“默认”即不传，交给上游默认值。原值不在声明内时回到默认。
fn listSpec(
    field: &'static str,
    title: &'static str,
    params: &Obj,
    values: Option<Vec<Option<Value>>>,
    label: impl Fn(Option<&Value>) -> String,
) -> Option<Spec> {
    let values = values.filter(|values| !values.is_empty())?;
    let mut choices = vec![Choice {
        label: unset.into(),
        value: vec![(field.into(), None)],
    }];
    for value in values {
        choices.push(Choice {
            label: label(value.as_ref()),
            value: vec![(field.into(), value)],
        });
    }
    let current = choices
        .iter()
        .find(|choice| strictEq(choice.value[0].1.as_ref(), get(params, field)))
        .map_or_else(|| unset.to_string(), |choice| choice.label.clone());
    Some(Spec {
        field,
        title,
        choices,
        current,
    })
}

// 视频生成方式：与服务端校验同样按首尾帧推断；参考素材生成返回 None。
fn videoMode(params: &Obj) -> Option<String> {
    match get(params, "mode") {
        Some(Value::String(mode)) => return Some(mode.clone()),
        Some(_) => return None,
        None => {}
    }
    if truthy(get(params, "lastFrame")) {
        Some("endFrameOptional".into())
    } else if truthy(get(params, "firstFrame")) {
        Some("singleImage".into())
    } else if truthy(get(params, "images"))
        || truthy(get(params, "videos"))
        || truthy(get(params, "audios"))
    {
        None
    } else {
        Some("text".into())
    }
}

// 模型是否声明了这次请求的生成方式；未声明生成方式的模型不排除。
fn videoModeSupported(model: &Value, params: &Obj) -> bool {
    let Some(modes) = list(model.get("mode")) else {
        return true;
    };
    match videoMode(params) {
        None => modes.iter().any(Value::is_array),
        Some(mode) => modes
            .iter()
            .any(|item| item.as_str() == Some(mode.as_str())),
    }
}

// `modes.includes(mode)`：数组按元素、字符串按子串。
fn includesMode(modes: Option<&Value>, mode: &str) -> bool {
    match modes {
        Some(Value::Array(items)) => items.iter().any(|item| item.as_str() == Some(mode)),
        Some(Value::String(text)) => text.contains(mode),
        _ => false,
    }
}

// `entry.duration.length ? entry.duration : [undefined]`
fn orUndefined(value: Option<&Value>) -> Vec<Option<Value>> {
    match list(value) {
        Some(items) if !items.is_empty() => items.iter().cloned().map(Some).collect(),
        _ => vec![None],
    }
}

// 视频时长与分辨率按目录条目成对声明，合成一个选项，避免选出未声明的组合。
fn videoSpecs(model: &Value, params: &Obj) -> Vec<Spec> {
    let mode = videoMode(params);
    let entries = list(model.get("durationResolutionMap"))
        .into_iter()
        .flatten()
        .filter(|entry| {
            let modes = entry.get("modes");
            !truthy(modes)
                || mode
                    .as_deref()
                    .is_some_and(|mode| includesMode(modes, mode))
        });
    // 渠道适配器要求必填时长（声明了分辨率时也要分辨率），所以这里没有“默认”项。
    let mut pairs: Vec<Choice> = Vec::new();
    for entry in entries {
        for duration in orUndefined(entry.get("duration")) {
            for resolution in orUndefined(entry.get("resolution")) {
                let mut parts = Vec::new();
                if let Some(duration) = &duration {
                    parts.push(format!("{} 秒", jsString(Some(duration))));
                }
                if truthy(resolution.as_ref()) {
                    parts.push(jsString(resolution.as_ref()));
                }
                let label = parts.join(" · ");
                if label.is_empty() {
                    continue;
                }
                if !pairs.iter().any(|pair| pair.label == label) {
                    pairs.push(Choice {
                        label,
                        value: vec![
                            ("duration".into(), duration.clone()),
                            ("resolution".into(), resolution),
                        ],
                    });
                }
            }
        }
    }
    let mut specs = Vec::new();
    if !pairs.is_empty() {
        let wanted: Obj = vec![
            ("duration".into(), get(params, "duration").cloned()),
            ("resolution".into(), get(params, "resolution").cloned()),
        ];
        let wantedJson = jsJson(&toValue(&wanted));
        let current = pairs
            .iter()
            .find(|pair| jsJson(&toValue(&pair.value)) == wantedJson)
            .or_else(|| {
                pairs.iter().find(|pair| {
                    pair.value[0].1.is_some()
                        && strictEq(pair.value[0].1.as_ref(), wanted[0].1.as_ref())
                })
            })
            .or_else(|| {
                pairs.iter().find(|pair| {
                    pair.value[1].1.is_some()
                        && strictEq(pair.value[1].1.as_ref(), wanted[1].1.as_ref())
                })
            })
            .unwrap_or(&pairs[0])
            .label
            .clone();
        specs.push(Spec {
            field: "durationResolution",
            title: "时长与分辨率",
            choices: pairs,
            current,
        });
    }
    let ratios = nullish(model.get("ratio")).or_else(|| model.get("imageRatios"));
    let mut ratios = listValues(ratios);
    if model["adaptiveRequiresInput"] == true && mode.as_deref() == Some("text")
        && let Some(values) = &mut ratios
    {
        values.retain(|item| item.as_ref().is_none_or(|value| value != "adaptive"));
    }
    if let Some(ratio) = listSpec("ratio", "比例", params, ratios, jsString) {
        specs.push(ratio);
    }
    if model.get("audio").and_then(Value::as_str) == Some("optional") {
        let choices = vec![
            Choice {
                label: unset.into(),
                value: vec![("generateAudio".into(), None)],
            },
            Choice {
                label: "生成".into(),
                value: vec![("generateAudio".into(), Some(Value::Bool(true)))],
            },
            Choice {
                label: "不生成".into(),
                value: vec![("generateAudio".into(), Some(Value::Bool(false)))],
            },
        ];
        let current = choices
            .iter()
            .find(|choice| strictEq(choice.value[0].1.as_ref(), get(params, "generateAudio")))
            .map_or_else(|| unset.to_string(), |choice| choice.label.clone());
        specs.push(Spec {
            field: "generateAudio",
            title: "声音",
            choices,
            current,
        });
    }
    specs
}

// resolveModelVendor(upstreamModelId ?? modelId, "audio", protocol, vendor) === "seedAudio"
fn supportsAdvancedAudio(model: &Value) -> bool {
    let vendor = model.get("vendor");
    if truthy(vendor) {
        return vendor.and_then(Value::as_str) == Some("seedAudio");
    }
    let name = nullish(model.get("upstreamModelId"))
        .or_else(|| model.get("modelId"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    name.contains("seed-audio") || name.contains("seedaudio")
}

fn specsFor(tool: &str, model: &Value, params: &Obj) -> Vec<Spec> {
    match tool {
        "generateVideo" => videoSpecs(model, params),
        "generateImage" => {
            // 直接写像素尺寸时换成档位与比例，否则卡上显示成默认，确认后这个尺寸就丢了。
            let mut args = params.clone();
            let declared = |field: &str, options: &str| {
                list(model.get(options))
                    .is_some_and(|items| items.iter().any(|item| Some(item) == get(params, field)))
            };
            if let Some(size) = get(params, "size")
                .and_then(Value::as_str)
                .filter(|_| !declared("size", "imageSizes"))
            {
                let tier = imageTier(model, size);
                if let Some((tier, _)) = tier {
                    set(&mut args, "size", Some(tier.into()));
                }
                let ratio = tier.map(|(_, ratio)| ratio).or_else(|| imageShape(model, size));
                if let Some(ratio) = ratio.filter(|_| !declared("ratio", "imageRatios")) {
                    set(&mut args, "ratio", Some(ratio.into()));
                }
            }
            [
                listSpec(
                    "size",
                    "尺寸",
                    &args,
                    listValues(model.get("imageSizes")),
                    jsString,
                ),
                listSpec(
                    "ratio",
                    "比例",
                    &args,
                    listValues(model.get("imageRatios")),
                    jsString,
                ),
                listSpec(
                    "quality",
                    "画质",
                    &args,
                    listValues(model.get("qualities")),
                    jsString,
                ),
                listSpec(
                    "outputFormat",
                    "格式",
                    &args,
                    listValues(model.get("outputFormats")),
                    jsString,
                ),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        "generateAudio" => {
            let voices = list(nullish(model.get("voices")))
                .cloned()
                .unwrap_or_default();
            let voiceValues = voices
                .iter()
                .map(|voice| voice.get("voice").cloned())
                .collect();
            let voiceLabel = |value: Option<&Value>| {
                let title = voices
                    .iter()
                    .find(|voice| strictEq(voice.get("voice"), value))
                    .and_then(|voice| voice.get("title"));
                if truthy(title) {
                    jsString(title)
                } else {
                    jsString(value)
                }
            };
            let sampleRates = if supportsAdvancedAudio(model) {
                listValues(model.get("sampleRates"))
            } else {
                None
            };
            [
                listSpec("voice", "音色", params, Some(voiceValues), voiceLabel),
                listSpec(
                    "format",
                    "格式",
                    params,
                    listValues(model.get("formats")),
                    jsString,
                ),
                listSpec("sampleRate", "采样率", params, sampleRates, |value| {
                    format!("{} Hz", jsString(value))
                }),
            ]
            .into_iter()
            .flatten()
            .collect()
        }
        "generateMusic" => {
            let input = spread(get(params, "input"));
            let music = nullish(model.get("music"));
            let variants = list(nullish(music.and_then(|music| music.get("variants"))))
                .cloned()
                .unwrap_or_default();
            let values = variants
                .iter()
                .map(|variant| variant.get("id").cloned())
                .collect();
            let label = |value: Option<&Value>| {
                let found = variants
                    .iter()
                    .find(|variant| strictEq(variant.get("id"), value))
                    .and_then(|variant| nullish(variant.get("label")));
                found.map_or_else(|| jsString(value), |label| jsString(Some(label)))
            };
            let mut specs: Vec<Spec> = listSpec("variantId", "档位", &input, Some(values), label)
                .into_iter()
                .collect();
            let supported = list(nullish(music.and_then(|m| m.get("supportedParams"))));
            let hasParam = |key: &str| {
                supported.is_some_and(|items| items.iter().any(|item| item.as_str() == Some(key)))
            };
            let op = get(&input, "op").and_then(Value::as_str).unwrap_or_default();
            let mode = get(&input, "mode").and_then(Value::as_str);
            let sourcesMax = music
                .and_then(|m| m.get("sources"))
                .and_then(|s| s.get("max"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let customOnly = music
                .and_then(|m| m.get("customOnly"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let instrumentalOnly = music
                .and_then(|m| m.get("instrumentalOnly"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let currentInstrumental = get(&input, "instrumental").and_then(Value::as_bool);
            let hasLyrics = get(&input, "lyrics")
                .and_then(Value::as_str)
                .is_some_and(|text| !text.trim().is_empty());

            if hasParam("instrumental")
                && !instrumentalOnly
                && matches!(op, "generate" | "cover" | "extend" | "mashup" | "inspire")
            {
                let canVocal = op != "generate"
                    || mode == Some("simple")
                    || sourcesMax > 0
                    || hasLyrics
                    || currentInstrumental != Some(true);
                if canVocal {
                    let choices = if op == "cover" {
                        vec![
                            Choice {
                                label: "带人声".into(),
                                value: vec![("instrumental".into(), Some(Value::Bool(false)))],
                            },
                            Choice {
                                label: "纯音乐".into(),
                                value: vec![("instrumental".into(), Some(Value::Bool(true)))],
                            },
                        ]
                    } else {
                        vec![
                            Choice {
                                label: unset.into(),
                                value: vec![("instrumental".into(), None)],
                            },
                            Choice {
                                label: "带人声".into(),
                                value: vec![("instrumental".into(), Some(Value::Bool(false)))],
                            },
                            Choice {
                                label: "纯音乐".into(),
                                value: vec![("instrumental".into(), Some(Value::Bool(true)))],
                            },
                        ]
                    };
                    let current = match currentInstrumental {
                        Some(true) => "纯音乐",
                        Some(false) => "带人声",
                        None if op == "cover" => "带人声",
                        None => unset,
                    }
                    .into();
                    specs.push(Spec {
                        field: "instrumental",
                        title: "人声",
                        choices,
                        current,
                    });
                }
            }
            if hasParam("vocalGender")
                && !customOnly
                && !instrumentalOnly
                && currentInstrumental != Some(true)
                && !(op == "generate" && mode == Some("simple") && sourcesMax > 0)
                && !(op == "speech" && mode == Some("simple"))
            {
                let choices = vec![
                    Choice {
                        label: unset.into(),
                        value: vec![("vocalGender".into(), None)],
                    },
                    Choice {
                        label: "女声".into(),
                        value: vec![("vocalGender".into(), Some(Value::String("f".into())))],
                    },
                    Choice {
                        label: "男声".into(),
                        value: vec![("vocalGender".into(), Some(Value::String("m".into())))],
                    },
                ];
                let current = match get(&input, "vocalGender").and_then(Value::as_str) {
                    Some("f") => "女声",
                    Some("m") => "男声",
                    _ => unset,
                }
                .into();
                specs.push(Spec {
                    field: "vocalGender",
                    title: "人声性别",
                    choices,
                    current,
                });
            }
            if op == "speech" && mode != Some("simple") && hasParam("backgroundMusic") {
                let choices = vec![
                    Choice {
                        label: unset.into(),
                        value: vec![("backgroundMusic".into(), None)],
                    },
                    Choice {
                        label: "带背景音乐".into(),
                        value: vec![("backgroundMusic".into(), Some(Value::Bool(true)))],
                    },
                    Choice {
                        label: "纯人声".into(),
                        value: vec![("backgroundMusic".into(), Some(Value::Bool(false)))],
                    },
                ];
                let current = match get(&input, "backgroundMusic").and_then(Value::as_bool) {
                    Some(true) => "带背景音乐",
                    Some(false) => "纯人声",
                    None => unset,
                }
                .into();
                specs.push(Spec {
                    field: "backgroundMusic",
                    title: "背景音乐",
                    choices,
                    current,
                });
            }
            if op == "sounds" && hasParam("soundLoop") {
                let choices = vec![
                    Choice {
                        label: unset.into(),
                        value: vec![("soundLoop".into(), None)],
                    },
                    Choice {
                        label: "单次音效".into(),
                        value: vec![("soundLoop".into(), Some(Value::Bool(false)))],
                    },
                    Choice {
                        label: "循环乐段".into(),
                        value: vec![("soundLoop".into(), Some(Value::Bool(true)))],
                    },
                ];
                let current = match get(&input, "soundLoop").and_then(Value::as_bool) {
                    Some(false) => "单次音效",
                    Some(true) => "循环乐段",
                    None => unset,
                }
                .into();
                specs.push(Spec {
                    field: "soundLoop",
                    title: "循环方式",
                    choices,
                    current,
                });
            }
            specs
        }
        _ => Vec::new(),
    }
}

// 卡上展示的参数字段；label 唯一，回答按 label 对回取值。
fn mediaParamFields(tool: &str, model: &Value, params: &Value) -> Vec<Value> {
    specsFor(tool, model, &spread(Some(params)))
        .into_iter()
        .map(|spec| {
            let options: Vec<String> = spec.choices.into_iter().map(|choice| choice.label).collect();
            json!({ "field": spec.field, "title": spec.title, "type": "select", "options": options, "defaultValue": spec.current })
        })
        .collect()
}

// 按主人在卡上的选择（缺省用卡上默认值）改写参数，并去掉所选模型目录明确不支持的参数；返回新参数与选择摘要。
fn applyMediaParams(
    tool: &str,
    model: &Value,
    params: &Value,
    values: Option<&Value>,
) -> Result<(Value, String)> {
    let music = tool == "generateMusic";
    let source = spread(Some(params));
    let mut target = if music {
        spread(get(&source, "input"))
    } else {
        source.clone()
    };
    let mut summary: Vec<String> = Vec::new();
    for spec in specsFor(tool, model, &source) {
        let label = values
            .and_then(|values| values.get(spec.field))
            .and_then(Value::as_str)
            .map_or_else(|| spec.current.clone(), str::to_string);
        let choice = spec
            .choices
            .iter()
            .find(|item| item.label == label)
            .or_else(|| spec.choices.iter().find(|item| item.label == spec.current))
            .expect("当前选项总在候选中");
        for (key, value) in &choice.value {
            set(&mut target, key, value.clone());
        }
        summary.push(format!("{}：{}", spec.title, choice.label));
    }
    let mut dropped: Vec<String> = Vec::new();
    let mut drop = |target: &mut Obj, key: &str| {
        if get(target, key).is_some() {
            dropped.push(key.to_string());
        }
        set(target, key, None);
    };
    if tool == "generateVideo" {
        if list(model.get("durationResolutionMap")).is_none_or(Vec::is_empty) {
            drop(&mut target, "duration");
            drop(&mut target, "resolution");
        }
        let audio = model.get("audio");
        let optional = audio.and_then(Value::as_str) == Some("optional");
        let forced = audio == Some(&Value::Bool(true))
            && get(&target, "generateAudio") == Some(&Value::Bool(true));
        if !optional && !forced {
            drop(&mut target, "generateAudio");
        }
    }
    if tool == "generateAudio" && !supportsAdvancedAudio(model) {
        for key in ["sampleRate", "pitch", "volume", "language"] {
            drop(&mut target, key);
        }
    }
    if music && truthy(model.get("music")) {
        let supported = model
            .get("music")
            .and_then(|music| music.get("supportedParams"));
        for key in jsKeys(&target) {
            if ["op", "modelId", "variantId", "mode", "sources"].contains(&key.as_str()) {
                continue;
            }
            let isSupported = match supported {
                Some(Value::Array(items)) => {
                    items.iter().any(|item| item.as_str() == Some(key.as_str()))
                }
                Some(Value::String(text)) => text.contains(key.as_str()),
                _ => return Err(anyhow!("音乐模型目录的 supportedParams 不是数组")),
            };
            if !isSupported {
                drop(&mut target, &key);
            }
        }
        let op = get(&target, "op")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if get(&target, "instrumental") == Some(&Value::Bool(true)) {
            drop(&mut target, "lyrics");
            drop(&mut target, "vocalGender");
            if op == "generate" {
                drop(&mut target, "audioWeight");
            }
        }
        let sourcesMax = model
            .get("music")
            .and_then(|m| m.get("sources"))
            .and_then(|s| s.get("max"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if op == "generate"
            && get(&target, "mode").and_then(Value::as_str) == Some("simple")
            && sourcesMax > 0
        {
            for key in ["vocalGender", "duration", "soundTempo"] {
                drop(&mut target, key);
            }
        }
    }
    if !dropped.is_empty() {
        summary.push(format!("去掉该模型不支持的 {}", dropped.join("、")));
    }
    // 未定义的键不进入请求，避免严格校验把 undefined 当成已传参数。
    let cleaned = toValue(&target);
    let params = if music {
        let mut whole = source;
        set(&mut whole, "input", Some(cleaned));
        toValue(&whole)
    } else {
        cleaned
    };
    Ok((params, summary.join("；")))
}

// ---------- review.ts ----------

struct ModelOption {
    modelId: String,
    label: String,
    model: Value,
}

pub struct MediaChoices {
    name: String,
    action: String,
    questionText: String,
    title: &'static str,
    params: Value,
    requested: Option<String>,
    options: Vec<ModelOption>,
}

pub struct MediaPick {
    pub modelId: String,
    /// 改写后的实际参数（applyMediaParams 结果；未变时为原参数）
    pub params: Value,
    /// 模型与参数都未变时为 None；否则为原 note（不带句号）
    pub note: Option<String>,
    /// 写入主人原话的那句
    pub ownerWords: String,
}

impl MediaChoices {
    /// models 为宿主 listMediaModels 返回的目录（受信）；无候选时 Ok(None)。
    /// 这类生成能用的模型：音乐按本次操作筛选 music 能力，其他按媒体类型（配音音效不列音乐模型），视频还要声明这次的生成方式；Agent 原本选的排第一。
    pub fn new(name: &str, params: &Value, models: &[Value]) -> Result<Option<Self>> {
        let Some(baseAction) = action(name) else {
            return Ok(None);
        };
        let requested = requested(name, params);
        let wanted = requested.clone().map(Value::String);
        let args = spread(Some(params));
        let op = (name == "generateMusic").then(|| musicOp(params)).flatten();
        let mediaType = match name {
            "generateImage" => "image",
            "generateVideo" => "video",
            _ => "audio",
        };
        let isRequested = |model: &Value| strictEq(model.get("modelId"), wanted.as_ref());
        let mut candidates: Vec<&Value> = models
            .iter()
            .filter(|model| {
                if name == "generateMusic" {
                    return truthy(model.get("music"))
                        && (isRequested(model)
                            || op.is_none_or(|targetOp| musicOpSupported(model, targetOp)));
                }
                model.get("type").and_then(Value::as_str) == Some(mediaType)
                    && (!truthy(model.get("music")) || isRequested(model))
                    && (name != "generateVideo"
                        || isRequested(model)
                        || videoModeSupported(model, &args))
            })
            .collect();
        candidates.sort_by_key(|model| !isRequested(model));
        // 选项只写模型名（音乐 V6 系列补充档位简标）；重名时补分组或供应商，再重名补模型 ID（回答按名称对回模型，必须唯一）。
        let baseLabels: Vec<String> = candidates
            .iter()
            .map(|model| {
                let raw = jsString(model.get("label"));
                // 关联账号的编号带着关联前缀，按上游模型 ID 认档位。
                let modelId = jsString(nullish(model.get("upstreamModelId")).or_else(|| model.get("modelId")));
                if name == "generateMusic" {
                    if let Some(tier) = musicVersionTierShort(&modelId) {
                        if !raw.contains(tier) {
                            return format!("{raw} · {tier}");
                        }
                    }
                }
                raw
            })
            .collect();
        let mut labels: Vec<String> = Vec::new();
        let options = candidates
            .iter()
            .enumerate()
            .map(|(index, model)| {
                let base = &baseLabels[index];
                let count = baseLabels.iter().filter(|other| *other == base).count();
                // 关联账号的模型名里已有站点与账号，重名只差分组。
                let linked = truthy(model.get("sourceId"));
                let provider = model.get(if linked { "group" } else { "providerLabel" });
                let mut label = if count > 1 && truthy(provider) {
                    format!("{base} · {}", jsString(provider))
                } else {
                    base.clone()
                };
                let modelId = jsString(model.get("modelId"));
                if labels.contains(&label) {
                    label = format!("{label} · {}", splitModelId(&modelId).0);
                }
                if labels.contains(&label) {
                    label = format!("{base} · {modelId}");
                }
                labels.push(label.clone());
                ModelOption {
                    modelId,
                    label,
                    model: (*model).clone(),
                }
            })
            .collect::<Vec<_>>();
        if options.is_empty() {
            return Ok(None);
        }
        let (title, actionLabel, questionText) = match op.and_then(musicOpMeta) {
            Some((category, opLabel)) => (
                "选择音乐模型",
                opLabel.to_string(),
                format!("用哪个模型进行「{category} · {opLabel}」？"),
            ),
            None => (
                "选择模型",
                baseAction.to_string(),
                format!("用哪个模型{baseAction}？"),
            ),
        };
        Ok(Some(Self {
            name: name.into(),
            action: actionLabel,
            questionText,
            title,
            params: params.clone(),
            requested,
            options,
        }))
    }

    /// 卡片请求体：{title, question, options, modelChoice:true, modelParams?}
    /// 每个模型的参数选项按换上该模型后的参数计算，卡上切换模型时直接显示新模型可用的参数。
    pub fn card(&self) -> Value {
        let mut modelParams: Obj = Vec::new();
        for option in &self.options {
            let fields = mediaParamFields(
                &self.name,
                &option.model,
                &withModelId(&self.name, &self.params, &option.modelId),
            );
            if !fields.is_empty() {
                set(&mut modelParams, &option.label, Some(Value::Array(fields)));
            }
        }
        let mut card = Map::new();
        card.insert("title".into(), self.title.into());
        card.insert("question".into(), self.questionText.clone().into());
        card.insert(
            "options".into(),
            self.options
                .iter()
                .map(|option| Value::String(option.label.clone()))
                .collect(),
        );
        card.insert("modelChoice".into(), true.into());
        if !modelParams.is_empty() {
            card.insert("modelParams".into(), toValue(&modelParams));
        }
        Value::Object(card)
    }

    /// answer 为已校验的 QuestionAnswer（{answer, values?, skipped?}）；跳过或选项不存在时返回 Err。
    pub fn pick(&self, answer: &Value) -> Result<MediaPick> {
        let chosen = if truthy(answer.get("skipped")) {
            None
        } else {
            let text = answer.get("answer").and_then(Value::as_str);
            self.options
                .iter()
                .find(|option| Some(option.label.as_str()) == text)
        };
        let Some(option) = chosen else {
            return Err(anyhow!(
                "主人取消了这次{}。不要换别的模型或工具重试，先问主人想怎么做。",
                self.action
            ));
        };
        let ownerWords = format!(
            "主人在模型选择卡上选了用「{}」{}",
            option.label, self.action
        );
        // 按主人在卡上选的参数（换模型时已默认换成新模型支持的值）改写请求；模型与参数都没变时原样执行。
        let withId = withModelId(&self.name, &self.params, &option.modelId);
        let (params, summary) =
            applyMediaParams(&self.name, &option.model, &withId, answer.get("values"))?;
        let sameModel = self.requested.as_deref() == Some(option.modelId.as_str());
        if sameModel && jsJson(&params) == jsJson(&self.params) {
            return Ok(MediaPick {
                modelId: option.modelId.clone(),
                params: self.params.clone(),
                note: None,
                ownerWords,
            });
        }
        // 主人没动参数时，变化只来自换算写法或去掉不支持的参数。
        let (untouched, _) = applyMediaParams(&self.name, &option.model, &withId, None)?;
        let picked = if sameModel && jsJson(&params) == jsJson(&untouched) {
            "参数已换成所选模型支持的写法".to_string()
        } else if sameModel {
            "主人在模型选择卡上调整了参数".to_string()
        } else {
            format!(
                "主人在模型选择卡上改选了「{}」（modelId：{}）",
                option.label, option.modelId
            )
        };
        let detail = if summary.is_empty() {
            String::new()
        } else {
            format!("，参数为「{summary}」")
        };
        let note = format!("{picked}{detail}，本次按所选模型和参数{}", self.action);
        Ok(MediaPick {
            modelId: option.modelId.clone(),
            params,
            note: Some(note),
            ownerWords,
        })
    }
}

/// 执行失败时包装错误文本：只有任务确未创建时才让 Agent 改参数重提；结果未知时按生成工具原提示查询原任务。
pub fn failureText(note: &str, message: &str, modelId: &str, taskNotCreated: bool) -> String {
    let retry = if taskNotCreated {
        format!("按这个模型的能力调整参数后重新提交，继续用 modelId {modelId}。")
    } else {
        String::new()
    };
    format!("{note}，但{message}{retry}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampleMusicModels() -> Vec<Value> {
        vec![
            json!({
                "modelId": "music-v6-generate-3",
                "label": "Suno V6 歌曲",
                "type": "audio",
                "music": {
                    "operations": ["generate"],
                    "supportedParams": ["title", "style", "lyrics", "instrumental", "vocalGender", "audioWeight"],
                    "sources": { "min": 0, "max": 5, "upload": true, "work": false }
                }
            }),
            json!({
                "modelId": "music-v6mini-generate-3",
                "label": "Suno V6 Mini 歌曲",
                "type": "audio",
                "music": {
                    "operations": ["generate"],
                    "supportedParams": ["title", "style", "lyrics", "instrumental", "vocalGender"],
                    "sources": { "min": 0, "max": 5, "upload": true, "work": false }
                }
            }),
            json!({
                "modelId": "music-vocal-separation-3",
                "label": "Suno 人声分离",
                "type": "audio",
                "music": {
                    "operations": ["vocal_separation"],
                    "supportedParams": [],
                    "sources": { "min": 1, "max": 1, "upload": true, "work": false }
                }
            }),
        ]
    }

    #[test]
    fn musicChoicesFilterByOperationAndStripIncompatibleOnInstrumental() {
        let models = sampleMusicModels();
        let params = json!({
            "input": {
                "op": "generate",
                "modelId": "music-v6-generate-3",
                "mode": "custom",
                "title": "夜航",
                "style": "synthwave",
                "lyrics": "[Verse]\nhello",
                "vocalGender": "f",
                "audioWeight": 0.5
            }
        });
        let choices = MediaChoices::new("generateMusic", &params, &models)
            .expect("choices")
            .expect("some");
        let card = choices.card();
        assert_eq!(card["title"], "选择音乐模型");
        assert_eq!(card["question"], "用哪个模型进行「音乐与音频创作 · 歌曲创作」？");
        let options = card["options"].as_array().expect("options");
        assert_eq!(options.len(), 2);
        assert_eq!(options[0], "Suno V6 歌曲 · 标准版");
        assert_eq!(options[1], "Suno V6 Mini 歌曲 · 轻量快速");

        let pick = choices
            .pick(&json!({
                "answer": "Suno V6 Mini 歌曲 · 轻量快速",
                "values": {
                    "instrumental": "纯音乐",
                    "vocalGender": "女声"
                }
            }))
            .expect("pick");
        assert_eq!(pick.modelId, "music-v6mini-generate-3");
        let input = &pick.params["input"];
        assert_eq!(input["instrumental"], true);
        assert!(input.get("lyrics").is_none());
        assert!(input.get("vocalGender").is_none());
        assert!(input.get("audioWeight").is_none());
    }

    #[test]
    fn musicChoicesStemCategoryAndChosenKey() {
        let models = sampleMusicModels();
        let params = json!({
            "input": {
                "op": "vocal_separation",
                "modelId": "music-vocal-separation-3"
            }
        });
        assert_eq!(chosenKey("generateMusic", &params), "generateMusic:vocal_separation");
        let choices = MediaChoices::new("generateMusic", &params, &models)
            .expect("choices")
            .expect("some");
        let card = choices.card();
        assert_eq!(card["question"], "用哪个模型进行「人声与分轨 · 人声分离」？");
        assert_eq!(card["options"], json!(["Suno 人声分离"]));
    }
}
