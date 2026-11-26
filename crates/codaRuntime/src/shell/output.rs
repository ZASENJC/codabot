use encoding_rs::{Decoder, UTF_8};
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

const maxBytes: usize = 50 * 1024;
const maxLines: usize = 2000;
const halfStructured: usize = 512 * 1024;

pub(super) struct ShellOutput {
    decoder: Decoder,
    tail: String,
    boundary: bool,
    raw: Vec<u8>,
    rawBytes: u64,
    textBytes: u64,
    newlines: u64,
    lastLineBytes: u64,
    log: Option<(File, PathBuf)>,
}

fn formatSize(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes}B"),
        1024..1048576 => format!("{:.1}KB", bytes as f64 / 1024.0),
        _ => format!("{:.1}MB", bytes as f64 / 1048576.0),
    }
}

fn decode(decoder: &mut Decoder, data: &[u8], end: bool) -> String {
    // 调用方每次最多传入 1 MiB，预留包含替换字符的最坏情况，无需重试。
    let mut text = String::with_capacity(decoder.max_utf8_buffer_length(data.len()).unwrap());
    let _ = decoder.decode_to_string(data, &mut text, end);
    text
}

impl ShellOutput {
    pub fn new() -> Self {
        Self {
            decoder: UTF_8.new_decoder_with_bom_removal(),
            tail: String::new(),
            boundary: true,
            raw: vec![],
            rawBytes: 0,
            textBytes: 0,
            newlines: 0,
            lastLineBytes: 0,
            log: None,
        }
    }

    fn lines(&self) -> u64 {
        self.newlines + u64::from(self.lastLineBytes > 0)
    }

    fn clipped(&self) -> bool {
        self.textBytes > maxBytes as u64 || self.lines() > maxLines as u64
    }

    pub fn append(&mut self, data: &[u8], end: bool) -> io::Result<()> {
        self.rawBytes += data.len() as u64;
        let text = decode(&mut self.decoder, data, end);
        self.textBytes += text.len() as u64;
        self.newlines += text.bytes().filter(|&b| b == b'\n').count() as u64;
        self.lastLineBytes = match text.rsplit_once('\n') {
            Some((_, line)) => line.len() as u64,
            None => self.lastLineBytes + text.len() as u64,
        };
        self.tail.push_str(&text);
        if self.tail.len() > 4 * maxBytes {
            let start = self.tail.ceil_char_boundary(self.tail.len() - 2 * maxBytes);
            self.boundary = self.tail.as_bytes()[start - 1] == b'\n';
            self.tail.drain(..start);
        }
        if self.log.is_none() && (self.rawBytes > maxBytes as u64 || self.clipped()) {
            let mut temp = tempfile::Builder::new()
                .prefix("pi-bash-")
                .suffix(".log")
                .tempfile()?;
            temp.write_all(&self.raw)?;
            temp.write_all(data)?;
            self.log = Some(temp.keep()?);
            self.raw = vec![];
        } else if let Some((file, _)) = &mut self.log {
            file.write_all(data)?;
        } else {
            self.raw.extend_from_slice(data);
        }
        Ok(())
    }

    // 保留整行，单行已超过字节预算时才从 UTF-8 边界截取这一行的末尾。
    fn view(&self) -> (&str, u64, &'static str, bool) {
        let tail = if !self.boundary
            && let Some((_, complete)) = self.tail.split_once('\n')
        {
            complete
        } else {
            &self.tail
        };
        let body = tail.strip_suffix('\n').unwrap_or(tail);
        let mut bytes = 0;
        let mut lines = 0;
        let mut reason = if self.textBytes > maxBytes as u64 {
            "bytes"
        } else {
            "lines"
        };
        if !tail.is_empty() {
            for line in body.rsplit('\n') {
                if lines == maxLines as u64 {
                    reason = "lines";
                    break;
                }
                let size = bytes + line.len() + usize::from(lines > 0);
                if size > maxBytes {
                    if lines == 0 {
                        let start = line.ceil_char_boundary(line.len() - maxBytes);
                        return (&line[start..], 1, "bytes", true);
                    }
                    reason = "bytes";
                    break;
                }
                bytes = size;
                lines += 1;
            }
        }
        // 旧实现仅在局部尾部也发生截断时去掉结尾换行。
        if body.len() == bytes && tail.len() <= maxBytes {
            (tail, lines, reason, false)
        } else {
            (&body[body.len() - bytes..], lines, reason, false)
        }
    }

    pub fn snapshot(&self, finalText: bool, empty: &str) -> (String, Value) {
        let mut details = json!({});
        if let Some((_, path)) = &self.log {
            details["fullOutputPath"] = json!(path);
        }
        if !self.clipped() {
            let text = if self.tail.is_empty() {
                empty
            } else {
                &self.tail
            };
            return (text.into(), if finalText { Value::Null } else { details });
        }
        let (content, lines, reason, partial) = self.view();
        let total = self.lines();
        details["truncation"] = json!({"content":content,"totalBytes":self.textBytes,"totalLines":total,
            "outputBytes":content.len(),"outputLines":lines,"truncated":true,"truncatedBy":reason,
            "lastLinePartial":partial,"firstLineExceedsLimit":false,"maxLines":maxLines,"maxBytes":maxBytes});
        if !finalText {
            return (content.into(), details);
        }
        let range = if partial {
            format!(
                "last {} of line {total} (line is {})",
                formatSize(content.len() as u64),
                formatSize(self.lastLineBytes)
            )
        } else {
            let suffix = if reason == "bytes" {
                format!(" ({} limit)", formatSize(maxBytes as u64))
            } else {
                String::new()
            };
            format!("lines {}-{total} of {total}{suffix}", total + 1 - lines)
        };
        let path = details["fullOutputPath"].as_str().unwrap_or_default();
        let text = if content.is_empty() { empty } else { content };
        (
            format!("{text}\n\n[Showing {range}. Full output: {path}]"),
            details,
        )
    }

    pub fn structured(&mut self) -> io::Result<Value> {
        let Some((file, path)) = &mut self.log else {
            return Ok(
                json!({"output":UTF_8.decode_with_bom_removal(&self.raw).0,"truncated":false}),
            );
        };
        // 始终读创建时的同一文件句柄；路径用来交付完整日志。
        file.rewind()?;
        if self.rawBytes <= 2 * halfStructured as u64 {
            let mut bytes = vec![0; self.rawBytes as usize];
            file.read_exact(&mut bytes)?;
            return Ok(json!({"output":UTF_8.decode_with_bom_removal(&bytes).0,"truncated":false}));
        }
        let mut chunk = vec![0; halfStructured];
        file.read_exact(&mut chunk)?;
        let mut output = decode(&mut UTF_8.new_decoder_with_bom_removal(), &chunk, false);
        file.seek(SeekFrom::Start(self.rawBytes - halfStructured as u64))?;
        file.read_exact(&mut chunk)?;
        let start = chunk
            .iter()
            .position(|b| b & 0xc0 != 0x80)
            .unwrap_or(chunk.len());
        let omitted = self.rawBytes - 2 * halfStructured as u64;
        output.push_str(&format!("\n\n[... {omitted} bytes omitted ...]\n\n"));
        output.push_str(&UTF_8.decode_with_bom_removal(&chunk[start..]).0);
        Ok(json!({"output":output,"truncated":true,"full_output_path":path}))
    }
}
