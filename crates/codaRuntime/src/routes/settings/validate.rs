//! `PUT /api/settings/save`、`POST /api/audioTranscription/config` 与个性化接口的入参校验。
//!
//! `PUT /api/settings/save` 先用 `@coda/contracts` 导出的 Draft-7 input JSON Schema
//! （`packages/contracts/settingsSaveInput.json`）编译校验，再执行与 Zod 4 等价的字段顺序、
//! 长度语义、安全整数、URL refine、跨字段 refine 与六语文案检查；
//! 校验只读不改输入，持久化的是请求体里原始的 `settings` 对象。
//!
//! 长度口径说明：仓库锁定的 `zod@4.6.7` 中 `$ZodCheckMaxLength`（`v4/core/checks.js:272`）调用
//! `util.codePointLength` 按 Unicode 码点计（对应 Rust `.chars().count()`），因此四处 Zod `.max()`
//! 用 `.chars().count()`；而 `isValidUpdateUrl` 的 `value.length` 与 `personalization.ts` 的
//! `content.length` 按 JS UTF-16 码元计，对应处使用 `.encode_utf16().count()`。
use super::{
    super::Fail,
    zod::{
        Issues, invalidOption, invalidPattern, invalidType, tooBigNumber, tooBigString,
        tooSmallNumber, typeName, unrecognizedKeys,
    },
};
use crate::{dispatch::LocaleService, tools::trimJs, turn::TurnError};
use jsonschema::Validator;
use serde_json::{Map, Value, json};
use std::sync::LazyLock;

pub(super) const maxSystemPromptLength: usize = 50_000;
const maxUpdateUrlLength: usize = 2048;
pub(super) const maxDocumentLength: usize = 20_000;
const maxAsrPathLength: usize = 4096;
const maxSafeInt: f64 = 9_007_199_254_740_991.0;

const updateSources: &[&str] = &["auto", "official", "github", "custom"];
const kernelValues: &[&str] = &["pi", "codacli"];
const newsTones: &[&str] = &["gossip", "roast", "deep"];
const asrEngines: &[&str] = &["auto", "native", "whisper"];
const personalizationDocs: &[&str] = &["memory", "agents", "persona"];
const revisionPattern: &str = "/^[a-f0-9]{64}$/";

const updateUrlRequirement: &str = "自定义更新源必须是不含账号、查询参数或锚点的 HTTP(S) 地址";
const customUrlRequired: &str = "选择自定义更新源前，请先填写有效地址";
const localPathRequired: &str = "请填写本机绝对路径";

static settingsSaveSchema: LazyLock<Validator> = LazyLock::new(|| {
    let raw = include_str!("../../../../../packages/contracts/settingsSaveInput.json");
    let schema: Value = serde_json::from_str(raw).expect("settingsSaveInput.json 无效");
    jsonschema::draft7::new(&schema).expect("编译 settingsSaveInput.json 失败")
});

/// 与 `@coda/contracts/settingsSave` 的 `isValidUpdateUrl` 等价：
/// JS `length` 按 UTF-16 码元计，前后不能有 JS 空白，WHATWG URL 仅限 http(s) 且不含非空账号/密码/查询/锚点。
pub(super) fn isValidUpdateUrl(value: &str) -> bool {
    if value.is_empty()
        || value.encode_utf16().count() > maxUpdateUrlLength
        || trimJs(value) != value
    {
        return false;
    }
    let Ok(parsed) = url::Url::parse(value) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.username().is_empty()
        && parsed.password().is_none_or(str::is_empty)
        && parsed.query().is_none_or(str::is_empty)
        && parsed.fragment().is_none_or(str::is_empty)
}

fn systemPromptTooLong(language: &str, locale: &dyn LocaleService) -> String {
    locale
        .translate(language, "系统提示词不能超过 {0} 个字符")
        .replacen("{0}", &maxSystemPromptLength.to_string(), 1)
}

/// 校验 `PUT /api/settings/save` 的原始 JSON 请求体，返回其中 `settings` 对象的只读引用。
pub(super) fn validateSettingsSave<'a>(
    body: &'a Map<String, Value>,
    language: &str,
    locale: &dyn LocaleService,
) -> Result<&'a Map<String, Value>, Fail> {
    let mut issues = Issues::new(language, locale);
    let Some(Value::Object(settings)) = body.get("settings") else {
        let received = typeName(body.get("settings"));
        issues.push("settings", &invalidType(language, "record", received), true);
        issues.push("settings", &invalidType(language, "object", received), true);
        return Err(issues.into_fail());
    };

    // 1. agentSystemPrompt
    if let Some(value) = settings.get("agentSystemPrompt") {
        match value.as_str() {
            Some(text) => {
                if text.chars().count() > maxSystemPromptLength {
                    let message = systemPromptTooLong(language, locale);
                    issues.push("settings.agentSystemPrompt", &message, false);
                }
            }
            None => issues.push(
                "settings.agentSystemPrompt",
                &invalidType(language, "string", typeName(Some(value))),
                true,
            ),
        }
    }

    // 2. desktopUpdateSource
    if let Some(value) = settings.get("desktopUpdateSource")
        && !value.as_str().is_some_and(|s| updateSources.contains(&s))
    {
        issues.push(
            "settings.desktopUpdateSource",
            &invalidOption(language, updateSources),
            true,
        );
    }

    // 3. desktopUpdateCustomUrl
    if let Some(value) = settings.get("desktopUpdateCustomUrl") {
        match value.as_str() {
            Some(text) => {
                if text.chars().count() > maxUpdateUrlLength {
                    issues.push(
                        "settings.desktopUpdateCustomUrl",
                        &tooBigString(language, maxUpdateUrlLength as u64),
                        false,
                    );
                }
                if !text.is_empty() && !isValidUpdateUrl(text) {
                    issues.push(
                        "settings.desktopUpdateCustomUrl",
                        updateUrlRequirement,
                        false,
                    );
                }
            }
            None => issues.push(
                "settings.desktopUpdateCustomUrl",
                &invalidType(language, "string", typeName(Some(value))),
                true,
            ),
        }
    }

    // 4. mcp
    if let Some(value) = settings.get("mcp") {
        match value.as_object() {
            Some(mcp) => {
                if let Some(enabled) = mcp.get("enabled")
                    && !enabled.is_boolean()
                {
                    issues.push(
                        "settings.mcp.enabled",
                        &invalidType(language, "boolean", typeName(Some(enabled))),
                        true,
                    );
                }
                if let Some(token) = mcp.get("token")
                    && !token.is_string()
                {
                    issues.push(
                        "settings.mcp.token",
                        &invalidType(language, "string", typeName(Some(token))),
                        true,
                    );
                }
                if let Some(port) = mcp.get("port") {
                    match port.as_f64() {
                        Some(n) if n.is_finite() => {
                            if n.fract() != 0.0 {
                                issues.push(
                                    "settings.mcp.port",
                                    &invalidType(language, "int", "number"),
                                    true,
                                );
                            } else {
                                if n < -maxSafeInt {
                                    issues.push(
                                        "settings.mcp.port",
                                        &tooSmallNumber(language, "int", "-9007199254740991"),
                                        false,
                                    );
                                }
                                if n > maxSafeInt {
                                    issues.push(
                                        "settings.mcp.port",
                                        &tooBigNumber(language, "int", "9007199254740991"),
                                        false,
                                    );
                                }
                                if n < 1.0 {
                                    issues.push(
                                        "settings.mcp.port",
                                        &tooSmallNumber(language, "number", "1"),
                                        false,
                                    );
                                }
                                if n > 65535.0 {
                                    issues.push(
                                        "settings.mcp.port",
                                        &tooBigNumber(language, "number", "65535"),
                                        false,
                                    );
                                }
                            }
                        }
                        _ => issues.push(
                            "settings.mcp.port",
                            &invalidType(language, "number", typeName(Some(port))),
                            true,
                        ),
                    }
                }
            }
            None => issues.push(
                "settings.mcp",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 5. workbench
    if let Some(value) = settings.get("workbench") {
        match value.as_object() {
            Some(workbench) => {
                if let Some(enabled) = workbench.get("enabled")
                    && !enabled.is_boolean()
                {
                    issues.push(
                        "settings.workbench.enabled",
                        &invalidType(language, "boolean", typeName(Some(enabled))),
                        true,
                    );
                }
            }
            None => issues.push(
                "settings.workbench",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 5b. science
    if let Some(value) = settings.get("science") {
        match value.as_object() {
            Some(science) => {
                if let Some(enabled) = science.get("enabled")
                    && !enabled.is_boolean()
                {
                    issues.push(
                        "settings.science.enabled",
                        &invalidType(language, "boolean", typeName(Some(enabled))),
                        true,
                    );
                }
            }
            None => issues.push(
                "settings.science",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 5c. news
    if let Some(value) = settings.get("news") {
        match value.as_object() {
            Some(news) => {
                if let Some(enabled) = news.get("enabled")
                    && !enabled.is_boolean()
                {
                    issues.push(
                        "settings.news.enabled",
                        &invalidType(language, "boolean", typeName(Some(enabled))),
                        true,
                    );
                }
                if let Some(useOfficial) = news.get("useOfficialFeed")
                    && !useOfficial.is_boolean()
                {
                    issues.push(
                        "settings.news.useOfficialFeed",
                        &invalidType(language, "boolean", typeName(Some(useOfficial))),
                        true,
                    );
                }
                if let Some(disabled) = news.get("disabledChannels") {
                    match disabled.as_array() {
                        Some(arr) => {
                            if arr.len() > 32 {
                                issues.push(
                                    "settings.news.disabledChannels",
                                    &tooBigNumber(language, "array", "32"),
                                    false,
                                );
                            }
                            for (idx, elem) in arr.iter().enumerate() {
                                let path = format!("settings.news.disabledChannels.{idx}");
                                match elem.as_str() {
                                    Some(ch) => {
                                        if ch.chars().count() > 64 {
                                            issues.push(&path, &tooBigString(language, 64), false);
                                        }
                                    }
                                    None => issues.push(
                                        &path,
                                        &invalidType(language, "string", typeName(Some(elem))),
                                        true,
                                    ),
                                }
                            }
                        }
                        None => issues.push(
                            "settings.news.disabledChannels",
                            &invalidType(language, "array", typeName(Some(disabled))),
                            true,
                        ),
                    }
                }
                if let Some(tone) = news.get("defaultTone")
                    && !tone.as_str().is_some_and(|s| newsTones.contains(&s))
                {
                    issues.push(
                        "settings.news.defaultTone",
                        &invalidOption(language, newsTones),
                        true,
                    );
                }
                if let Some(cloudUrl) = news.get("cloudBaseUrl") {
                    match cloudUrl.as_str() {
                        Some(text) => {
                            if text.chars().count() > maxUpdateUrlLength {
                                issues.push(
                                    "settings.news.cloudBaseUrl",
                                    &tooBigString(language, maxUpdateUrlLength as u64),
                                    false,
                                );
                            }
                            if !text.is_empty() && !isValidUpdateUrl(text) {
                                issues.push(
                                    "settings.news.cloudBaseUrl",
                                    updateUrlRequirement,
                                    false,
                                );
                            }
                        }
                        None => issues.push(
                            "settings.news.cloudBaseUrl",
                            &invalidType(language, "string", typeName(Some(cloudUrl))),
                            true,
                        ),
                    }
                }
            }
            None => issues.push(
                "settings.news",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 6. agent
    if let Some(value) = settings.get("agent") {
        match value.as_object() {
            Some(agent) => {
                if let Some(kernel) = agent.get("kernel")
                    && !kernel.as_str().is_some_and(|s| kernelValues.contains(&s))
                {
                    issues.push(
                        "settings.agent.kernel",
                        &invalidOption(language, kernelValues),
                        true,
                    );
                }
            }
            None => issues.push(
                "settings.agent",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 6b. deviceLink
    if let Some(value) = settings.get("deviceLink") {
        match value.as_object() {
            Some(deviceLink) => {
                if let Some(autoStart) = deviceLink.get("autoStart")
                    && !autoStart.is_boolean()
                {
                    issues.push(
                        "settings.deviceLink.autoStart",
                        &invalidType(language, "boolean", typeName(Some(autoStart))),
                        true,
                    );
                }
                if let Some(startHidden) = deviceLink.get("startHidden")
                    && !startHidden.is_boolean()
                {
                    issues.push(
                        "settings.deviceLink.startHidden",
                        &invalidType(language, "boolean", typeName(Some(startHidden))),
                        true,
                    );
                }
            }
            None => issues.push(
                "settings.deviceLink",
                &invalidType(language, "object", typeName(Some(value))),
                true,
            ),
        }
    }

    // 7. 跨字段 refine：仅在未发生中断型类型/枚举错误时执行（与 Zod 4 一致）。
    if !issues.aborted()
        && settings.get("desktopUpdateSource").and_then(Value::as_str) == Some("custom")
        && settings
            .get("desktopUpdateCustomUrl")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
    {
        issues.push("settings.desktopUpdateCustomUrl", customUrlRequired, false);
    }

    if !issues.isEmpty() {
        return Err(issues.into_fail());
    }

    // 固定 Draft-7 JSON Schema 双重兜底：若契约 schema 新增约束而手写分支漏掉，直接拒绝。
    if !settingsSaveSchema.is_valid(&Value::Object(body.clone())) {
        return Err(Fail {
            error: TurnError::bad("参数错误"),
            data: Some(Box::new(json!([]))),
        });
    }

    Ok(settings)
}

fn isHexRevision(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DocumentKind {
    Memory,
    Agents,
    Persona,
}
impl DocumentKind {
    pub(super) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "memory" => Some(Self::Memory),
            "agents" => Some(Self::Agents),
            "persona" => Some(Self::Persona),
            _ => None,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Memory => "全局记忆",
            Self::Agents => "全局 AGENTS.md",
            Self::Persona => "Coda 人设",
        }
    }
    pub(super) fn fileName(self) -> &'static str {
        match self {
            Self::Memory => "memories/memory.md",
            Self::Agents => "AGENTS.md",
            Self::Persona => "persona.md",
        }
    }
}

pub(super) fn validatePersonalizationGet(
    query: &Map<String, Value>,
    language: &str,
    locale: &dyn LocaleService,
) -> Result<DocumentKind, Fail> {
    if let Some(doc) = query
        .get("document")
        .and_then(Value::as_str)
        .and_then(DocumentKind::parse)
    {
        return Ok(doc);
    }
    let mut issues = Issues::new(language, locale);
    issues.push("document", &invalidOption(language, personalizationDocs), true);
    Err(issues.into_fail())
}

pub(super) fn validatePersonalizationSave<'a>(
    body: &'a Map<String, Value>,
    language: &str,
    locale: &dyn LocaleService,
) -> Result<(DocumentKind, &'a str, &'a str), Fail> {
    let mut issues = Issues::new(language, locale);
    let doc = body
        .get("document")
        .and_then(Value::as_str)
        .and_then(DocumentKind::parse);
    if doc.is_none() {
        issues.push("document", &invalidOption(language, personalizationDocs), true);
    }

    let content = match body.get("content") {
        Some(Value::String(text)) => {
            if text.chars().count() > maxDocumentLength {
                issues.push(
                    "content",
                    &tooBigString(language, maxDocumentLength as u64),
                    false,
                );
            }
            Some(text.as_str())
        }
        other => {
            issues.push(
                "content",
                &invalidType(language, "string", typeName(other)),
                true,
            );
            None
        }
    };

    let revision = match body.get("revision") {
        Some(Value::String(text)) => {
            if !isHexRevision(text) {
                issues.push("revision", &invalidPattern(language, revisionPattern), false);
            }
            Some(text.as_str())
        }
        other => {
            issues.push(
                "revision",
                &invalidType(language, "string", typeName(other)),
                true,
            );
            None
        }
    };

    if !issues.isEmpty() {
        return Err(issues.into_fail());
    }
    Ok((doc.unwrap(), content.unwrap(), revision.unwrap()))
}

pub(super) fn validateClearMemories<'a>(
    body: &'a Map<String, Value>,
    language: &str,
    locale: &dyn LocaleService,
) -> Result<&'a str, Fail> {
    let mut issues = Issues::new(language, locale);
    let revision = match body.get("revision") {
        Some(Value::String(text)) => {
            if !isHexRevision(text) {
                issues.push("revision", &invalidPattern(language, revisionPattern), false);
            }
            Some(text.as_str())
        }
        other => {
            issues.push(
                "revision",
                &invalidType(language, "string", typeName(other)),
                true,
            );
            None
        }
    };
    if !issues.isEmpty() {
        return Err(issues.into_fail());
    }
    Ok(revision.unwrap())
}

pub(super) struct AudioConfig {
    pub(super) engine: String,
    pub(super) executablePath: String,
    pub(super) modelPath: String,
}

fn isAbsoluteNodePath(path: &str) -> bool {
    #[cfg(windows)]
    {
        path.starts_with('/')
            || path.starts_with('\\')
            || {
                let bytes = path.as_bytes();
                bytes.len() >= 3
                    && bytes[0].is_ascii_alphabetic()
                    && bytes[1] == b':'
                    && matches!(bytes[2], b'/' | b'\\')
            }
    }
    #[cfg(not(windows))]
    {
        path.starts_with('/')
    }
}

fn validateAsrPath(
    body: &Map<String, Value>,
    field: &str,
    issues: &mut Issues<'_>,
) -> String {
    let Some(value) = body.get(field) else {
        return String::new();
    };
    let Some(raw) = value.as_str() else {
        issues.push(
            field,
            &invalidType(issues.language(), "string", typeName(Some(value))),
            true,
        );
        return String::new();
    };
    let trimmed = trimJs(raw);
    if trimmed.chars().count() > maxAsrPathLength {
        issues.push(
            field,
            &tooBigString(issues.language(), maxAsrPathLength as u64),
            false,
        );
    }
    if !trimmed.is_empty()
        && (!isAbsoluteNodePath(trimmed) || trimmed.bytes().any(|b| b <= 0x1f))
    {
        issues.push(field, localPathRequired, false);
    }
    trimmed.to_owned()
}

/// 对应 `routes/audioTranscription/config.ts` 的 `validateFields(configSchema.shape)` 阶段（允许额外键，后续严格检查由第二阶段执行）。
pub(super) fn validateAudioFields(
    body: &Map<String, Value>,
    language: &str,
    locale: &dyn LocaleService,
) -> Result<AudioConfig, Fail> {
    let mut issues = Issues::new(language, locale);
    let engine = match body.get("engine") {
        None => "auto".to_owned(),
        Some(value) => match value.as_str() {
            Some(s) if asrEngines.contains(&s) => s.to_owned(),
            _ => {
                issues.push("engine", &invalidOption(language, asrEngines), true);
                String::new()
            }
        },
    };
    let executablePath = validateAsrPath(body, "executablePath", &mut issues);
    let modelPath = validateAsrPath(body, "modelPath", &mut issues);
    if !issues.isEmpty() {
        return Err(issues.into_fail());
    }
    Ok(AudioConfig {
        engine,
        executablePath,
        modelPath,
    })
}

/// 对应 `configSchema.parse(req.body)` 的 `strictObject` 未知键检查：返回与 `errorFromCause(ZodError)` 一致的结构化问题数组。
pub(super) fn checkAudioStrictKeys(
    body: &Map<String, Value>,
    language: &str,
) -> Result<(), Fail> {
    let unknown: Vec<&str> = body
        .keys()
        .map(String::as_str)
        .filter(|k| !matches!(*k, "engine" | "executablePath" | "modelPath"))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let message = unrecognizedKeys(language, &unknown);
    Err(Fail {
        error: TurnError::bad("参数错误"),
        data: Some(Box::new(json!([{
            "code": "unrecognized_keys",
            "keys": unknown,
            "path": [],
            "message": message,
        }]))),
    })
}
