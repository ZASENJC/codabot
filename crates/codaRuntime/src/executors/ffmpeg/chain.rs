//! 把插件传来的 fluent 链式调用还原成 ffmpeg 参数，顺序与 fluent-ffmpeg 2.3.3 一致。
use super::super::invalid;
use coda_contracts::HostFailure;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, path::PathBuf};

/// 链中出现的文件引用，由调用方换成经过授权与复核的绝对路径。
pub(super) trait Paths: Sync {
    fn input(&self, raw: &str) -> Result<String, HostFailure>;
    fn output(&self, raw: &str) -> Result<String, HostFailure>;
    /// 输出目录（如截图 `folder`）；允许指向授权根目录本身。
    fn outputDir(&self, raw: &str) -> Result<PathBuf, HostFailure>;
    /// 滤镜参数里的文件引用：只确认已授权，仍保留根内相对写法。
    fn filterFile(&self, raw: &str) -> Result<String, HostFailure>;
}

pub(super) struct Input {
    pub source: String,
    options: Vec<String>,
}

#[derive(Default)]
pub(super) struct Output {
    pub target: Option<String>,
    audio: Vec<String>,
    audioFilters: Vec<String>,
    video: Vec<String>,
    videoFilters: Vec<String>,
    sizeFilters: Vec<Value>,
    size: Option<String>,
    aspect: Option<f64>,
    pad: Option<Option<String>>,
    options: Vec<String>,
}

pub(super) struct Chain {
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    complex: Vec<String>,
}

pub(super) fn text(value: &Value) -> Result<String, HostFailure> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Bool(flag) => Ok(flag.to_string()),
        Value::Number(number) => Ok(match number.as_f64() {
            // 与 JS 的 String() 一致：整数值的浮点不带小数点。
            Some(float) if number.is_f64() && float.fract() == 0.0 && float.abs() < 9e15 => {
                format!("{}", float as i64)
            }
            _ => number.to_string(),
        }),
        _ => Err(invalid("FFmpeg 参数必须是字符串、数值或布尔值")),
    }
}

fn first(args: &[Value]) -> Result<String, HostFailure> {
    text(args.first().ok_or_else(|| invalid("FFmpeg 方法缺少参数"))?)
}

fn string(args: &[Value]) -> Result<&str, HostFailure> {
    args.first()
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("FFmpeg 方法需要字符串参数"))
}

fn push(target: &mut Vec<String>, items: &[&str]) {
    target.extend(items.iter().map(|item| (*item).to_owned()));
}

/// `a`、`[a]` 都归一为 `[a]`。
fn label(raw: &str) -> String {
    let inner = raw.strip_prefix('[').unwrap_or(raw);
    format!("[{}]", inner.strip_suffix(']').unwrap_or(inner))
}

/// 与 fluent 的 makeFilterStrings 一致；带逗号的值加引号，之后由最终校验拒绝。
fn filterString(spec: &Value) -> Result<String, HostFailure> {
    if let Value::String(text) = spec {
        return Ok(text.clone());
    }
    let object = spec
        .as_object()
        .ok_or_else(|| invalid("FFmpeg 滤镜必须是字符串或对象"))?;
    let name = object
        .get("filter")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("FFmpeg 滤镜缺少名称"))?;
    let pads = |key: &str| -> Result<String, HostFailure> {
        match object.get(key) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::Array(items)) => items.iter().map(|item| Ok(label(&text(item)?))).collect(),
            Some(item) => Ok(label(&text(item)?)),
        }
    };
    let quoted = |value: &Value| -> Result<String, HostFailure> {
        let value = text(value)?;
        Ok(if value.contains(',') {
            format!("'{value}'")
        } else {
            value
        })
    };
    let options = match object.get("options") {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .map(quoted)
                .collect::<Result<Vec<_>, _>>()?
                .join(":"),
        ),
        Some(Value::Object(map)) if map.is_empty() => None,
        Some(Value::Object(map)) => Some(
            map.iter()
                .map(|(key, value)| Ok(format!("{key}={}", quoted(value)?)))
                .collect::<Result<Vec<_>, HostFailure>>()?
                .join(":"),
        ),
        Some(value) => Some(text(value)?).filter(|value| !value.is_empty()),
    };
    let mut result = pads("inputs")?;
    result.push_str(name);
    if let Some(options) = options {
        result.push('=');
        result.push_str(&options);
    }
    result.push_str(&pads("outputs")?);
    Ok(result)
}

type FilterFile<'a> = dyn Fn(&str) -> Result<String, HostFailure> + 'a;

/// 把滤镜字符串或对象里的文件引用换成已授权的根内相对路径。
fn authorizeFilter(value: &Value, paths: &FilterFile<'_>) -> Result<Value, HostFailure> {
    Ok(match value {
        Value::String(graph) => Value::String(authorizeGraph(graph, paths)?),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| authorizeFilter(item, paths))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(object) => {
            let mut object = object.clone();
            let name = object
                .get("filter")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if let Some(options) = object.get("options").cloned()
                && matches!(name.as_str(), "drawtext" | "subtitles" | "ass")
            {
                let rewritten = match options {
                    Value::String(options) => {
                        Value::String(authorizeOptions(&name, &options, paths)?)
                    }
                    Value::Array(items) => Value::Array(
                        items
                            .into_iter()
                            .enumerate()
                            .map(|(index, item)| match item {
                                Value::String(item) => {
                                    authorizeOption(&name, index, &item, paths).map(Value::String)
                                }
                                other => Ok(other),
                            })
                            .collect::<Result<_, HostFailure>>()?,
                    ),
                    Value::Object(mut map) => {
                        for (key, value) in map.iter_mut() {
                            if fileKey(&name, key) {
                                *value = Value::String(paths(&text(value)?)?);
                            }
                        }
                        Value::Object(map)
                    }
                    other => other,
                };
                object.insert("options".into(), rewritten);
            }
            Value::Object(object)
        }
        other => other.clone(),
    })
}

pub(super) fn fileKey(filter: &str, key: &str) -> bool {
    (filter == "drawtext" && key == "textfile")
        || (matches!(filter, "subtitles" | "ass") && matches!(key, "filename" | "f"))
}

fn authorizeOption(
    filter: &str,
    index: usize,
    item: &str,
    paths: &FilterFile<'_>,
) -> Result<String, HostFailure> {
    match item.split_once('=') {
        Some((key, value)) if fileKey(filter, key) => {
            Ok(format!("{key}={}", paths(value)?))
        }
        None if index == 0 && filter != "drawtext" => paths(item),
        _ => Ok(item.to_owned()),
    }
}

fn authorizeOptions(filter: &str, options: &str, paths: &FilterFile<'_>) -> Result<String, HostFailure> {
    if !matches!(filter, "drawtext" | "subtitles" | "ass") {
        return Ok(options.to_owned());
    }
    Ok(options
        .split(':')
        .enumerate()
        .map(|(index, item)| authorizeOption(filter, index, item, paths))
        .collect::<Result<Vec<_>, _>>()?
        .join(":"))
}

fn authorizeGraph(graph: &str, paths: &FilterFile<'_>) -> Result<String, HostFailure> {
    let mut result = String::with_capacity(graph.len());
    for part in graph.split_inclusive([';', ',']) {
        let (clause, separator) = match part.strip_suffix([';', ',']) {
            Some(clause) => (clause, &part[clause.len()..]),
            None => (part, ""),
        };
        let mut start = 0;
        while clause[start..].trim_start().starts_with('[') {
            match clause[start..].find(']') {
                Some(end) => start += end + 1,
                None => break,
            }
        }
        let body = &clause[start..];
        match body.split_once('=') {
            Some((head, rest)) => {
                let end = rest.find('[').unwrap_or(rest.len());
                let name = head.trim().split('@').next().unwrap_or_default();
                result.push_str(&clause[..start]);
                result.push_str(head);
                result.push('=');
                result.push_str(&authorizeOptions(name, &rest[..end], paths)?);
                result.push_str(&rest[end..]);
            }
            None => result.push_str(clause),
        }
        result.push_str(separator);
    }
    Ok(result)
}

fn filterFlag(option: &str) -> bool {
    option.strip_prefix('-')
        .and_then(|rest| rest.split(':').next())
        .is_some_and(|name| coda_host::filterOptionBaseNames.contains(&name))
}

/// 同时处理 `-vf x` 和分开传入的 `-filter:v`、`x`。
fn mapFilterOption(
    option: &mut String,
    split: bool,
    expected: &mut bool,
    map: &FilterFile<'_>,
) -> Result<(), HostFailure> {
    if std::mem::take(expected) {
        *option = authorizeGraph(option, map)?;
    } else if split && let Some((flag, graph)) = option.split_once(' ')
        && !graph.contains(' ') && filterFlag(flag)
    {
        *option = format!("{flag} {}", authorizeGraph(graph, map)?);
    } else {
        *expected = filterFlag(option);
    }
    Ok(())
}

/// inputOptions / outputOptions：单个参数时按一个空格拆成两项，多个参数时原样。
fn rawOptions(args: &[Value], paths: &dyn Paths) -> Result<Vec<String>, HostFailure> {
    let split = args.len() == 1;
    let items: Vec<&Value> = match args {
        [Value::Array(items)] => items.iter().collect(),
        _ => args.iter().collect(),
    };
    let mut result = Vec::new();
    for item in items {
        let item = text(item)?;
        let parts: Vec<&str> = item.split(' ').collect();
        if split && parts.len() == 2 {
            push(&mut result, &parts);
        } else {
            result.push(item);
        }
    }
    let mut expected = false;
    for option in &mut result {
        mapFilterOption(option, false, &mut expected, &|path| paths.filterFile(path))?;
    }
    Ok(result)
}

/// C1 预检前同步已声明输入的相对路径。未声明的引用仍交给预检和最终 argv 校验拒绝。
pub(crate) fn mapFilterInputs(steps: &mut [Value], aliases: &HashMap<String, String>) -> Result<(), HostFailure> {
    use coda_host::ffmpeg::{isFilterMethod, isInputOptionMethod, isOutputOptionMethod};
    if aliases.is_empty() {
        return Ok(());
    }
    let map = |path: &str| {
        let key = super::super::normalize(path, false)?;
        Ok(aliases.get(&key).cloned().unwrap_or_else(|| path.to_owned()))
    };
    for step in steps {
        let method = step["method"].as_str().unwrap_or_default().to_owned();
        let Some(args) = step.get_mut("args").and_then(Value::as_array_mut) else { continue };
        if isFilterMethod(&method) {
            let count = if matches!(method.as_str(), "filterGraph" | "complexFilter") { 1 } else { args.len() };
            for arg in args.iter_mut().take(count) {
                *arg = authorizeFilter(arg, &map)?;
            }
        } else if isInputOptionMethod(&method) || isOutputOptionMethod(&method) {
            // 保留原始参数数量和 undefinedArgs 下标，只改滤镜引用。
            let split = args.len() == 1;
            let items = match args.as_mut_slice() {
                [Value::Array(items)] => items.as_mut_slice(),
                items => items,
            };
            let mut expected = false;
            for item in items {
                if let Value::String(option) = item {
                    mapFilterOption(option, split, &mut expected, &map)?;
                } else {
                    expected = false;
                }
            }
        }
    }
    Ok(())
}

fn filterList(args: &[Value], paths: &dyn Paths) -> Result<Vec<String>, HostFailure> {
    let items: Vec<&Value> = match args {
        [Value::Array(items)] => items.iter().collect(),
        _ => args.iter().collect(),
    };
    items
        .into_iter()
        .map(|item| filterString(&authorizeFilter(item, &|path| paths.filterFile(path))?))
        .collect()
}

fn even(value: f64) -> i64 {
    (value / 2.0).round() as i64 * 2
}

/// fluent 的 size / aspect / autopad 组合。
fn sizeFilters(output: &Output) -> Result<Vec<Value>, HostFailure> {
    let Some(size) = output.size.as_deref() else {
        return Ok(Vec::new());
    };
    let bad = || invalid(format!("无效的画面尺寸：{size}"));
    let scale = |w: Value, h: Value| vec![json!({"filter": "scale", "options": {"w": w, "h": h}})];
    if let Some(percent) = size.strip_suffix('%') {
        let ratio = percent.parse::<u32>().map_err(|_| bad())? as f64 / 100.0;
        return Ok(scale(
            json!(format!("trunc(iw*{ratio}/2)*2")),
            json!(format!("trunc(ih*{ratio}/2)*2")),
        ));
    }
    let (rawWidth, rawHeight) = size.split_once('x').ok_or_else(bad)?;
    let width = (rawWidth != "?")
        .then(|| rawWidth.parse::<u32>().map(f64::from))
        .transpose()
        .map_err(|_| bad())?;
    let height = (rawHeight != "?")
        .then(|| rawHeight.parse::<u32>().map(f64::from))
        .transpose()
        .map_err(|_| bad())?;
    let padded = |width: i64, height: i64, aspect: f64| match &output.pad {
        Some(Some(color)) => vec![
            json!({"filter": "scale", "options": {
                "w": format!("if(gt(a,{aspect}),{width},trunc({height}*a/2)*2)"),
                "h": format!("if(lt(a,{aspect}),{height},trunc({width}/a/2)*2)")}}),
            json!({"filter": "pad", "options": {
                "w": width, "h": height,
                "x": format!("if(gt(a,{aspect}),0,({width}-iw)/2)"),
                "y": format!("if(lt(a,{aspect}),0,({height}-ih)/2)"),
                "color": color}}),
        ],
        _ => scale(json!(width), json!(height)),
    };
    Ok(match (width, height, output.aspect) {
        (Some(w), Some(h), _) => {
            let (w, h) = (even(w), even(h));
            padded(w, h, w as f64 / h as f64)
        }
        (Some(w), None, Some(aspect)) => padded(even(w), even((w / aspect).round()), aspect),
        (None, Some(h), Some(aspect)) => padded(even((h * aspect).round()), even(h), aspect),
        (Some(w), None, None) => scale(json!(even(w)), json!("trunc(ow/a/2)*2")),
        (None, Some(h), None) => scale(json!("trunc(oh*a/2)*2"), json!(even(h))),
        (None, None, _) => return Err(bad()),
    })
}

impl Chain {
    pub fn new(source: Option<String>) -> Self {
        let mut chain = Self {
            inputs: Vec::new(),
            outputs: vec![Output::default()],
            complex: Vec::new(),
        };
        if let Some(source) = source {
            chain.inputs.push(Input {
                source,
                options: Vec::new(),
            });
        }
        chain
    }

    fn input(&mut self) -> Result<&mut Input, HostFailure> {
        self.inputs
            .last_mut()
            .ok_or_else(|| invalid("尚未指定输入"))
    }

    fn output(&mut self) -> &mut Output {
        let last = self.outputs.len() - 1;
        &mut self.outputs[last]
    }

    pub fn addOutput(&mut self, target: String) {
        if self.output().target.is_none() {
            self.output().target = Some(target);
        } else {
            self.outputs.push(Output {
                target: Some(target),
                ..Output::default()
            });
        }
    }

    pub fn seekInput(&mut self, seek: &str) -> Result<(), HostFailure> {
        push(&mut self.input()?.options, &["-ss", seek]);
        Ok(())
    }

    pub fn seekOutput(&mut self, seek: &str) {
        push(&mut self.output().options, &["-ss", seek]);
    }

    pub fn frames(&mut self, count: &str) {
        push(&mut self.output().video, &["-vframes", count]);
    }

    pub fn map(&mut self, spec: &str) {
        let spec = label(spec);
        push(&mut self.output().options, &["-map", &spec]);
    }

    pub fn complexFilter(
        &mut self,
        specs: &[Value],
        maps: Option<&Value>,
    ) -> Result<(), HostFailure> {
        let graph = specs
            .iter()
            .map(filterString)
            .collect::<Result<Vec<_>, _>>()?
            .join(";");
        self.complex = vec!["-filter_complex".into(), graph];
        match maps {
            Some(Value::Array(items)) => {
                for item in items {
                    let item = label(&text(item)?);
                    push(&mut self.complex, &["-map", &item]);
                }
            }
            Some(Value::String(item)) => push(&mut self.complex, &["-map", &label(item)]),
            _ => {}
        }
        Ok(())
    }

    /// 取出并清空当前输出的尺寸滤镜（截图配方把它并入滤镜图）。
    pub fn takeSizeFilters(&mut self, size: String) -> Result<Vec<Value>, HostFailure> {
        self.output().size = Some(size);
        let filters = sizeFilters(self.output())?;
        self.output().sizeFilters.clear();
        Ok(filters)
    }

    fn resize(&mut self) -> Result<(), HostFailure> {
        let filters = sizeFilters(self.output())?;
        self.output().sizeFilters = filters;
        Ok(())
    }

    /// 应用一条链式方法。`args` 末尾的 null 视为未传。
    pub fn apply(
        &mut self,
        method: &str,
        args: &[Value],
        paths: &dyn Paths,
    ) -> Result<(), HostFailure> {
        let end = args.iter().rposition(|v| !v.is_null()).map_or(0, |i| i + 1);
        let args = &args[..end];
        match method {
            "input" | "addInput" | "mergeAdd" => {
                let source = paths.input(string(args)?)?;
                self.inputs.push(Input {
                    source,
                    options: Vec::new(),
                });
            }
            "output" | "addOutput" => {
                let target = paths.output(string(args)?)?;
                self.addOutput(target);
            }
            "withInputFormat" | "inputFormat" | "fromFormat" => {
                let value = first(args)?;
                push(&mut self.input()?.options, &["-f", &value]);
            }
            "withInputFps" | "withInputFPS" | "withFpsInput" | "withFPSInput" | "inputFPS"
            | "inputFps" | "fpsInput" | "FPSInput" => {
                let value = first(args)?;
                push(&mut self.input()?.options, &["-r", &value]);
            }
            "nativeFramerate" | "withNativeFramerate" | "native" => {
                push(&mut self.input()?.options, &["-re"]);
            }
            "setStartTime" | "seekInput" => self.seekInput(&first(args)?)?,
            "loop" => {
                push(&mut self.input()?.options, &["-loop", "1"]);
                if let Some(duration) = args.first() {
                    let duration = text(duration)?;
                    push(&mut self.output().options, &["-t", &duration]);
                }
            }
            "withNoAudio" | "noAudio" => {
                self.output().audioFilters.clear();
                self.output().audio = vec!["-an".into()];
            }
            "withNoVideo" | "noVideo" => {
                self.output().videoFilters.clear();
                self.output().video = vec!["-vn".into()];
            }
            "withAudioCodec" | "audioCodec" => {
                let value = first(args)?;
                push(&mut self.output().audio, &["-acodec", &value]);
            }
            "withAudioBitrate" | "audioBitrate" => {
                let value = first(args)?;
                let value = format!("{}k", value.strip_suffix('k').unwrap_or(&value));
                push(&mut self.output().audio, &["-b:a", &value]);
            }
            "withAudioChannels" | "audioChannels" => {
                let value = first(args)?;
                push(&mut self.output().audio, &["-ac", &value]);
            }
            "withAudioFrequency" | "audioFrequency" => {
                let value = first(args)?;
                push(&mut self.output().audio, &["-ar", &value]);
            }
            "withAudioQuality" | "audioQuality" => {
                let value = first(args)?;
                push(&mut self.output().audio, &["-aq", &value]);
            }
            "withAudioFilter" | "withAudioFilters" | "audioFilter" | "audioFilters" => {
                let filters = filterList(args, paths)?;
                self.output().audioFilters.extend(filters);
            }
            "withVideoCodec" | "videoCodec" => {
                let value = first(args)?;
                push(&mut self.output().video, &["-vcodec", &value]);
            }
            "withVideoBitrate" | "videoBitrate" => {
                let value = first(args)?;
                let value = format!("{}k", value.strip_suffix('k').unwrap_or(&value));
                push(&mut self.output().video, &["-b:v", &value]);
                if args.get(1).and_then(Value::as_bool) == Some(true) {
                    push(
                        &mut self.output().video,
                        &["-maxrate", &value, "-minrate", &value, "-bufsize", "3M"],
                    );
                }
            }
            "withVideoFilter" | "withVideoFilters" | "videoFilter" | "videoFilters" => {
                let filters = filterList(args, paths)?;
                self.output().videoFilters.extend(filters);
            }
            "withOutputFps" | "withOutputFPS" | "withFpsOutput" | "withFPSOutput" | "withFps"
            | "withFPS" | "outputFPS" | "outputFps" | "fpsOutput" | "FPSOutput" | "fps" | "FPS" => {
                let value = first(args)?;
                push(&mut self.output().video, &["-r", &value]);
            }
            "takeFrames" | "withFrames" | "frames" => self.frames(&first(args)?),
            "keepPixelAspect" | "keepDisplayAspect" | "keepDisplayAspectRatio" | "keepDAR" => {
                for spec in [
                    json!({"filter": "scale", "options": {
                        "w": "if(gt(sar,1),iw*sar,iw)", "h": "if(lt(sar,1),ih/sar,ih)"}}),
                    json!({"filter": "setsar", "options": "1"}),
                ] {
                    let filter = filterString(&spec)?;
                    self.output().videoFilters.push(filter);
                }
            }
            "withSize" | "setSize" | "size" => {
                self.output().size = Some(first(args)?);
                self.resize()?;
            }
            "withAspect" | "withAspectRatio" | "setAspect" | "setAspectRatio" | "aspect"
            | "aspectRatio" => {
                let raw = first(args)?;
                let aspect = raw.parse::<f64>().ok().or_else(|| {
                    let (w, h) = raw.split_once(':')?;
                    Some(f64::from(w.parse::<u32>().ok()?) / f64::from(h.parse::<u32>().ok()?))
                });
                let aspect = aspect
                    .filter(|value| value.is_finite() && *value > 0.0)
                    .ok_or_else(|| invalid(format!("无效的画面比例：{raw}")))?;
                self.output().aspect = Some(aspect);
                self.resize()?;
            }
            "applyAutopadding" | "applyAutoPadding" | "applyAutopad" | "applyAutoPad"
            | "withAutopadding" | "withAutoPadding" | "withAutopad" | "withAutoPad" | "autoPad"
            | "autopad" => {
                let pad = match args.first() {
                    Some(Value::String(color)) => Some(color.clone()),
                    Some(Value::Bool(false)) => None,
                    _ => Some(
                        args.get(1)
                            .and_then(Value::as_str)
                            .unwrap_or("black")
                            .to_owned(),
                    ),
                };
                self.output().pad = Some(pad);
                self.resize()?;
            }
            "seekOutput" | "seek" => self.seekOutput(&first(args)?),
            "withDuration" | "setDuration" | "duration" => {
                let value = first(args)?;
                push(&mut self.output().options, &["-t", &value]);
            }
            "toFormat" | "withOutputFormat" | "outputFormat" | "format" => {
                let value = first(args)?;
                push(&mut self.output().options, &["-f", &value]);
            }
            "map" => self.map(string(args)?),
            "addInputOption" | "addInputOptions" | "withInputOption" | "withInputOptions"
            | "inputOption" | "inputOptions" => {
                let options = rawOptions(args, paths)?;
                self.input()?.options.extend(options);
            }
            "addOutputOption" | "addOutputOptions" | "addOption" | "addOptions"
            | "withOutputOption" | "withOutputOptions" | "withOption" | "withOptions"
            | "outputOption" | "outputOptions" => {
                let options = rawOptions(args, paths)?;
                self.output().options.extend(options);
            }
            "filterGraph" | "complexFilter" => {
                let spec = authorizeFilter(
                    args.first().ok_or_else(|| invalid("滤镜图不能为空"))?,
                    &|path| paths.filterFile(path),
                )?;
                let specs = match spec {
                    Value::Array(items) => items,
                    other => vec![other],
                };
                self.complexFilter(&specs, args.get(1))?;
            }
            // 与工作区工厂一致：已设置输出时 clone 不复制输出。
            "clone" => {
                if self.outputs[0].target.is_some() {
                    self.outputs = vec![Output::default()];
                }
            }
            // ACT: renice 与 niceness/priority 只影响调度优先级，原生执行器暂不调整。
            "renice" => {}
            _ => return Err(invalid("不支持的 FFmpeg 方法")),
        }
        Ok(())
    }

    pub fn arguments(&self) -> Result<Vec<String>, HostFailure> {
        let mut args = Vec::new();
        for input in &self.inputs {
            args.extend(input.options.iter().cloned());
            push(&mut args, &["-i", &input.source]);
        }
        if self.outputs.iter().any(|output| output.target.is_some()) {
            args.push("-y".into());
        }
        args.extend(self.complex.iter().cloned());
        for output in &self.outputs {
            let mut video = output.videoFilters.clone();
            for filter in &output.sizeFilters {
                video.push(filterString(filter)?);
            }
            args.extend(output.audio.iter().cloned());
            if !output.audioFilters.is_empty() {
                push(&mut args, &["-filter:a", &output.audioFilters.join(",")]);
            }
            args.extend(output.video.iter().cloned());
            if !video.is_empty() {
                push(&mut args, &["-filter:v", &video.join(",")]);
            }
            args.extend(output.options.iter().cloned());
            args.extend(output.target.clone());
        }
        Ok(args)
    }
}

/// 解析对象形式的步骤；`undefinedArgs` 指向的位置按未传处理。
pub(super) fn step(raw: &Value) -> Result<(String, Vec<Value>), HostFailure> {
    let object: &Map<String, Value> = raw
        .as_object()
        .ok_or_else(|| invalid("FFmpeg 步骤必须是对象"))?;
    let method = object
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("FFmpeg 步骤缺少方法名"))?;
    let mut args = object
        .get("args")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("FFmpeg 步骤参数必须是数组"))?
        .clone();
    if let Some(indices) = object.get("undefinedArgs").and_then(Value::as_array) {
        for index in indices.iter().filter_map(Value::as_u64) {
            if let Some(slot) = args.get_mut(index as usize) {
                *slot = Value::Null;
            }
        }
    }
    Ok((method.to_owned(), args))
}
