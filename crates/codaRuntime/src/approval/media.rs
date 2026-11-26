// 生成媒体前的模型选择卡，逐字移植自：
// - apps/desktop/server/src/utils/bot/mediaChoice.ts（参数选项与改写）
// - apps/desktop/server/src/utils/bot/review.ts 的 modelOptions、chooseModel 与 reviewTools 模型选择分支
// - packages/bot/src/index.ts 的 modelChoiceTools、requestedModelId、withModelId
// - packages/providers/src/compat/endpoints.ts 的 resolveModelVendor（只判断是否为 seedAudio）
// 目录字段按 MediaModel 类型读取：数组字段不是数组时按未声明处理（TS 会抛 TypeError）。
use anyhow::{Result, anyhow};
use serde_json::{Map, Value, json};

use crate::context::jsJson;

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
    if let Some(ratio) = listSpec("ratio", "比例", params, listValues(ratios), jsString) {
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
        "generateImage" => [
            listSpec(
                "size",
                "尺寸",
                params,
                listValues(model.get("imageSizes")),
                jsString,
            ),
            listSpec(
                "ratio",
                "比例",
                params,
                listValues(model.get("imageRatios")),
                jsString,
            ),
            listSpec(
                "quality",
                "画质",
                params,
                listValues(model.get("qualities")),
                jsString,
            ),
            listSpec(
                "outputFormat",
                "格式",
                params,
                listValues(model.get("outputFormats")),
                jsString,
            ),
        ]
        .into_iter()
        .flatten()
        .collect(),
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
            let variants = list(nullish(
                nullish(model.get("music")).and_then(|music| music.get("variants")),
            ))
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
            listSpec("variantId", "档位", &input, Some(values), label)
                .into_iter()
                .collect()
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
    action: &'static str,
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
    /// 这类生成能用的模型：音乐看 music 能力，其他按媒体类型（配音音效不列音乐模型），视频还要声明这次的生成方式；Agent 原本选的排第一。
    pub fn new(name: &str, params: &Value, models: &[Value]) -> Result<Option<Self>> {
        let Some(action) = action(name) else {
            return Ok(None);
        };
        let requested = requested(name, params);
        let wanted = requested.clone().map(Value::String);
        let args = spread(Some(params));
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
                    return truthy(model.get("music"));
                }
                model.get("type").and_then(Value::as_str) == Some(mediaType)
                    && (!truthy(model.get("music")) || isRequested(model))
                    && (name != "generateVideo"
                        || isRequested(model)
                        || videoModeSupported(model, &args))
            })
            .collect();
        candidates.sort_by_key(|model| !isRequested(model));
        // 选项只写模型名；重名时才补供应商，再重名补模型 ID（回答按名称对回模型，必须唯一）。
        let mut labels: Vec<String> = Vec::new();
        let options = candidates
            .iter()
            .map(|model| {
                let name = model.get("label");
                let count = candidates
                    .iter()
                    .filter(|other| strictEq(other.get("label"), name))
                    .count();
                let provider = model.get("providerLabel");
                let mut label = if count > 1 && truthy(provider) {
                    format!("{} · {}", jsString(name), jsString(provider))
                } else {
                    jsString(name)
                };
                let modelId = jsString(model.get("modelId"));
                if labels.contains(&label) {
                    label = format!("{label}（{modelId}）");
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
        Ok(Some(Self {
            name: name.into(),
            action,
            params: params.clone(),
            requested,
            options,
        }))
    }

    /// 卡片请求体：{title:"选择模型", question, options, modelChoice:true, modelParams?}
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
        card.insert("title".into(), "选择模型".into());
        card.insert(
            "question".into(),
            format!("用哪个模型{}？", self.action).into(),
        );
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
        let picked = if sameModel {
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
