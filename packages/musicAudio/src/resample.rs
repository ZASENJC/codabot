use crate::samples::Samples;
use audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};
pub fn resample(
    input: &Samples,
    channels: usize,
    from: u32,
    to: u32,
    frames_out: usize,
) -> Result<Samples, String> {
    let mut resampler =
        Fft::<f32>::new(from as usize, to as usize, 1024, channels, FixedSync::Both)
            .map_err(|_| "无法创建重采样器。")?;
    let frames = input.len() / channels;
    let mut output = Samples::new();
    let mut position = 0;
    let mut skip = resampler.output_delay();
    while output.len() < frames_out * channels {
        let size = resampler.input_frames_next();
        let available = (frames - position).min(size);
        let mut block = vec![0.0; size * channels];
        input.copy(position * channels, &mut block[..available * channels]);
        let adapter =
            InterleavedSlice::new(&block, channels, size).map_err(|_| "重采样输入无效。")?;
        let result = resampler
            .process(&adapter, Some(&Indexing::new().partial_len(available)))
            .map_err(|_| "采样率转换失败。")?
            .take_data();
        let discard = skip.min(result.len() / channels);
        skip -= discard;
        let needed = frames_out * channels - output.len();
        output.extend(result.into_iter().skip(discard * channels).take(needed));
        crate::block_store::check()?;
        position += available;
        crate::progress::report("resample", position, frames);
    }
    Ok(output)
}
