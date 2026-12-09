//! 群聊首字 `[NO_REPLY]` 门控（挂载在通用 `ThinkingStreamFilter` 之后，`botGroupChatDesign` §4.4.1）。
//!
//! - 按 `char` 逐字符比对 `[NO_REPLY]` 前缀，首字不匹配即 0ms 放行，不提前发 `memberStreamStart`；
//! - 仅在 `canSkip == true`（未 `@` 广播、被早先打断标记 `preempted`、或 `trigger.seq <= prevTurnLastSeenSeq`）
//!   且尚未落盘 `memberAck`、未调用任何工具时启用；
//! - 一旦落盘 `memberAck` 或调过工具，立即调用 `disable()` 永久关闭本轮门控（防双成员互让死锁）。
#![allow(non_snake_case, non_upper_case_globals)]

const noReplyToken: &str = "[NO_REPLY]";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateOutput {
    /// 仍在 `[NO_REPLY]` 合法前缀内，暂不向前端发送 `memberStreamStart`。
    Buffered,
    /// 已确认不是 `[NO_REPLY]`，立即放行这段可见文本（含先前暂存字符）。
    Release(String),
    /// 整段文本精确匹配 `[NO_REPLY]`（或全空白且允许跳过）。
    MatchedNoReply,
}

#[derive(Clone, Debug)]
pub struct NoReplyGate {
    enabled: bool,
    released: bool,
    buffer: String,
}

impl NoReplyGate {
    pub fn new(canSkip: bool) -> Self {
        Self {
            enabled: canSkip,
            released: !canSkip,
            buffer: String::new(),
        }
    }

    /// 一旦落盘 `memberAck` 或调过工具，立即关闭 `[NO_REPLY]` 门控并冲刷已有缓冲。
    pub fn disable(&mut self) -> Option<String> {
        self.enabled = false;
        self.released = true;
        if self.buffer.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buffer))
        }
    }

    pub fn isReleased(&self) -> bool {
        self.released
    }

    /// 推入经过 `ThinkingStreamFilter` 过滤后的可见文本增量。
    pub fn push(&mut self, visibleDelta: &str) -> GateOutput {
        if visibleDelta.is_empty() {
            return GateOutput::Buffered;
        }
        if !self.enabled || self.released {
            return GateOutput::Release(visibleDelta.to_owned());
        }
        self.buffer.push_str(visibleDelta);
        let trimmed = self.buffer.trim_start();
        if trimmed.is_empty() {
            return GateOutput::Buffered;
        }
        // 逐字符前缀校验：一旦出现任何不匹配字符（或超出 token 长度的非空白后缀），立即 0ms 放行。
        if noReplyToken.starts_with(trimmed) {
            return GateOutput::Buffered;
        }
        if let Some(after) = trimmed.strip_prefix(noReplyToken)
            && after.trim().is_empty()
        {
            return GateOutput::Buffered;
        }
        self.released = true;
        GateOutput::Release(std::mem::take(&mut self.buffer))
    }

    /// 步末结算：判断缓冲区是否精确匹配 `[NO_REPLY]`。
    pub fn finish(&mut self) -> GateOutput {
        if !self.enabled || self.released {
            if self.buffer.is_empty() {
                return GateOutput::Buffered;
            }
            return GateOutput::Release(std::mem::take(&mut self.buffer));
        }
        let trimmed = self.buffer.trim();
        if trimmed == noReplyToken || trimmed.is_empty() {
            self.buffer.clear();
            GateOutput::MatchedNoReply
        } else {
            self.released = true;
            GateOutput::Release(std::mem::take(&mut self.buffer))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn releasesImmediatelyOnFirstNonMatchingChar() {
        let mut gate = NoReplyGate::new(true);
        assert_eq!(gate.push("好"), GateOutput::Release("好".into()));
        assert_eq!(gate.push("的"), GateOutput::Release("的".into()));
    }

    #[test]
    fn detectsChunkedNoReply() {
        let mut gate = NoReplyGate::new(true);
        assert_eq!(gate.push("  [NO_"), GateOutput::Buffered);
        assert_eq!(gate.push("REPLY]  "), GateOutput::Buffered);
        assert_eq!(gate.finish(), GateOutput::MatchedNoReply);
    }

    #[test]
    fn releasesIfExtraProseFollowsNoReply() {
        let mut gate = NoReplyGate::new(true);
        assert_eq!(gate.push("[NO_REPLY]"), GateOutput::Buffered);
        assert_eq!(
            gate.push(" 其实我有话说"),
            GateOutput::Release("[NO_REPLY] 其实我有话说".into())
        );
    }

    #[test]
    fn disabledGateNeverSkips() {
        let mut gate = NoReplyGate::new(false);
        assert_eq!(
            gate.push("[NO_REPLY]"),
            GateOutput::Release("[NO_REPLY]".into())
        );
    }
}
