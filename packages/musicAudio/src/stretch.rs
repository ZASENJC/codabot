//! WSOLA with a shared stereo alignment, followed by band-limited resampling.
use crate::{
    dsp::{Pcm, MAX_SAMPLES, MAX_SECONDS},
    samples::Samples,
};
pub fn transform(input: &Pcm, speed: f64, semitones: f64) -> Result<Pcm, String> {
    if !speed.is_finite()
        || !(0.5..=2.0).contains(&speed)
        || !semitones.is_finite()
        || !(-12.0..=12.0).contains(&semitones)
    {
        return Err("速度范围为 0.5–2 倍，变调范围为 −12 至 +12 半音。".into());
    }
    let target = (input.frames() as f64 / speed).round() as usize;
    let ratio = 2.0f64.powf(semitones / 12.0);
    let intermediate = (target as f64 * ratio).round() as usize;
    if target as f64 / input.rate as f64 > MAX_SECONDS
        || intermediate
            .max(target)
            .checked_mul(input.channels)
            .is_none_or(|n| n > MAX_SAMPLES)
    {
        return Err("变速后的音频超出时长或内存限制。".into());
    }
    if speed == 1.0 && semitones == 0.0 {
        return Ok(input.clone());
    }
    let mut samples = wsola(input, intermediate)?;
    if ratio != 1.0 {
        samples = crate::resample::resample(
            &samples,
            input.channels,
            (input.rate as f64 * ratio).round() as u32,
            input.rate,
            target,
        )?;
    }
    let result = Pcm {
        rate: input.rate,
        channels: input.channels,
        samples,
    };
    result.validate()?;
    Ok(result)
}
fn wsola(input: &Pcm, frames: usize) -> Result<Samples, String> {
    let channels = input.channels;
    let source = input.frames();
    if frames == source {
        return Ok(input.samples.clone());
    }
    let hop = (input.rate as usize / 50).max(32);
    let window = hop * 2;
    let search = (input.rate as usize / 200).max(8);
    // Tiny clips have insufficient periodic context: preserve endpoints with interpolation.
    if source < window * 2 {
        return Ok((0..frames)
            .flat_map(|i| {
                let at =
                    (i as f64 * (source - 1) as f64 / (frames - 1).max(1) as f64).round() as usize;
                (0..channels).map(move |ch| input.samples.at(at * channels + ch))
            })
            .collect());
    }
    let mut output: Samples = std::iter::repeat_n(0.0, frames * channels).collect();
    crate::block_store::check()?;
    let scale = source as f64 / frames as f64;
    let mut out = 0usize;
    let mut previous = 0usize;
    while out < frames {
        let expected = (out as f64 * scale).round() as usize;
        let expected = expected.min(source.saturating_sub(window));
        let selected = if out == 0 {
            0
        } else {
            let low = expected
                .saturating_sub(search)
                .max(previous.saturating_add(1))
                .min(source - window);
            let high = (expected + search).min(source - window).max(low);
            let mut best = low;
            let mut score = f64::NEG_INFINITY;
            // Coarse search then refine. Normalize to avoid preferring loud candidates.
            let metric = |candidate: usize| {
                let (mut dot, mut a, mut b) = (0.0f64, 0.0f64, 0.0f64);
                for i in (0..hop.min(frames - out)).step_by(4) {
                    for ch in 0..channels {
                        let x = output.at((out + i) * channels + ch) as f64;
                        let y = input.samples.at((candidate + i) * channels + ch) as f64;
                        dot += x * y;
                        a += x * x;
                        b += y * y;
                    }
                }
                dot / (a * b).sqrt().max(1e-12)
            };
            for candidate in (low..=high).step_by(8) {
                let value = metric(candidate);
                if value > score {
                    score = value;
                    best = candidate;
                }
            }
            for candidate in best.saturating_sub(7).max(low)..=(best + 7).min(high) {
                let value = metric(candidate);
                if value > score {
                    score = value;
                    best = candidate;
                }
            }
            best
        };
        for i in 0..window.min(frames - out) {
            let weight = if out > 0 && i < hop {
                i as f32 / hop as f32
            } else {
                1.0
            };
            for ch in 0..channels {
                let at = (out + i) * channels + ch;
                output.set(
                    at,
                    output.at(at) * (1.0 - weight)
                        + input.samples.at((selected + i) * channels + ch) * weight,
                );
            }
        }
        crate::block_store::check()?;
        previous = selected;
        out += hop;
        crate::progress::report("transform", out.min(frames), frames);
    }
    output.seal_all();
    crate::block_store::check()?;
    Ok(output)
}

