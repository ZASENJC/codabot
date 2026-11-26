use serde_json::{Value, json};
use similar::{ChangeTag, DiffTag, TextDiff};
use std::fmt::Write;
use unicode_normalization::UnicodeNormalization;

struct Edit {
    oldText: String,
    newText: String,
    foldedText: String,
}

struct Match {
    id: usize,
    start: usize,
    end: usize,
}

fn lineFeeds(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn folded(text: &str) -> String {
    let normalized: String = text.nfkc().collect();
    let mut result = String::with_capacity(normalized.len());
    for (index, line) in normalized.split('\n').enumerate() {
        if index > 0 {
            result.push('\n');
        }
        // ECMAScript 的 trimEnd 包含 BOM，不包含 U+0085。
        let line = line
            .trim_end_matches(|c: char| (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}');
        result.extend(line.chars().map(|c| match c {
            '‘' | '’' | '‚' | '‛' => '\'',
            '“' | '”' | '„' | '‟' => '"',
            '‐' | '‑' | '‒' | '–' | '—' | '―' | '−' => '-',
            '\u{a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => ' ',
            _ => c,
        }));
    }
    result
}

fn replacement(value: &Value) -> Option<Edit> {
    let oldText = lineFeeds(value.get("oldText")?.as_str()?);
    let newText = lineFeeds(value.get("newText")?.as_str()?);
    Some(Edit {
        foldedText: folded(&oldText),
        oldText,
        newText,
    })
}

fn prepareEdits(args: &Value) -> Result<Vec<Edit>, String> {
    // 历史调用既可能传单个对象，也可能把整个 edits 编成 JSON 字符串。
    let input = args.get("edits");
    let parsed = input
        .and_then(Value::as_str)
        .and_then(|text| serde_json::from_str::<Value>(text).ok());
    let mut edits = match parsed.as_ref().or(input) {
        Some(Value::Array(items)) => items.iter().enumerate().map(|(i, item)| {
            replacement(item).ok_or_else(|| format!("Edit tool input is invalid. edits[{i}] must contain string oldText and newText."))
        }).collect::<Result<Vec<_>, _>>()?,
        Some(item) => replacement(item).into_iter().collect(),
        None => Vec::new(),
    };
    edits.extend(replacement(args));
    if edits.is_empty() {
        return Err(
            "Edit tool input is invalid. edits must contain at least one replacement.".into(),
        );
    }
    Ok(edits)
}

fn findMatches(
    source: &str,
    fuzzy: &str,
    edits: &[Edit],
    path: &str,
) -> Result<Vec<Match>, String> {
    let mut matches = Vec::with_capacity(edits.len());
    for (id, edit) in edits.iter().enumerate() {
        let exact = &edit.oldText;
        let key = if source.contains(exact.as_str()) {
            exact
        } else {
            &edit.foldedText
        };
        let Some(start) = source.find(key.as_str()) else {
            return Err(if edits.len() == 1 {
                format!(
                    "Could not find the exact text in {path}. The old text must match exactly including all whitespace and newlines."
                )
            } else {
                format!(
                    "Could not find edits[{id}] in {path}. The oldText must match exactly including all whitespace and newlines."
                )
            });
        };
        let count = if edit.foldedText.is_empty() {
            // 与 JS split("").length - 1 的重复判断一致，按 UTF-16 码元计数。
            fuzzy.encode_utf16().count().saturating_sub(1)
        } else {
            fuzzy.matches(edit.foldedText.as_str()).count()
        };
        if count > 1 {
            return Err(if edits.len() == 1 {
                format!(
                    "Found {count} occurrences of the text in {path}. The text must be unique. Please provide more context to make it unique."
                )
            } else {
                format!(
                    "Found {count} occurrences of edits[{id}] in {path}. Each oldText must be unique. Please provide more context to make it unique."
                )
            });
        }
        matches.push(Match {
            id,
            start,
            end: start + key.len(),
        });
    }
    matches.sort_by_key(|m| m.start);
    for pair in matches.windows(2) {
        if pair[0].end > pair[1].start {
            return Err(format!(
                "edits[{}] and edits[{}] overlap in {path}. Merge them into one edit or target disjoint regions.",
                pair[0].id, pair[1].id
            ));
        }
    }
    Ok(matches)
}

fn substitute(
    text: &mut String,
    source: &str,
    start: usize,
    end: usize,
    matches: &[Match],
    edits: &[Edit],
) {
    let mut cursor = start;
    for m in matches {
        text.push_str(&source[cursor..m.start]);
        text.push_str(&edits[m.id].newText);
        cursor = m.end;
    }
    text.push_str(&source[cursor..end]);
}

fn applyChanges(base: &str, edits: &[Edit], path: &str) -> Result<String, String> {
    if let Some(index) = edits.iter().position(|edit| edit.oldText.is_empty()) {
        let prefix = if edits.len() == 1 {
            String::new()
        } else {
            format!("edits[{index}].")
        };
        return Err(format!("{prefix}oldText must not be empty in {path}."));
    }
    let fuzzy = folded(base);
    let useFuzzy = edits
        .iter()
        .any(|e| !base.contains(e.oldText.as_str()) && fuzzy.contains(e.foldedText.as_str()));
    let source = if useFuzzy { fuzzy.as_str() } else { base };
    let matches = findMatches(source, &fuzzy, edits, path)?;
    let mut text = String::with_capacity(base.len());
    if !useFuzzy {
        substitute(&mut text, source, 0, source.len(), &matches, edits);
        return Ok(text);
    }

    // 折叠会改变字节偏移。只重写命中范围跨过的整行，其他行从原文取回。
    let original: Vec<_> = base.split_inclusive('\n').collect();
    let normalized: Vec<_> = source.split_inclusive('\n').collect();
    if original.len() != normalized.len() {
        return Err(
            "Cannot preserve unchanged lines because the base content has a different line count."
                .into(),
        );
    }
    let (mut line, mut offset, mut next) = (0, 0, 0);
    while line < original.len() {
        let (start, first) = (offset, next);
        offset += normalized[line].len();
        while next < matches.len() && matches[next].start < offset {
            while offset < matches[next].end && line + 1 < original.len() {
                line += 1;
                offset += normalized[line].len();
            }
            next += 1;
        }
        if first == next {
            text.push_str(original[line]);
        } else {
            substitute(
                &mut text,
                source,
                start,
                offset,
                &matches[first..next],
                edits,
            );
        }
        line += 1;
    }
    if next != matches.len() {
        return Err("Replacement range is outside the base content.".into());
    }
    Ok(text)
}

const contextLines: usize = 4;

fn mark(tag: ChangeTag) -> char {
    match tag {
        ChangeTag::Equal => ' ',
        ChangeTag::Delete => '-',
        ChangeTag::Insert => '+',
    }
}

fn unifiedPatch(path: &str, diff: &TextDiff<'_, '_, '_, str>) -> String {
    let mut patch = format!("--- {path}\n+++ {path}\n");
    for group in diff.grouped_ops(contextLines) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old = first.old_range().start..last.old_range().end;
        let new = first.new_range().start..last.new_range().end;
        // 旧接口连单行区块也带长度；空区块以它前一行的行号起算。
        writeln!(
            patch,
            "@@ -{},{} +{},{} @@",
            old.start + usize::from(!old.is_empty()),
            old.len(),
            new.start + usize::from(!new.is_empty()),
            new.len()
        )
        .unwrap();
        for op in &group {
            for change in diff.iter_changes(op) {
                let line = change.value();
                patch.push(mark(change.tag()));
                patch.push_str(line);
                if !line.ends_with('\n') {
                    patch.push_str("\n\\ No newline at end of file\n");
                }
            }
        }
    }
    patch
}

fn diffDetails(path: &str, before: &str, after: &str) -> Value {
    let diff = TextDiff::from_lines(before, after);
    let width = before
        .split('\n')
        .count()
        .max(after.split('\n').count())
        .to_string()
        .len();
    let mut rows = Vec::new();
    let mut firstChangedLine = None;
    for (index, op) in diff.ops().iter().enumerate() {
        let equal = op.tag() == DiffTag::Equal;
        if !equal {
            firstChangedLine.get_or_insert(op.new_range().start + 1);
        }
        let mut skipped = false;
        for (n, change) in diff.iter_changes(op).enumerate() {
            let visible = !equal
                || (index > 0 && n < contextLines)
                || (index + 1 < diff.ops().len()
                    && n >= op.old_range().len().saturating_sub(contextLines));
            if visible {
                let number = change.old_index().or(change.new_index()).unwrap() + 1;
                let line = change.value().strip_suffix('\n').unwrap_or(change.value());
                rows.push(format!("{}{number:>width$} {line}", mark(change.tag())));
            } else if !skipped {
                rows.push(format!("{} ...", " ".repeat(width + 1)));
                skipped = true;
            }
        }
    }
    json!({ "diff": rows.join("\n"), "patch": unifiedPatch(path, &diff), "firstChangedLine": firstChangedLine })
}

pub fn apply(path: &str, args: &Value, original: &[u8]) -> Result<(Vec<u8>, Value), String> {
    let edits = prepareEdits(args)?;
    let raw = String::from_utf8_lossy(original);
    let withoutBom = raw.strip_prefix('\u{feff}');
    let before = lineFeeds(withoutBom.unwrap_or(&raw));
    let after = applyChanges(&before, &edits, path)?;
    if before == after {
        let reason = if edits.len() == 1 {
            "The replacement produced identical content. This might indicate an issue with special characters or the text not existing as expected."
        } else {
            "The replacements produced identical content."
        };
        return Err(format!("No changes made to {path}. {reason}"));
    }
    let result = json!({
        "content": [{ "type": "text", "text": format!("Successfully replaced {} block(s) in {path}.", edits.len()) }],
        "details": diffDetails(path, &before, &after)
    });
    let mut output = String::new();
    if withoutBom.is_some() {
        output.push('\u{feff}');
    }
    if raw
        .split_once('\n')
        .is_some_and(|(first, _)| first.ends_with('\r'))
    {
        output.push_str(&after.replace('\n', "\r\n"));
    } else {
        output.push_str(&after);
    }
    Ok((output.into_bytes(), result))
}
