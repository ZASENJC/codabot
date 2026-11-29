//! 文本快照的编码识别与回写，对照 `packages/serverKit/src/textSnapshot.ts`。
use super::{super::Fail, fsPath::fail};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub(super) const encodings: &[&str] = &["utf-8", "utf-8-bom", "utf-16le", "utf-16be"];
const utf8Bom: &[u8] = &[0xef, 0xbb, 0xbf];

pub(super) fn revision(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn utf16(bytes: &[u8], read: fn([u8; 2]) -> u16) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    String::from_utf16(&pairs.iter().map(|&pair| read(pair)).collect::<Vec<_>>()).ok()
}

/// 按 BOM 识别编码并严格解码；非文本或无法识别的编码返回 415。
pub(super) fn decode(bytes: &[u8]) -> Result<Value, Fail> {
    let (encoding, text) = match bytes {
        [0xff, 0xfe, rest @ ..] => ("utf-16le", utf16(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => ("utf-16be", utf16(rest, u16::from_be_bytes)),
        [0xef, 0xbb, 0xbf, rest @ ..] => (
            "utf-8-bom",
            std::str::from_utf8(rest).ok().map(str::to_owned),
        ),
        _ => ("utf-8", std::str::from_utf8(bytes).ok().map(str::to_owned)),
    };
    match text.filter(|text| !text.contains('\0')) {
        Some(text) => Ok(json!({"text": text, "encoding": encoding, "revision": revision(bytes)})),
        None => Err(fail(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "文件不是受支持的 UTF-8 或带 BOM 的 UTF-16 文本，请先用原编辑器转换编码后再打开，原文件未修改",
        )),
    }
}

/// 页面以 UTF-8 提交文本，按读取时的原编码写回。
pub(super) fn encode(bytes: Vec<u8>, encoding: Option<&str>) -> Result<Vec<u8>, Fail> {
    let Some(encoding) = encoding.filter(|encoding| *encoding != "utf-8") else {
        return Ok(bytes);
    };
    let text =
        std::str::from_utf8(bytes.strip_prefix(utf8Bom).unwrap_or(&bytes)).map_err(|_| {
            fail(
                StatusCode::INTERNAL_SERVER_ERROR,
                "文本内容不是有效的 UTF-8",
            )
        })?;
    Ok(match encoding {
        "utf-8-bom" => [utf8Bom, text.as_bytes()].concat(),
        "utf-16be" => [0xfe, 0xff]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect(),
        _ => [0xff, 0xfe]
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect(),
    })
}
