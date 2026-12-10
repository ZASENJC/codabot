//! `status` / `ls` / `read` / `tail` / `write`（设计 §5、§6）。
//!
//! 读：工作区内、排除清单之外的任何文件（含被同步过滤的日志与构建产物）；回传前过密钥特征扫描。
//! 写：只写同步范围外、且不在信任门清单上的文件；同步范围内的文件请远端直接改副本，由同步带回本机。

use super::paths::{self, display};
use super::{Ctx, LinkFail};
use crate::remote::sync::localScan::sha256Bytes;
use crate::remote::sync::trash::LocalTrash;
use crate::remote::syncApi::SyncTrashReason;
use coda_core::storage::{ScopedFiles, StorageError, WriteMode};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// 单次读取上限（设计 §6.2）。
const readMax: u64 = 8 << 20;
/// 列目录最多返回的条目数。
const listMax: usize = 2000;
/// `tail` 默认与最多行数。
const tailDefault: u64 = 50;
const tailMax: u64 = 20_000;
/// `tail -f` 的轮询间隔与单次回传上限。
const followEvery: Duration = Duration::from_millis(500);
const followChunk: u64 = 1 << 20;

fn arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

fn argU64(args: &Value, key: &str) -> Result<Option<u64>, LinkFail> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| LinkFail::usage(format!("{key} 需要非负整数"))),
    }
}

/// 映射并核对一个已存在的路径：字面路径与真实路径（经工作区内的符号链接）都不能命中排除清单。
fn resolveExisting(ctx: &Ctx, raw: &str) -> Result<(String, PathBuf), LinkFail> {
    let rel = paths::mapPath(&ctx.binding.remotePath, &ctx.cwd, raw)?;
    let exclusions = ctx.exclusions();
    if let Some(reason) = exclusions.reason(&rel) {
        return Err(LinkFail::outside(format!("{}：{reason}", display(&rel))));
    }
    let real = paths::existing(&ctx.root, &rel)?;
    let realRel = relOf(&ctx.root, &real);
    if let Some(reason) = exclusions.reason(&realRel) {
        return Err(LinkFail::outside(format!("{} 指向 {}：{reason}", display(&rel), display(&realRel))));
    }
    Ok((rel, real))
}

/// 真实路径相对工作区根（`/` 分隔）。
fn relOf(root: &Path, real: &Path) -> String {
    real.strip_prefix(root).map(|p| p.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/")).unwrap_or_default()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, LinkFail> + Send + 'static) -> Result<T, LinkFail> {
    tokio::task::spawn_blocking(f).await.map_err(|_| LinkFail::io("本机读写任务异常"))?
}

fn ioFail(rel: &str, e: &std::io::Error) -> LinkFail {
    LinkFail::io(format!("无法访问本机 {}：{e}", display(rel)))
}

fn localName(root: &Path) -> String {
    root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `status`：联调状态、映射与限额（不回传本机绝对路径，只给工作区目录名）。
pub(super) async fn status(ctx: &Ctx) -> Result<i32, LinkFail> {
    let settings = ctx.link.settings.lock().clone();
    let here = paths::remoteRel(&ctx.binding.remotePath, &ctx.cwd);
    let session = match (&settings.sessionFile, &settings.sessionTitle) {
        (Some(_), Some(title)) if !title.trim().is_empty() => format!("「{}」", title.trim()),
        (Some(_), _) => "已指定".to_owned(),
        _ => "未指定（ask / tell 暂不可用）".to_owned(),
    };
    let extra = if settings.excludes.is_empty() { "无".to_owned() } else { settings.excludes.join("、") };
    let text = format!(
        "联调：开启中（来源 {source}）\n本机工作区：{local}（本机目录名）\n远端绑定目录：{remote}\n当前目录：{here}\n联调会话：{session}\n\
         可读：工作区内的文件（含被同步过滤的日志与构建产物），单次最多 8 MiB\n\
         不可读写：.git/、.coda/、.coda.json、.agent/、.memory/、密钥类文件（.env*、*.pem、*.key、id_rsa* 等）\n\
         主人追加的排除：{extra}\n\
         可写：同步范围外、且不是可执行配置 / Agent 指令文件的路径；同步范围内请直接改远端副本\n\
         命令：每条需主人在 Coda 里批准；同时最多 4 条运行，默认时限 600 秒（--timeout 最长 3600）\n\
         限额（每台主机）：读取 8 个同时、待批卡 5 张、来信排队 5 条\n",
        source = ctx.source,
        local = localName(&ctx.root),
        remote = ctx.binding.remotePath,
        here = match here {
            Some(rel) if rel.is_empty() => "绑定目录根".to_owned(),
            Some(rel) => rel,
            None => "不在绑定目录内（相对路径按绑定目录根解析）".to_owned(),
        },
    );
    ctx.reply.text(&text).await;
    Ok(0)
}

/// `ls [路径]`。
pub(super) async fn list(ctx: &Ctx, args: &Value) -> Result<i32, LinkFail> {
    let (rel, real) = resolveExisting(ctx, arg(args, "path").unwrap_or(""))?;
    let exclusions = ctx.exclusions();
    let relDir = rel.clone();
    let text = blocking(move || {
        let meta = std::fs::metadata(&real).map_err(|e| ioFail(&relDir, &e))?;
        if !meta.is_dir() {
            return Ok(format!("{}\t{} 字节\n", display(&relDir), meta.len()));
        }
        let mut rows = Vec::new();
        let mut hidden = 0usize;
        for entry in std::fs::read_dir(&real).map_err(|e| ioFail(&relDir, &e))?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let childRel = if relDir.is_empty() { name.clone() } else { format!("{relDir}/{name}") };
            let kind = entry.file_type().ok();
            let isDir = kind.is_some_and(|k| k.is_dir());
            if exclusions.hidden(&childRel, isDir) {
                hidden += 1;
                continue;
            }
            let row = if isDir {
                format!("{name}/")
            } else if kind.is_some_and(|k| k.is_symlink()) {
                format!("{name}@")
            } else {
                format!("{name}\t{}", entry.metadata().map(|m| m.len()).unwrap_or(0))
            };
            rows.push(row);
        }
        rows.sort();
        let total = rows.len();
        rows.truncate(listMax);
        let mut text = rows.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        if total > listMax {
            text.push_str(&format!("…（共 {total} 项，只列出前 {listMax} 项）\n"));
        }
        if hidden > 0 {
            text.push_str(&format!("（另有 {hidden} 项属于排除清单，未列出）\n"));
        }
        Ok(text)
    })
    .await?;
    ctx.reply.text(&text).await;
    Ok(0)
}

fn readRange(path: &Path, rel: &str, offset: u64, limit: u64) -> Result<(Vec<u8>, u64), LinkFail> {
    let mut file = std::fs::File::open(path).map_err(|e| ioFail(rel, &e))?;
    let meta = file.metadata().map_err(|e| ioFail(rel, &e))?;
    if !meta.is_file() {
        return Err(LinkFail::usage(format!("{} 不是普通文件", display(rel))));
    }
    let size = meta.len();
    file.seek(SeekFrom::Start(offset.min(size))).map_err(|e| ioFail(rel, &e))?;
    let mut data = Vec::new();
    file.take(limit).read_to_end(&mut data).map_err(|e| ioFail(rel, &e))?;
    Ok((data, size))
}

/// `read <路径> [--offset N] [--limit N]`。
pub(super) async fn read(ctx: &Ctx, args: &Value) -> Result<i32, LinkFail> {
    let raw = arg(args, "path").ok_or_else(|| LinkFail::usage("缺少路径"))?;
    let (rel, real) = resolveExisting(ctx, raw)?;
    let offset = argU64(args, "offset")?.unwrap_or(0);
    let limit = argU64(args, "limit")?.unwrap_or(readMax).clamp(1, readMax);
    let relRead = rel.clone();
    let (data, size) = blocking(move || readRange(&real, &relRead, offset, limit)).await?;
    ctx.guardOutgoing(&String::from_utf8_lossy(&data), &format!(" {} ", display(&rel))).await?;
    ctx.reply.out(&data).await;
    let end = offset.min(size) + data.len() as u64;
    if end < size {
        ctx.reply.note(&format!("{} 共 {size} 字节，本次读到第 {end} 字节；用 --offset {end} 继续", display(&rel))).await;
    } else if offset == 0 {
        ctx.reply.note(&format!("sha256:{}（写回时用 --base 防止覆盖本机的新改动）", sha256Bytes(&data))).await;
    }
    Ok(0)
}

/// 文件末尾的若干行（最多看最后 8 MiB）与当前大小。
fn lastLines(path: &Path, rel: &str, lines: u64) -> Result<(Vec<u8>, u64), LinkFail> {
    let size = std::fs::metadata(path).map_err(|e| ioFail(rel, &e))?.len();
    let start = size.saturating_sub(readMax);
    let (data, _) = readRange(path, rel, start, readMax)?;
    let mut body: &[u8] = &data;
    if start > 0 {
        let cut = body.iter().position(|b| *b == b'\n').map_or(body.len(), |p| p + 1);
        body = &body[cut..];
    }
    let trimmed = body.strip_suffix(b"\n").unwrap_or(body);
    let mut seen = 0;
    let mut from = 0;
    for (i, b) in trimmed.iter().enumerate().rev() {
        if *b == b'\n' {
            seen += 1;
            if seen == lines {
                from = i + 1;
                break;
            }
        }
    }
    Ok((body[from..].to_vec(), start + data.len() as u64))
}

/// `tail <路径> [-n 行数] [-f]`。
pub(super) async fn tail(ctx: &Ctx, args: &Value) -> Result<i32, LinkFail> {
    let raw = arg(args, "path").ok_or_else(|| LinkFail::usage("缺少路径"))?;
    let (rel, real) = resolveExisting(ctx, raw)?;
    let lines = argU64(args, "lines")?.unwrap_or(tailDefault).clamp(1, tailMax);
    let follow = args.get("follow").and_then(Value::as_bool).unwrap_or(false);
    let (relRead, path) = (rel.clone(), real.clone());
    let (data, mut pos) = blocking(move || lastLines(&path, &relRead, lines)).await?;
    ctx.guardOutgoing(&String::from_utf8_lossy(&data), &format!(" {} 末尾", display(&rel))).await?;
    if !ctx.reply.out(&data).await || !follow {
        return Ok(0);
    }
    let mut partial: Vec<u8> = Vec::new();
    loop {
        tokio::select! {
            () = tokio::time::sleep(followEvery) => {}
            () = ctx.cancel.cancelled() => return Err(LinkFail::denied("已停止跟随")),
        }
        let (relRead, path, from) = (rel.clone(), real.clone(), pos);
        let step = blocking(move || {
            let size = std::fs::metadata(&path).map_err(|e| ioFail(&relRead, &e))?.len();
            if size < from {
                return Ok((Vec::new(), 0, true));
            }
            let (data, _) = readRange(&path, &relRead, from, followChunk)?;
            Ok((data, from, false))
        })
        .await;
        let (data, from, truncated) = match step {
            Ok(step) => step,
            Err(_) => {
                ctx.reply.note(&format!("{} 暂时无法读取（可能正在轮转），继续等待", display(&rel))).await;
                continue;
            }
        };
        if truncated {
            pos = 0;
            partial.clear();
            if !ctx.reply.note(&format!("{} 被截断或替换，从头跟随", display(&rel))).await {
                return Ok(0);
            }
            continue;
        }
        if data.is_empty() {
            continue;
        }
        pos = from + data.len() as u64;
        partial.extend_from_slice(&data);
        // 按整行回传；一行过长时直接回传已有部分
        let cut = match partial.iter().rposition(|b| *b == b'\n') {
            Some(p) => p + 1,
            None if partial.len() as u64 >= followChunk => partial.len(),
            None => continue,
        };
        let chunk: Vec<u8> = partial.drain(..cut).collect();
        let shown = match ctx.guardOutgoing(&String::from_utf8_lossy(&chunk), &format!(" {} 新增内容", display(&rel))).await {
            Ok(()) => chunk,
            Err(fail) if ctx.cancel.isCancelled() => return Err(fail),
            Err(_) => "[这一段含疑似密钥，主人未允许发往远端]\n".as_bytes().to_vec(),
        };
        if !ctx.reply.out(&shown).await {
            return Ok(0);
        }
    }
}

fn hexDecode(text: &str) -> Option<[u8; 32]> {
    let text = text.trim().strip_prefix("sha256:").unwrap_or(text.trim());
    if text.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// `write <路径> [--base <摘要>]`，内容为载荷。
pub(super) async fn write(ctx: &Ctx, args: &Value, payload: Vec<u8>) -> Result<i32, LinkFail> {
    let raw = arg(args, "path").ok_or_else(|| LinkFail::usage("缺少路径"))?;
    let rel = paths::mapPath(&ctx.binding.remotePath, &ctx.cwd, raw)?;
    if rel.is_empty() {
        return Err(LinkFail::usage("不能写工作区根目录"));
    }
    let base = match arg(args, "base") {
        Some(text) => Some(hexDecode(text).ok_or_else(|| LinkFail::usage("--base 需要 read 给出的 sha256 摘要"))?),
        None => None,
    };
    let rt = ctx.hub.sync.runtime(&ctx.binding.bindingId).ok_or_else(|| LinkFail::unavailable("同步绑定不可用"))?;
    let rules = rt.rules.lock().local.clone().ok_or_else(|| LinkFail::temp("同步规则尚未就绪，请稍后再试"))?;
    let exclusions = ctx.exclusions();
    let refuse = |target: &str| -> Result<(), LinkFail> {
        if let Some(reason) = exclusions.reason(target) {
            return Err(LinkFail::outside(format!("{}：{reason}", display(target))));
        }
        if rules.allowed(target, false) {
            return Err(LinkFail::outside(format!("{} 在同步范围内：请直接修改远端副本，本机执行命令前会先同步到本机", display(target))));
        }
        if let Some(category) = rt.trust.classify(target) {
            let what = match category {
                crate::remote::syncApi::SyncReviewCategory::Agent => "Agent 指令文件",
                crate::remote::syncApi::SyncReviewCategory::Exec => "可执行配置",
            };
            return Err(LinkFail::outside(format!("{} 属于{what}（信任门清单），不能经联调写入；需要改动时请主人在本机处理", display(target))));
        }
        Ok(())
    };
    refuse(&rel)?;
    // 按本机真实路径再判一次：大小写不敏感的文件系统、Windows 短文件名等写法会落到另一个路径上（如 `.GIT/config` 落进 `.git/`）
    let real = {
        let (root, rel) = (ctx.root.clone(), rel.clone());
        blocking(move || paths::realRel(&root, &rel)).await?
    };
    if real != rel {
        refuse(&real)?;
    }
    let root = ctx.root.clone();
    let bindingDir = rt.dir.clone();
    let size = payload.len();
    let relWrite = rel.clone();
    let digest = sha256Bytes(&payload);
    blocking(move || {
        let target = paths::prepareParents(&root, &relWrite)?;
        if let Ok(meta) = std::fs::symlink_metadata(&target) {
            if !meta.is_file() {
                return Err(LinkFail::outside(format!("{} 不是普通文件", display(&relWrite))));
            }
            // 旧内容先进同步的本机回收目录（与同步覆盖同一位置，可在同步面板里找回）
            let trash = LocalTrash::new(&bindingDir, SyncTrashReason::Overwrite);
            trash.keep(&relWrite, &target).map_err(|e| LinkFail::io(format!("无法把旧内容留进回收目录：{e}")))?;
            trash.finish();
        } else if base.is_some() {
            return Err(LinkFail::outside(format!("{} 在本机已不存在（--base 不一致），未写入", display(&relWrite))));
        }
        let files = ScopedFiles::openUnleased(&root).map_err(|e| LinkFail::io(format!("无法打开本机工作区：{e}")))?;
        files.write(&relWrite, &payload, WriteMode::Atomic, base.as_ref()).map_err(|e| match e {
            StorageError::Stale => LinkFail::outside(format!("{} 在你读取后被本机改动过（--base 不一致），未覆盖；请重新读取后再写", display(&relWrite))),
            other => LinkFail::io(format!("写入本机 {} 失败：{other}", display(&relWrite))),
        })
    })
    .await?;
    ctx.reply.text(&format!("已写入 {}（{size} 字节，sha256:{digest}）\n", display(&rel))).await;
    Ok(0)
}
