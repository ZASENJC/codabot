//! 更新归档的布局版本。`version.json` 的 `layoutVersion` 随归档被已签名的 tar SHA-256 覆盖，
//! 缺省或 1 是 N5-B 之前带 Bun 的 sidecar 旧布局（旧安装与旧归档仍按它识别），2 是现行的单 Rust 宿主布局（N5-B 起产出），其余值一律拒绝。
//! 归档扫描（下载后）与解包后的目录检查（安装助手）共用同一份必需文件表。
use super::{AppTarget, Error, Result, json};
use serde::{Deserialize, Deserializer};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};

/// N5-B 之前的旧布局：Bun sidecar 与 `app/sidecar.js`。
pub const bunLayout: u32 = 1;
/// 现行的单 Rust 宿主布局：没有 Bun 与 sidecar，改为验真实宿主、助手与静态资源。
pub const nativeLayout: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    Bun,
    Native,
}

impl Layout {
    /// 缺字段视为旧的 Bun 布局；已知值之外（含 0、更大的版本）一律不当成可安装的归档。
    pub fn parse(version: Option<u32>) -> Result<Self> {
        match version {
            None | Some(bunLayout) => Ok(Self::Bun),
            Some(nativeLayout) => Ok(Self::Native),
            Some(_) => Err(Error::Conflict("更新歸檔的布局版本未知")),
        }
    }
    pub fn asU32(self) -> u32 {
        match self {
            Self::Bun => bunLayout,
            Self::Native => nativeLayout,
        }
    }
}

/// 搭配 `#[serde(default)]`：欄位缺省為 `None`，顯式 `null` 或非整數一律視為格式無效。
pub fn deserializeOptionalLayout<'de, D>(deserializer: D) -> std::result::Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    u32::deserialize(deserializer).map(Some)
}

#[derive(Debug)]
pub struct Required {
    /// 相對頂層目錄（`Coda Bot.app` 或 `CodaBot`）。
    pub path: PathBuf,
    /// 只在 Unix 检查执行位；旧的 Bun 布局不加这项要求，维持原行为。
    pub executable: bool,
}

pub fn topDir(os: &str) -> &'static str {
    AppTarget::current()
        .map(|app| app.topDir(os))
        .unwrap_or(if os == "macos" {
            "Coda Bot.app"
        } else {
            "CodaBot"
        })
}

/// `version.json` 相對頂層目錄的位置。
pub fn infoPath(os: &str) -> PathBuf {
    PathBuf::from(resources(os)).join("version.json")
}

fn resources(os: &str) -> &'static str {
    if os == "macos" {
        "Contents/Resources"
    } else {
        "Resources"
    }
}

/// 各布局在該平台上的必需檔案。ACT: 內置策略編譯進宿主可執行檔（`include_str!`），
/// 由宿主、tar 摘要與平台簽名共同覆蓋，沒有獨立檔案；若 N5-B 改為隨包檔案，在此補一行。
pub fn required(layout: Layout, os: &str) -> Result<Vec<Required>> {
    let helper = match os {
        "macos" | "linux" => "codaUpdate",
        "windows" => "codaUpdate.exe",
        _ => return Err(Error::Configuration("不支援的更新平台")),
    };
    let res = resources(os);
    let item = |path: String, executable: bool| Required {
        path: PathBuf::from(path),
        executable,
    };
    Ok(match layout {
        Layout::Bun => vec![
            item(format!("{res}/app/sidecar.js"), false),
            item(format!("{res}/app/{helper}"), false),
        ],
        Layout::Native => {
            let host = match os {
                "macos" => "Contents/MacOS/coda-desktop",
                "windows" => "bin/launcher.exe",
                _ => "bin/launcher",
            };
            let mut files = vec![
                item(host.into(), true),
                item(format!("{res}/app/{helper}"), true),
                item(format!("{res}/app/web/index.html"), false),
            ];
            if os == "macos" {
                files.push(item("Contents/Info.plist".into(), false));
            }
            files
        }
    })
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default, deserialize_with = "deserializeOptionalLayout")]
    layoutVersion: Option<u32>,
}

pub struct Archive {
    pub layout: Layout,
    /// 歸檔內 `version.json` 的原始位元組，由下載器解析其餘欄位。
    pub info: Vec<u8>,
}

struct Seen {
    usable: bool,
    executable: bool,
}

fn hasOnlyNormal(path: &Path) -> bool {
    let mut count = 0usize;
    for component in path.components() {
        if !matches!(component, Component::Normal(_)) {
            return false;
        }
        count += 1;
    }
    count > 0
}

fn matchKey(path: &Path, foldCase: bool) -> Option<String> {
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(part) = component else {
            return None;
        };
        let text = part.to_str()?;
        parts.push(if foldCase {
            text.to_ascii_lowercase()
        } else {
            text.to_owned()
        });
    }
    Some(parts.join("/"))
}

fn prepareLayoutSeen(
    top: &Path,
    os: &str,
    foldCase: bool,
) -> Result<(String, HashMap<String, Option<Seen>>)> {
    let infoKey = matchKey(&top.join(infoPath(os)), foldCase)
        .ok_or(Error::Configuration("安裝資訊路徑無效"))?;
    let mut seen = HashMap::new();
    for layout in [Layout::Bun, Layout::Native] {
        for file in required(layout, os)? {
            let key = matchKey(&top.join(file.path), foldCase)
                .ok_or(Error::Configuration("必需檔案路徑無效"))?;
            seen.insert(key, None::<Seen>);
        }
    }
    Ok((infoKey, seen))
}

fn matchAppByTopDir(firstComponent: &str, os: &str) -> Option<AppTarget> {
    for product in ["bot", "work", "harness", "science"] {
        if let Ok(app) = AppTarget::forProduct(product)
            && app.topDir(os) == firstComponent
        {
            return Some(app);
        }
    }
    None
}

fn inspectArchiveInternal(
    tar: impl Read,
    os: &str,
    fixedApp: Option<&AppTarget>,
) -> Result<(Option<AppTarget>, Archive)> {
    let foldCase = os == "windows";
    let mut detectedApp = fixedApp.cloned();
    let mut prepared = fixedApp
        .map(|app| prepareLayoutSeen(Path::new(app.topDir(os)), os, foldCase))
        .transpose()?;
    let mut info = None;
    for entry in tar::Archive::new(tar).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        if !hasOnlyNormal(&path) {
            return Err(Error::InvalidDocument("更新歸檔路徑不在程式目錄內"));
        }
        let app = match detectedApp.as_ref() {
            Some(app) => app,
            None => {
                let Some(Component::Normal(first)) = path.components().next() else {
                    return Err(Error::InvalidDocument("更新歸檔路徑不在程式目錄內"));
                };
                let Some(firstStr) = first.to_str() else {
                    return Err(Error::InvalidDocument("更新歸檔路徑不在程式目錄內"));
                };
                let Some(matched) = matchAppByTopDir(firstStr, os) else {
                    return Err(Error::InvalidDocument("更新歸檔路徑不在程式目錄內"));
                };
                prepared = Some(prepareLayoutSeen(Path::new(matched.topDir(os)), os, foldCase)?);
                detectedApp.insert(matched)
            }
        };
        let top = Path::new(app.topDir(os));
        if !path.starts_with(top) {
            return Err(Error::InvalidDocument("更新歸檔路徑不在程式目錄內"));
        }
        let (infoKey, seen) = prepared
            .as_mut()
            .ok_or(Error::Configuration("安裝資訊路徑無效"))?;
        let key = matchKey(&path, foldCase);
        if key.as_deref() == Some(infoKey.as_str()) {
            if info.is_some()
                || !entry.header().entry_type().is_file()
                || entry.size() == 0
                || entry.size() > 65536
            {
                return Err(Error::InvalidDocument("安裝資訊重複或無效"));
            }
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            info = Some(data);
        } else if let Some(slot) = key.as_deref().and_then(|k| seen.get_mut(k)) {
            let usable = entry.header().entry_type().is_file() && entry.size() > 0;
            let executable = entry.header().mode().is_ok_and(|mode| mode & 0o111 != 0);
            if slot.replace(Seen { usable, executable }).is_some() {
                return Err(Error::InvalidDocument("必需檔案在歸檔中重複"));
            }
        }
    }
    let info = info.ok_or(Error::Conflict("更新歸檔缺少安裝資訊"))?;
    let app = detectedApp.as_ref().ok_or(Error::Conflict("更新歸檔缺少安裝資訊"))?;
    let top = Path::new(app.topDir(os));
    let (_, seen) = prepared
        .as_ref()
        .ok_or(Error::Configuration("必需檔案路徑無效"))?;
    let layout = Layout::parse(json::<Probe>(&info, 65536)?.layoutVersion)?;
    for file in required(layout, os)? {
        let key = matchKey(&top.join(&file.path), foldCase)
            .ok_or(Error::Configuration("必需檔案路徑無效"))?;
        let found = seen.get(&key).and_then(Option::as_ref);
        if !found.is_some_and(|f| f.usable && (!file.executable || os == "windows" || f.executable))
        {
            return Err(Error::Conflict("更新歸檔缺少該布局必需的檔案"));
        }
    }
    Ok((detectedApp, Archive { layout, info }))
}

/// 掃描未壓縮 tar（不解包）：找出 `version.json`，依其布局版本逐項核對必需檔案是
/// 非空的一般檔案（連結、目錄、空檔都不算，重複項及越界路徑一律拒絕）；原生布局在 Unix 上還要有執行位。
pub fn inspectArchive(tar: impl Read, os: &str) -> Result<Archive> {
    let app = AppTarget::current()?;
    inspectArchiveForApp(tar, os, &app)
}

/// 依指定 `AppTarget` 掃描未壓縮 tar 並核對其頂層程式目錄與必需檔案。
pub fn inspectArchiveForApp(tar: impl Read, os: &str, app: &AppTarget) -> Result<Archive> {
    let (_, archive) = inspectArchiveInternal(tar, os, Some(app))?;
    Ok(archive)
}

/// 按歸檔首個項目頂層目錄識別所屬已知 `AppTarget` 後完成布局與必需檔案核對。
pub fn inspectArchiveAnyApp(tar: impl Read, os: &str) -> Result<(AppTarget, Archive)> {
    let (app, archive) = inspectArchiveInternal(tar, os, None)?;
    let app = app.ok_or(Error::Conflict("更新歸檔缺少安裝資訊"))?;
    Ok((app, archive))
}

/// 解包後的檢查：不跟隨連結，每項須是非空一般檔，原生布局在 Unix 上須帶執行位。
pub fn checkTree(layout: Layout, os: &str, app: &Path) -> Result<()> {
    for file in required(layout, os)? {
        let meta = fs::symlink_metadata(app.join(&file.path))
            .map_err(|_| Error::Conflict("新版缺少該布局必需的檔案"))?;
        if !meta.is_file() || meta.len() == 0 || (file.executable && !hasExecuteBit(&meta)) {
            return Err(Error::Conflict("新版必需檔案不是有效的一般檔案"));
        }
    }
    Ok(())
}

#[cfg(unix)]
fn hasExecuteBit(meta: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn hasExecuteBit(_: &fs::Metadata) -> bool {
    true
}
