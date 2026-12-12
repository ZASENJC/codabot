use super::*;
use crate::{
    history::{HistoryDirectory, WorkHistory},
    profile::Workbench,
    routes::bot::registry::{
        BotRegistry, cardsJson, defaultCodaName, isValidBotFile, registryToValue,
    },
};
use chrono::{DateTime, SecondsFormat, Utc};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

fn valid(file: &str) -> bool {
    isValidBotFile(file)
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
fn ensureRegistry(host: &DesktopHost) -> Result<Value, TurnError> {
    let (_, reg) = host
        .botRegistry()
        .ensureDefaultBot(|home| host.createBotSessionSync(home, defaultCodaName(), None))?;
    Ok(registryToValue(&reg))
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
        if let Some((_, groupMsg)) = crate::history::roomMessage::parseGroupMsg(r) {
            if groupMsg.kind.isVisibleAssistantContent() && !groupMsg.content.trim().is_empty() {
                let compact = groupMsg
                    .content
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                last = truncate(&format!("{}：{compact}", groupMsg.speaker.name), 120);
            }
            continue;
        }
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
    let cards = cardsJson();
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

fn statModified(files: &ScopedFiles, rel: &str) -> Result<Option<String>, TurnError> {
    let modified = |path: &str| match files.stat(path) {
        Ok(v) => Ok(Some(v.modifiedMs)),
        Err(e) if e.code() == "ENOENT" => Ok(None),
        Err(e) => Err(turnError(e)),
    };
    // 先查日志再查主件，收尾时日志可能已合并并删除。孤立日志不构成会话。
    let pending = modified(&format!("{rel}.pending"))?;
    let resend = modified(&format!("{rel}.resend"))?;
    let Some(main) = modified(rel)? else {
        return Ok(None);
    };
    let latest = main.max(pending.unwrap_or_default()).max(resend.unwrap_or_default());
    Ok(DateTime::<Utc>::from_timestamp_millis(latest as i64)
        .map(|t| t.to_rfc3339_opts(SecondsFormat::Millis, true)))
}

fn buildListCards(
    host: &DesktopHost,
    home: &Path,
    client: &str,
    reg: &Value,
    paired: bool,
) -> Result<Vec<Value>, TurnError> {
    let files = ScopedFiles::openUnleased(home).map_err(turnError)?;
    let workbench = matches!(host.workbench().map_err(turnError)?, Workbench::Enabled);
    let dir = HistoryDirectory::open(
        home.to_str()
            .ok_or_else(|| TurnError::bad("工作目录无效"))?,
        ".agent/sessions",
        client,
    )
    .map_err(turnError)?;
    // 与 HistoryDirectory::list 一致，仅枚举候选名，实际历史按授权能力读取；目录读锁会等待所有活跃子文件。
    let mut entries = Vec::new();
    match std::fs::read_dir(home.join(".agent/sessions")) {
        Ok(readDir) => {
            for item in readDir {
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
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(turnError(e)),
    }
    let names = entries.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut bots = Vec::new();
    for file in &entries {
        let active = host.active(home, file);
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
        let running = host.active(home, &thread).is_some();
        let modified = if running {
            if paired {
                host.active(home, &thread)
                    .map(|r| r.view())
                    .transpose()
                    .map_err(turnError)?
                    .flatten()
                    .and_then(|(v, _)| v.summary(file)["modified"].as_str().map(str::to_owned))
            } else {
                work.summary(file)["modified"].as_str().map(str::to_owned)
            }
        } else {
            let primary = statModified(&files, &format!(".agent/sessions/{thread}"))?;
            if primary.is_some() {
                primary
            } else if paired {
                statModified(&files, &format!(".agent/sessions/{file}"))?
            } else {
                None
            }
        };
        let groupRunning = !paired
            && (if reg["bots"][file]["members"].is_array() {
                host.groupRooms().isGroupActive(file)
            } else {
                host.groupRooms().isMemberActiveAnywhere(file) || host.activity().isActive(file)
            });
        let mut card = json!({"file":file,"storeId":storeId(file),"name":name,"preview":preview,"modified":modified.as_deref().unwrap_or("1970-01-01T00:00:00.000Z"),"running":running||groupRunning,"timers":[]});
        metadata(&mut card, &reg["bots"][file], paired, workbench, &names);
        bots.push(card);
    }
    bots.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
    Ok(bots)
}

pub(crate) fn listBotSummaries(
    host: &DesktopHost,
    home: &Path,
    paired: bool,
) -> Result<Vec<Value>, TurnError> {
    let reg = registryToValue(&host.botRegistry().read()?);
    buildListCards(host, home, host.internalClient(), &reg, paired)
}

pub(crate) fn readBotSummary(
    host: &DesktopHost,
    home: &Path,
    file: &str,
    registry: Option<&BotRegistry>,
) -> Result<Option<Value>, TurnError> {
    if !valid(file) {
        return Ok(None);
    }
    let regVal = match registry {
        Some(r) => registryToValue(r),
        None => registryToValue(&host.botRegistry().read()?),
    };
    let files = ScopedFiles::openUnleased(home).map_err(turnError)?;
    let workbench = matches!(host.workbench().map_err(turnError)?, Workbench::Enabled);
    let dir = HistoryDirectory::open(
        home.to_str()
            .ok_or_else(|| TurnError::bad("工作目录无效"))?,
        ".agent/sessions",
        host.internalClient(),
    )
    .map_err(turnError)?;
    let active = host.active(home, file);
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
            Err(e) if e.0 == "ENOENT" => return Ok(None),
            Err(e) if e.0 == "EIO" => return Err(turnError(e)),
            Err(_) => return Ok(None),
        },
    };
    if work.parentSession().is_some() {
        return Ok(None);
    }
    let (name, preview) = summary(&work, leaf.as_deref(), false)?;
    let running = active.is_some();
    let modified = if running {
        work.summary(file)["modified"].as_str().map(str::to_owned)
    } else {
        statModified(&files, &format!(".agent/sessions/{file}"))?
    };
    let meta = &regVal["bots"][file];
    let mut existingMembers = HashSet::new();
    for m in strings(&meta["members"]) {
        if files.stat(&format!(".agent/sessions/{m}")).is_ok() {
            existingMembers.insert(m);
        }
    }
    let groupRunning = if meta["members"].is_array() {
        host.groupRooms().isGroupActive(file)
    } else {
        host.groupRooms().isMemberActiveAnywhere(file) || host.activity().isActive(file)
    };
    let mut card = json!({"file":file,"storeId":storeId(file),"name":name,"preview":preview,"modified":modified.as_deref().unwrap_or("1970-01-01T00:00:00.000Z"),"running":running||groupRunning,"timers":[]});
    metadata(&mut card, meta, false, workbench, &existingMembers);
    Ok(Some(card))
}

pub(super) fn list(host: &DesktopHost, ctx: &RequestContext) -> Result<Value, TurnError> {
    let home = host.ensureBotHome()?;
    let reg = ensureRegistry(host)?;
    let paired = matches!(ctx.source, RequestSource::Paired(_));
    let bots = buildListCards(host, &home, host.client(ctx), &reg, paired)?;
    let visible = bots.iter().filter_map(|b| b["file"].as_str()).collect();
    let (folders, dock) = layout(&reg, &visible);
    Ok(json!({"bots":bots,"folders":folders,"dockOrder":dock}))
}
