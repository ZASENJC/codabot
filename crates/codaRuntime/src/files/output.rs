use super::{FileResult, text};
use serde_json::{Value, json};

const maxBytes: usize = 50 * 1024;
const maxLines: usize = 2000;

fn size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes}B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1}KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1}MB", bytes as f64 / 1048576.0)
    }
}

fn clip(input: &str, limit: usize) -> (String, Option<Value>, usize) {
    let mut lines = input.split_terminator('\n').peekable();
    let totalLines = lines.clone().count();
    if totalLines <= limit && input.len() <= maxBytes {
        return (input.to_owned(), None, totalLines);
    }
    let mut output = String::new();
    let mut count = 0;
    let mut reason = "lines";
    while count < limit {
        let Some(line) = lines.next() else { break };
        if output.len() + line.len() + usize::from(count > 0) > maxBytes {
            reason = "bytes";
            break;
        }
        if count > 0 {
            output.push('\n');
        }
        output.push_str(line);
        count += 1;
    }
    let details = json!({"content":output,"totalBytes":input.len(),"totalLines":totalLines,"outputBytes":output.len(),"outputLines":count,"truncated":true,"truncatedBy":reason,"lastLinePartial":false,"firstLineExceedsLimit":count==0 && reason=="bytes","maxLines":limit,"maxBytes":maxBytes});
    (output, Some(details), count)
}

pub(super) fn page(bytes: &[u8], path: &str, offset: usize, limit: usize) -> FileResult<Value> {
    let decoded = String::from_utf8_lossy(bytes);
    let lines = decoded.split('\n').collect::<Vec<_>>();
    let start = offset.saturating_sub(1);
    if start >= lines.len() {
        return Err(format!(
            "Offset {offset} is beyond end of file ({} lines total)",
            lines.len()
        ));
    }
    let end = start.saturating_add(limit).min(lines.len());
    let (mut output, truncation, count) = clip(&lines[start..end].join("\n"), maxLines);
    if let Some(details) = &truncation {
        if count == 0 {
            let n = start + 1;
            output = format!(
                "[Line {n} is {}, exceeds {} limit. Use bash: sed -n '{n}p' {path} | head -c {maxBytes}]",
                size(lines[start].len()),
                size(maxBytes)
            );
        } else {
            let last = start + count;
            let suffix = if details["truncatedBy"] == "bytes" {
                format!(" ({} limit)", size(maxBytes))
            } else {
                String::new()
            };
            output.push_str(&format!(
                "\n\n[Showing lines {}-{last} of {}{suffix}. Use offset={} to continue.]",
                start + 1,
                lines.len(),
                last + 1
            ));
        }
    } else if end < lines.len() {
        output.push_str(&format!(
            "\n\n[{} more lines in file. Use offset={} to continue.]",
            lines.len() - end,
            end + 1
        ));
    }
    let mut result = text(&output);
    result["structuredContent"] = output.into();
    if let Some(truncation) = truncation {
        result["details"] = json!({"truncation":truncation});
    }
    Ok(result)
}

pub(super) fn listing(names: &[String], limit: usize) -> Value {
    if names.is_empty() || limit == 0 {
        return text("(empty directory)");
    }
    let mut details = json!({});
    let mut notices = vec![];
    if names.len() > limit {
        details["entryLimitReached"] = limit.into();
        notices.push(format!(
            "{limit} entries limit reached. Use limit={} for more",
            limit.saturating_mul(2)
        ));
    }
    let (mut output, truncation, _) = clip(
        &names[..names.len().min(limit)].join("\n"),
        usize::try_from(9_007_199_254_740_991u64).unwrap_or(usize::MAX),
    );
    if let Some(truncation) = truncation {
        details["truncation"] = truncation;
        notices.push(format!("{} limit reached", size(maxBytes)));
    }
    if notices.is_empty() {
        return text(&output);
    }
    output.push_str(&format!("\n\n[{}]", notices.join(". ")));
    let mut result = text(&output);
    result["details"] = details;
    result
}
