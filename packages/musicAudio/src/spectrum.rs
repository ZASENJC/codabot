//! Windowed short-time FFT, computed from bounded PCM windows.
use crate::dsp::Pcm;
use serde::Serialize;
#[derive(Serialize)]
pub struct Spectrum {
    pub columns: usize,
    pub rows: usize,
    pub fft: usize,
    pub duration: f64,
    pub maximum_hz: f64,
    pub minimum_hz: f64,
    pub db: Vec<f32>,
    pub logarithmic: bool,
}
// In-place radix-2 FFT. Shared by the spectrum view and DSP verification.
pub fn fft(real: &mut [f32], imag: &mut [f32]) {
    let n = real.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            real.swap(i, j);
            imag.swap(i, j);
        }
    }
    let mut size = 2;
    while size <= n {
        let angle = -std::f32::consts::TAU / size as f32;
        let (wi, wr) = angle.sin_cos();
        for start in (0..n).step_by(size) {
            let (mut ur, mut ui) = (1.0, 0.0);
            for k in 0..size / 2 {
                let a = start + k;
                let b = a + size / 2;
                let tr = ur * real[b] - ui * imag[b];
                let ti = ur * imag[b] + ui * real[b];
                real[b] = real[a] - tr;
                imag[b] = imag[a] - ti;
                real[a] += tr;
                imag[a] += ti;
                (ur, ui) = (ur * wr - ui * wi, ur * wi + ui * wr);
            }
        }
        size *= 2;
    }
}
pub fn analyze(pcm: &Pcm, size: usize, logarithmic: bool) -> Result<Spectrum, String> {
    if ![512, 1024, 2048, 4096].contains(&size) {
        return Err("频谱窗口必须为 512、1024、2048 或 4096。".into());
    }
    let columns = pcm.frames().div_ceil(size / 2).clamp(1, 256);
    let rows = 128;
    let mut db = Vec::with_capacity(columns * rows);
    let max = pcm.rate as f64 / 2.0;
    let min = 20.0f64.min(max);
    let mut real = vec![0.0; size];
    let mut imag = vec![0.0; size];
    for column in 0..columns {
        let center = ((column as u64 * pcm.frames() as u64) / columns as u64) as i64;
        let mut power = vec![0.0; size / 2 + 1];
        for channel in 0..pcm.channels {
            for i in 0..size {
                let frame = center + i as i64 - size as i64 / 2;
                let sample = if frame >= 0 && (frame as usize) < pcm.frames() {
                    pcm.samples.at(frame as usize * pcm.channels + channel)
                } else {
                    0.0
                };
                real[i] =
                    sample * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / size as f32).cos());
                imag[i] = 0.0;
            }
            fft(&mut real, &mut imag);
            for i in 0..power.len() {
                power[i] += (real[i] * real[i] + imag[i] * imag[i]) / pcm.channels as f32;
            }
        }
        for row in 0..rows {
            let bounds = |r: usize| {
                let t = r as f64 / rows as f64;
                let hz = if logarithmic {
                    min * (max / min).powf(t)
                } else {
                    max * t
                };
                ((hz * size as f64 / pcm.rate as f64).floor() as usize).min(size / 2)
            };
            let a = bounds(row);
            let b = bounds(row + 1).max(a + 1).min(size / 2 + 1);
            let peak = (a..b)
                .map(|i| power[i].sqrt() * 4.0 / size as f32)
                .fold(0.0f32, f32::max);
            db.push((20.0 * peak.max(0.00001).log10()).clamp(-100.0, 0.0));
        }
        crate::progress::report("spectrum", column + 1, columns);
    }
    Ok(Spectrum {
        columns,
        rows,
        fft: size,
        duration: pcm.seconds(),
        maximum_hz: max,
        minimum_hz: if logarithmic { min } else { 0.0 },
        db,
        logarithmic,
    })
}

