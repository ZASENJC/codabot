//! `dsh` 实时生成预览（设计 `docs/harnessDshDesign.md` §12.6）：`dsh` 的 ACP 只在一步定稿后整段发出思考与正文，
//! 模型路由插件另把进程内的 `agent/assistant-stream` 分片经模型桥转述过来。这里为每个会话维护「还没定稿的尾巴」，
//! 并在 ACP 定稿内容到达时对账：
//! - 定稿与实时块一致：实时块原地转正（`acp.live.commit`），定稿不再重复下发；
//! - 实时块只到了一部分（插件那批还在路上）：转正后补上差的后缀；
//! - 对不上、生成作废（重试 / 失败）或回合结束还有剩：剩下的实时块整体撤回（`acp.live.drop`），定稿照常下发。
//!
//! 定稿始终以 ACP 为准，实时内容只是预览；两条通道互不保证先后，迟到的分片按尝试号丢弃。
//! 纯状态与转换，不碰中枢的锁与广播。

use super::api::{AcpLiveBlock, AcpLiveKind, AcpLiveTail, AcpStreamEvent};
use std::collections::VecDeque;
use uuid::Uuid;

/// 一条尾巴最多累积的字节数；超出后不再追加（之后由定稿补齐）。
const maxTailBytes: usize = 8 * 1024 * 1024;
/// 记住的已结束尝试号与已定稿消息 ID 个数（只用来丢迟到的分片）。
const keepRecent: usize = 32;
/// 一条尾巴最多的块数（只带工具名的空增量不计字节，靠它封顶）。
const maxTailBlocks: usize = 256;

#[derive(Clone)]
struct Block {
    /// `dsh` 流里的块序号。
    index: u32,
    kind: AcpLiveKind,
    text: String,
    toolCallId: Option<String>,
    toolName: Option<String>,
    committed: bool,
}

#[derive(Clone)]
struct Tail {
    /// 发给页面的生成标识（插件的尝试号在 `dsh` 重启后会重复，不外发）。
    key: String,
    attempt: String,
    blocks: Vec<Block>,
    /// 插件报的定稿消息 ID：`None` 还没结束，`Some(None)` 已定稿但插件没对上 ID。
    outcome: Option<Option<String>>,
    /// 已开始与这条 ACP 消息对账（之后不再接收实时增量）。
    bound: Option<String>,
    /// 已对上的内容块个数（不含工具块）。
    cursor: usize,
    bytes: usize,
}

impl Tail {
    fn contentBlocks(&self) -> Vec<usize> {
        (0..self.blocks.len()).filter(|&i| self.blocks[i].kind != AcpLiveKind::Tool).collect()
    }
}

/// 对账时中枢要做的事，按顺序执行。
pub(super) enum LiveStep {
    Emit(Box<AcpStreamEvent>),
    /// 把这段定稿内容作为新的一段（不并入前一段）记进会话。
    Commit { kind: AcpLiveKind, text: String },
    /// 定稿比实时多出的后缀：并入刚转正的那段，并照常下发 `acp.turn.text` / `acp.turn.thinking`。
    Append { kind: AcpLiveKind, text: String },
}

#[derive(Clone, Default)]
pub(super) struct LiveState {
    tail: Option<Tail>,
    done: VecDeque<String>,
    committed: VecDeque<String>,
    /// ACP 已送到的工具调用 ID：只含工具调用的一步没有可对账的正文，实时分片迟到时靠它认出已定稿。
    committedTools: VecDeque<String>,
}

fn remember(list: &mut VecDeque<String>, value: &str) {
    if list.iter().any(|item| item == value) {
        return;
    }
    if list.len() >= keepRecent {
        list.pop_front();
    }
    list.push_back(value.to_owned());
}

impl LiveState {
    /// 当前尾巴里还没定稿的块（会话快照用）。
    pub fn snapshot(&self) -> Option<AcpLiveTail> {
        let tail = self.tail.as_ref()?;
        let blocks: Vec<_> = tail
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| !b.committed && (!b.text.is_empty() || b.toolName.is_some()))
            .map(|(block, b)| AcpLiveBlock {
                block,
                kind: b.kind,
                text: b.text.clone(),
                toolCallId: b.toolCallId.clone(),
                toolName: b.toolName.clone(),
            })
            .collect();
        (!blocks.is_empty()).then(|| AcpLiveTail { attempt: tail.key.clone(), blocks })
    }

    /// 会话内容被整体换掉（重新载入、回放）：丢掉尾巴，不发事件（页面会拿新快照）。
    pub fn reset(&mut self) {
        if let Some(tail) = self.tail.take() {
            remember(&mut self.done, &tail.attempt);
        }
    }

    /// 结束当前尾巴：还有没定稿的块就整体撤回。
    pub fn finish(&mut self, sessionId: &str) -> Vec<AcpStreamEvent> {
        let Some(tail) = self.tail.take() else {
            return Vec::new();
        };
        remember(&mut self.done, &tail.attempt);
        if tail.blocks.iter().all(|b| b.committed) {
            return Vec::new();
        }
        vec![AcpStreamEvent::LiveDrop { sessionId: sessionId.to_owned(), attempt: tail.key }]
    }

    /// 已在对账的消息之后来了别的更新（工具调用、用量、计划）：这条消息的定稿内容已经到齐。
    /// 只含工具调用的一步没有可对账的思考与正文：定稿的工具调用 ID 与实时工具块对上，也说明这条尾巴已定稿。
    pub fn boundary(&mut self, sessionId: &str, toolCallId: Option<&str>) -> Vec<AcpStreamEvent> {
        if let Some(id) = toolCallId {
            remember(&mut self.committedTools, id);
        }
        let ends = self.tail.as_ref().is_some_and(|tail| {
            tail.bound.is_some()
                || toolCallId.is_some_and(|id| {
                    tail.blocks.iter().any(|b| b.kind == AcpLiveKind::Tool && b.toolCallId.as_deref() == Some(id))
                })
        });
        if ends {
            return self.finish(sessionId);
        }
        Vec::new()
    }

    pub fn start(&mut self, sessionId: &str, attempt: &str) -> Vec<AcpStreamEvent> {
        if self.done.iter().any(|a| a == attempt) || self.tail.as_ref().is_some_and(|t| t.attempt == attempt) {
            return Vec::new();
        }
        let events = self.finish(sessionId);
        self.tail = Some(Tail {
            key: Uuid::new_v4().simple().to_string(),
            attempt: attempt.to_owned(),
            blocks: Vec::new(),
            outcome: None,
            bound: None,
            cursor: 0,
            bytes: 0,
        });
        events
    }

    #[allow(clippy::too_many_arguments)]
    pub fn delta(
        &mut self,
        sessionId: &str,
        attempt: &str,
        index: u32,
        kind: AcpLiveKind,
        text: &str,
        toolCallId: Option<String>,
        toolName: Option<String>,
    ) -> Vec<AcpStreamEvent> {
        let Some(tail) = self.tail.as_mut().filter(|t| t.attempt == attempt && t.bound.is_none() && t.outcome.is_none()) else {
            return Vec::new();
        };
        // 这个工具调用 ACP 已经定稿送到（实时分片迟到）：这次生成已经结束，撤回预览。
        if kind == AcpLiveKind::Tool && toolCallId.as_ref().is_some_and(|id| self.committedTools.contains(id)) {
            return self.finish(sessionId);
        }
        let nameOnly = text.is_empty() && kind == AcpLiveKind::Tool && toolName.is_some();
        if (text.is_empty() && !nameOnly) || tail.bytes + text.len() > maxTailBytes {
            return Vec::new();
        }
        let block = match tail.blocks.iter().rposition(|b| b.index == index && b.kind == kind) {
            Some(found) => found,
            None if tail.blocks.len() >= maxTailBlocks => return Vec::new(),
            None => {
                tail.blocks.push(Block { index, kind, text: String::new(), toolCallId: None, toolName: None, committed: false });
                tail.blocks.len() - 1
            }
        };
        let entry = &mut tail.blocks[block];
        entry.text.push_str(text);
        if entry.toolCallId.is_none() {
            entry.toolCallId = toolCallId;
        }
        if entry.toolName.is_none() {
            entry.toolName = toolName;
        }
        tail.bytes += text.len();
        let tool = kind == AcpLiveKind::Tool;
        vec![AcpStreamEvent::LiveDelta {
            sessionId: sessionId.to_owned(),
            attempt: tail.key.clone(),
            block,
            kind,
            delta: text.to_owned(),
            toolCallId: if tool { entry.toolCallId.clone() } else { None },
            toolName: if tool { entry.toolName.clone() } else { None },
        }]
    }

    pub fn end(&mut self, sessionId: &str, attempt: &str, committed: bool, messageId: Option<String>) -> Vec<AcpStreamEvent> {
        let Some(tail) = self.tail.as_mut().filter(|t| t.attempt == attempt) else {
            remember(&mut self.done, attempt);
            return Vec::new();
        };
        // 作废的生成，或它的定稿早已经 ACP 送到（实时流整个迟到）：撤回预览。
        let stale = messageId.as_ref().is_some_and(|id| tail.bound.is_none() && self.committed.contains(id));
        if !committed || stale {
            return self.finish(sessionId);
        }
        tail.outcome = Some(messageId);
        Vec::new()
    }

    /// ACP 送来一段定稿的思考或正文。返回中枢要做的事，以及这段是否已被处理（否则照常走原流程）。
    pub fn content(&mut self, sessionId: &str, kind: AcpLiveKind, text: &str, messageId: Option<&str>) -> (Vec<LiveStep>, bool) {
        let mut steps = Vec::new();
        let Some(messageId) = messageId else {
            return (steps, false);
        };
        remember(&mut self.committed, messageId);
        let Some(tail) = self.tail.as_mut() else {
            return (steps, false);
        };
        match &tail.bound {
            Some(bound) if bound != messageId => {
                steps.extend(self.finish(sessionId).into_iter().map(|event| LiveStep::Emit(Box::new(event))));
                return (steps, false);
            }
            Some(_) => {}
            None => {
                // 尾巴属于哪条消息：插件报过 ID 就按 ID；还没报就看首块是否吻合（同一会话同时只有一次生成）。
                let claimed = match &tail.outcome {
                    Some(Some(id)) => Some(id == messageId),
                    _ => None,
                };
                if claimed == Some(false) {
                    return (steps, false);
                }
                let agrees = tail
                    .contentBlocks()
                    .first()
                    .map(|&i| &tail.blocks[i])
                    .is_some_and(|b| b.kind == kind && text.starts_with(b.text.as_str()));
                if !agrees {
                    if claimed == Some(true) {
                        steps.extend(self.finish(sessionId).into_iter().map(|event| LiveStep::Emit(Box::new(event))));
                    }
                    return (steps, false);
                }
                tail.bound = Some(messageId.to_owned());
            }
        }
        let content = tail.contentBlocks();
        // 定稿比实时多出整块：照常下发。
        let Some(&at) = content.get(tail.cursor) else {
            return (steps, false);
        };
        let last = tail.cursor + 1 == content.len();
        let block = &mut tail.blocks[at];
        let same = block.kind == kind && block.text == text;
        let extends = block.kind == kind && last && text.starts_with(block.text.as_str());
        if !same && !extends {
            steps.extend(self.finish(sessionId).into_iter().map(|event| LiveStep::Emit(Box::new(event))));
            return (steps, false);
        }
        block.committed = true;
        tail.cursor += 1;
        let shown = block.text.len();
        steps.push(LiveStep::Commit { kind, text: block.text.clone() });
        steps.push(LiveStep::Emit(Box::new(AcpStreamEvent::LiveCommit {
            sessionId: sessionId.to_owned(),
            attempt: tail.key.clone(),
            block: at,
        })));
        if !same {
            steps.push(LiveStep::Append { kind, text: text[shown..].to_owned() });
        }
        (steps, true)
    }
}
