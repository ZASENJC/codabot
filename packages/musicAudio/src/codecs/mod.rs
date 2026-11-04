use crate::dsp::{transform, Pcm};
use serde::{Deserialize, Serialize};
#[cfg(feature = "aac")]
pub mod aac;
#[cfg(feature = "flac")]
mod flac;
#[cfg(feature = "mp3")]
mod mp3;
#[cfg(feature = "opus")]
pub mod opus;
#[cfg(feature = "vorbis")]
mod vorbis;
mod wav;

#[derive(Serialize)]
pub struct Format {
    pub id: &'static str,
    pub label: &'static str,
    pub mime: &'static str,
    pub lossy: bool,
    pub rates: &'static [u32],
}
#[cfg(any(feature = "mp3", feature = "vorbis", feature = "aac"))]
const COMMON_RATES: &[u32] = &[8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];
const LOSSLESS_RATES: &[u32] = &[
    8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000, 176400,
    192000,
];
macro_rules! formats { ($($feature:literal => $id:literal,$label:literal,$mime:literal,$rates:expr);* $(;)?) => {
    pub const FORMATS: &[Format] = &[
        Format{id:"wav",label:"WAV",mime:"audio/wav",lossy:false,rates:LOSSLESS_RATES},
        $(#[cfg(feature=$feature)] Format{id:$id,label:$label,mime:$mime,lossy:true,rates:$rates},)*
        #[cfg(feature="flac")] Format{id:"flac",label:"FLAC",mime:"audio/flac",lossy:false,rates:LOSSLESS_RATES},
    ];
}; }
formats! {
    "mp3" => "mp3","MP3","audio/mpeg",COMMON_RATES;
    "opus" => "opus","Opus","audio/ogg",&[48000];
    "vorbis" => "ogg","Ogg Vorbis","audio/ogg",COMMON_RATES;
    "aac" => "aac","AAC","audio/aac",COMMON_RATES;
    "aac" => "m4a","M4A (AAC)","audio/mp4",COMMON_RATES;
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Options {
    pub format: String,
    pub rate: u32,
    pub channels: usize,
    pub bitrate: u32,
    #[serde(default)]
    #[cfg_attr(not(feature = "mp3"), allow(dead_code))]
    pub vbr: bool,
    #[serde(default = "default_quality")]
    pub quality: u8,
}
fn default_quality() -> u8 {
    3
}
pub fn encode(pcm: &Pcm, options: &Options) -> Result<Vec<u8>, String> {
    if options.quality > 9 {
        return Err("VBR 质量档位必须为 0–9。".into());
    }
    if !(32..=320).contains(&options.bitrate) {
        return Err("码率必须为 32–320 kbps。".into());
    }
    let rate = if options.format == "opus" {
        48000
    } else {
        options.rate
    };
    let format = FORMATS
        .iter()
        .find(|format| format.id == options.format)
        .ok_or("此格式未启用。")?;
    if format.lossy && !format.rates.contains(&rate) {
        return Err("该格式不支持所选采样率。".into());
    }
    let converted;
    let pcm = if pcm.rate == rate && pcm.channels == options.channels {
        pcm.validate()?;
        pcm
    } else {
        converted = transform(pcm, rate, options.channels)?;
        &converted
    };
    match options.format.as_str() {
        "wav" => wav::encode(pcm),
        #[cfg(feature = "mp3")]
        "mp3" => mp3::encode(pcm, options),
        #[cfg(feature = "flac")]
        "flac" => flac::encode(pcm),
        #[cfg(feature = "opus")]
        "opus" => opus::encode(pcm, options),
        #[cfg(feature = "vorbis")]
        "ogg" => vorbis::encode(pcm, options),
        #[cfg(feature = "aac")]
        "aac" | "m4a" => aac::encode(pcm, options),
        _ => Err("此格式未启用。".into()),
    }
}
pub fn preview(pcm: &Pcm) -> Result<Vec<u8>, String> {
    wav::encode(pcm)
}
