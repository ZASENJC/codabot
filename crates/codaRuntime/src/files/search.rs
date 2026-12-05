use super::{
    FileResult, WorkspaceFiles, active,
    paths::{error, skippable},
    text,
};
use coda_core::storage::{FileKind, glob::PathPattern};
use rquickjs::{CatchResultExt, Context, Function, Runtime};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    pattern: String,
    path: Option<String>,
    include: Option<String>,
    ignoreCase: Option<bool>,
}

fn string(value: &str, max: usize) -> FileResult<&str> {
    if value.is_empty() || value.encode_utf16().count() > max {
        return Err("搜索参数为空或过长".into());
    }
    Ok(value)
}
struct Found {
    display: String,
    matchPath: String,
    size: u64,
    modified: u64,
}

fn collect(
    files: &WorkspaceFiles,
    root: &str,
    signal: &CancellationToken,
) -> FileResult<(Vec<Found>, bool)> {
    let base = files.resolve(root, false, false)?;
    let meta = base.scope.stat(&base.relative).map_err(error)?;
    if meta.kind == FileKind::File {
        return Ok((
            vec![Found {
                display: root.into(),
                matchPath: root.rsplit('/').next().unwrap_or(root).into(),
                size: meta.size,
                modified: meta.modifiedMs,
            }],
            false,
        ));
    }
    let mut dirs = VecDeque::from([(String::new(), 0u8)]);
    let mut found = vec![];
    let mut scanned = 0;
    let display = |path: &str| {
        if root == "." {
            path.to_owned()
        } else {
            format!("{}/{path}", root.trim_end_matches('/'))
        }
    };
    while let Some((dir, depth)) = dirs.pop_front() {
        active(signal)?;
        let path = if dir.is_empty() {
            root.to_owned()
        } else {
            display(&dir)
        };
        let t = files.resolve(&path, false, false)?;
        let mut entries = match t.scope.list(&t.relative) {
            Ok(rows) => rows,
            Err(e) if skippable(&e) => continue,
            Err(e) => return Err(error(e)),
        };
        entries.sort_by(|a, b| a.name.encode_utf16().cmp(b.name.encode_utf16()));
        for entry in entries {
            scanned += 1;
            if scanned > 20000 {
                return Ok((found, true));
            }
            let sub = if dir.is_empty() {
                entry.name.clone()
            } else {
                format!("{dir}/{}", entry.name)
            };
            if entry.kind == FileKind::File {
                found.push(Found {
                    display: display(&sub),
                    matchPath: sub,
                    size: entry.size,
                    modified: entry.modifiedMs,
                });
            } else if depth < 32
                && !matches!(
                    entry.name.as_str(),
                    ".git" | ".agent" | ".memory" | "node_modules"
                )
            {
                dirs.push_back((sub, depth + 1));
            }
        }
    }
    Ok((found, false))
}

pub(super) fn search(
    files: &WorkspaceFiles,
    name: &str,
    input: &Value,
    signal: &CancellationToken,
) -> FileResult<Value> {
    let args: Args = serde_json::from_value(input.clone()).map_err(error)?;
    let root = string(args.path.as_deref().unwrap_or(".").trim(), 4096)?;
    if name == "glob" && (args.include.is_some() || args.ignoreCase.is_some()) {
        return Err("glob 参数无效".into());
    }
    let pattern = string(
        if name == "glob" {
            args.pattern.trim()
        } else {
            &args.pattern
        },
        1000,
    )?;
    let include = if name == "glob" {
        Some(pattern)
    } else {
        args.include
            .as_deref()
            .map(|s| string(s.trim(), 1000))
            .transpose()?
    };
    let matcher = include.map(PathPattern::new).transpose().map_err(error)?;
    let (list, truncated) = collect(files, root, signal)?;
    let mut selected = list
        .into_iter()
        .filter(|f| matcher.as_ref().is_none_or(|m| m.matches(&f.matchPath)))
        .collect::<Vec<_>>();
    let note = if truncated {
        "\n[Stopped after scanning 20000 entries; narrow path or pattern.]"
    } else {
        ""
    };
    let (mut body, details) = if name == "glob" {
        selected.sort_by_key(|f| std::cmp::Reverse(f.modified));
        let paths: Vec<_> = selected
            .iter()
            .take(200)
            .map(|f| f.display.as_str())
            .collect();
        let mut body = if paths.is_empty() {
            "No files found.".to_owned()
        } else {
            paths.join("\n")
        };
        if selected.len() > paths.len() {
            body.push_str(&format!(
                "\n[Showing {} of {} matches; narrow the pattern or path.]",
                paths.len(),
                selected.len()
            ));
        }
        (
            body,
            json!({"paths":paths,"total":selected.len(),"truncated":truncated}),
        )
    } else {
        let (lines, total) = grep(
            files,
            pattern,
            args.ignoreCase.unwrap_or(false),
            selected,
            signal,
        )?;
        let mut body = if lines.is_empty() {
            "No matches found.".to_owned()
        } else {
            lines.join("\n")
        };
        if total > lines.len() {
            body.push_str(&format!(
                "\n[Showing {} of {total} matches; narrow the pattern, path or include.]",
                lines.len()
            ));
        }
        (body, json!({"total":total,"truncated":truncated}))
    };
    body.push_str(note);
    let mut result = text(&body);
    result["details"] = details;
    Ok(result)
}

// 正则只接触已经授权的文本。QuickJS 执行固定函数，模式、文件内容从参数传入。
const matchFile: &str = r#"(pattern, flags) => {
  const regex = new RegExp(pattern, flags);
  return (text, remaining) => {
    const lines = text.split(/\r?\n/), shown = [];
    let total = 0;
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i];
      if (!regex.test(line.slice(0, 4000))) continue;
      total++;
      if (shown.length < remaining) shown.push(`${i + 1}: ${line.length > 300 ? line.slice(0, 300) + '…' : line}`);
    }
    return JSON.stringify([total, shown]);
  };
}"#;

fn grep(
    files: &WorkspaceFiles,
    pattern: &str,
    ignoreCase: bool,
    list: Vec<Found>,
    signal: &CancellationToken,
) -> FileResult<(Vec<String>, usize)> {
    let runtime = Runtime::new().map_err(error)?;
    runtime.set_memory_limit(96 * 1024 * 1024);
    runtime.set_max_stack_size(512 * 1024);
    let epoch = Instant::now();
    let deadline = Arc::new(AtomicU64::new(3000));
    let timeout = deadline.clone();
    let cancelled = signal.clone();
    runtime.set_interrupt_handler(Some(Box::new(move || {
        cancelled.is_cancelled()
            || epoch.elapsed().as_millis() >= u128::from(timeout.load(Ordering::Relaxed))
    })));
    let context = Context::full(&runtime).map_err(error)?;
    context.with(|ctx| {
        let make: Function = ctx.eval(matchFile).catch(&ctx).map_err(error)?;
        let run: Function = make
            .call((pattern, if ignoreCase { "i" } else { "" }))
            .catch(&ctx)
            .map_err(error)?;
        let mut lines = vec![];
        let mut total = 0;
        for f in list {
            active(signal)?;
            if f.size > 2 * 1024 * 1024 {
                continue;
            }
            let t = files.resolve(&f.display, false, false)?;
            let bytes = match t.scope.read(&t.relative, 2 * 1024 * 1024) {
                Ok(b) => b,
                Err(e) if skippable(&e) || e.code() == "EFBIG" => continue,
                Err(e) => return Err(error(e)),
            };
            if bytes.iter().take(8192).any(|b| *b == 0) {
                continue;
            }
            let until = epoch.elapsed() + Duration::from_secs(3);
            deadline.store(until.as_millis() as u64, Ordering::Relaxed);
            let batch: String = run
                .call((String::from_utf8_lossy(&bytes).as_ref(), 100 - lines.len()))
                .catch(&ctx)
                .map_err(|e| {
                    if signal.is_cancelled() {
                        "Operation aborted".into()
                    } else if epoch.elapsed() >= until {
                        "正则匹配超时，请简化表达式或缩小搜索范围".into()
                    } else {
                        error(e)
                    }
                })?;
            let (count, shown): (usize, Vec<String>) =
                serde_json::from_str(&batch).map_err(error)?;
            total += count;
            lines.extend(
                shown
                    .into_iter()
                    .map(|line| format!("{}:{line}", f.display)),
            );
        }
        Ok((lines, total))
    })
}
