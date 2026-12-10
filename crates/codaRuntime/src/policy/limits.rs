use super::dto::{CharacterCardInput, MemoryOperation, PolicyInput};
use coda_plugin_host::{PluginError, Result};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::{self, Write};

pub(super) const maxInputBytes: usize = 4 * 1024 * 1024;
pub(super) const maxOutputBytes: usize = 8 * 1024 * 1024;
// 20 MiB 的角色卡经 Base64 展开为 27,962,028 字节，另给文件名和 DTO 留空间。
const maxCardBytes: usize = 20 * 1024 * 1024;
pub(super) const maxCardWireBytes: usize = 32 * 1024 * 1024;
const maxJsInteger: u64 = (1 << 53) - 1;
const maxJsonDepth: usize = 64;

struct Budget(usize);

impl Write for Budget {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0 = self
            .0
            .checked_sub(bytes.len())
            .ok_or_else(|| io::Error::other("超出策略字节上限"))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 按 UTF-8 JSON 实际字节计数，超过上限后立即停止，无需再分配整个 JSON 串。
pub(super) fn wireLimit(value: &impl Serialize, limit: usize) -> Result<()> {
    serde_json::to_writer(Budget(limit), value).map_err(|error| {
        if error.is_io() {
            PluginError::tooLarge("POLICY_SIZE_LIMIT", "策略 DTO 超过字节上限")
        } else {
            PluginError::internal("无法编码策略 DTO")
        }
    })
}

fn checkValue(value: &Value, depth: usize) -> Result<()> {
    if depth > maxJsonDepth {
        return Err(PluginError::invalid("工具参数嵌套过深"));
    }
    match value {
        Value::Array(items) => items
            .iter()
            .try_for_each(|item| checkValue(item, depth + 1)),
        Value::Object(fields) => fields
            .values()
            .try_for_each(|item| checkValue(item, depth + 1)),
        Value::Number(number)
            if number.as_u64().is_some_and(|n| n > maxJsInteger)
                || number.as_i64().is_some_and(|n| n < -(maxJsInteger as i64)) =>
        {
            Err(PluginError::invalid("工具参数含无法无损传给 JS 的整数"))
        }
        _ => Ok(()),
    }
}

fn checkArgs(args: &Map<String, Value>) -> Result<()> {
    args.values().try_for_each(|value| checkValue(value, 1))
}

fn cardLimit(input: &CharacterCardInput) -> Result<usize> {
    let CharacterCardInput::Bytes { base64, .. } = input else {
        // 粘贴的字符串只受传输上限约束，20 MiB 是原解析器的二进制文件上限。
        return Ok(maxCardWireBytes);
    };
    let tooLarge = || PluginError::tooLarge("POLICY_CARD_LIMIT", "角色卡文件不能超过 20MB");
    let len = base64.len();
    if len > 4 * maxCardBytes.div_ceil(3) {
        return Err(tooLarge());
    }
    let body = base64.trim_end_matches('=');
    let padding = len - body.len();
    if len % 4 != 0
        || padding > 2
        || !body
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'+' || c == b'/')
    {
        return Err(PluginError::invalid("角色卡的 Base64 无效"));
    }
    if len / 4 * 3 - padding > maxCardBytes {
        return Err(tooLarge());
    }
    Ok(maxCardWireBytes)
}

pub(super) fn inputLimit(input: &PolicyInput) -> Result<usize> {
    match input {
        PolicyInput::ParseCharacterCard(card) => return cardLimit(card),
        PolicyInput::NamedByOwner(intent) | PolicyInput::BuildIntentReview(intent) => {
            checkArgs(&intent.call.args)?;
        }
        PolicyInput::Review(call) => checkArgs(&call.params)?,
        PolicyInput::ProgressNote(progress)
            if progress.elapsedMs > maxJsInteger
                || progress.state.lastTimeMs > maxJsInteger
                || progress.state.lastStatusPromptMs > maxJsInteger =>
        {
            return Err(PluginError::invalid("回合耗时超出 JS 安全整数范围"));
        }
        PolicyInput::BuildMemoryExtraction { scopes, .. } => {
            let mut seen = BTreeSet::new();
            if !scopes.iter().all(|item| seen.insert(item.scope)) {
                return Err(PluginError::invalid("记忆作用域重复"));
            }
        }
        _ => {}
    }
    Ok(maxInputBytes)
}

pub(super) fn validMemoryOperations(operations: &[MemoryOperation]) -> bool {
    // TS 的 length 按 UTF-16 码元计，emoji 等补充平面字符占两个。
    let valid = |s: &str, max: usize| !s.is_empty() && s.encode_utf16().count() <= max;
    let optValid = |v: &Option<String>, max: usize| v.as_deref().is_none_or(|s| valid(s, max));
    operations.len() <= 5
        && operations.iter().all(|item| match item {
            MemoryOperation::Add {
                scope,
                content,
                tier,
                kind,
                why,
            } => {
                valid(scope, 20)
                    && valid(content, 500)
                    && optValid(tier, 20)
                    && optValid(kind, 20)
                    && optValid(why, 200)
            }
            MemoryOperation::Update {
                id,
                content,
                tier,
                why,
            } => valid(id, 64) && valid(content, 500) && optValid(tier, 20) && optValid(why, 200),
            MemoryOperation::Invalidate { id, reason } => valid(id, 64) && valid(reason, 200),
        })
}
