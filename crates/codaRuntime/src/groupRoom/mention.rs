//! 群聊实时成员名表、`@` 解析与 `interruptGroupMember` 目标解析（`botGroupChatDesign` §4.2 / §4.5 / §4.7）。
#![allow(non_snake_case, non_upper_case_globals)]

use crate::policy::GroupPeerEntry;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RosterMember {
    pub file: String,
    pub name: String,
    pub storeId: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionParseResult {
    pub mentionAll: bool,
    /// 按出现顺序去重后的被提及成员文件列表（绝不含 `excludeSelfFile`）。
    pub targetFiles: Vec<String>,
}

/// 生成每回合注入的 `<group_members>` 同伴名单条目（仅含名字与 `@` 写法，不含人设、职责、模型与工作区）。
pub fn buildGroupPeerEntries(roster: &[RosterMember], selfFile: &str) -> Vec<GroupPeerEntry> {
    let mut nameCounts: HashMap<&str, usize> = HashMap::new();
    for m in roster {
        *nameCounts.entry(m.name.as_str()).or_insert(0) += 1;
    }
    roster
        .iter()
        .filter(|m| m.file != selfFile)
        .map(|m| {
            let duplicated = nameCounts.get(m.name.as_str()).copied().unwrap_or(0) > 1;
            let mention = if duplicated {
                format!("@{}({})", m.name, m.storeId)
            } else {
                format!("@{}", m.name)
            };
            GroupPeerEntry {
                name: m.name.clone(),
                mention,
            }
        })
        .collect()
}

/// 格式化实时 `<group_members>` 文本块（用于工具边界名表变更热下发）。
pub fn formatGroupMembersBlock(roster: &[RosterMember], selfFile: &str) -> String {
    let entries = buildGroupPeerEntries(roster, selfFile);
    if entries.is_empty() {
        return "<group_members>\n(no other members)\n</group_members>".into();
    }
    let lines = entries
        .into_iter()
        .map(|e| format!("- {}: {}", e.name, e.mention))
        .collect::<Vec<_>>()
        .join("\n");
    format!("<group_members>\n{lines}\n</group_members>")
}

/// 解析正文中的 `@` 提及：
/// - 忽略围栏代码块（```` ``` ````）、行内代码（`` ` ``）与邮箱地址；
/// - 识别 `@所有人` / `@all`；
/// - 优先匹配 `@名字(cd-<uuid>)` 与 `@cd-<uuid>`，再按名字从长到短匹配 `@名字`；
/// - 若传入 `excludeSelfFile`，自动排除自身（成员不可 `@` 自己）。
pub fn parseMentions(
    text: &str,
    roster: &[RosterMember],
    excludeSelfFile: Option<&str>,
) -> MentionParseResult {
    let stripped = stripCodeRegions(text);
    let mut mentionAll = false;
    let mut targets: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // 按名字长度降序排列用于前缀匹配。
    let mut sortedByName: Vec<&RosterMember> = roster.iter().collect();
    sortedByName.sort_by_key(|a| std::cmp::Reverse(a.name.len()));

    let mut prevChar: Option<char> = None;

    for (idx, ch) in stripped.char_indices() {
        if ch != '@' && ch != '＠' {
            prevChar = Some(ch);
            continue;
        }
        // 邮箱或标识符中间的 `@`（如 `foo@bar.com`）忽略。
        if prevChar.is_some_and(isEmailLocalChar) {
            prevChar = Some(ch);
            continue;
        }
        let after = &stripped[idx + ch.len_utf8()..];
        if after.is_empty() {
            prevChar = Some(ch);
            continue;
        }

        // 1. `@所有人` / `@all`
        if let Some(rest) = after.strip_prefix("所有人")
            && isMentionBoundary(rest)
        {
            mentionAll = true;
            prevChar = Some(ch);
            continue;
        }
        if after.len() >= 3
            && after.is_char_boundary(3)
            && after[..3].eq_ignore_ascii_case("all")
            && isMentionBoundary(&after[3..])
        {
            mentionAll = true;
            prevChar = Some(ch);
            continue;
        }

        // 2. 优先匹配 `@名字(cd-<uuid>)`
        let mut matchedMember: Option<&RosterMember> = None;
        for m in &sortedByName {
            if m.name.is_empty() || m.storeId.is_empty() {
                continue;
            }
            let pattern = format!("{}({})", m.name, m.storeId);
            if let Some(rest) = stripAsciiCaseInsensitivePrefix(after, &pattern)
                && isMentionBoundary(rest)
            {
                matchedMember = Some(*m);
                break;
            }
        }

        // 3. 匹配 `@cd-<uuid>`
        if matchedMember.is_none() {
            for m in roster {
                if m.storeId.is_empty() {
                    continue;
                }
                if let Some(rest) = stripAsciiCaseInsensitivePrefix(after, &m.storeId)
                    && isMentionBoundary(rest)
                {
                    matchedMember = Some(m);
                    break;
                }
            }
        }

        // 4. 按名字从长到短匹配 `@名字`
        if matchedMember.is_none() {
            let mut matchedName: Option<&str> = None;
            for m in &sortedByName {
                if m.name.is_empty() {
                    continue;
                }
                if let Some(rest) = after.strip_prefix(m.name.as_str())
                    && isMentionBoundary(rest)
                {
                    matchedName = Some(m.name.as_str());
                    break;
                }
            }
            if let Some(name) = matchedName {
                // 若存在重名且未带 `(cd-<uuid>)`，全部同名成员都匹配（不丢消息）。
                for m in roster {
                    if m.name == name
                        && excludeSelfFile != Some(m.file.as_str())
                        && seen.insert(m.file.clone())
                    {
                        targets.push(m.file.clone());
                    }
                }
                prevChar = Some(ch);
                continue;
            }
        }

        if let Some(m) = matchedMember
            && excludeSelfFile != Some(m.file.as_str())
            && seen.insert(m.file.clone())
        {
            targets.push(m.file.clone());
        }
        prevChar = Some(ch);
    }

    if mentionAll {
        for m in roster {
            if excludeSelfFile != Some(m.file.as_str()) && seen.insert(m.file.clone()) {
                targets.push(m.file.clone());
            }
        }
    }

    MentionParseResult {
        mentionAll,
        targetFiles: targets,
    }
}

/// 按实时成员名表解析 `interruptGroupMember` 的 `member` 参数（§4.5.1）：
/// - 支持 `名字`、`名字(cd-<uuid>)`、`cd-<uuid>`（允许带前导 `@` / `＠`）；
/// - 禁止打断自己；
/// - 重名未带 `cd-<uuid>`、无匹配或已移出时直接返回错误，绝不猜测目标。
pub fn resolveInterruptTarget(
    rawMember: &str,
    roster: &[RosterMember],
    selfFile: &str,
) -> Result<RosterMember, String> {
    let trimmed = rawMember
        .trim()
        .trim_start_matches(['@', '＠'])
        .trim();
    if trimmed.is_empty() {
        return Err("请指定要打断的群成员名称或 cd-<uuid>".into());
    }

    // 1. 精确匹配 `cd-<uuid>` 或 `名字(cd-<uuid>)`
    if let Some(found) = roster.iter().find(|m| {
        m.storeId.eq_ignore_ascii_case(trimmed)
            || format!("{}({})", m.name, m.storeId).eq_ignore_ascii_case(trimmed)
    }) {
        if found.file == selfFile {
            return Err("不能打断自己".into());
        }
        return Ok(found.clone());
    }

    // 2. 按名字匹配（严格拒绝重名歧义）
    let matches: Vec<&RosterMember> = roster.iter().filter(|m| m.name == trimmed).collect();
    match matches.len() {
        0 => Err(format!("群聊中找不到成员「{trimmed}」（可能未在群内或已被移出）")),
        1 => {
            let m = matches[0];
            if m.file == selfFile {
                return Err("不能打断自己".into());
            }
            Ok(m.clone())
        }
        _ => {
            let options = matches
                .iter()
                .filter(|m| m.file != selfFile)
                .map(|m| format!("{}({})", m.name, m.storeId))
                .collect::<Vec<_>>()
                .join("、");
            Err(format!(
                "群聊中有多位名为「{trimmed}」的成员，请改用带标识的写法明确指定：{options}"
            ))
        }
    }
}

fn isEmailLocalChar(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '+')
}

fn isMentionBoundary(rest: &str) -> bool {
    let Some(next) = rest.chars().next() else {
        return true;
    };
    !next.is_alphanumeric() && next != '_' && next != '-'
}

fn stripAsciiCaseInsensitivePrefix<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    if s[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// 将围栏代码块与行内代码片段替换为空格，避免代码中的 `@foo` 触发群成员。
fn stripCodeRegions(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut inFenced = false;
    let mut inInline = false;

    while let Some(ch) = chars.next() {
        if ch == '`' {
            if !inInline && chars.peek() == Some(&'`') {
                let mut count = 1;
                while chars.peek() == Some(&'`') {
                    chars.next();
                    count += 1;
                }
                if count >= 3 {
                    inFenced = !inFenced;
                    out.push(' ');
                    continue;
                }
            }
            if !inFenced {
                inInline = !inInline;
                out.push(' ');
                continue;
            }
        }
        if inFenced || inInline {
            if ch == '\n' {
                out.push('\n');
            } else {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampleRoster() -> Vec<RosterMember> {
        vec![
            RosterMember {
                file: "alice.jsonl".into(),
                name: "小研".into(),
                storeId: "cd-11111111-1111-1111-1111-111111111111".into(),
            },
            RosterMember {
                file: "alice2.jsonl".into(),
                name: "小研".into(),
                storeId: "cd-22222222-2222-2222-2222-222222222222".into(),
            },
            RosterMember {
                file: "coder.jsonl".into(),
                name: "小研助手".into(),
                storeId: "cd-33333333-3333-3333-3333-333333333333".into(),
            },
        ]
    }

    #[test]
    fn longestNameAndDisambiguatedMentionAndIgnoreEmailCode() {
        let roster = sampleRoster();
        let text = "请 @小研助手 看一下，另外 @小研(cd-22222222-2222-2222-2222-222222222222) 帮忙，邮箱 test@小研助手.com 和 `@小研` 忽略";
        let res = parseMentions(text, &roster, None);
        assert!(!res.mentionAll);
        assert_eq!(res.targetFiles, vec!["coder.jsonl", "alice2.jsonl"]);
    }

    #[test]
    fn mentionAllExcludesSelf() {
        let roster = sampleRoster();
        let res = parseMentions("@所有人 同步一下", &roster, Some("coder.jsonl"));
        assert!(res.mentionAll);
        assert_eq!(res.targetFiles, vec!["alice.jsonl", "alice2.jsonl"]);
    }

    #[test]
    fn resolveInterruptRejectsDuplicateNameWithoutStoreId() {
        let roster = sampleRoster();
        let err = resolveInterruptTarget("小研", &roster, "coder.jsonl").unwrap_err();
        assert!(err.contains("cd-11111111"));
        let ok = resolveInterruptTarget(
            "@小研(cd-22222222-2222-2222-2222-222222222222)",
            &roster,
            "coder.jsonl",
        )
        .unwrap();
        assert_eq!(ok.file, "alice2.jsonl");
        assert!(resolveInterruptTarget("小研助手", &roster, "coder.jsonl").is_err());
    }

    #[test]
    fn groupPeersDisambiguatesDuplicatesWithoutExtraFields() {
        let roster = sampleRoster();
        let block = formatGroupMembersBlock(&roster, "coder.jsonl");
        assert!(block.contains("@小研(cd-11111111-1111-1111-1111-111111111111)"));
        assert!(block.contains("@小研(cd-22222222-2222-2222-2222-222222222222)"));
        assert!(!block.contains("小研助手"));
    }
}
