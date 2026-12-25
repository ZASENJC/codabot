//! `dsh` 插件清单：只读 `DSH_HOME/profiles/*/package.json` 与已安装插件的 `package.json`（`KM` 设计 §5.3）。
//! 不读凭据、`.env`、`cordis.patch.yml` 与 `compatibility.json`；改动一律经 `dsh plugin --profile acp`。

use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Coda 使用的 profile。
pub const codaProfile: &str = "acp";
const maxManifestBytes: u64 = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PluginKind {
    /// 带后端能力，可以在 Coda 里用。
    Usable,
    /// 只有网页界面，在 Coda 里没有效果。
    WebOnly,
    /// 不是组合包，只是普通依赖。
    Dependency,
    /// 清单读不到。
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEntry {
    pub profile: String,
    pub name: String,
    pub version: Option<String>,
    pub description: Option<String>,
    pub enabled: bool,
    pub kind: PluginKind,
    /// 是否从 npm 源安装（只有这类能更新到最新版）。
    pub registry: bool,
    /// 展示用来源，已去掉地址里的账号与查询串。
    pub origin: String,
    /// `acp` 里已有同名插件。
    pub inCoda: bool,
}

/// `dsh` 的数据目录：`DSH_HOME`，缺省 `~/.dsh`。
pub fn dshHome() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("DSH_HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(home));
    }
    let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(key).filter(|value| !value.is_empty()).map(|home| PathBuf::from(home).join(".dsh"))
}

fn readJson(path: &Path) -> Option<Value> {
    if std::fs::metadata(path).ok()?.len() > maxManifestBytes {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// npm 包名：`name` 或 `@scope/name`。
pub fn validPluginName(name: &str) -> bool {
    let part = |text: &str| {
        !text.is_empty()
            && !text.starts_with(['.', '-', '_'])
            && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(rest) => rest.split_once('/').is_some_and(|(scope, name)| part(scope) && part(name)),
            None => part(name),
        }
}

pub fn validProfileName(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name != "node_modules"
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// 依赖写法是不是 npm 源上的版本（不含 `file:`、`link:`、git 与网址）。
fn isRegistrySpec(spec: &str) -> bool {
    !spec.contains(':') && !spec.contains('/')
}

fn displayOrigin(spec: &str) -> String {
    if isRegistrySpec(spec) {
        return "npm".to_owned();
    }
    let bare = spec.split('?').next().unwrap_or(spec);
    match bare.split_once("://") {
        Some((scheme, rest)) => {
            let host = rest.split('/').next().unwrap_or("");
            let clean = host.rsplit_once('@').map_or(rest, |(user, _)| &rest[user.len() + 1..]);
            format!("{scheme}://{clean}")
        }
        None => bare.to_owned(),
    }
}

/// 只有网页界面的判断：包声明了 `dsh.client` 且平台是 `web`，又没有命令行可用的后端标记。
/// 官方约定里这类包名以 `client-ui-` / `ui-` 开头；两个条件都满足才下结论，否则按可用处理并交给用户判断。
fn classify(name: &str, manifest: Option<&Value>) -> PluginKind {
    let Some(manifest) = manifest else { return PluginKind::Unknown };
    let dsh = &manifest["dsh"];
    if dsh["bundle"]["patch"].is_null() {
        return PluginKind::Dependency;
    }
    let short = name.rsplit('/').next().unwrap_or(name);
    let uiName = short.contains("client-ui-") || short.starts_with("ui-") || short.starts_with("dsh-ui-");
    if uiName && dsh["client"]["platform"] == "web" { PluginKind::WebOnly } else { PluginKind::Usable }
}

fn readProfile(dir: &Path, profile: &str) -> Vec<PluginEntry> {
    let Some(manifest) = readJson(&dir.join("package.json")) else { return Vec::new() };
    let bundles: Vec<&str> = manifest["dsh"]["profile"]["bundles"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(deps) = manifest["dependencies"].as_object() else { return Vec::new() };
    deps.iter()
        .filter(|(name, _)| validPluginName(name))
        .filter_map(|(name, spec)| {
            let spec = spec.as_str()?;
            let installed = readJson(&dir.join("node_modules").join(name).join("package.json"));
            let text = |key: &str| installed.as_ref()?[key].as_str().map(|value| value.chars().take(300).collect::<String>());
            Some(PluginEntry {
                profile: profile.to_owned(),
                name: name.clone(),
                version: text("version"),
                description: text("description"),
                enabled: bundles.contains(&name.as_str()),
                kind: classify(name, installed.as_ref()),
                registry: isRegistrySpec(spec),
                origin: displayOrigin(spec),
                inCoda: false,
            })
        })
        .collect()
}

/// 全部 profile 的插件，`acp` 在前。
pub fn listPlugins(home: &Path) -> Vec<PluginEntry> {
    let root = home.join("profiles");
    let mut own = readProfile(&root.join(codaProfile), codaProfile);
    let names: Vec<String> = own.iter().map(|item| item.name.clone()).collect();
    let mut profiles: Vec<String> = std::fs::read_dir(&root)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .filter(|name| name != codaProfile && validProfileName(name))
                .collect()
        })
        .unwrap_or_default();
    profiles.sort();
    for profile in profiles {
        own.extend(readProfile(&root.join(&profile), &profile));
    }
    for item in &mut own {
        item.inCoda = names.contains(&item.name);
    }
    own
}

/// 从另一个 profile 导入时交给 `dsh plugin add` 的安装参数。npm 源的插件固定到已安装的版本；本地路径换成绝对路径。
pub fn importSpec(home: &Path, profile: &str, name: &str) -> Option<String> {
    if !validProfileName(profile) || !validPluginName(name) {
        return None;
    }
    let dir = home.join("profiles").join(profile);
    let manifest = readJson(&dir.join("package.json"))?;
    let spec = manifest["dependencies"][name].as_str()?.trim();
    if isRegistrySpec(spec) {
        let installed = readJson(&dir.join("node_modules").join(name).join("package.json"));
        let version = installed.as_ref().and_then(|value| value["version"].as_str()).unwrap_or(spec);
        let safe = !version.is_empty()
            && version.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'^' | b'~'));
        return safe.then(|| format!("{name}@{version}"));
    }
    for scheme in ["file:", "link:"] {
        if let Some(path) = spec.strip_prefix(scheme) {
            let path = Path::new(path);
            let full = if path.is_absolute() { path.to_path_buf() } else { dir.join(path) };
            let full = dunce::canonicalize(full).ok()?;
            return Some(format!("{scheme}{}", full.to_string_lossy()));
        }
    }
    // git 与网址原样交给 pnpm；以 `-` 开头会被当成参数，拒绝。
    (!spec.starts_with('-') && !spec.chars().any(char::is_control)).then(|| format!("{name}@{spec}"))
}
