//! iOS 覆盖安装时数据容器的 UUID 可改变。仅在手机原生宿主启动、尚未接收请求时迁移。
//! 路径来自沙盒，旧路径只作身份比对，永远不用它打开文件。
use super::{SessionFile, legacy, limit, pending, resend, sha, storage::validFile};
use anyhow::{Context, Result, ensure};
use coda_core::storage::{ScopedFiles, WriteMode};
use serde_json::Value;
use std::{io, path::Path};
use uuid::Uuid;

fn sameLayout(old: &Path, current: &Path) -> bool {
    let suffix = Path::new("Library/Application Support/coda/.coda");
    if !old.ends_with(suffix) || !current.ends_with(suffix) {
        return false;
    }
    let Some(a) = old.ancestors().nth(4) else {
        return false;
    };
    let Some(b) = current.ancestors().nth(4) else {
        return false;
    };
    a.parent() == b.parent()
        && [a, b].iter().all(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| Uuid::parse_str(s).is_ok())
        })
}

fn prepare(home: &Path) -> Result<()> {
    let root = ScopedFiles::openUnleased(home)?;
    let current = home.to_str().context("无效数据目录")?;
    let marker = "iosContainer";
    let previous = match root.read(marker, 8192) {
        Ok(bytes) => Some(String::from_utf8(bytes)?),
        Err(e) if e.code() == "ENOENT" => None,
        Err(e) => return Err(e.into()),
    };
    if previous.as_deref() == Some(current) {
        return Ok(());
    }
    let registry = match root.read("bots.json", 16 * 1024 * 1024) {
        Ok(bytes) => Some(serde_json::from_slice::<Value>(&bytes)?),
        Err(e) if e.code() == "ENOENT" => None,
        Err(e) => return Err(e.into()),
    };
    if let Some(registry) = registry {
        let bots = registry["bots"].as_object().context("角色表无效")?;
        let sessions = ScopedFiles::openUnleased(&home.join(".agent/sessions"))?;
        let mut expected = previous.clone();
        for file in bots.keys().filter(|f| validFile(f)) {
            let mut bytes = match sessions.read(file, limit) {
                Ok(b) => b,
                Err(e) if e.code() == "ENOENT" => continue,
                Err(e) => return Err(e.into()),
            };
            let first = bytes.split(|b| *b == b'\n').next().unwrap_or_default();
            let Ok(mut header) = serde_json::from_slice::<Value>(first) else {
                continue;
            };
            let Some(stored) = header["workspace"].as_str().map(str::to_owned) else {
                continue;
            };
            if stored == current || header["format"] != "codaSession" || header["version"] != 2 {
                continue;
            }
            ensure!(sameLayout(Path::new(&stored), home), "会话归属与本机不符");
            // 首次从未保存容器标记的开发版升级时，只认可同一旧容器内已登记的角色。
            ensure!(
                expected.get_or_insert_with(|| stored.clone()) == &stored,
                "角色来自不同的数据容器"
            );
            if let Some(journal) = pending::load(&sessions, file)? {
                bytes = pending::recover(&sessions, file, &stored, &bytes, &journal)?;
            }
            if let Some(marker) = resend::Marker::load(&sessions, file)? {
                bytes = marker.recover(&sessions, file, &bytes, &stored)?;
            }
            let tree = SessionFile::read(&bytes[..]).map_err(|_| anyhow::anyhow!("会话损坏"))?;
            legacy::audit(&tree, &stored)?;
            header = serde_json::from_str(tree.header())?;
            header["workspace"] = Value::String(current.to_owned());
            let mut updated = serde_json::to_vec(&header)?;
            let at = bytes
                .iter()
                .position(|b| *b == b'\n')
                .context("会话头不完整")?;
            updated.extend_from_slice(&bytes[at..]);
            ensure!(updated.len() <= limit, "会话大小超限");
            let result =
                SessionFile::read(&updated[..]).map_err(|_| anyhow::anyhow!("会话校验失败"))?;
            legacy::audit(&result, current)?;
            sessions.write(file, &updated, WriteMode::Atomic, Some(&sha(&bytes)))?;
        }
    }
    let oldHash = previous.as_ref().map(|p| sha(p.as_bytes()));
    root.write(
        marker,
        current.as_bytes(),
        if previous.is_some() {
            WriteMode::Atomic
        } else {
            WriteMode::Exclusive
        },
        oldHash.as_ref(),
    )?;
    Ok(())
}

pub(crate) fn restore(home: &Path) -> io::Result<()> {
    prepare(home)
        .map_err(|_| io::Error::other("本机数据容器发生变化，部分会话无法安全恢复，原文件已保留"))
}
