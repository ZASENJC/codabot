use super::*;
use crate::{
    history::{HistoryDirectory, WorkHistory},
    profile::Workbench,
};
use chrono::{DateTime, SecondsFormat, Utc};
use coda_core::storage::FileKind;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::LazyLock,
};

static cards: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/botCards.json")))
        .expect("内置 Coda 卡牌资料无效")
});
static initialize: Mutex<()> = Mutex::new(());
fn valid(file: &str) -> bool {
    file.strip_suffix(".jsonl").is_some_and(|s| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}
pub(crate) fn storeId(file: &str) -> String {
    if let Some(stem) = file.strip_suffix(".jsonl")
        && let Some(s) = stem.get(stem.len().saturating_sub(36)..)
        && s.len() == 36
        && let Ok(id) = Uuid::parse_str(s)
    {
        return format!("cd-{id}");
    }
    let hex: String = (0..4)
        .map(|seed| {
            format!(
                "{:08x}",
                file.chars()
                    .fold(0x811c9dc5u32 ^ seed, |h, c| (h ^ c as u32)
                        .wrapping_mul(0x01000193))
            )
        })
        .collect();
    format!(
        "cd-{}-{}-4{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}
fn invalid() -> TurnError {
    TurnError::new(
        StatusCode::CONFLICT,
        "Coda 登记文件 bots.json 结构无效，请检查后重试",
    )
}
fn strings(v: &Value) -> impl Iterator<Item = &str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str)
}
fn layout(reg: &Value, names: &HashSet<&str>) -> (Vec<Value>, Vec<String>) {
    let mut visible = names.iter().map(|s| s.to_string()).collect::<HashSet<_>>();
    let mut folders = Vec::new();
    for f in reg["folders"].as_array().into_iter().flatten() {
        let items = strings(&f["items"])
            .filter(|s| names.contains(s))
            .collect::<Vec<_>>();
        if !items.is_empty() {
            for s in &items {
                visible.remove(*s);
            }
            visible.insert(format!("folder:{}", f["id"].as_str().unwrap_or_default()));
            folders.push(json!({"id":f["id"],"name":f["name"],"items":items}));
        }
    }
    let dock = strings(&reg["dockOrder"])
        .filter(|s| visible.remove(*s))
        .map(str::to_owned)
        .collect();
    (folders, dock)
}
fn validMeta(meta: &Value) -> bool {
    let Some(obj) = meta.as_object() else {
        return false;
    };
    obj.iter().all(|(key, value)| match key.as_str() {
        "isDefault" => value.as_bool() == Some(true),
        "preset" | "persona" | "avatar" | "workspace" => value.is_string(),
        "intro" => value.as_object().is_some_and(|m| {
            m.len() == 2
                && value["greeting"].is_string()
                && value["suggestions"]
                    .as_array()
                    .is_some_and(|s| s.iter().all(Value::is_string))
        }),
        "members" => value
            .as_array()
            .is_some_and(|v| v.iter().all(|f| f.as_str().is_some_and(valid))),
        "timers" => value
            .as_array()
            .is_some_and(|v| v.iter().all(Value::is_object)),
        "plugins" => value.is_object(),
        _ => false,
    })
}
fn validFolders(value: &Value) -> bool {
    value.as_array().is_some_and(|v| {
        v.iter().all(|f| {
            f.as_object().is_some_and(|m| m.len() == 3)
                && f["name"].is_string()
                && f["id"].as_str().is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                })
                && f["items"]
                    .as_array()
                    .is_some_and(|items| items.iter().all(|i| i.as_str().is_some_and(valid)))
        })
    })
}
fn registry(
    host: &DesktopHost,
    ctx: &RequestContext,
    home: &Path,
    files: &ScopedFiles,
) -> Result<Value, TurnError> {
    let _guard = initialize.lock();
    let raw = optional(files, "bots.json", 32 * 1024 * 1024).map_err(turnError)?;
    let mut reg: Value = match &raw {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|_| invalid())?,
        None => json!({"formatVersion":1,"bots":{},"folders":[],"dockOrder":[]}),
    };
    if reg["formatVersion"] != 1
        || !reg["bots"]
            .as_object()
            .is_some_and(|m| m.iter().all(|(k, v)| valid(k) && validMeta(v)))
        || reg.get("folders").is_some_and(|v| !validFolders(v))
        || reg
            .get("dockOrder")
            .is_some_and(|v| !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)))
    {
        return Err(invalid());
    }
    let old = reg["bots"]
        .as_object()
        .and_then(|bots| bots.iter().find(|(_, v)| v["isDefault"] == true))
        .map(|(k, _)| k.clone());
    if let Some(file) = &old {
        let exists = if host.active(home, file).is_some() {
            true
        } else {
            match files.stat(&format!(".agent/sessions/{file}")) {
                Ok(m) if m.kind == FileKind::File => true,
                Ok(_) => return Err(invalid()),
                Err(e) if e.code() == "ENOENT" => false,
                Err(e) => return Err(turnError(e)),
            }
        };
        if exists {
            files.mkdir(&storeId(file), true).map_err(turnError)?;
            return Ok(reg);
        }
    }
    let sessions = host.history(home, ".agent/sessions", ctx)?;
    let file = format!("{}.jsonl", Uuid::new_v4());
    let folder = storeId(&file);
    if let Some(old) = old {
        reg["bots"]
            .as_object_mut()
            .ok_or_else(invalid)?
            .remove(&old);
        if let Some(folders) = reg["folders"].as_array_mut() {
            folders.retain_mut(|f| {
                if let Some(items) = f["items"].as_array_mut() {
                    items.retain(|item| item != &old);
                    !items.is_empty()
                } else {
                    false
                }
            });
        }
        let folderKeys = reg["folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["id"].as_str())
            .map(|id| format!("folder:{id}"))
            .collect::<HashSet<_>>();
        if let Some(order) = reg["dockOrder"].as_array_mut() {
            order.retain(|i| {
                i.as_str().is_some_and(|s| {
                    s != old && (!s.starts_with("folder:") || folderKeys.contains(s))
                })
            });
        }
    }
    reg["bots"][&file] = json!({"isDefault":true,"timers":[]});
    // 先独占登记；中断时后续读取按丢失的默认会话重建，不留下无登记的新卡。
    let rev = raw.as_ref().map(|s| <[u8; 32]>::from(Sha256::digest(s)));
    files
        .write(
            "bots.json",
            reg.to_string().as_bytes(),
            if rev.is_some() {
                WriteMode::Atomic
            } else {
                WriteMode::Exclusive
            },
            rev.as_ref(),
        )
        .map_err(turnError)?;
    sessions
        .create(&file, None, &[json!({"type":"session_info","name":"Coda"})])
        .map_err(turnError)?;
    files.mkdir(&folder, true).map_err(turnError)?;
    Ok(reg)
}
fn truncate(s: &str, n: usize) -> String {
    String::from_utf16_lossy(&s.encode_utf16().take(n).collect::<Vec<_>>())
}
pub(crate) fn summary(
    work: &WorkHistory,
    leaf: Option<&str>,
    paired: bool,
) -> Result<(String, String), TurnError> {
    let branch = work.branch(leaf).map_err(turnError)?;
    let name = branch
        .iter()
        .rev()
        .find(|r| r["type"] == "session_info" && r["name"].as_str().is_some_and(|s| !s.is_empty()))
        .and_then(|r| r["name"].as_str());
    if paired {
        return Ok((name.unwrap_or("新对话").into(), String::new()));
    }
    let relays: HashMap<_, _> = branch
        .iter()
        .filter(|r| r["customType"] == "codaRelay")
        .filter_map(|r| {
            let d = &r["data"];
            Some((
                d["messageId"].as_str()?,
                if d["kind"] == "timer" {
                    format!("例行任务：{}", d["name"].as_str().unwrap_or_default())
                } else {
                    d["content"].as_str().unwrap_or_default().into()
                },
            ))
        })
        .collect();
    let mut first = None;
    let mut last = String::new();
    for r in branch {
        let msg = &r["message"];
        if !matches!(msg["role"].as_str(), Some("user" | "assistant")) {
            continue;
        }
        let content = &msg["content"];
        let text = relays
            .get(r["id"].as_str().unwrap_or_default())
            .cloned()
            .unwrap_or_else(|| {
                content.as_str().map(str::to_owned).unwrap_or_else(|| {
                    content
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|v| v["type"] == "text")
                        .filter_map(|v| v["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n")
                })
            });
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if text.is_empty() {
            continue;
        }
        if first.is_none() && msg["role"] == "user" {
            first = Some(truncate(&text, 60));
        }
        last = truncate(&text, 120);
    }
    Ok((
        name.map(str::to_owned)
            .or(first)
            .unwrap_or_else(|| "新对话".into()),
        last,
    ))
}
fn metadata(card: &mut Value, meta: &Value, paired: bool, workbench: bool, names: &HashSet<&str>) {
    let preset = cards["presets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|p| p["id"] == meta["preset"]);
    let default = meta["isDefault"] == true;
    if default {
        card["isDefault"] = json!(true);
    }
    if let Some(p) = preset {
        card["preset"] = p["id"].clone();
    }
    if let Some(intro) = if default {
        cards.get(if workbench {
            "intro"
        } else {
            "introWithoutWork"
        })
    } else {
        meta.get("intro").or_else(|| preset?.get("intro"))
    } {
        card["intro"] = intro.clone();
    }
    if meta["members"].is_array() {
        card["members"] = json!(
            strings(&meta["members"])
                .filter(|s| names.contains(s))
                .collect::<Vec<_>>()
        );
    } else {
        if let Some(avatar) = meta.get("avatar").or_else(|| preset?.get("avatar")) {
            card["avatar"] = avatar.clone();
        } else if default {
            card["avatar"] = json!("codaAvatar");
        }
        if !paired {
            for k in ["workspace", "plugins"] {
                if let Some(v) = meta.get(k) {
                    card[k] = v.clone();
                }
            }
            if preset.is_none()
                && let Some(v) = meta
                    .get("persona")
                    .or_else(|| default.then(|| &cards["persona"]))
            {
                card["persona"] = v.clone();
            }
        }
    }
    if !paired && let Some(t) = meta.get("timers") {
        card["timers"] = t.clone();
    }
}
pub(super) fn list(host: &DesktopHost, ctx: &RequestContext) -> Result<Value, TurnError> {
    let home = host.ensureBotHome()?;
    let files = ScopedFiles::openUnleased(&home).map_err(turnError)?;
    let reg = registry(host, ctx, &home, &files)?;
    let paired = matches!(ctx.source, RequestSource::Paired(_));
    let workbench = matches!(host.workbench().map_err(turnError)?, Workbench::Enabled);
    let dir = HistoryDirectory::open(
        home.to_str()
            .ok_or_else(|| TurnError::bad("工作目录无效"))?,
        ".agent/sessions",
        host.client(ctx),
    )
    .map_err(turnError)?;
    // 与 HistoryDirectory::list 一致，仅枚举候选名，实际历史按授权能力读取；目录读锁会等待所有活跃子文件。
    let mut entries = Vec::new();
    for item in std::fs::read_dir(home.join(".agent/sessions")).map_err(turnError)? {
        let item = item.map_err(turnError)?;
        let Some(file) = item
            .file_name()
            .to_str()
            .filter(|s| valid(s))
            .map(str::to_owned)
        else {
            continue;
        };
        if item.file_type().map_err(turnError)?.is_file() {
            entries.push(file);
        }
    }
    let names = entries.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut bots = Vec::new();
    for file in &entries {
        let active = host.active(&home, file);
        let view = active
            .as_ref()
            .map(|run| run.view())
            .transpose()
            .map_err(turnError)?
            .flatten();
        let (work, leaf) = match view {
            Some(v) => v,
            None => match dir.read(file) {
                Ok(v) => {
                    let leaf = v.work.lastLeaf().map(str::to_owned);
                    (v.work, leaf)
                }
                Err(e) if e.0 == "EIO" => return Err(turnError(e)),
                Err(_) => continue,
            },
        };
        if work.parentSession().is_some() {
            continue;
        }
        let (name, preview) = summary(&work, leaf.as_deref(), paired)?;
        let thread = if paired {
            format!("devices/{file}")
        } else {
            file.clone()
        };
        let running = host.active(&home, &thread).is_some();
        let modified = if running {
            if paired {
                host.active(&home, &thread)
                    .map(|r| r.view())
                    .transpose()
                    .map_err(turnError)?
                    .flatten()
                    .map(|(v, _)| v.summary(file)["modified"].clone())
                    .unwrap_or(Value::Null)
            } else {
                work.summary(file)["modified"].clone()
            }
        } else {
            match files.stat(&format!(".agent/sessions/{thread}")) {
                Ok(v) => json!(
                    DateTime::<Utc>::from_timestamp_millis(v.modifiedMs as i64)
                        .map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true))
                ),
                Err(e) if e.code() == "ENOENT" => Value::Null,
                Err(e) => return Err(turnError(e)),
            }
        };
        let groupRunning = !paired
            && !reg["bots"][file]["members"].is_array()
            && reg["bots"]
                .as_object()
                .into_iter()
                .flatten()
                .any(|(group, meta)| {
                    strings(&meta["members"]).any(|m| m == file)
                        && host
                            .active(
                                &home,
                                &format!("groups/{}/{file}", group.trim_end_matches(".jsonl")),
                            )
                            .is_some()
                });
        let mut card = json!({"file":file,"storeId":storeId(file),"name":name,"preview":preview,"modified":modified.as_str().unwrap_or("1970-01-01T00:00:00.000Z"),"running":running||groupRunning,"timers":[]});
        metadata(&mut card, &reg["bots"][file], paired, workbench, &names);
        bots.push(card);
    }
    bots.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
    let visible = bots.iter().filter_map(|b| b["file"].as_str()).collect();
    let (folders, dock) = layout(&reg, &visible);
    Ok(json!({"bots":bots,"folders":folders,"dockOrder":dock}))
}
