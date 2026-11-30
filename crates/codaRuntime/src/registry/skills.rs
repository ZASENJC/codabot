//! 原生全局技能资源读取（迁移自 `apps/desktop/server/src/utils/mcp/resources.ts` 与 `utils/skills/{catalog,files}.ts`）。
//!
//! 供对外 MCP 的 `resources/list` 与 `resources/read` 暴露 `coda://skills/<name>/<path>`。
use base64::{Engine as _, engine::general_purpose::STANDARD};
use coda_core::storage::{FileKind, ScopedFiles};
use rmcp::{
    ErrorData,
    model::{ListResourcesResult, ReadResourceResult, Resource, ResourceContents},
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

const maxSkillBytes: usize = 20 * 1024 * 1024;
const maxSkillFiles: usize = 2000;
const orderFileName: &str = ".codaOrder.json";

#[derive(Clone)]
struct ListedSkill {
    name: String,
    description: String,
    filePath: PathBuf,
    baseDir: PathBuf,
}

fn disabledSkills(data: &Path) -> HashSet<String> {
    crate::desktop::readJson(data, "settings.json")
        .ok()
        .and_then(|v| v["disabledSkills"].as_array().cloned())
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn parseFrontmatter(content: &str) -> HashMap<String, Value> {
    let text = content
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let Some(rest) = text.strip_prefix("---") else {
        return HashMap::new();
    };
    let Some(end) = rest.find("\n---") else {
        return HashMap::new();
    };
    let yamlStr = rest.get(1..end).unwrap_or("");
    serde_yaml_ng::from_str::<HashMap<String, Value>>(yamlStr).unwrap_or_default()
}

fn loadSkillsFromDir(root: &Path) -> Vec<ListedSkill> {
    let mut skills = Vec::new();
    let mut ancestors = HashSet::new();
    fn walk(root: &Path, dir: &Path, ancestors: &mut HashSet<PathBuf>, out: &mut Vec<ListedSkill>) {
        let Ok(actual) = dunce::canonicalize(dir) else {
            return;
        };
        if !ancestors.insert(actual.clone()) {
            return;
        }
        let Ok(readDir) = std::fs::read_dir(dir) else {
            ancestors.remove(&actual);
            return;
        };
        let mut entries: Vec<_> = readDir.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        if let Some(manifest) = entries.iter().find(|e| e.file_name() == "SKILL.md") {
            let path = manifest.path();
            if std::fs::metadata(&path).is_ok_and(|m| m.is_file()) {
                loadSkillFile(&path, out);
                ancestors.remove(&actual);
                return;
            }
        }
        for entry in entries {
            let name = entry.file_name();
            let Some(nameStr) = name.to_str() else {
                continue;
            };
            if nameStr.starts_with('.') || nameStr == "node_modules" {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                walk(root, &path, ancestors, out);
            } else if dir == root && meta.is_file() && nameStr.ends_with(".md") {
                loadSkillFile(&path, out);
            }
        }
        ancestors.remove(&actual);
    }
    walk(root, root, &mut ancestors, &mut skills);
    skills
}

fn loadSkillFile(filePath: &Path, out: &mut Vec<ListedSkill>) {
    let Ok(text) = std::fs::read_to_string(filePath) else {
        return;
    };
    let fm = parseFrontmatter(&text);
    let Some(desc) = fm.get("description").and_then(Value::as_str) else {
        return;
    };
    if desc.trim().is_empty() {
        return;
    }
    let Some(baseDir) = filePath.parent() else {
        return;
    };
    let name = fm
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            baseDir
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_owned)
        })
        .unwrap_or_default();
    if name.is_empty() {
        return;
    }
    out.push(ListedSkill {
        name,
        description: desc.to_owned(),
        filePath: filePath.to_path_buf(),
        baseDir: baseDir.to_path_buf(),
    });
}

fn isDirectorySkill(root: &Path, skill: &ListedSkill) -> bool {
    skill.filePath.file_name().is_some_and(|n| n == "SKILL.md")
        && skill.baseDir.parent().is_some_and(|p| p == root)
}

fn readOrder(baseDir: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(baseDir.join(orderFileName)) else {
        return vec![];
    };
    serde_json::from_slice::<Vec<String>>(&bytes).unwrap_or_default()
}

fn listSkillFiles(root: &Path, skill: &ListedSkill) -> Result<(String, Vec<String>), String> {
    if !isDirectorySkill(root, skill) {
        let rel = skill
            .filePath
            .strip_prefix(root)
            .map_err(|_| "技能文件超出目录范围".to_owned())?
            .to_string_lossy()
            .replace('\\', "/");
        return Ok((rel.clone(), vec![rel]));
    }
    let scope = ScopedFiles::openUnleased(&skill.baseDir).map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    fn walk(scope: &ScopedFiles, prefix: &str, files: &mut Vec<String>) -> Result<(), String> {
        let entries = scope.list(prefix).map_err(|e| e.to_string())?;
        for entry in entries {
            if prefix.is_empty() && entry.name == orderFileName {
                continue;
            }
            if files.len() >= maxSkillFiles {
                return Err("技能文件过多，无法列出".into());
            }
            let rel = if prefix.is_empty() {
                entry.name
            } else {
                format!("{prefix}/{}", entry.name)
            };
            match entry.kind {
                FileKind::Directory => walk(scope, &rel, files)?,
                FileKind::File => files.push(rel),
            }
        }
        Ok(())
    }
    walk(&scope, "", &mut files)?;
    let known: HashSet<&str> = files.iter().map(String::as_str).collect();
    let order: Vec<String> = readOrder(&skill.baseDir)
        .into_iter()
        .filter(|p| p != "SKILL.md" && known.contains(p.as_str()))
        .collect();
    let ordered: HashSet<&str> = order.iter().map(String::as_str).collect();
    let mut remaining: Vec<String> = files
        .iter()
        .filter(|p| p.as_str() != "SKILL.md" && !ordered.contains(p.as_str()))
        .cloned()
        .collect();
    remaining.sort();
    let mut result = Vec::with_capacity(files.len());
    result.push("SKILL.md".into());
    result.extend(order);
    result.extend(remaining);
    Ok(("SKILL.md".into(), result))
}

fn encodeUriComponent(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        let unreserved = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            );
        if unreserved {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn decodeUriComponent(input: &str) -> Result<String, String> {
    let mut bytes = Vec::with_capacity(input.len());
    let raw = input.as_bytes();
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            if i + 2 >= raw.len() {
                return Err("技能资源地址无效".into());
            }
            let hex = std::str::from_utf8(&raw[i + 1..i + 3]).map_err(|_| "技能资源地址无效")?;
            let val = u8::from_str_radix(hex, 16).map_err(|_| "技能资源地址无效")?;
            bytes.push(val);
            i += 3;
        } else {
            bytes.push(raw[i]);
            i += 1;
        }
    }
    String::from_utf8(bytes).map_err(|_| "技能资源地址无效".into())
}

fn guessMimeType(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("md" | "markdown") => "text/markdown;charset=utf-8",
        Some("txt") => "text/plain;charset=utf-8",
        Some("json") => "application/json;charset=utf-8",
        Some("yaml" | "yml") => "text/yaml;charset=utf-8",
        Some("js" | "mjs" | "cjs") => "text/javascript;charset=utf-8",
        Some("ts" | "mts" | "cts") => "text/typescript;charset=utf-8",
        Some("html" | "htm") => "text/html;charset=utf-8",
        Some("css") => "text/css;charset=utf-8",
        Some("xml") => "text/xml;charset=utf-8",
        Some("csv") => "text/csv;charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        Some("pdf") => "application/pdf",
        _ => "application/octet-stream",
    }
}

pub fn listEnabledSkills(data: &Path, workspace: &Path) -> Vec<(String, String)> {
    let disabled = disabledSkills(data);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in [workspace.join("skill"), data.join("skills")] {
        for skill in loadSkillsFromDir(&root) {
            if disabled.contains(&skill.name) || !seen.insert(skill.name.clone()) {
                continue;
            }
            out.push((skill.name, skill.description));
        }
    }
    out
}

pub fn listSkillResources(data: &Path) -> Result<ListResourcesResult, ErrorData> {
    let root = data.join("skills");
    if !root.exists() {
        return Ok(ListResourcesResult::default());
    }
    let meta = std::fs::symlink_metadata(&root)
        .map_err(|_| ErrorData::internal_error("技能根目录无法读取", None))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(ErrorData::internal_error("技能根目录必须是非符号链接目录", None));
    }
    let disabled = disabledSkills(data);
    let skills = loadSkillsFromDir(&root);
    let mut resources: Vec<Resource> = Vec::new();
    for skill in skills {
        if disabled.contains(&skill.name) {
            continue;
        }
        let Ok((mainPath, files)) = listSkillFiles(&root, &skill) else {
            continue;
        };
        for path in files {
            let main = path == mainPath;
            let encodedPath = path
                .split('/')
                .map(encodeUriComponent)
                .collect::<Vec<_>>()
                .join("/");
            let uri = format!("coda://skills/{}/{encodedPath}", encodeUriComponent(&skill.name));
            let target = if main {
                skill.filePath.clone()
            } else {
                skill.baseDir.join(&path)
            };
            let mut resource = Resource::new(uri, format!("{}/{path}", skill.name));
            resource.description = Some(if main {
                skill.description.clone()
            } else {
                format!("Supporting file of {}: {path}", skill.name)
            });
            resource.mime_type = Some(guessMimeType(&target).to_owned());
            resources.push(resource);
        }
    }
    Ok(ListResourcesResult {
        resources,
        ..Default::default()
    })
}

pub fn readSkillResource(data: &Path, uri: &str) -> Result<ReadResourceResult, ErrorData> {
    let Some(rest) = uri.strip_prefix("coda://skills/") else {
        return Err(ErrorData::invalid_params("技能资源地址无效", None));
    };
    let Some((rawName, rawPath)) = rest.split_once('/') else {
        return Err(ErrorData::invalid_params("技能资源地址无效", None));
    };
    if rawName.is_empty() || rawPath.is_empty() {
        return Err(ErrorData::invalid_params("技能资源地址无效", None));
    }
    let name = decodeUriComponent(rawName)
        .map_err(|msg| ErrorData::invalid_params(msg, None))?;
    if disabledSkills(data).contains(&name) {
        return Err(ErrorData::resource_not_found("技能已禁用", None));
    }
    let path = rawPath
        .split('/')
        .map(decodeUriComponent)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|msg| ErrorData::invalid_params(msg, None))?
        .join("/");

    let root = data.join("skills");
    let rootMeta = std::fs::symlink_metadata(&root)
        .map_err(|_| ErrorData::resource_not_found("技能不存在", None))?;
    if rootMeta.file_type().is_symlink() || !rootMeta.is_dir() {
        return Err(ErrorData::internal_error("技能根目录必须是非符号链接目录", None));
    }
    let skill = loadSkillsFromDir(&root)
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| ErrorData::resource_not_found("技能不存在", None))?;
    let (mainPath, files) = listSkillFiles(&root, &skill)
        .map_err(|msg| ErrorData::internal_error(msg, None))?;
    if !files.iter().any(|f| f == &path) {
        return Err(ErrorData::resource_not_found("技能资源不存在", None));
    }
    let (scopeDir, relPath, targetForMime) = if isDirectorySkill(&root, &skill) {
        (skill.baseDir.clone(), path.clone(), skill.baseDir.join(&path))
    } else {
        (root.clone(), mainPath.clone(), skill.filePath.clone())
    };
    let scope = ScopedFiles::openUnleased(&scopeDir)
        .map_err(|_| ErrorData::internal_error("技能目录不可访问", None))?;
    let bytes = scope.read(&relPath, maxSkillBytes).map_err(|e| {
        if e.code() == "EFBIG" {
            ErrorData::internal_error("技能文件不能超过 20 MB", None)
        } else if e.code() == "ENOENT" {
            ErrorData::resource_not_found("技能资源不存在", None)
        } else {
            ErrorData::internal_error(format!("读取技能文件失败：{}", e.code()), None)
        }
    })?;
    let mimeType = Some(guessMimeType(&targetForMime).to_owned());
    let content = if !bytes.contains(&0)
        && let Ok(text) = String::from_utf8(bytes.clone())
    {
        ResourceContents::TextResourceContents {
            uri: uri.to_owned(),
            mime_type: mimeType,
            text,
            meta: None,
        }
    } else {
        ResourceContents::BlobResourceContents {
            uri: uri.to_owned(),
            mime_type: mimeType,
            blob: STANDARD.encode(&bytes),
            meta: None,
        }
    };
    Ok(ReadResourceResult::new(vec![content]))
}
