//! 音乐模型档案与入参校验，完整对照 `packages/music/src/{catalog,operations,validation}.ts`。
//!
//! 原则：按精确模型 ID 登记，不按前缀猜；伙伴作品引用 `work` 始终为 false，直连上传 `upload` 仅在开启直连来源且精确模型支持时为 true。
#![allow(non_snake_case, non_upper_case_globals)]
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

#[derive(Clone, Debug)]
pub struct ContinueAtRule {
    pub required: bool,
    pub min: f64,
    pub minExclusive: bool,
}

#[derive(Clone, Debug)]
pub struct MusicProfile {
    pub family: &'static str,
    pub op: &'static str,
    pub params: Vec<&'static str>,
    pub directSource: bool,
    pub durationMax: Option<f64>,
    pub customOnly: bool,
    pub instrumentalOnly: bool,
    pub simpleMode: Option<bool>,
    pub continueAt: Option<ContinueAtRule>,
    pub soundKeys: Option<Vec<&'static str>>,
    pub grabLyrics: Option<bool>,
}

struct OperationSpec {
    op: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
}

const musicOps: &[OperationSpec] = &[
    OperationSpec {
        op: "generate",
        required: &[],
        optional: &[
            "mode",
            "title",
            "style",
            "lyrics",
            "prompt",
            "instrumental",
            "negativeTags",
            "vocalGender",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "duration",
            "variety",
            "soundTempo",
        ],
    },
    OperationSpec {
        op: "lyrics",
        required: &["prompt"],
        optional: &[],
    },
    OperationSpec {
        op: "boost_style",
        required: &["style"],
        optional: &[],
    },
    OperationSpec {
        op: "sounds",
        required: &["prompt"],
        optional: &["soundLoop", "soundTempo", "soundKey", "grabLyrics"],
    },
    OperationSpec {
        op: "inspire",
        required: &[],
        optional: &[
            "title",
            "style",
            "lyrics",
            "instrumental",
            "negativeTags",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "vocalGender",
            "variety",
        ],
    },
    OperationSpec {
        op: "speech",
        required: &["prompt"],
        optional: &["backgroundMusic", "style", "vocalGender", "variety", "title"],
    },
    OperationSpec {
        op: "cover",
        required: &["instrumental"],
        optional: &[
            "title",
            "style",
            "lyrics",
            "negativeTags",
            "vocalGender",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "duration",
            "variety",
        ],
    },
    OperationSpec {
        op: "extend",
        required: &[],
        optional: &[
            "instrumental",
            "continueAt",
            "title",
            "style",
            "lyrics",
            "negativeTags",
            "duration",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "vocalGender",
            "variety",
        ],
    },
    OperationSpec {
        op: "replace_section",
        required: &[
            "prompt",
            "style",
            "title",
            "infillStartS",
            "infillEndS",
            "fullLyrics",
        ],
        optional: &["negativeTags"],
    },
    OperationSpec {
        op: "add_vocals",
        required: &["title", "style", "negativeTags", "lyrics"],
        optional: &[
            "duration",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "vocalGender",
            "variety",
        ],
    },
    OperationSpec {
        op: "add_instrumental",
        required: &["title", "style", "negativeTags"],
        optional: &[
            "duration",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "vocalGender",
            "variety",
        ],
    },
    OperationSpec {
        op: "mashup",
        required: &["title", "style"],
        optional: &[
            "instrumental",
            "lyrics",
            "negativeTags",
            "duration",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "vocalGender",
            "variety",
        ],
    },
    OperationSpec {
        op: "vocal_separation",
        required: &[],
        optional: &[],
    },
    OperationSpec {
        op: "stem_separation",
        required: &[],
        optional: &[],
    },
    OperationSpec {
        op: "stem_extract",
        required: &["stemName"],
        optional: &[],
    },
];

const fieldNames: &[&str] = &[
    "mode",
    "prompt",
    "title",
    "style",
    "lyrics",
    "fullLyrics",
    "instrumental",
    "negativeTags",
    "vocalGender",
    "styleWeight",
    "weirdnessConstraint",
    "audioWeight",
    "duration",
    "variety",
    "continueAt",
    "infillStartS",
    "infillEndS",
    "stemName",
    "soundLoop",
    "soundTempo",
    "soundKey",
    "grabLyrics",
    "backgroundMusic",
];

const stemNames: &[&str] = &[
    "Lead Vocal", "Backing Vocals", "Drum Kit", "Kick", "Snare", "Hi-Hat", "Cymbals", "Risers",
    "Bass", "Electric Bass", "Bass Guitar", "Upright Bass", "Double Bass", "Synth Bass", "808",
    "Piano", "Electric Piano", "Digital Piano", "Rhodes", "Keyboards", "Organ", "Harpsichord",
    "Celesta", "Accordion", "Melodica", "Guitar", "Acoustic Guitar", "Rhythm Acoustic Guitar",
    "Electric Guitar", "Lead Electric Guitar", "Rhythm Electric Guitar", "Distorted Electric Guitar",
    "Lead Guitar", "Pedal Steel Guitar", "Lap Steel Guitar", "Ukulele", "Banjo", "Mandolin",
    "Sitar", "Koto", "Harp", "Synth", "Synth Pad", "Synth Lead", "Synth Keys", "Synth Strings",
    "Synth Brass", "Synth Voice", "Arpeggiator", "Drone", "Theremin", "String Section", "Violin",
    "Fiddle", "Viola", "Cello", "Orchestra", "Choir", "Brass Section", "Horns", "Trumpet",
    "Trombone", "French Horn", "Tuba", "Woodwinds", "Flute", "Piccolo", "Clarinet", "Oboe",
    "Bassoon", "Saxophone", "Alto Saxophone", "Tenor Saxophone", "Baritone Saxophone", "Harmonica",
    "Bagpipes", "Didgeridoo", "Whistle", "Percussion", "Electronic Drum Kit", "Timpani", "Congas",
    "Bongos", "Djembe", "Tabla", "Taiko", "Steel Drums", "Tambourine", "Shaker", "Cowbell",
    "Hand Clap", "Marimba", "Vibraphone", "Xylophone", "Glockenspiel", "Bells", "Music Box",
    "Sound Effects",
];

const soundKeys: &[&str] = &[
    "Cm", "C#m", "Dm", "D#m", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "A#m", "Bm", "C", "C#", "D",
    "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
const ttapiSoundKeys: &[&str] = &[
    "C", "C#", "Cm", "C#m", "D", "D#", "Dm", "D#m", "F", "F#", "Fm", "F#m", "G", "G#", "Gm",
    "G#m", "A", "A#", "Am", "A#m", "B", "B#", "Bm", "B#m",
];

struct MusicCatalogData {
    profiles: HashMap<String, MusicProfile>,
    boundVersions: HashMap<String, &'static str>,
}

fn findOpSpec(op: &str) -> Option<&'static OperationSpec> {
    musicOps.iter().find(|s| s.op == op)
}

fn makeSunoProfile(op: &'static str, plugin: &str) -> MusicProfile {
    let spec = findOpSpec(op).expect("known music op");
    let params = spec
        .required
        .iter()
        .chain(spec.optional.iter())
        .copied()
        .filter(|&p| {
            p != "mode"
                && !(p == "soundTempo" && op == "generate")
                && !(p == "grabLyrics" && plugin == "ttapi")
        })
        .collect();
    let keys = if op == "sounds" {
        Some(if plugin == "ttapi" {
            ttapiSoundKeys
                .iter()
                .copied()
                .filter(|k| soundKeys.contains(k))
                .collect()
        } else {
            soundKeys.to_vec()
        })
    } else {
        None
    };
    let directSource = matches!(
        op,
        "cover"
            | "extend"
            | "replace_section"
            | "add_vocals"
            | "add_instrumental"
            | "mashup"
            | "inspire"
            | "vocal_separation"
            | "stem_separation"
            | "stem_extract"
    );
    MusicProfile {
        family: "suno",
        op,
        params,
        directSource,
        durationMax: None,
        customOnly: false,
        instrumentalOnly: false,
        simpleMode: (plugin == "kie" && op == "generate").then_some(false),
        continueAt: (plugin == "ttapi" && op == "extend").then_some(ContinueAtRule {
            required: true,
            min: 1.0,
            minExclusive: false,
        }),
        soundKeys: keys,
        grabLyrics: (op == "sounds").then_some(plugin != "ttapi"),
    }
}

fn hasChannelSuffix(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() >= 2 && bytes[bytes.len() - 2] == b'-' && matches!(bytes[bytes.len() - 1], b'1' | b'2' | b'3') {
        return true;
    }
    bytes.len() >= 3
        && bytes[bytes.len() - 3] == b'-'
        && bytes[bytes.len() - 2] == b'0'
        && matches!(bytes[bytes.len() - 1], b'1' | b'2' | b'3')
}

static catalog: LazyLock<MusicCatalogData> = LazyLock::new(|| {
    let mut profiles: HashMap<String, MusicProfile> = HashMap::new();
    let mut boundVersions: HashMap<String, &'static str> = HashMap::new();

    for (id, family, op, params, durationMax) in [
        (
            "music-lyria3pro-generate",
            "l3p",
            "generate",
            vec!["prompt", "title", "style", "lyrics", "instrumental", "duration", "soundTempo"],
            Some(240.0),
        ),
        (
            "music-lyria35-generate",
            "l35",
            "generate",
            vec!["prompt", "title", "style", "lyrics", "instrumental", "duration", "soundTempo"],
            Some(240.0),
        ),
        (
            "music-qw-generate",
            "qw",
            "generate",
            vec!["prompt", "title", "style", "lyrics", "instrumental"],
            None,
        ),
        (
            "music-qw-cover",
            "qw",
            "cover",
            vec!["prompt", "title", "style", "lyrics", "instrumental"],
            None,
        ),
    ] {
        let p = MusicProfile {
            family,
            op,
            params,
            directSource: id == "music-qw-cover",
            durationMax,
            customOnly: false,
            instrumentalOnly: false,
            simpleMode: None,
            continueAt: None,
            soundKeys: None,
            grabLyrics: None,
        };
        profiles.insert(id.to_owned(), p.clone());
        profiles.insert(format!("{id}-2"), p);
    }

    for id in [
        "music-music3",
        "music-music3-generate",
        "music-v3",
        "music-v3-generate",
        "music-music3-instrumental",
        "music-v3-instrumental",
        "music-minimax",
        "music-minimax-generate",
        "music-minimax-instrumental",
    ] {
        let instrumentalOnly = id.ends_with("-instrumental");
        profiles.insert(
            id.to_owned(),
            MusicProfile {
                family: if instrumentalOnly { "m3i" } else { "m3" },
                op: "generate",
                params: vec!["prompt", "title", "style", "lyrics", "instrumental", "duration"],
                directSource: false,
                durationMax: Some(300.0),
                customOnly: true,
                instrumentalOnly,
                simpleMode: None,
                continueAt: None,
                soundKeys: None,
                grabLyrics: None,
            },
        );
    }

    let commonOps = [
        "generate",
        "sounds",
        "extend",
        "cover",
        "add_vocals",
        "add_instrumental",
        "mashup",
        "replace_section",
    ];
    let ttapiOps = ["generate", "sounds", "extend", "cover", "inspire"];
    let independentOps = [
        "lyrics",
        "boost_style",
        "vocal_separation",
        "stem_separation",
        "stem_extract",
    ];

    for prefix in ["music", "suno"] {
        for (family, version) in [
            ("v6", "V6"),
            ("v6mini", "V6_MINI"),
            ("v6-mini", "V6_MINI"),
            ("v6wild", "V6_WILD"),
            ("v6-wild", "V6_WILD"),
        ] {
            for (ops, suffixes) in [
                (commonOps.as_slice(), &["", "-1", "-01", "-3", "-03"][..]),
                (ttapiOps.as_slice(), &["-2", "-02"][..]),
            ] {
                for &op in ops {
                    for &suffix in suffixes {
                        let id = format!("{prefix}-{family}-{}{suffix}", op.replace('_', "-"));
                        let plugin = match suffix {
                            "-2" | "-02" => "ttapi",
                            "-3" | "-03" => "sunoapi",
                            _ => "kie",
                        };
                        let mut p = makeSunoProfile(op, plugin);
                        if op == "generate" {
                            p.durationMax = Some(360.0);
                        }
                        profiles.insert(id.clone(), p);
                        boundVersions.insert(id, version);
                    }
                }
            }
        }
        for &op in &independentOps {
            for &suffix in &["-1", "-01", "-3", "-03"] {
                let id = format!("{prefix}-{}{suffix}", op.replace('_', "-"));
                let plugin = if matches!(suffix, "-1" | "-01") {
                    "kie"
                } else {
                    "sunoapi"
                };
                profiles.insert(id, makeSunoProfile(op, plugin));
            }
        }
        for &op in &["lyrics", "boost_style", "speech"] {
            for &suffix in &["-2", "-02"] {
                let id = format!("{prefix}-{}{suffix}", op.replace('_', "-"));
                profiles.insert(id, makeSunoProfile(op, "ttapi"));
            }
        }
        for &op in ttapiOps
            .iter()
            .chain(["lyrics", "boost_style", "speech"].iter())
        {
            let id = format!("{prefix}-{}", op.replace('_', "-"));
            profiles.insert(id, makeSunoProfile(op, "ttapi"));
        }
    }

    let snapshot: Vec<(String, MusicProfile)> = profiles
        .iter()
        .filter(|(id, _)| hasChannelSuffix(id))
        .map(|(id, p)| (id.clone(), p.clone()))
        .collect();
    for (id, p) in snapshot {
        let alias = format!("{id}-aitreez");
        profiles.insert(alias.clone(), p);
        if let Some(&ver) = boundVersions.get(&id) {
            boundVersions.insert(alias, ver);
        }
    }

    MusicCatalogData {
        profiles,
        boundVersions,
    }
});

pub fn sourceBounds(op: &str) -> (usize, usize) {
    match op {
        "mashup" => (2, 2),
        "inspire" => (1, 4),
        "generate" | "lyrics" | "boost_style" | "sounds" | "speech" => (0, 0),
        _ => (1, 1),
    }
}

/// 对照 `packages/music/src/catalog.ts` 的 `getDirectMusicCapabilities`。
pub fn getDirectMusicCapabilities(
    modelId: &str,
    declaration: Option<&Value>,
    directSourceEnabled: bool,
) -> Option<Value> {
    let profile = catalog.profiles.get(modelId);
    let decl = declaration.and_then(Value::as_object);
    if profile.is_none() && decl.is_none() {
        return None;
    }
    let mut out = decl.cloned().unwrap_or_default();
    out.insert("modelId".into(), json!(modelId));
    if let Some(p) = profile {
        out.insert("modelFamily".into(), json!(p.family));
        out.insert("operations".into(), json!([p.op]));
        let declParams: Option<HashSet<&str>> = decl
            .and_then(|d| d.get("supportedParams"))
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect());
        let supported: Vec<&str> = p
            .params
            .iter()
            .copied()
            .filter(|param| declParams.as_ref().is_none_or(|set| set.contains(param)))
            .collect();
        out.insert("supportedParams".into(), json!(supported));
        let (minB, maxB) = sourceBounds(p.op);
        let min = decl
            .and_then(|d| d.get("sources"))
            .and_then(|s| s.get("min"))
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(minB);
        let max = decl
            .and_then(|d| d.get("sources"))
            .and_then(|s| s.get("max"))
            .and_then(Value::as_u64)
            .map(|v| v as usize)
            .unwrap_or(maxB);
        if min > max {
            return None;
        }
        let declUploadAllowed = decl
            .and_then(|d| d.get("sources"))
            .and_then(|s| s.get("upload"))
            .and_then(Value::as_bool)
            != Some(false);
        let canUpload = directSourceEnabled && max > 0 && p.directSource && declUploadAllowed;
        out.insert(
            "sources".into(),
            json!({ "min": min, "max": max, "upload": canUpload, "work": false }),
        );
        if let Some(maxDur) = p.durationMax {
            out.insert("durationMax".into(), json!(maxDur));
            out.insert("durationInteger".into(), json!(true));
        }
        if p.customOnly {
            out.insert("customOnly".into(), json!(true));
        }
        if p.instrumentalOnly {
            out.insert("instrumentalOnly".into(), json!(true));
        }
        if p.simpleMode == Some(false) {
            out.insert("simpleMode".into(), json!(false));
        }
        if let Some(rule) = &p.continueAt {
            out.insert(
                "continueAt".into(),
                json!({
                    "required": rule.required,
                    "min": rule.min,
                    "minExclusive": rule.minExclusive,
                }),
            );
        }
        if let Some(keys) = &p.soundKeys {
            out.insert("soundKeys".into(), json!(keys));
        }
        if let Some(grab) = p.grabLyrics {
            out.insert("grabLyrics".into(), json!(grab));
        }
    } else if let Some(sources) = out.get_mut("sources").and_then(Value::as_object_mut) {
        let max = sources.get("max").and_then(Value::as_u64).unwrap_or(0);
        let allowUpload =
            directSourceEnabled && max > 0 && sources.get("upload").and_then(Value::as_bool) == Some(true);
        sources.insert("upload".into(), json!(allowUpload));
        sources.insert("work".into(), json!(false));
    }
    if let Some(&ver) = catalog.boundVersions.get(modelId) {
        out.insert("version".into(), json!(ver));
    }
    out.remove("routePreference");
    let candidate = Value::Object(out);
    validateMusicCapabilities(&candidate).ok()?;
    Some(candidate)
}

fn validVariantString(s: &str) -> bool {
    !s.is_empty()
        && s == s.trim()
        && !s.bytes().any(|b| b <= 0x1f || b == 0x7f)
}

pub fn validateMusicCapabilities(value: &Value) -> Result<(), String> {
    let obj = value.as_object().ok_or("无效模型能力")?;
    let modelId = obj
        .get("modelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("无效模型能力")?;
    let _ = modelId;
    if obj
        .get("modelFamily")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err("无效模型能力".into());
    }
    let ops = obj
        .get("operations")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or("无效模型能力")?;
    if ops
        .iter()
        .any(|v| v.as_str().is_none_or(|op| findOpSpec(op).is_none()))
    {
        return Err("无效模型能力".into());
    }
    let sources = obj
        .get("sources")
        .and_then(Value::as_object)
        .ok_or("无效模型能力")?;
    let min = sources.get("min").and_then(Value::as_u64).ok_or("无效模型能力")?;
    let max = sources.get("max").and_then(Value::as_u64).ok_or("无效模型能力")?;
    if min > max
        || !sources.get("upload").is_some_and(Value::is_boolean)
        || !sources.get("work").is_some_and(Value::is_boolean)
    {
        return Err("无效模型能力".into());
    }
    if let Some(variants) = obj.get("variants") {
        let arr = variants
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or("无效模型能力")?;
        let mut seen = HashSet::new();
        for item in arr {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| validVariantString(s))
                .ok_or("无效档位字符串")?;
            if item
                .get("label")
                .and_then(Value::as_str)
                .is_none_or(|s| !validVariantString(s))
            {
                return Err("无效档位字符串".into());
            }
            if !seen.insert(id) {
                return Err("档位标识重复".into());
            }
        }
        if let Some(def) = obj.get("defaultVariantId").and_then(Value::as_str)
            && !seen.contains(def)
        {
            return Err("默认档位不存在".into());
        }
    } else if obj.get("defaultVariantId").is_some() {
        return Err("默认档位不存在".into());
    }
    Ok(())
}

/// 对照 `packages/music/src/validation.ts` 的 `resolveMusicVariant`。
pub fn resolveMusicVariant(model: &Value, variantId: Option<&str>) -> Result<Value, String> {
    validateMusicCapabilities(model)?;
    if let Some(id) = variantId
        && !validVariantString(id)
    {
        return Err("无效档位字符串".into());
    }
    let obj = model.as_object().ok_or("无效模型能力")?;
    let Some(variants) = obj.get("variants").and_then(Value::as_array) else {
        if variantId.is_some() {
            return Err("模型未声明档位".into());
        }
        return Ok(model.clone());
    };
    let target = variantId
        .or_else(|| obj.get("defaultVariantId").and_then(Value::as_str))
        .or_else(|| variants.first().and_then(|v| v.get("id")).and_then(Value::as_str))
        .ok_or("模型不支持所选档位")?;
    let variant = variants
        .iter()
        .find(|v| v.get("id").and_then(Value::as_str) == Some(target))
        .ok_or("模型不支持所选档位")?;
    let mut out = obj.clone();
    match variant.get("version") {
        Some(ver) if !ver.is_null() => {
            out.insert("version".into(), ver.clone());
        }
        _ => {
            out.remove("version");
        }
    }
    Ok(Value::Object(out))
}

fn checkFiniteRange(val: &Value, min: f64, max: f64) -> bool {
    val.as_f64()
        .is_some_and(|n| n.is_finite() && n >= min && n <= max)
}

fn checkBaseMusicShape(input: &Map<String, Value>) -> Result<(), String> {
    for key in input.keys() {
        if !matches!(key.as_str(), "op" | "modelId" | "variantId" | "sources")
            && !fieldNames.contains(&key.as_str())
        {
            return Err(format!("不支持的字段 {key}"));
        }
    }
    let op = input
        .get("op")
        .and_then(Value::as_str)
        .ok_or("缺少音乐操作类型")?;
    if findOpSpec(op).is_none() {
        return Err("无效音乐操作类型".into());
    }
    if input
        .get("modelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_none_or(str::is_empty)
    {
        return Err("缺少模型标识".into());
    }
    if let Some(v) = input.get("variantId")
        && v.as_str().is_none_or(|s| !validVariantString(s))
    {
        return Err("无效档位字符串".into());
    }
    if let Some(v) = input.get("mode")
        && !matches!(v.as_str(), Some("simple" | "custom"))
    {
        return Err("无效创作模式".into());
    }
    for k in [
        "prompt",
        "title",
        "style",
        "lyrics",
        "fullLyrics",
        "negativeTags",
        "stemName",
        "soundKey",
    ] {
        if let Some(v) = input.get(k)
            && !v.is_string()
        {
            return Err(format!("字段 {k} 类型无效"));
        }
    }
    for k in ["instrumental", "soundLoop", "grabLyrics", "backgroundMusic"] {
        if let Some(v) = input.get(k)
            && !v.is_boolean()
        {
            return Err(format!("字段 {k} 类型无效"));
        }
    }
    if let Some(v) = input.get("vocalGender")
        && !matches!(v.as_str(), Some("m" | "f"))
    {
        return Err("无效人声性别".into());
    }
    for k in ["styleWeight", "weirdnessConstraint", "audioWeight"] {
        if let Some(v) = input.get(k)
            && !checkFiniteRange(v, 0.0, 1.0)
        {
            return Err(format!("字段 {k} 超出范围"));
        }
    }
    if let Some(v) = input.get("duration")
        && !checkFiniteRange(v, 1.0, 360.0)
    {
        return Err("duration 超出范围".into());
    }
    if let Some(v) = input.get("variety")
        && !matches!(v.as_i64(), Some(0..=4))
    {
        return Err("variety 无效".into());
    }
    for k in ["continueAt", "infillStartS", "infillEndS"] {
        if let Some(v) = input.get(k)
            && !v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0)
        {
            return Err(format!("字段 {k} 无效"));
        }
    }
    if let Some(v) = input.get("soundTempo")
        && !v.as_i64().is_some_and(|n| (1..=300).contains(&n))
    {
        return Err("soundTempo 超出范围".into());
    }
    if let Some(sources) = input.get("sources") {
        let arr = sources.as_array().ok_or("来源格式无效")?;
        for item in arr {
            let obj = item.as_object().ok_or("来源格式无效")?;
            match obj.get("kind").and_then(Value::as_str) {
                Some("work") => {
                    if obj.len() != 3
                        || obj
                            .get("taskId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .is_none_or(str::is_empty)
                        || obj.get("clip").and_then(Value::as_i64).is_none_or(|c| c < 0)
                    {
                        return Err("作品来源格式无效".into());
                    }
                }
                Some("upload") => {
                    if obj.len() != 2
                        || obj
                            .get("uploadId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .is_none_or(str::is_empty)
                    {
                        return Err("上传来源格式无效".into());
                    }
                }
                _ => return Err("来源类型无效".into()),
            }
        }
    }
    Ok(())
}

/// 对照 `packages/music/src/validation.ts` 的 `musicInputSchema`。
pub fn validateMusicInput(value: &Value) -> Result<(), String> {
    let input = value.as_object().ok_or("音乐输入参数无效")?;
    checkBaseMusicShape(input)?;
    let op = input["op"].as_str().unwrap_or_default();
    let spec = findOpSpec(op).ok_or("无效音乐操作类型")?;
    for &key in fieldNames {
        if input.contains_key(key)
            && !spec.required.contains(&key)
            && !spec.optional.contains(&key)
        {
            return Err(format!("操作不支持 {key}"));
        }
    }
    for &key in spec.required {
        match input.get(key) {
            None => return Err(format!("缺少必填项 {key}")),
            Some(Value::String(s)) if s.trim().is_empty() => {
                return Err(format!("缺少必填项 {key}"));
            }
            _ => {}
        }
    }
    let nonEmpty = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty())
    };
    let simple = op == "generate" && input.get("mode").and_then(Value::as_str) == Some("simple");
    if op == "generate" {
        if input.get("mode").is_none() {
            return Err("缺少创作模式".into());
        }
        if simple {
            if !nonEmpty("prompt") {
                return Err("请填写创作灵感".into());
            }
            for k in [
                "title",
                "style",
                "lyrics",
                "negativeTags",
                "styleWeight",
                "weirdnessConstraint",
                "audioWeight",
                "variety",
            ] {
                if input.contains_key(k) {
                    return Err(format!("简单模式不支持 {k}"));
                }
            }
        } else {
            if input.contains_key("prompt") {
                return Err("自定义模式不支持 prompt".into());
            }
            let instrumental = input.get("instrumental").and_then(Value::as_bool) == Some(true);
            if !nonEmpty("title")
                || (!nonEmpty("style") && !nonEmpty("lyrics") && !nonEmpty("negativeTags"))
                || (!instrumental && !nonEmpty("lyrics"))
            {
                return Err("自定义创作缺少标题、风格或歌词".into());
            }
        }
    }
    if input.get("instrumental").and_then(Value::as_bool) == Some(true) {
        for k in ["lyrics", "vocalGender", "audioWeight"] {
            if input.contains_key(k) {
                return Err(format!("纯音乐不支持 {k}"));
            }
        }
    }
    if op == "inspire" && !nonEmpty("style") && !nonEmpty("lyrics") {
        return Err("请填写音乐风格或歌词".into());
    }
    let sources = input
        .get("sources")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let (minS, maxS) = sourceBounds(op);
    if sources.len() < minS || sources.len() > maxS {
        return Err("来源数量不符合操作要求".into());
    }
    let firstKind = sources.first().and_then(|s| s.get("kind")).and_then(Value::as_str);
    if sources.iter().any(|s| {
        let kind = s.get("kind").and_then(Value::as_str);
        kind != firstKind || (op == "inspire" && kind == Some("work"))
    }) {
        return Err("来源类型不符合操作要求".into());
    }
    let promptLimit = match op {
        "sounds" => 500,
        "speech" => 5000,
        _ => 3000,
    };
    for (k, maxLen) in [
        ("title", 80usize),
        ("style", 1000),
        ("lyrics", 5000),
        ("fullLyrics", 5000),
        ("negativeTags", 1000),
        ("prompt", promptLimit),
        ("stemName", 64),
    ] {
        if let Some(s) = input.get(k).and_then(Value::as_str)
            && s.trim().chars().count() > maxLen
        {
            return Err(format!("{k} 超出长度限制"));
        }
    }
    if op == "replace_section"
        && let (Some(start), Some(end)) = (
            input.get("infillStartS").and_then(Value::as_f64),
            input.get("infillEndS").and_then(Value::as_f64),
        )
        && (end - start < 10.0 || end - start > 60.0)
    {
        return Err("替换片段需为 10–60 秒".into());
    }
    if op == "stem_extract"
        && !input
            .get("stemName")
            .and_then(Value::as_str)
            .is_some_and(|name| stemNames.contains(&name))
    {
        return Err("无效分轨名称".into());
    }
    Ok(())
}

/// 对照 `packages/music/src/validation.ts` 的 `musicInputForModelSchema`。
pub fn validateMusicInputForModel(capabilities: &Value, inputValue: &Value) -> Result<(), String> {
    validateMusicCapabilities(capabilities)?;
    validateMusicInput(inputValue)?;
    let cap = capabilities.as_object().ok_or("无效模型能力")?;
    let input = inputValue.as_object().ok_or("音乐输入参数无效")?;
    let modelId = input["modelId"].as_str().unwrap_or_default().trim();
    let capModelId = cap["modelId"].as_str().unwrap_or_default().trim();
    let op = input["op"].as_str().unwrap_or_default();
    let ops = cap["operations"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    if modelId != capModelId || !ops.iter().any(|v| v.as_str() == Some(op)) {
        return Err("模型不支持此操作".into());
    }
    if let Some(vid) = input.get("variantId").and_then(Value::as_str)
        && !cap
            .get("variants")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.get("id").and_then(Value::as_str) == Some(vid)))
    {
        return Err("模型不支持所选档位".into());
    }
    let supported: HashSet<&str> = cap
        .get("supportedParams")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for &key in fieldNames {
        if input.contains_key(key) && key != "mode" && !supported.contains(key) {
            return Err(format!("模型不支持 {key}"));
        }
    }
    if cap.get("simpleMode").and_then(Value::as_bool) == Some(false)
        && op == "generate"
        && input.get("mode").and_then(Value::as_str) == Some("simple")
    {
        return Err("当前模型不支持简单模式，请切换到自定义模式".into());
    }
    let sources = input
        .get("sources")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let customOnly = cap.get("customOnly").and_then(Value::as_bool) == Some(true);
    if customOnly {
        let styleNonEmpty = input
            .get("style")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if op != "generate"
            || input.get("mode").and_then(Value::as_str) != Some("custom")
            || !sources.is_empty()
            || !styleNonEmpty
        {
            return Err("模型仅支持无来源的自定义创作且需要风格".into());
        }
        for k in [
            "negativeTags",
            "vocalGender",
            "styleWeight",
            "weirdnessConstraint",
            "audioWeight",
            "variety",
        ] {
            if input.contains_key(k) {
                return Err(format!("模型不支持 {k}"));
            }
        }
    }
    if cap.get("instrumentalOnly").and_then(Value::as_bool) == Some(true)
        && input.get("instrumental").and_then(Value::as_bool) != Some(true)
    {
        return Err("模型仅支持纯音乐".into());
    }
    let minS = cap["sources"]["min"].as_u64().unwrap_or(0) as usize;
    let maxS = cap["sources"]["max"].as_u64().unwrap_or(0) as usize;
    let allowWork = cap["sources"]["work"].as_bool().unwrap_or(false);
    let allowUpload = cap["sources"]["upload"].as_bool().unwrap_or(false);
    if sources.len() < minS
        || sources.len() > maxS
        || sources.iter().any(|s| match s["kind"].as_str() {
            Some("work") => !allowWork,
            _ => !allowUpload,
        })
    {
        return Err("来源不符合模型能力".into());
    }
    if let Some(dur) = input.get("duration").and_then(Value::as_f64) {
        let maxDur = cap.get("durationMax").and_then(Value::as_f64).unwrap_or(360.0);
        let requireInt =
            cap.get("durationInteger").and_then(Value::as_bool) == Some(true) || customOnly;
        if dur > maxDur || (requireInt && dur.fract() != 0.0) {
            return Err("时长不符合模型限制".into());
        }
    }
    if op == "extend" {
        let rule = cap.get("continueAt").and_then(Value::as_object);
        let req = rule
            .and_then(|r| r.get("required"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let min = rule
            .and_then(|r| r.get("min"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        let excl = rule
            .and_then(|r| r.get("minExclusive"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        match input.get("continueAt").and_then(Value::as_f64) {
            None if req => return Err("续写起点不符合模型限制".into()),
            Some(n) if (excl && n <= min) || (!excl && n < min) => {
                return Err("续写起点不符合模型限制".into());
            }
            _ => {}
        }
    }
    if let Some(key) = input.get("soundKey").and_then(Value::as_str)
        && !cap
            .get("soundKeys")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(key)))
    {
        return Err("调性不符合模型限制".into());
    }
    if input.get("grabLyrics").and_then(Value::as_bool) == Some(true)
        && cap.get("grabLyrics").and_then(Value::as_bool) != Some(true)
    {
        return Err("模型不支持提取歌词".into());
    }
    if op == "speech" {
        let promptMax = cap.get("promptMax").and_then(Value::as_u64).unwrap_or(5000) as usize;
        let titleMax = cap.get("titleMax").and_then(Value::as_u64).unwrap_or(80) as usize;
        if input
            .get("prompt")
            .and_then(Value::as_str)
            .is_some_and(|s| s.chars().count() > promptMax)
            || input
                .get("title")
                .and_then(Value::as_str)
                .is_some_and(|s| s.chars().count() > titleMax)
        {
            return Err("语音文本超出模型限制".into());
        }
    }
    Ok(())
}

/// 校验草稿基础形态（用于 `generateMusic` 的前置校验，对齐 `musicDraftSchema`）。
pub fn validateMusicDraft(value: &Value) -> Result<(), String> {
    let input = value.as_object().ok_or("音乐输入参数无效")?;
    checkBaseMusicShape(input)
}
