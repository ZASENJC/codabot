//! DXT/MCPB 0.1–0.3 的预览、导入与删除，对应 `utils/mcp/dxt.ts`。
//!
//! 这里只处理包与目录。`mcpServers`、`mcpBundles` 的写入由 Bun 完成；写入失败时由它要求删除目录。
use super::{
    McpError,
    archive::{self, File},
    config::{self, Pairs, length},
};
use crate::tools::trimJs;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value, json};
use std::{
    collections::HashMap,
    fs, io,
    io::Write,
    path::{Component, Path, PathBuf},
};
use uuid::Uuid;

pub(crate) const packageLimit: usize = 50 * 1024 * 1024;
const unpackedLimit: usize = 200 * 1024 * 1024;
const entryLimit: usize = 20_000;
const manifestLimit: usize = 1024 * 1024;
const optionLimit: usize = 128;
const bundleDirectory: &str = "mcpBundles";

#[cfg(windows)]
const platform: &str = "win32";
#[cfg(target_os = "macos")]
const platform: &str = "darwin";
#[cfg(not(any(windows, target_os = "macos")))]
const platform: &str = "linux";

fn invalid(message: impl Into<String>) -> McpError {
    McpError::invalid(message)
}

fn failed(error: io::Error) -> McpError {
    McpError::new(500, format!("DXT 文件操作失败：{error}"))
}

/// 与 zod 的 `.optional()` 一致：字段可以缺省，但不能是 null。
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(untagged)]
enum UserValue {
    Text(String),
    Number(Number),
    Flag(bool),
    List(Vec<String>),
}

impl UserValue {
    fn bounded(&self) -> bool {
        let text = |text: &String| length(text) <= 8192 && !text.contains('\0');
        match self {
            Self::Text(value) => text(value),
            Self::List(items) => items.len() <= 256 && items.iter().all(text),
            Self::Number(_) | Self::Flag(_) => true,
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum OptionType {
    String,
    Number,
    Boolean,
    Directory,
    File,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct UserOption {
    #[serde(rename = "type")]
    kind: OptionType,
    title: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    description: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    required: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    default: Option<UserValue>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    sensitive: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    multiple: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    min: Option<f64>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    max: Option<f64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Override {
    #[serde(default, deserialize_with = "present")]
    command: Option<String>,
    #[serde(default, deserialize_with = "present")]
    args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    env: Option<Map<String, Value>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LaunchConfig {
    command: String,
    #[serde(default, deserialize_with = "present")]
    args: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    env: Option<Map<String, Value>>,
    #[serde(default, deserialize_with = "present")]
    platform_overrides: Option<HashMap<String, Override>>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum ServerType {
    Node,
    Python,
    Binary,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BundleServer {
    #[serde(rename = "type")]
    kind: ServerType,
    entry_point: String,
    mcp_config: LaunchConfig,
}

#[derive(Deserialize)]
struct Author {
    name: String,
}

#[derive(Deserialize)]
struct Compatibility {
    #[serde(default, deserialize_with = "present")]
    platforms: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Manifest {
    #[serde(default, deserialize_with = "present")]
    dxt_version: Option<String>,
    #[serde(default, deserialize_with = "present")]
    manifest_version: Option<String>,
    name: String,
    #[serde(default, deserialize_with = "present")]
    display_name: Option<String>,
    version: String,
    description: String,
    author: Author,
    server: BundleServer,
    #[serde(default, deserialize_with = "present")]
    compatibility: Option<Compatibility>,
    #[serde(default, deserialize_with = "present")]
    user_config: Option<Map<String, Value>>,
}

/// 启动配置的字段上限，与导入后服务配置的上限相同。
fn bounded(
    command: Option<&str>,
    args: Option<&Vec<String>>,
    env: Option<&Map<String, Value>>,
) -> bool {
    let text = |text: &str| length(text) <= 8192 && !text.contains('\0');
    command.is_none_or(|command| text(command) && !trimJs(command).is_empty())
        && args.is_none_or(|args| args.len() <= 256 && args.iter().all(|arg| text(arg)))
        && env.is_none_or(|env| config::record(&Value::Object(env.clone())).is_some())
}

impl Manifest {
    fn check(&self) -> Result<(), McpError> {
        let within = |text: &str, min: usize, max: usize| (min..=max).contains(&length(text));
        let base = &self.server.mcp_config;
        let platforms = |name: &str| matches!(name, "win32" | "darwin" | "linux");
        let field = if !within(&self.name, 1, 100) {
            "name"
        } else if !self
            .display_name
            .as_deref()
            .is_none_or(|n| within(n, 1, 100))
        {
            "display_name"
        } else if !within(&self.version, 1, 100) {
            "version"
        } else if !within(&self.description, 0, 4000) {
            "description"
        } else if self.author.name.is_empty() {
            "author.name"
        } else if !within(&self.server.entry_point, 1, 1024) {
            "server.entry_point"
        } else if !bounded(Some(&base.command), base.args.as_ref(), base.env.as_ref())
            || !base.platform_overrides.iter().flatten().all(|(name, o)| {
                platforms(name) && bounded(o.command.as_deref(), o.args.as_ref(), o.env.as_ref())
            })
        {
            "server.mcp_config"
        } else if !self
            .compatibility
            .as_ref()
            .and_then(|c| c.platforms.as_ref())
            .is_none_or(|names| names.iter().all(|name| platforms(name)))
        {
            "compatibility.platforms"
        } else {
            return Ok(());
        };
        Err(invalid(format!("DXT 清单格式无效：{field}")))
    }
}

enum Variable {
    One(String),
    Many(Vec<String>),
}

type Variables = HashMap<String, Variable>;

fn systemVariables(home: &Path) -> Variables {
    // ACT: Linux 优先读取 XDG user-dirs.dirs 本地化目录；其他平台与未配置项回退到宿主默认用户目录，重定向目录可在导入表单改写。
    let directory = |xdgKey: &str, name: &str| {
        #[cfg(target_os = "linux")]
        if let Some(resolved) = coda_core::linuxEnv::xdgUserDir(xdgKey, name) {
            return resolved.to_string_lossy().into_owned();
        }
        #[cfg(not(target_os = "linux"))]
        let _ = xdgKey;
        home.join(name).to_string_lossy().into_owned()
    };
    let separator = std::path::MAIN_SEPARATOR.to_string();
    [
        ("HOME", home.to_string_lossy().into_owned()),
        ("DESKTOP", directory("XDG_DESKTOP_DIR", "Desktop")),
        ("DOCUMENTS", directory("XDG_DOCUMENTS_DIR", "Documents")),
        ("DOWNLOADS", directory("XDG_DOWNLOAD_DIR", "Downloads")),
        ("pathSeparator", separator.clone()),
        ("/", separator),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), Variable::One(value)))
    .collect()
}

/// 依次取出 `${键}`；返回各段之前的原文、键以及剩余部分。
fn placeholder(text: &str) -> Option<(&str, &str, &str)> {
    let start = text.find("${")?;
    let close = text[start + 2..].find('}')?;
    Some((
        &text[..start],
        &text[start + 2..start + 2 + close],
        &text[start + close + 3..],
    ))
}

fn replace(value: &str, variables: &Variables) -> Result<String, McpError> {
    let mut stripped = String::new();
    let mut rest = value;
    while let Some((before, _, after)) = placeholder(rest) {
        stripped.push_str(before);
        rest = after;
    }
    stripped.push_str(rest);
    if stripped.contains("${") {
        return Err(invalid("DXT 包包含不完整的变量表达式"));
    }
    let mut result = String::new();
    let mut rest = value;
    while let Some((before, key, after)) = placeholder(rest) {
        result.push_str(before);
        match variables.get(key) {
            Some(Variable::One(replacement)) => result.push_str(replacement),
            Some(Variable::Many(_)) => {
                return Err(invalid(format!(
                    "DXT 多值配置只能作为独立启动参数使用：{key}"
                )));
            }
            None => {
                return Err(invalid(format!(
                    "DXT 包包含未支持的变量或未填写的配置：{key}"
                )));
            }
        }
        rest = after;
    }
    result.push_str(rest);
    Ok(result)
}

struct Package {
    files: Vec<File>,
    manifest: Manifest,
    options: Vec<(String, UserOption)>,
}

impl Package {
    fn has(&self, path: &str) -> bool {
        self.files.iter().any(|file| file.path == path)
    }
}

fn decode(fileName: &str, content: &str) -> Result<Vec<u8>, McpError> {
    if !cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        return Err(invalid(
            "当前移动端不支持安装本地 DXT，请在桌面端或服务器本机导入",
        ));
    }
    let extension = Path::new(fileName)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    if length(fileName) > 128
        || fileName.contains(['\\', '/'])
        || !(matches!(extension.as_deref(), Some("dxt" | "mcpb"))
            || fileName.eq_ignore_ascii_case(".dxt")
            || fileName.eq_ignore_ascii_case(".mcpb"))
    {
        return Err(invalid("请选择 .dxt 或 .mcpb 文件"));
    }
    if content.len() > packageLimit.div_ceil(3) * 4 {
        return Err(McpError::new(413, "DXT 压缩包不能超过 50 MB"));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(content)
        .map_err(|_| invalid("DXT 压缩包内容无效"))?;
    if bytes.is_empty() || bytes.len() > packageLimit {
        return Err(McpError::new(413, "DXT 压缩包为空或超过 50 MB"));
    }
    Ok(bytes)
}

fn options(
    source: Option<&Map<String, Value>>,
    variables: &Variables,
) -> Result<Vec<(String, UserOption)>, McpError> {
    let Some(source) = source else {
        return Ok(Vec::new());
    };
    if source.len() > optionLimit {
        return Err(invalid("DXT 最多支持 128 个配置项"));
    }
    source
        .iter()
        .map(|(key, value)| {
            let wrong = || invalid(format!("DXT 清单格式无效：user_config.{key}"));
            let mut option = UserOption::deserialize(value).map_err(|_| wrong())?;
            if !(1..=128).contains(&length(key))
                || !(1..=200).contains(&length(&option.title))
                || option
                    .description
                    .as_deref()
                    .is_some_and(|d| length(d) > 4000)
                || option.default.as_ref().is_some_and(|v| !v.bounded())
            {
                return Err(wrong());
            }
            if option.multiple == Some(true)
                && !matches!(option.kind, OptionType::File | OptionType::Directory)
            {
                return Err(invalid(format!("DXT 多值配置仅支持文件或目录：{key}")));
            }
            if option
                .min
                .zip(option.max)
                .is_some_and(|(min, max)| min > max)
            {
                return Err(invalid(format!("DXT 配置的最小值大于最大值：{key}")));
            }
            option.default = match option.default {
                Some(UserValue::Text(text)) => Some(UserValue::Text(replace(&text, variables)?)),
                Some(UserValue::List(items)) => Some(UserValue::List(
                    items
                        .iter()
                        .map(|item| replace(item, variables))
                        .collect::<Result<_, _>>()?,
                )),
                other => other,
            };
            Ok((key.clone(), option))
        })
        .collect()
}

fn read(home: &Path, fileName: &str, content: &str) -> Result<Package, McpError> {
    let bytes = decode(fileName, content)?;
    let files = archive::unzip(&bytes, unpackedLimit, entryLimit)?;
    let raw = files
        .iter()
        .find(|file| file.path == "manifest.json")
        .filter(|file| file.bytes.len() <= manifestLimit)
        .ok_or_else(|| invalid("DXT 包根目录必须包含不超过 1 MB 的 manifest.json"))?;
    let source: Value = archive::decode(&raw.bytes)
        .and_then(|text| serde_json::from_str(text).ok())
        .ok_or_else(|| invalid("DXT manifest.json 不是有效的 UTF-8 JSON"))?;
    let manifest = Manifest::deserialize(&source)
        .map_err(|error| invalid(format!("DXT 清单格式无效：{error}")))?;
    manifest.check()?;
    let version = manifest
        .manifest_version
        .as_deref()
        .or(manifest.dxt_version.as_deref());
    if !matches!(version, Some("0.1" | "0.2" | "0.3")) {
        return Err(invalid(
            "当前仅支持 DXT/MCPB 0.1、0.2、0.3 的静态 node、python 或 binary 服务",
        ));
    }
    if manifest
        .manifest_version
        .as_ref()
        .zip(manifest.dxt_version.as_ref())
        .is_some_and(|(a, b)| a != b)
    {
        return Err(invalid("DXT 清单中的规范版本不一致"));
    }
    if manifest
        .compatibility
        .as_ref()
        .and_then(|c| c.platforms.as_ref())
        .is_some_and(|names| !names.iter().any(|name| name == platform))
    {
        return Err(invalid("此 DXT 包不支持当前操作系统"));
    }
    let entry = archive::relativePath(&manifest.server.entry_point, false)
        .ok_or_else(|| invalid("DXT entry_point 必须是包内安全的相对文件路径"))?;
    let options = options(manifest.user_config.as_ref(), &systemVariables(home))?;
    let package = Package {
        files,
        manifest,
        options,
    };
    if !package.has(&entry)
        && !(package.manifest.server.kind == ServerType::Binary
            && cfg!(windows)
            && package.has(&format!("{entry}.exe")))
    {
        return Err(invalid(format!("DXT 包缺少入口文件：{entry}")));
    }
    Ok(package)
}

struct Resolved {
    command: String,
    args: Vec<String>,
    env: Pairs,
}

/// 应用当前平台的覆盖项并替换变量。独占一个参数的多值配置展开为多个参数。
fn resolve(launch: &LaunchConfig, variables: &Variables) -> Result<Resolved, McpError> {
    let current = launch
        .platform_overrides
        .as_ref()
        .and_then(|overrides| overrides.get(platform));
    let command = current
        .and_then(|o| o.command.as_ref())
        .unwrap_or(&launch.command);
    let mut args = Vec::new();
    for arg in current
        .and_then(|o| o.args.as_ref())
        .or(launch.args.as_ref())
        .into_iter()
        .flatten()
    {
        let many = placeholder(arg)
            .filter(|(before, key, after)| {
                before.is_empty() && after.is_empty() && key.starts_with("user_config.")
            })
            .and_then(|(_, key, _)| variables.get(key));
        match many {
            Some(Variable::Many(items)) => args.extend(items.iter().cloned()),
            _ => args.push(replace(arg, variables)?),
        }
    }
    let mut merged = launch.env.clone().unwrap_or_default();
    merged.extend(current.and_then(|o| o.env.clone()).unwrap_or_default());
    let env = merged
        .iter()
        .map(|(key, value)| {
            Ok((
                key.clone(),
                replace(value.as_str().unwrap_or_default(), variables)?,
            ))
        })
        .collect::<Result<_, McpError>>()?;
    Ok(Resolved {
        command: replace(command, variables)?,
        args,
        env,
    })
}

/// 预览只检查模板与声明，不启动包内代码，也不要求此时已填写必填项。
pub(crate) fn inspect(home: &Path, fileName: &str, content: &str) -> Result<Value, McpError> {
    let package = read(home, fileName, content)?;
    let mut variables = systemVariables(home);
    variables.insert("__dirname".into(), Variable::One(String::new()));
    for (key, option) in &package.options {
        let empty = if option.multiple == Some(true) {
            Variable::Many(Vec::new())
        } else {
            Variable::One(String::new())
        };
        variables.insert(format!("user_config.{key}"), empty);
    }
    resolve(&package.manifest.server.mcp_config, &variables)?;
    let userConfig = package
        .options
        .iter()
        .map(|(key, option)| {
            let mut value = serde_json::to_value(option)
                .map_err(|error| McpError::new(500, error.to_string()))?;
            value["key"] = json!(key);
            Ok(value)
        })
        .collect::<Result<Vec<_>, McpError>>()?;
    let manifest = &package.manifest;
    Ok(json!({
        "name": manifest.display_name.as_ref().unwrap_or(&manifest.name),
        "version": manifest.version,
        "description": manifest.description,
        "userConfig": userConfig,
    }))
}

/// JS 的 `String(number)`。
fn numberText(number: &Number) -> String {
    match number.as_f64() {
        Some(value) => ryu_js::Buffer::new().format(value).to_owned(),
        None => number.to_string(),
    }
}

fn userVariables(options: &[(String, UserOption)], values: &Value) -> Result<Variables, McpError> {
    let wrong = || invalid("DXT 配置值格式无效");
    let values = values.as_object().ok_or_else(wrong)?;
    let values: HashMap<&str, UserValue> = values
        .iter()
        .map(|(key, value)| {
            let value = UserValue::deserialize(value).map_err(|_| wrong())?;
            if !(1..=128).contains(&length(key)) || !value.bounded() {
                return Err(wrong());
            }
            Ok((key.as_str(), value))
        })
        .collect::<Result<_, _>>()?;
    if values
        .keys()
        .any(|key| !options.iter().any(|(name, _)| name == key))
    {
        return Err(invalid("DXT 配置中包含清单未声明的字段"));
    }
    options
        .iter()
        .map(|(key, option)| {
            let title = &option.title;
            let required = option.required == Some(true);
            let multiple = option.multiple == Some(true);
            let name = format!("user_config.{key}");
            let Some(value) = values.get(key.as_str()).or(option.default.as_ref()) else {
                if required {
                    return Err(invalid(format!("请填写 DXT 配置：{title}")));
                }
                // ACT: 可选项未填写时传空值，不把清单声明的可选项变成必填项。
                let empty = if multiple {
                    Variable::Many(Vec::new())
                } else {
                    Variable::One(String::new())
                };
                return Ok((name, empty));
            };
            let valid = match value {
                UserValue::List(_) => multiple,
                UserValue::Number(_) => !multiple && option.kind == OptionType::Number,
                UserValue::Flag(_) => !multiple && option.kind == OptionType::Boolean,
                UserValue::Text(_) => {
                    !multiple && !matches!(option.kind, OptionType::Number | OptionType::Boolean)
                }
            };
            if !valid {
                return Err(invalid(format!("DXT 配置类型不正确：{title}")));
            }
            let blank = |text: &String| trimJs(text).is_empty();
            if required
                && match value {
                    UserValue::Text(text) => blank(text),
                    UserValue::List(items) => items.is_empty() || items.iter().any(blank),
                    UserValue::Number(_) | UserValue::Flag(_) => false,
                }
            {
                return Err(invalid(format!("请填写 DXT 配置：{title}")));
            }
            if let UserValue::Number(number) = value
                && let Some(number) = number.as_f64()
                && (option.min.is_some_and(|min| number < min)
                    || option.max.is_some_and(|max| number > max))
            {
                return Err(invalid(format!("DXT 配置超出允许范围：{title}")));
            }
            let variable = match value {
                UserValue::List(items) => Variable::Many(items.clone()),
                UserValue::Text(text) => Variable::One(text.clone()),
                UserValue::Number(number) => Variable::One(numberText(number)),
                UserValue::Flag(flag) => Variable::One(flag.to_string()),
            };
            Ok((name, variable))
        })
        .collect()
}

/// 词法归一化，等价于 `path.resolve(base, value)`。
fn absolute(base: &Path, value: &str) -> PathBuf {
    let mut result = PathBuf::new();
    for part in base.join(value).components() {
        match part {
            Component::CurDir => (),
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other),
        }
    }
    result
}

fn privateDirectory(path: &Path, recursive: bool) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// 包根目录本身不能是链接或被重定向。
fn bundleRoot(data: &Path, create: bool) -> Result<Option<PathBuf>, McpError> {
    let root = data.join(bundleDirectory);
    if create {
        privateDirectory(&root, true).map_err(failed)?;
    }
    let info = match fs::symlink_metadata(&root) {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound && !create => return Ok(None),
        Err(error) => return Err(failed(error)),
    };
    if !info.is_dir()
        || dunce::canonicalize(&root).map_err(failed)?
            != dunce::canonicalize(data)
                .map_err(failed)?
                .join(bundleDirectory)
    {
        return Err(McpError::new(403, "MCP 包目录不能包含符号链接或重定向路径"));
    }
    Ok(Some(root))
}

pub(crate) fn remove(data: &Path, bundleId: &str) -> Result<(), McpError> {
    if bundleId.len() != 36 || Uuid::parse_str(bundleId).is_err() {
        return Err(McpError::new(403, "MCP 包目录标识无效"));
    }
    let Some(root) = bundleRoot(data, false)? else {
        return Ok(());
    };
    let target = root.join(bundleId);
    let info = match fs::symlink_metadata(&target) {
        Ok(info) => info,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(failed(error)),
    };
    if !info.is_dir()
        || dunce::canonicalize(&target).map_err(failed)?
            != dunce::canonicalize(&root).map_err(failed)?.join(bundleId)
    {
        return Err(McpError::new(403, "MCP 包目录不能包含符号链接或重定向路径"));
    }
    // 标准库的递归删除不跟随链接。
    fs::remove_dir_all(target).map_err(failed)
}

fn extract(directory: &Path, files: &[File]) -> io::Result<()> {
    for file in files {
        // 路径已逐段校验，目录是本次新建的，包内没有链接可供穿越。
        let target = file
            .path
            .split('/')
            .fold(directory.to_path_buf(), |path, part| path.join(part));
        if let Some(parent) = target.parent() {
            privateDirectory(parent, true)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600 | (file.mode & 0o100));
        }
        options.open(target)?.write_all(&file.bytes)?;
    }
    Ok(())
}

/// 解包到新的包目录，返回待保存的服务配置与包编号。
pub(crate) fn import(
    data: &Path,
    home: &Path,
    fileName: &str,
    content: &str,
    userConfig: &Value,
) -> Result<Value, McpError> {
    let package = read(home, fileName, content)?;
    let user = userVariables(&package.options, userConfig)?;
    let bundleId = Uuid::new_v4().to_string();
    let root = bundleRoot(data, true)?.ok_or_else(|| McpError::new(500, "无法创建 MCP 包目录"))?;
    let directory = root.join(&bundleId);
    let mut variables = systemVariables(home);
    variables.insert(
        "__dirname".into(),
        Variable::One(directory.to_string_lossy().into_owned()),
    );
    variables.extend(user);
    let mut launch = resolve(&package.manifest.server.mcp_config, &variables)?;
    let binary = package.manifest.server.kind == ServerType::Binary;
    let mut executable = None;
    if binary || launch.command.contains(['\\', '/']) && !Path::new(&launch.command).has_root() {
        let mut command = absolute(&directory, &launch.command).into_os_string();
        if binary && cfg!(windows) && !command.to_string_lossy().to_lowercase().ends_with(".exe") {
            command.push(".exe");
        }
        let command = PathBuf::from(command);
        let inside = command.strip_prefix(&directory).ok().map(|relative| {
            relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        });
        if !inside.is_some_and(|path| package.has(&path)) {
            return Err(invalid("DXT 启动文件必须存在于包内，且不能指向包外目录"));
        }
        launch.command = command.to_string_lossy().into_owned();
        executable = binary.then_some(command);
    }
    let manifest = &package.manifest;
    let env: Map<String, Value> = launch
        .env
        .into_iter()
        .map(|(key, value)| (key, Value::from(value)))
        .collect();
    let server = config::parse(&json!({
        "name": manifest.display_name.as_ref().unwrap_or(&manifest.name),
        "transport": "stdio",
        "enabled": true,
        "cwd": directory.to_string_lossy(),
        "command": launch.command,
        "args": launch.args,
        "env": env,
    }))
    .map_err(|field| invalid(format!("DXT 生成的服务配置 {field} 无效")))?;
    privateDirectory(&directory, false).map_err(failed)?;
    let written = extract(&directory, &package.files).and_then(|()| {
        #[cfg(unix)]
        if let Some(executable) = &executable {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(executable, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    });
    #[cfg(not(unix))]
    let _ = executable;
    if let Err(error) = written {
        let _ = remove(data, &bundleId);
        return Err(failed(error));
    }
    Ok(json!({"server":server.toValue(),"bundleId":bundleId}))
}
