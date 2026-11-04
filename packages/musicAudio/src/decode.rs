use crate::dsp::{Pcm, MAX_SAMPLES};
use std::io::Cursor;
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    formats::{probe::Hint, FormatOptions, TrackType},
    io::{MediaSource, MediaSourceStream},
};
pub fn decode(bytes: Vec<u8>) -> Result<Pcm, String> {
    decode_source(Cursor::new(bytes))
}
pub fn decode_source(mut source: impl MediaSource + 'static) -> Result<Pcm, String> {
    use std::io::SeekFrom;
    let length = source.byte_len().ok_or("文件长度未知。")?;
    if length > 128 * 1024 * 1024 {
        return Err("单个文件不能超过 128 MiB。".into());
    }
    let mut prefix = vec![0; length.min(1024) as usize];
    source
        .read_exact(&mut prefix)
        .map_err(|_| "读取文件失败。")?;
    source
        .seek(SeekFrom::Start(0))
        .map_err(|_| "文件无法定位。")?;
    #[cfg(feature = "opus")]
    if prefix.starts_with(b"OggS") && prefix.windows(8).any(|s| s == b"OpusHead") {
        return crate::codecs::opus::decode(source);
    }
    #[cfg(feature = "aac")]
    if prefix.get(4..8) == Some(b"ftyp") {
        if let Ok(pcm) = crate::codecs::aac::decode_mp4(&mut source, length) {
            return Ok(pcm);
        }
        source
            .seek(SeekFrom::Start(0))
            .map_err(|_| "文件无法定位。")?;
    }
    let stream = MediaSourceStream::new(Box::new(source), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &Hint::new(),
            stream,
            FormatOptions::default(),
            Default::default(),
        )
        .map_err(|_| "无法识别音频格式，或文件已损坏。")?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or("文件没有可用的音轨。")?;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or("音轨参数无效。")?;
    let id = track.id;
    let expected_frames = track.num_frames;
    let mut options = AudioDecoderOptions::default();
    options.gapless = true;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &options)
        .map_err(|_| "暂不支持此音频编码。")?;
    let mut output = Pcm {
        rate: 44100,
        channels: 1,
        samples: crate::samples::Samples::new(),
    };
    while let Some(packet) = format
        .next_packet()
        .map_err(|_| "读取音频失败，文件可能不完整。")?
    {
        if packet.track_id != id {
            continue;
        }
        let buffer = decoder
            .decode(&packet)
            .map_err(|_| "解码失败，文件可能不完整或编码不受支持。")?;
        let rate = buffer.spec().rate();
        let channels = buffer.spec().channels().count();
        if !(1..=2).contains(&channels)
            || (!output.samples.is_empty() && (rate != output.rate || channels != output.channels))
        {
            return Err("仅支持采样率稳定的单声道或立体声音轨。".into());
        }
        output.rate = rate;
        output.channels = channels;
        let count = buffer.samples_interleaved();
        if output
            .samples
            .len()
            .checked_add(count)
            .is_none_or(|len| len > MAX_SAMPLES)
        {
            return Err("解码后音频超过 256 MiB。".into());
        }
        let mut block = vec![0.0; count];
        buffer.copy_to_slice_interleaved(&mut block);
        output.samples.extend(block);
        crate::block_store::check()?;
        if let Some(total) = expected_frames {
            crate::progress::report("decode", output.frames(), total as usize);
        }
    }
    output.samples.seal_all();
    output.validate()?;
    Ok(output)
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(catch,js_namespace=globalThis,js_name=codaReadChunk)]
    fn read_chunk(offset: u32, length: u32) -> Result<Vec<u8>, wasm_bindgen::JsValue>;
}
/// The source owns no JS objects; every access is synchronous on the worker thread.
#[cfg(target_arch = "wasm32")]
pub struct BrowserSource {
    position: u64,
    length: u64,
}
#[cfg(target_arch = "wasm32")]
impl BrowserSource {
    pub fn new(length: u32) -> Self {
        Self {
            position: 0,
            length: length as u64,
        }
    }
}
#[cfg(target_arch = "wasm32")]
impl std::io::Read for BrowserSource {
    fn read(&mut self, dest: &mut [u8]) -> std::io::Result<usize> {
        let count = (self.length.saturating_sub(self.position) as usize)
            .min(dest.len())
            .min(1024 * 1024);
        if count == 0 {
            return Ok(0);
        }
        let data = read_chunk(self.position as u32, count as u32)
            .map_err(|_| std::io::Error::other("file read failed"))?;
        if data.len() != count {
            return Err(std::io::Error::other("incomplete file read"));
        }
        dest[..count].copy_from_slice(&data);
        self.position += count as u64;
        crate::progress::report("read", self.position as usize, self.length as usize);
        Ok(count)
    }
}
#[cfg(target_arch = "wasm32")]
impl std::io::Seek for BrowserSource {
    fn seek(&mut self, from: std::io::SeekFrom) -> std::io::Result<u64> {
        let pos = match from {
            std::io::SeekFrom::Start(n) => n as i128,
            std::io::SeekFrom::Current(n) => self.position as i128 + n as i128,
            std::io::SeekFrom::End(n) => self.length as i128 + n as i128,
        };
        if pos < 0 || pos > self.length as i128 {
            return Err(std::io::Error::other("file seek out of range"));
        }
        self.position = pos as u64;
        Ok(self.position)
    }
}
#[cfg(target_arch = "wasm32")]
impl MediaSource for BrowserSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}
