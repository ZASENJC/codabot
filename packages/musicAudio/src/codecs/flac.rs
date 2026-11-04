use crate::dsp::Pcm;
use flacenc::{
    component::BitRepr,
    error::SourceError,
    error::Verify,
    source::{Fill, Source},
};
struct PcmSource<'a> {
    pcm: &'a Pcm,
    position: usize,
}
impl Source for PcmSource<'_> {
    fn channels(&self) -> usize {
        self.pcm.channels
    }
    fn bits_per_sample(&self) -> usize {
        16
    }
    fn sample_rate(&self) -> usize {
        self.pcm.rate as usize
    }
    fn len_hint(&self) -> Option<usize> {
        Some(self.pcm.frames())
    }
    fn read_samples<F: Fill>(&mut self, size: usize, dest: &mut F) -> Result<usize, SourceError> {
        let count = size.min(self.pcm.frames() - self.position);
        let start = self.position * self.pcm.channels;
        let block: Vec<i32> = (start..start + count * self.pcm.channels)
            .map(|i| {
                (self.pcm.samples.at(i).clamp(-1.0, 1.0) * 32768.0)
                    .round()
                    .clamp(-32768.0, 32767.0) as i32
            })
            .collect();
        dest.fill_interleaved(&block)?;
        self.position += count;
        crate::progress::report("encode", self.position, self.pcm.frames());
        Ok(count)
    }
}
pub fn encode(pcm: &Pcm) -> Result<Vec<u8>, String> {
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|_| "FLAC 配置无效。")?;
    let mut stream = flacenc::encode_with_fixed_block_size(
        &config,
        PcmSource { pcm, position: 0 },
        config.block_size,
    )
    .map_err(|_| "FLAC 编码失败。")?;
    stream
        .stream_info_mut()
        .set_block_sizes(config.block_size, config.block_size)
        .map_err(|_| "FLAC 块长无效。")?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|_| "FLAC 封装失败。")?;
    Ok(sink.as_slice().to_vec())
}
