//! 通用流式思考链过滤器（`ThinkingStreamFilter`）。
//!
//! 剥离混入文本流中的 `<think>`/`<thinking>`/`<thought>` 标签块、孤立闭合标签（跳过反引号代码片段）
//! 与行首 `vet_context:` 草稿前缀。正常正文零延迟放行，仅在遇到疑似标签或前缀的边界处做最小缓冲。
#![allow(non_snake_case, non_upper_case_globals)]

const openTags: [&str; 3] = ["<think>", "<thinking>", "<thought>"];
const closeTags: [&str; 3] = ["</think>", "</thinking>", "</thought>"];
const vetPrefix: &str = "vet_context:";

#[derive(Clone, Debug)]
pub struct ThinkingStreamFilter {
    /// 尚未确认是否属于起始 `vet_context:` 或前置 `<think>` 块的前导缓冲区。
    leadingBuf: String,
    /// 是否已完成前导 `vet_context:` 探测。
    leadingDone: bool,
    /// 当前是否处于前导 `vet_context:` 草稿段内（等待空行切回正文）。
    inVetContext: bool,
    /// 当前打开的思考标签嵌套栈（按标签名匹配闭合，如 `"think"` / `"thinking"` / `"thought"`）。
    tagStack: Vec<&'static str>,
    /// 思考标签内或正文尾部可能截断标签的临时尾缓冲。
    tailBuf: String,
    /// 是否在正文反引号代码片段中（跳过孤立闭合标签判定）。
    inBacktick: bool,
    /// 尚未释放任何非空正文（用于在剥离思考块后顺手吃掉紧跟的前导空白）。
    emittedAny: bool,
}

impl Default for ThinkingStreamFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl ThinkingStreamFilter {
    pub fn new() -> Self {
        Self {
            leadingBuf: String::new(),
            leadingDone: false,
            inVetContext: false,
            tagStack: Vec::new(),
            tailBuf: String::new(),
            inBacktick: false,
            emittedAny: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 推入一段模型文本增量，立即返回可安全展示给用户的可见正文。
    pub fn push(&mut self, delta: &str) -> String {
        if delta.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        if !self.leadingDone {
            self.leadingBuf.push_str(delta);
            self.processLeading(&mut out, false);
        } else {
            self.processBody(delta, &mut out, false);
        }
        out
    }

    /// 结束当前步，冲刷所有已缓冲但非思考标签的残余正文。
    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        if !self.leadingDone {
            self.processLeading(&mut out, true);
        }
        self.processBody("", &mut out, true);
        out
    }

    fn processLeading(&mut self, out: &mut String, eof: bool) {
        if self.inVetContext {
            if let Some(sep) = findDoubleNewline(&self.leadingBuf) {
                let rest = self.leadingBuf[sep..].to_owned();
                self.leadingBuf.clear();
                self.inVetContext = false;
                self.leadingDone = true;
                self.processBody(&rest, out, eof);
            } else if eof {
                // 整段都是 vet_context 且没有后续正文，保持清空。
                self.leadingBuf.clear();
                self.inVetContext = false;
                self.leadingDone = true;
            }
            return;
        }

        let trimmedStart = self.leadingBuf.trim_start_matches([' ', '\t', '\r', '\n']);
        if trimmedStart.is_empty() {
            if eof {
                self.leadingBuf.clear();
                self.leadingDone = true;
            }
            return;
        }
        let lower = trimmedStart.to_ascii_lowercase();
        if lower.starts_with(vetPrefix) {
            self.inVetContext = true;
            if let Some(sep) = findDoubleNewline(&self.leadingBuf) {
                let rest = self.leadingBuf[sep..].to_owned();
                self.leadingBuf.clear();
                self.inVetContext = false;
                self.leadingDone = true;
                self.processBody(&rest, out, eof);
            } else if eof {
                self.leadingBuf.clear();
                self.inVetContext = false;
                self.leadingDone = true;
            }
            return;
        }
        if !eof && vetPrefix.starts_with(&lower) {
            // 仍可能是 vet_context: 的不完整前缀，继续等下一片。
            return;
        }
        // 已确认不是 vet_context:，整段转交主体标签过滤器。
        let buf = std::mem::take(&mut self.leadingBuf);
        self.leadingDone = true;
        self.processBody(&buf, out, eof);
    }

    fn processBody(&mut self, incoming: &str, out: &mut String, eof: bool) {
        if !incoming.is_empty() {
            self.tailBuf.push_str(incoming);
        }
        let mut idx = 0;
        let totalLen = self.tailBuf.len();
        while idx < totalLen {
            let rest = &self.tailBuf[idx..];
            if !self.tagStack.is_empty() {
                if let Some(lt) = rest.find('<') {
                    idx += lt;
                    let afterLt = &self.tailBuf[idx..];
                    if let Some((tagName, len)) = matchOpenTag(afterLt) {
                        self.tagStack.push(tagName);
                        idx += len;
                        continue;
                    }
                    if let Some((tagName, len)) = matchCloseTag(afterLt) {
                        if let Some(pos) = self.tagStack.iter().rposition(|&t| t == tagName) {
                            self.tagStack.truncate(pos);
                        }
                        idx += len;
                        continue;
                    }
                    if !eof && couldBeTagPrefix(afterLt) {
                        break;
                    }
                    idx += 1;
                } else {
                    idx = totalLen;
                }
                continue;
            }

            // 正文态：扫描到 `<` 或 `` ` ``。
            let mut nextSpecial = None;
            for (offset, ch) in rest.char_indices() {
                if ch == '<' || ch == '`' {
                    nextSpecial = Some((offset, ch));
                    break;
                }
            }
            match nextSpecial {
                None => {
                    emitVisible(&mut self.emittedAny, rest, out);
                    idx = totalLen;
                }
                Some((offset, ch)) => {
                    if offset > 0 {
                        emitVisible(&mut self.emittedAny, &rest[..offset], out);
                        idx += offset;
                    }
                    if ch == '`' {
                        self.inBacktick = !self.inBacktick;
                        emitVisible(&mut self.emittedAny, "`", out);
                        idx += 1;
                        continue;
                    }
                    let afterLt = &self.tailBuf[idx..];
                    if !self.inBacktick {
                        if let Some((tagName, len)) = matchOpenTag(afterLt) {
                            self.tagStack.push(tagName);
                            idx += len;
                            continue;
                        }
                        if let Some((_, len)) = matchCloseTag(afterLt) {
                            // 剥离代码片段外的孤立闭合思考标签。
                            idx += len;
                            continue;
                        }
                        if !eof && couldBeTagPrefix(afterLt) {
                            break;
                        }
                    }
                    emitVisible(&mut self.emittedAny, "<", out);
                    idx += 1;
                }
            }
        }
        if idx > 0 {
            self.tailBuf.drain(..idx);
        }
        if eof && !self.tailBuf.is_empty() {
            if self.tagStack.is_empty() {
                let tail = std::mem::take(&mut self.tailBuf);
                emitVisible(&mut self.emittedAny, &tail, out);
            } else {
                // 未闭合的思考标签不泄漏到正文。
                self.tailBuf.clear();
            }
        }
    }
}

fn emitVisible(emittedAny: &mut bool, piece: &str, out: &mut String) {
    if piece.is_empty() {
        return;
    }
    if !*emittedAny {
        let trimmed = piece.trim_start_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return;
        }
        if !trimmed.trim().is_empty() {
            *emittedAny = true;
        }
        out.push_str(trimmed);
    } else {
        out.push_str(piece);
    }
}

fn findDoubleNewline(s: &str) -> Option<usize> {
    if let Some(pos) = s.find("\r\n\r\n") {
        return Some(pos + 4);
    }
    if let Some(pos) = s.find("\n\n") {
        return Some(pos + 2);
    }
    None
}

fn matchOpenTag(s: &str) -> Option<(&'static str, usize)> {
    for tag in openTags {
        if s.len() >= tag.len() && s.is_char_boundary(tag.len()) && s[..tag.len()].eq_ignore_ascii_case(tag) {
            let name = match tag {
                "<think>" => "think",
                "<thinking>" => "thinking",
                _ => "thought",
            };
            return Some((name, tag.len()));
        }
    }
    None
}

fn matchCloseTag(s: &str) -> Option<(&'static str, usize)> {
    for tag in closeTags {
        if s.len() >= tag.len() && s.is_char_boundary(tag.len()) && s[..tag.len()].eq_ignore_ascii_case(tag) {
            let name = match tag {
                "</think>" => "think",
                "</thinking>" => "thinking",
                _ => "thought",
            };
            return Some((name, tag.len()));
        }
    }
    None
}

fn couldBeTagPrefix(s: &str) -> bool {
    if !s.starts_with('<') || s.len() >= "</thinking>".len() {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    openTags.iter().chain(closeTags.iter()).any(|tag| tag.starts_with(&lower))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runChunks(chunks: &[&str]) -> String {
        let mut f = ThinkingStreamFilter::new();
        let mut out = String::new();
        for c in chunks {
            out.push_str(&f.push(c));
        }
        out.push_str(&f.finish());
        out
    }

    #[test]
    fn stripsSplitThinkTags() {
        let out = runChunks(&["<th", "ink>秘密推理", "</thi", "nk>\n\n你好世界"]);
        assert_eq!(out, "你好世界");
    }

    #[test]
    fn stripsNestedThinkingAndThought() {
        let out = runChunks(&["<thinking>a<thought>b</thought>c</thinking>最终答复"]);
        assert_eq!(out, "最终答复");
    }

    #[test]
    fn stripsVetContextPrefix() {
        let out = runChunks(&["vet_", "context: draft note\nline2\n\n正式回复"]);
        assert_eq!(out, "正式回复");
    }

    #[test]
    fn preservesNormalAngleBracketsAndInlineCodeCloseTag() {
        let out = runChunks(&["1 < 2 且 `</think>` 保留", "，孤立</think>去除"]);
        assert_eq!(out, "1 < 2 且 `</think>` 保留，孤立去除");
    }

    #[test]
    fn streamsNormalChineseImmediately() {
        let mut f = ThinkingStreamFilter::new();
        assert_eq!(f.push("好的"), "好的");
        assert_eq!(f.push("，我来看看"), "，我来看看");
        assert_eq!(f.finish(), "");
    }
}
