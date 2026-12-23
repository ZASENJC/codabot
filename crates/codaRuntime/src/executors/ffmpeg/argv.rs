//! 最终 argv 复核，对齐 `packages/ffmpeg/src/arguments.ts` 与 `filters.ts`。
//! 白名单与 `codaHost` 预检是同一份。
use super::super::{Root, invalid};
use super::chain::fileKey;
use coda_contracts::HostFailure;
use coda_host::{
    filterAllowedOptions, filterOptionBaseNames, forbiddenInputExtensions, inputFormats,
    optionFlags, optionValues, outputFormats,
};
use regex::Regex;
use std::{path::Path, sync::LazyLock};

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

static optionName: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^-([a-zA-Z_][a-zA-Z0-9_]*)(?::([vasdtu]|\d+)(?::\d+)?)?$"));
static filterClause: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"^((?:\[[0-9A-Za-z_:.?+-]+\])*)([a-zA-Z][0-9A-Za-z_]*)(?:@([0-9A-Za-z_]+))?(?:=([^\[\]]*))?((?:\[[0-9A-Za-z_:.?+-]+\])*)$",
    )
});
static sequence: LazyLock<Regex> = LazyLock::new(|| pattern(r"%(?:0?[1-9][0-9]*)?d"));

/// 每个输入都加上的协议与格式限制。
pub(super) fn inputRestrictions() -> [String; 4] {
    [
        "-protocol_whitelist".into(),
        "file,pipe".into(),
        "-format_whitelist".into(),
        inputFormats.join(","),
    ]
}

fn extensionFormat(extension: &str) -> Option<&'static str> {
    Some(match extension {
        "mp4" | "m4v" => "mp4",
        "m4b" | "m4a" => "ipod",
        "mov" => "mov",
        "mkv" | "mka" | "mks" => "matroska",
        "webm" => "webm",
        "avi" => "avi",
        "ts" | "mts" | "m2ts" => "mpegts",
        "mpg" | "mpeg" => "mpeg",
        "aac" => "adts",
        "mp3" => "mp3",
        "wav" => "wav",
        "aif" | "aiff" => "aiff",
        "caf" => "caf",
        "flac" => "flac",
        "ogg" => "ogg",
        "opus" => "opus",
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff" => "image2",
        "gif" => "gif",
        "apng" => "apng",
        "srt" => "srt",
        "ass" => "ass",
        "vtt" => "webvtt",
        "rgb" | "yuv" => "rawvideo",
        "h264" => "h264",
        "h265" | "hevc" => "hevc",
        "obu" => "obu",
        "wma" | "wmv" => "asf",
        "flv" => "flv",
        _ => return None,
    })
}

fn extension(path: &str) -> String {
    Path::new(path)
        .extension()
        .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// 匹配数字序列文件名的正则。
pub(super) fn sequenceMatcher(name: &str) -> Result<Regex, HostFailure> {
    let literals: Vec<String> = sequence.split(name).map(regex::escape).collect();
    if literals.len() < 2 || sequence.replace_all(name, "").contains('%') {
        return Err(invalid("文件序列只允许文件名中的 %d 或 %0Nd 数字占位符"));
    }
    Regex::new(&format!("^{}$", literals.join("-?[0-9]+"))).map_err(|_| invalid("文件序列名称无效"))
}

/// 复核一个绝对路径仍在根内、没有链接；序列则逐个检查现有匹配项。
fn checkPath(root: &Root, path: &str) -> Result<(), HostFailure> {
    let relative = root.relative(Path::new(path))?;
    if relative.contains(['?', '*', '[', ']', '{', '}']) {
        return Err(invalid("文件路径不支持通配符"));
    }
    if !relative.contains('%') {
        root.walk(&relative)?;
        return Ok(());
    }
    let (parent, name) = relative.rsplit_once('/').unwrap_or(("", &relative));
    if parent.contains('%') {
        return Err(invalid("文件序列占位符只能出现在文件名中"));
    }
    let matcher = sequenceMatcher(name)?;
    let (directory, found) = root.walk(parent)?;
    if found.is_some() {
        let entries = std::fs::read_dir(&directory).map_err(|_| invalid("无法读取序列目录"))?;
        for entry in entries.flatten() {
            let entry = entry.file_name().to_string_lossy().into_owned();
            if matcher.is_match(&entry) {
                let child = if parent.is_empty() {
                    entry
                } else {
                    format!("{parent}/{entry}")
                };
                root.walk(&child)?;
            }
        }
    }
    Ok(())
}

pub(super) fn checkInput(root: &Root, path: &str) -> Result<(), HostFailure> {
    if forbiddenInputExtensions.contains(&extension(path).as_str()) {
        return Err(invalid("不能用脚本、播放列表或间接文件清单作为输入"));
    }
    checkPath(root, path)
}

fn subtitleFile(path: &Path) -> Result<(), HostFailure> {
    static ass: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)^\s*\[Script Info\]\s*\r?\n"));
    static vtt: LazyLock<Regex> = LazyLock::new(|| pattern(r"^WEBVTT(?:[ \t].*)?\r?\n"));
    static srt: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^\s*\d+\r?\n\d{2,}:\d{2}:\d{2}[,.]\d{3}\s+-->\s+\d{2,}:\d{2}:\d{2}[,.]\d{3}")
    });
    let bad = || invalid("只接受具有有效文件头的 ASS、SSA、SRT 或 WebVTT 字幕");
    if std::fs::metadata(path).map_err(|_| bad())?.len() > 16 * 1024 * 1024 {
        return Err(invalid("字幕文件不能超过 16 MB"));
    }
    let content = std::fs::read_to_string(path).map_err(|_| bad())?;
    let content = content.strip_prefix('\u{feff}').unwrap_or(&content);
    let valid = match extension(&path.to_string_lossy()).as_str() {
        "ass" | "ssa" => ass.is_match(content),
        "vtt" => vtt.is_match(content),
        "srt" => srt.is_match(content),
        _ => false,
    };
    if valid && !content.contains('\0') {
        Ok(())
    } else {
        Err(bad())
    }
}

/// 从 `base` 指向 `target` 的相对写法，两者都在同一授权根内。
fn relativeFrom(root: &Root, base: &Path, target: &Path) -> Result<String, HostFailure> {
    let base = root.relative(base)?;
    let target = root.relative(target)?;
    let base: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    let target: Vec<&str> = target.split('/').collect();
    let shared = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; base.len() - shared];
    parts.extend(&target[shared..]);
    Ok(parts.join("/"))
}

fn filterGraph(graph: &str, root: &Root, cwd: &Path) -> Result<String, HostFailure> {
    if graph.is_empty()
        || graph
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"' | '\\'))
    {
        return Err(invalid("滤镜图不支持引号、转义或控制字符"));
    }
    let mut result = String::with_capacity(graph.len());
    for part in graph.split_inclusive([';', ',']) {
        let (clause, separator) = match part.strip_suffix([';', ',']) {
            Some(clause) => (clause, &part[clause.len()..]),
            None => (part, ""),
        };
        let captures = filterClause
            .captures(clause.trim())
            .ok_or_else(|| invalid("滤镜图语法无法安全解析"))?;
        let name = &captures[2];
        let names = filterAllowedOptions(name)
            .ok_or_else(|| invalid(format!("不允许使用未登记的滤镜：{name}")))?;
        let Some(options) = captures.get(4) else {
            result.push_str(clause);
            result.push_str(separator);
            continue;
        };
        let (mut named, mut seen, mut values) = (false, Vec::new(), Vec::new());
        for (index, option) in options.as_str().split(':').enumerate() {
            let (key, value, isNamed) = match option.split_once('=') {
                Some((key, value)) => (key, value, true),
                None => {
                    if named || name == "drawtext" {
                        return Err(invalid("滤镜位置参数的写法不受支持"));
                    }
                    (names.get(index).copied().unwrap_or(""), option, false)
                }
            };
            named |= isNamed;
            if key.is_empty() || (!names.contains(&key) && key != "enable") || seen.contains(&key) {
                return Err(invalid(format!("滤镜 {name} 的参数未登记或重复")));
            }
            seen.push(key);
            if fileKey(name, key) {
                let (file, _) = root.file(&super::super::normalize(value, false)?)?;
                if name != "drawtext" {
                    subtitleFile(&file)?;
                }
                let local = relativeFrom(root, cwd, &file)?;
                if local.is_empty()
                    || local.chars().any(|c| {
                        c.is_whitespace()
                            || matches!(c, ':' | '\'' | '"' | '\\' | ',' | ';' | '[' | ']')
                    })
                {
                    return Err(invalid("滤镜文件路径含有需要转义的字符"));
                }
                values.push(format!("{key}={local}"));
            } else {
                values.push(option.to_owned());
            }
        }
        result.push_str(captures.get(1).map_or("", |m| m.as_str()));
        result.push_str(name);
        if let Some(id) = captures.get(3) {
            result.push('@');
            result.push_str(id.as_str());
        }
        result.push('=');
        result.push_str(&values.join(":"));
        result.push_str(captures.get(5).map_or("", |m| m.as_str()));
        result.push_str(separator);
    }
    Ok(result)
}

/// 校验选项、参数个数及输入输出归属；不根据斜线猜测文件路径。
pub(super) fn validate(
    args: &[String],
    inputs: &[String],
    outputs: &[String],
    root: &Root,
    cwd: &Path,
) -> Result<(Vec<String>, Vec<String>), HostFailure> {
    let mut result = Vec::with_capacity(args.len() + 8 * inputs.len());
    let mut fileOutputs = Vec::new();
    let (mut inputIndex, mut outputIndex) = (0, 0);
    let (mut format, mut segmentFormat): (Option<&str>, Option<&str>) = (None, None);
    let writable = |name: &str| outputFormats.contains(&name) && name != "ape";
    let mut tokens = args.iter();
    while let Some(argument) = tokens.next() {
        if argument.is_empty() || argument.chars().any(char::is_control) {
            return Err(invalid("FFmpeg 参数无效"));
        }
        if argument == "-i" {
            let source = tokens.next().ok_or_else(|| invalid("缺少输入文件"))?;
            if inputs.get(inputIndex) != Some(source) {
                return Err(invalid("不允许通过原始选项增加或替换输入"));
            }
            inputIndex += 1;
            if format.is_some_and(|format| !inputFormats.contains(&format)) {
                return Err(invalid("不允许使用此输入格式"));
            }
            if segmentFormat.is_some() {
                return Err(invalid("分片格式只能用于输出"));
            }
            checkInput(root, source)?;
            result.extend(inputRestrictions());
            result.push("-i".into());
            result.push(source.clone());
            format = None;
            continue;
        }
        if !argument.starts_with('-') {
            if outputs.get(outputIndex) != Some(argument) {
                return Err(invalid("原始选项不能包含额外输出路径"));
            }
            outputIndex += 1;
            let ext = extension(argument);
            let kind = format
                .or_else(|| extensionFormat(&ext))
                .ok_or_else(|| invalid("输出格式未登记"))?;
            if kind != "segment" && !writable(kind) {
                return Err(invalid("输出格式未登记"));
            }
            if kind == "segment"
                && !segmentFormat
                    .is_some_and(|inner| writable(inner) && inner != "null" && inner != "segment")
            {
                return Err(invalid("分片输出必须显式指定安全的 segment_format"));
            }
            if segmentFormat.is_some() && kind != "segment" {
                return Err(invalid("segment_format 只能用于 segment 输出"));
            }
            if (kind == "image2" || segmentFormat == Some("image2"))
                && !matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"
                )
            {
                return Err(invalid("image2 输出只支持已登记图片扩展名"));
            }
            if format.is_none() {
                result.push("-f".into());
                result.push(kind.into());
            }
            checkPath(root, argument)?;
            // null 复用器只消费流，不产生文件，不能把同名的旧文件当成本次输出。
            if kind != "null" {
                fileOutputs.push(argument.clone());
            }
            result.push(argument.clone());
            (format, segmentFormat) = (None, None);
            continue;
        }
        let captures = optionName
            .captures(argument)
            .ok_or_else(|| invalid(format!("选项语法不安全或不支持：{argument}")))?;
        let name = captures.get(1).map_or("", |m| m.as_str());
        if optionFlags.contains(&name) && captures.get(2).is_none() {
            result.push(argument.clone());
            continue;
        }
        let isFilter = filterOptionBaseNames.contains(&name);
        if !optionValues.contains(&name) && !isFilter && name != "f" && name != "segment_format" {
            return Err(invalid(format!("不允许使用未登记的选项：{argument}")));
        }
        let value = tokens
            .next()
            .filter(|value| !value.is_empty() && !value.chars().any(char::is_control))
            .filter(|value| {
                let rest = value
                    .strip_prefix('-')
                    .map(|v| v.strip_prefix('-').unwrap_or(v));
                !rest.is_some_and(|v| v.starts_with(|c: char| c.is_ascii_alphabetic() || c == '/'))
            })
            .ok_or_else(|| invalid(format!("选项缺少有效参数：{argument}")))?;
        if name == "f" {
            if format.is_some() {
                return Err(invalid("同一输入或输出不能重复指定格式"));
            }
            format = Some(value);
        }
        if name == "segment_format" {
            segmentFormat = Some(value);
        }
        result.push(argument.clone());
        result.push(if isFilter {
            filterGraph(value, root, cwd)?
        } else {
            value.clone()
        });
    }
    if inputIndex != inputs.len()
        || outputIndex != outputs.len()
        || format.is_some()
        || segmentFormat.is_some()
    {
        return Err(invalid("FFmpeg 输入输出或参数归属不完整"));
    }
    Ok((result, fileOutputs))
}
