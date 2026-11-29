//! 只读查询：ffprobe 与 ffmpeg 能力列表，返回结构对齐旧 fluent 接口。
use super::super::{failure, internal, process};
use super::argv::inputRestrictions;
use coda_contracts::HostFailure;
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{path::Path, process::Command, time::Duration};

const queryOutputLimit: usize = 16 * 1024 * 1024;

pub(super) fn extractError(stderr: &str) -> String {
    let mut lines = Vec::new();
    for line in stderr.split(['\n', '\r']).filter(|line| !line.is_empty()) {
        if line.starts_with(' ') || line.starts_with('[') {
            lines.clear();
        } else {
            lines.push(line);
        }
    }
    let text = match lines.is_empty() {
        true => stderr.trim(),
        false => return lines.join("\n"),
    };
    let skip = text.chars().count().saturating_sub(800);
    text.chars().skip(skip).collect()
}

async fn capture(
    program: &Path,
    args: &[String],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<String, HostFailure> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let output = process::run(command, queryOutputLimit, timeout).await?;
    if !output.status.success() {
        return Err(failure(
            500,
            "FFMPEG_ERROR",
            format!("查询失败：{}", extractError(&output.stderrTail)),
        ));
    }
    if output.stdoutTruncated {
        return Err(failure(413, "EFBIG", "查询输出超过大小限制"));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `options` 已经过白名单复核，`source` 是授权根内的绝对路径。
pub(in super::super) async fn probe(
    ffprobe: &Path,
    options: &[String],
    source: &Path,
    cwd: Option<&Path>,
    timeout: Duration,
) -> Result<Value, HostFailure> {
    let mut args: Vec<String> = vec!["-show_streams".into(), "-show_format".into()];
    args.extend(options.iter().cloned());
    args.extend(["-of".into(), "json".into()]);
    args.extend(inputRestrictions());
    args.push(source.to_string_lossy().into_owned());
    let stdout = capture(ffprobe, &args, cwd, timeout).await?;
    let parsed: Map<String, Value> =
        serde_json::from_str(&stdout).map_err(|_| internal("FFprobe 返回的数据无效"))?;
    let mut data = Map::new();
    data.insert("streams".into(), json!([]));
    data.insert("format".into(), json!({}));
    data.insert("chapters".into(), json!([]));
    data.extend(parsed);
    Ok(Value::Object(data))
}

/// `filters`、`codecs`、`encoders`、`formats` 四类能力列表。
pub(super) async fn capabilities(
    ffmpeg: &Path,
    method: &str,
    timeout: Duration,
) -> Result<Value, HostFailure> {
    let kind = ["Filters", "Codecs", "Encoders", "Formats"]
        .into_iter()
        .find(|kind| method.ends_with(kind))
        .ok_or_else(|| failure(400, "INVALID_INPUT", "不支持的能力查询"))?;
    let flag = format!("-{}", kind.to_ascii_lowercase());
    let stdout = capture(ffmpeg, &[flag], None, timeout).await?;
    Ok(Value::Object(match kind {
        "Filters" => filters(&stdout),
        "Codecs" => codecs(&stdout),
        "Encoders" => encoders(&stdout),
        _ => formats(&stdout),
    }))
}

fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("static pattern")
}

fn mediaType(code: &str) -> Value {
    match code.chars().next() {
        Some('V') => json!("video"),
        Some('A') => json!("audio"),
        Some('S') => json!("subtitle"),
        _ => json!("none"),
    }
}

fn filters(stdout: &str) -> Map<String, Value> {
    let line = pattern(
        r"^(?: [T.][S.][C.] )?\s*(?:[T.][S.]\s+)?([^ ]+) +(AA?|VV?|\|)->(AA?|VV?|\|) +(.*)$",
    );
    let mut result = Map::new();
    for captures in stdout.lines().filter_map(|text| line.captures(text)) {
        result.insert(
            captures[1].to_owned(),
            json!({
                "description": &captures[4],
                "input": mediaType(&captures[2]),
                "multipleInputs": captures[2].len() > 1,
                "output": mediaType(&captures[3]),
                "multipleOutputs": captures[3].len() > 1,
            }),
        );
    }
    result
}

fn codecs(stdout: &str) -> Map<String, Value> {
    let line = pattern(r"^\s*([D.])([E.])([VAS])([I.])([L.])([S.]) ([^ ]+) +(.*)$");
    let encoderList = pattern(r"\(encoders:([^)]+)\)");
    let decoderList = pattern(r"\(decoders:([^)]+)\)");
    let names = |list: &Regex, text: &str| -> Vec<String> {
        list.captures(text)
            .map(|c| c[1].split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let mut result = Map::new();
    for captures in stdout.lines().filter_map(|text| line.captures(text)) {
        if &captures[7] == "=" {
            continue;
        }
        let data = json!({
            "type": mediaType(&captures[3]),
            "description": &captures[8],
            "canDecode": &captures[1] == "D",
            "canEncode": &captures[2] == "E",
            "intraFrameOnly": &captures[4] == "I",
            "isLossy": &captures[5] == "L",
            "isLossless": &captures[6] == "S",
        });
        let encoders = names(&encoderList, &captures[8]);
        let decoders = names(&decoderList, &captures[8]);
        result.insert(captures[7].to_owned(), data.clone());
        if encoders.is_empty() && decoders.is_empty() {
            continue;
        }
        let mut coder = data;
        if let Some(object) = coder.as_object_mut() {
            object.remove("canEncode");
            object.remove("canDecode");
        }
        for name in encoders {
            let mut entry = coder.clone();
            entry["canEncode"] = json!(true);
            result.insert(name, entry);
        }
        for name in decoders {
            let entry = result.entry(name).or_insert_with(|| coder.clone());
            entry["canDecode"] = json!(true);
        }
    }
    result
}

fn encoders(stdout: &str) -> Map<String, Value> {
    let line = pattern(r"^\s*([VAS.])([F.])([S.])([X.])([B.])([D.]) ([^ ]+) +(.*)$");
    let mut result = Map::new();
    for captures in stdout.lines().filter_map(|text| line.captures(text)) {
        if &captures[7] == "=" {
            continue;
        }
        result.insert(
            captures[7].to_owned(),
            json!({
                "type": mediaType(&captures[1]),
                "description": &captures[8],
                "frameMT": &captures[2] == "F",
                "sliceMT": &captures[3] == "S",
                "experimental": &captures[4] == "X",
                "drawHorizBand": &captures[5] == "B",
                "directRendering": &captures[6] == "D",
            }),
        );
    }
    result
}

fn formats(stdout: &str) -> Map<String, Value> {
    // ffmpeg 7 起多出一列设备标记。
    let line = pattern(r"^\s*([D ])([E ])[d ]?\s+([^ =]+)\s+(.*)$");
    let mut result = Map::new();
    for captures in stdout.lines().filter_map(|text| line.captures(text)) {
        for name in captures[3].split(',') {
            let entry = result.entry(name).or_insert_with(
                || json!({"description": &captures[4], "canDemux": false, "canMux": false}),
            );
            if &captures[1] == "D" {
                entry["canDemux"] = json!(true);
            }
            if &captures[2] == "E" {
                entry["canMux"] = json!(true);
            }
        }
    }
    result
}

/// 从 stderr 开头取第一个输入的编解码信息，同 fluent 的 `codecData` 事件。
pub(super) fn codecData(stderr: &str) -> Option<Value> {
    let input = pattern(r"Input #[0-9]+, ([^ ]+),");
    let fields = [
        ("duration", pattern(r"Duration: ([^,]+)")),
        ("audio", pattern(r"Audio: (.*)")),
        ("video", pattern(r"Video: (.*)")),
    ];
    let mut data = Map::new();
    for line in stderr.lines() {
        if let Some(captures) = input.captures(line) {
            if data.contains_key("format") {
                break;
            }
            data.insert("format".into(), json!(&captures[1]));
            continue;
        }
        if line.starts_with("Output #") || line.contains("Stream mapping:") {
            break;
        }
        if !data.contains_key("format") {
            continue;
        }
        for (key, field) in &fields {
            let Some(captures) = field.captures(line) else {
                continue;
            };
            if data.contains_key(*key) {
                continue;
            }
            let value = captures[1].to_owned();
            if *key != "duration" {
                let details: Vec<&str> = value.split(", ").collect();
                data.insert(format!("{key}_details"), json!(details));
                data.insert((*key).into(), json!(details[0]));
            } else {
                data.insert((*key).into(), json!(value));
            }
        }
    }
    data.contains_key("format").then(|| Value::Object(data))
}
