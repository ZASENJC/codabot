//! 角色卡只经内嵌策略解析，路由与协作工具使用同一份内容判定和错误映射。
use crate::{
    policy::{BotPolicy, CharacterCardInput, ParsedCharacterCard, PolicyInput, PolicyOutput},
    turnError::TurnError,
};
use axum::http::StatusCode;
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_plugin_host::Cancellation;

pub(crate) fn parseCharacterCardViaPolicy(
    bytes: &[u8],
    fileName: &str,
) -> Result<ParsedCharacterCard, TurnError> {
    let input = if fileName.to_ascii_lowercase().ends_with(".png")
        || bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47])
    {
        CharacterCardInput::Bytes {
            base64: STANDARD.encode(bytes),
            fileName: Some(fileName.to_owned()),
        }
    } else {
        match std::str::from_utf8(bytes) {
            Ok(text) => CharacterCardInput::Text {
                text: text.to_owned(),
                fileName: Some(fileName.to_owned()),
            },
            Err(_) => CharacterCardInput::Bytes {
                base64: STANDARD.encode(bytes),
                fileName: Some(fileName.to_owned()),
            },
        }
    };
    let policy = BotPolicy::start()
        .map_err(|e| TurnError::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match policy
        .callBot(PolicyInput::ParseCharacterCard(input), Cancellation::new())
        .map_err(|e| {
            let status = u16::try_from(e.status)
                .ok()
                .and_then(|code| StatusCode::from_u16(code).ok())
                .unwrap_or(StatusCode::BAD_REQUEST);
            TurnError::new(status, e.message)
        })? {
        PolicyOutput::ParseCharacterCard(parsed) => Ok(parsed),
        _ => Err(TurnError::bad("解析角色卡失败")),
    }
}
