//! 摘要与读取：`hash`（整文件 SHA-256）、`blocks`（定长分块 SHA-256，用于分块差分）、`read`（按范围读取原始字节）。

use crate::paths::{openRegular, openRoot, resolve};
use crate::{Fail, Reply, Request};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;

const readMax: u64 = 32 << 20;
const blockMin: u64 = 4 << 10;
const blockMax: u64 = 64 << 20;

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// 整文件摘要；不是普通文件或不存在时返回 `None`。
fn fileSha(root: &std::path::Path, rel: &str) -> Option<String> {
    let abs = resolve(root, rel).ok()?;
    let (mut file, _) = openRegular(&abs).ok()?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Some(hex(&hasher.finalize()))
}

/// `hash {root, paths}` → `{"hashes": {path: sha256 | null}}`。
pub fn hash(request: &Request) -> Result<Reply, Fail> {
    let root = openRoot(&request.root)?;
    let mut hashes = serde_json::Map::new();
    for rel in &request.paths {
        hashes.insert(rel.clone(), fileSha(&root, rel).map_or(serde_json::Value::Null, serde_json::Value::String));
    }
    Ok(Reply::json(json!({"hashes": hashes})))
}

/// `blocks {root, path, blockSize}` → 大小、修改时间（纳秒）、整文件摘要与各块摘要。
pub fn blocks(request: &Request) -> Result<Reply, Fail> {
    let root = openRoot(&request.root)?;
    if !(blockMin..=blockMax).contains(&request.blockSize) {
        return Err(Fail::new("badArg", "分块大小超出范围"));
    }
    let (mut file, meta) = openRegular(&resolve(&root, &request.path)?)?;
    let size = request.blockSize as usize;
    let (mut whole, mut list) = (Sha256::new(), Vec::new());
    let mut buf = vec![0u8; size];
    loop {
        let mut filled = 0;
        while filled < size {
            let n = file.read(&mut buf[filled..]).map_err(Fail::io)?;
            if n == 0 {
                break;
            }
            filled += n;
        }
        if filled == 0 {
            break;
        }
        whole.update(&buf[..filled]);
        list.push(hex(&Sha256::digest(&buf[..filled])));
        if filled < size {
            break;
        }
    }
    let mtimeNs = i128::from(meta.mtime()) * 1_000_000_000 + i128::from(meta.mtime_nsec());
    Ok(Reply::json(json!({"size": meta.len(), "mtimeNs": mtimeNs.to_string(), "sha256": hex(&whole.finalize()), "blocks": list})))
}

/// `read {root, path, ranges:[[offset,len],...]}` → 各范围实际读到的长度 `lens`，载荷为按序拼接的字节。
pub fn read(request: &Request) -> Result<Reply, Fail> {
    let root = openRoot(&request.root)?;
    let total: u64 = request.ranges.iter().map(|(_, len)| *len).sum();
    if total > readMax {
        return Err(Fail::new("tooLarge", "单次读取超过上限"));
    }
    let (mut file, _) = openRegular(&resolve(&root, &request.path)?)?;
    let (mut payload, mut lens) = (Vec::with_capacity(total as usize), Vec::new());
    for (offset, len) in &request.ranges {
        file.seek(SeekFrom::Start(*offset)).map_err(Fail::io)?;
        let before = payload.len();
        (&mut file).take(*len).read_to_end(&mut payload).map_err(Fail::io)?;
        lens.push(payload.len() - before);
    }
    Ok(Reply { fields: json!({"lens": lens}), payload })
}
