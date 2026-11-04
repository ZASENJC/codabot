use crate::samples::Samples;
use serde::{Deserialize, Serialize};

pub const MAX_SAMPLES: usize = 64 * 1024 * 1024;
pub const MAX_SECONDS: f64 = 20.0 * 60.0;

// Products must use 64 bits: ten minutes at 44.1 kHz already overflows wasm32 usize.
fn bucket_frame(bucket: u32, frames: u32, buckets: u32) -> usize {
    (u64::from(bucket) * u64::from(frames) / u64::from(buckets)) as usize
}

#[derive(Clone, Debug)]
pub struct Pcm {
    pub rate: u32,
    pub channels: usize,
    pub samples: Samples,
}
impl Pcm {
    pub fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / self.rate as f64
    }
    pub fn validate(&self) -> Result<(), String> {
        crate::block_store::check()?;
        if !(8000..=192000).contains(&self.rate)
            || !(1..=2).contains(&self.channels)
            || self.samples.is_empty()
            || !self.samples.len().is_multiple_of(self.channels)
            || self.samples.len() > MAX_SAMPLES
            || self.seconds() > MAX_SECONDS
            || self.samples.iter().any(|s| !s.is_finite())
        {
            return Err("仅支持单声道或立体声；文件最长 20 分钟，解码后不超过 256 MiB。".into());
        }
        crate::block_store::check()
    }
    pub fn summary(&self) -> Summary {
        let frames = self.frames();
        let buckets = frames.min(1000);
        let mut maximum = 0.0f32;
        let peaks = (0..buckets)
            .map(|bucket| {
                let start =
                    bucket_frame(bucket as u32, frames as u32, buckets as u32) * self.channels;
                let end = bucket_frame((bucket + 1) as u32, frames as u32, buckets as u32)
                    * self.channels;
                let peak = (start..end)
                    .map(|i| self.samples.at(i))
                    .fold(0.0f32, |a, b| a.max(b.abs()));
                maximum = maximum.max(peak);
                crate::progress::report("waveform", bucket + 1, buckets);
                peak.min(1.0)
            })
            .collect();
        Summary {
            duration: self.seconds(),
            frames,
            rate: self.rate,
            channels: self.channels,
            peaks,
            peak: maximum,
            envelope: Vec::new(),
        }
    }
}
#[derive(Serialize)]
pub struct Summary {
    pub duration: f64,
    pub frames: usize,
    pub rate: u32,
    pub channels: usize,
    pub peaks: Vec<f32>,
    pub peak: f32,
    pub envelope: Vec<[f64; 2]>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Edit {
    Trim {
        start: f64,
        end: f64,
    },
    Cut {
        start: f64,
        end: f64,
    },
    Fade {
        seconds: f64,
        fade_in: bool,
        curve: Curve,
    },
    Gain {
        db: f64,
    },
    Normalize {
        db: f64,
    },
    Join {
        source: usize,
    },
    Transform {
        speed: f64,
        semitones: f64,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Curve {
    Linear,
    Log,
    Smooth,
}

impl Curve {
    fn level(self, t: f32) -> f32 {
        match self {
            Self::Linear => t,
            Self::Log => (1.0 + 9.0 * t).log10(),
            Self::Smooth => t * t * (3.0 - 2.0 * t),
        }
    }
}
impl Pcm {
    pub(crate) fn fade_envelope(&self, seconds: f64, fade_in: bool, curve: Curve) -> Vec<[f64; 2]> {
        let count = ((seconds * self.rate as f64).round() as usize)
            .max(1)
            .min(self.frames());
        let offset = if fade_in { 0 } else { self.frames() - count };
        let steps = count.saturating_sub(1).min(64);
        let mut points = Vec::with_capacity(67);
        if !fade_in {
            points.push([0.0, 1.0]);
        }
        for i in 0..=steps {
            let t = if steps == 0 {
                0.0
            } else {
                i as f32 / steps as f32
            };
            let gain = if count == 1 {
                0.0
            } else {
                curve.level(if fade_in { t } else { 1.0 - t })
            };
            let time =
                (offset as f64 + t as f64 * (count.saturating_sub(1)) as f64) / self.rate as f64;
            points.push([time, gain as f64]);
        }
        points.push([self.seconds(), if fade_in { 1.0 } else { 0.0 }]);
        points
    }
}

pub fn frame_at(pcm: &Pcm, seconds: f64) -> Result<usize, String> {
    if !seconds.is_finite() || seconds < 0.0 || seconds > pcm.seconds() + 0.5 / pcm.rate as f64 {
        return Err("选区超出音频范围。".into());
    }
    Ok((seconds * pcm.rate as f64).round().min(pcm.frames() as f64) as usize)
}
pub fn range(pcm: &Pcm, start: f64, end: f64) -> Result<(usize, usize), String> {
    let a = frame_at(pcm, start)?;
    let b = frame_at(pcm, end)?;
    if a >= b {
        return Err("选区结束时间必须晚于开始时间。".into());
    }
    Ok((a * pcm.channels, b * pcm.channels))
}
pub fn apply(pcm: &mut Pcm, edit: &Edit, sources: &[&Pcm]) -> Result<(), String> {
    match edit {
        Edit::Transform { speed, semitones } => {
            *pcm = crate::stretch::transform(pcm, *speed, *semitones)?;
        }
        Edit::Trim { start, end } => {
            let (a, b) = range(pcm, *start, *end)?;
            pcm.samples = pcm.samples.slice(a..b);
        }
        Edit::Cut { start, end } => {
            let (a, b) = range(pcm, *start, *end)?;
            if b - a == pcm.samples.len() {
                return Err("不能剪掉整段音频。".into());
            }
            let mut result = pcm.samples.slice(0..a);
            result.extend((b..pcm.samples.len()).map(|i| pcm.samples.at(i)));
            pcm.samples = result;
        }
        Edit::Gain { db } | Edit::Normalize { db } => {
            if !db.is_finite()
                || !(-60.0..=24.0).contains(db)
                || (matches!(edit, Edit::Normalize { .. }) && *db > 0.0)
            {
                return Err("增益应在 -60 至 24 dB，标准化目标不得高于 0 dB。".into());
            }
            let target = 10.0f32.powf(*db as f32 / 20.0);
            let scale = if matches!(edit, Edit::Normalize { .. }) {
                let peak = pcm.samples.iter().fold(0.0f32, |a, b| a.max(b.abs()));
                if peak == 0.0 {
                    1.0
                } else {
                    target / peak
                }
            } else {
                target
            };
            pcm.samples.map(|_, sample| sample * scale);
        }
        Edit::Fade {
            seconds,
            fade_in,
            curve,
        } => {
            if !seconds.is_finite() || *seconds <= 0.0 || *seconds > pcm.seconds() {
                return Err("淡化时长必须大于 0 且不超过音频时长。".into());
            }
            let count = ((*seconds * pcm.rate as f64).round() as usize)
                .max(1)
                .min(pcm.frames());
            let first = if *fade_in { 0 } else { pcm.frames() - count };
            for i in 0..count {
                let value = if count == 1 {
                    0.0
                } else {
                    let t = i as f32 / (count - 1) as f32;
                    curve.level(if *fade_in { t } else { 1.0 - t })
                };
                for ch in 0..pcm.channels {
                    let at = (first + i) * pcm.channels + ch;
                    pcm.samples.set(at, pcm.samples.at(at) * value);
                }
            }
        }
        Edit::Join { source } => {
            let other = sources.get(*source).ok_or("拼接文件已失效，请重新选择。")?;
            let other = transform(other, pcm.rate, pcm.channels)?;
            join_same(pcm, &other)?;
        }
    }
    pcm.validate()
}
fn join_same(pcm: &mut Pcm, other: &Pcm) -> Result<(), String> {
    let overlap = (pcm.rate as usize / 200)
        .min(pcm.frames())
        .min(other.frames());
    let length = pcm
        .samples
        .len()
        .checked_add(other.samples.len())
        .ok_or("音频过大。")?
        - overlap * pcm.channels;
    if length > MAX_SAMPLES {
        return Err("拼接后音频超过 256 MiB 限制。".into());
    }
    let offset = pcm.samples.len() - overlap * pcm.channels;
    for i in 0..overlap {
        let weight = (i + 1) as f32 / (overlap + 1) as f32;
        for ch in 0..pcm.channels {
            let at = offset + i * pcm.channels + ch;
            pcm.samples.set(
                at,
                pcm.samples.at(at) * (1.0 - weight)
                    + other.samples.at(i * pcm.channels + ch) * weight,
            );
        }
    }
    pcm.samples
        .extend((overlap * pcm.channels..other.samples.len()).map(|i| other.samples.at(i)));
    Ok(())
}
pub fn transform(pcm: &Pcm, rate: u32, channels: usize) -> Result<Pcm, String> {
    if !(8000..=192000).contains(&rate) || !(1..=2).contains(&channels) {
        return Err("不支持该采样率或声道数。".into());
    }
    let frames = pcm.frames();
    let target_frames = (frames as u64 * rate as u64).div_ceil(pcm.rate as u64) as usize;
    if target_frames
        .checked_mul(channels)
        .is_none_or(|n| n > MAX_SAMPLES)
    {
        return Err("转换后的音频超过内存限制。".into());
    }
    let mut input = if pcm.channels == channels {
        pcm.samples.clone()
    } else {
        (0..frames)
            .flat_map(|frame| {
                let left = pcm.samples.at(frame * pcm.channels);
                let value = if channels == 1 && pcm.channels == 2 {
                    (left + pcm.samples.at(frame * 2 + 1)) * 0.5
                } else {
                    left
                };
                std::iter::repeat_n(value, channels)
            })
            .collect()
    };
    let samples = if rate == pcm.rate {
        std::mem::take(&mut input)
    } else {
        crate::resample::resample(&input, channels, pcm.rate, rate, target_frames)?
    };
    let output = Pcm {
        rate,
        channels,
        samples,
    };
    output.validate()?;
    Ok(output)
}


