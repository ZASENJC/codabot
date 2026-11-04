use super::Options;
use crate::dsp::Pcm;
pub fn encode(pcm: &Pcm, options: &Options) -> Result<Vec<u8>, String> {
    let mut encoder = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig {
        bitrate_kbps: options.bitrate,
        vbr_quality: options
            .vbr
            .then(|| rusty_mp3::vbr_quality_index(options.quality as f32)),
    });
    let mut audio = Vec::new();
    for (i, block) in pcm.samples.blocks().enumerate() {
        encoder
            .push_pcm_f32(&block, pcm.channels as u16, pcm.rate)
            .map_err(|_| "MP3 编码失败。")?;
        while let Ok(packet) = encoder.next_packet() {
            audio.extend(packet);
        }
        crate::progress::report(
            "encode",
            ((i + 1) * crate::samples::BLOCK).min(pcm.samples.len()),
            pcm.samples.len(),
        );
    }
    // Flush the filterbank/MDCT tail; otherwise the final source samples are lost.
    let tail = vec![0.0; 1152 * pcm.channels];
    encoder
        .push_pcm_f32(&tail, pcm.channels as u16, pcm.rate)
        .map_err(|_| "MP3 尾部写入失败。")?;
    encoder.finish();
    let mut packets = Vec::new();
    loop {
        match encoder.next_packet() {
            Ok(p) => packets.push(p),
            Err(rusty_mp3::Error::Eof) => break,
            Err(_) => return Err("MP3 编码未完成。".into()),
        }
    }
    let mut header = packets.first().cloned().ok_or("MP3 文件为空。")?;
    for packet in packets.into_iter().skip(1) {
        audio.extend(packet);
    }
    write_gapless(&mut header, pcm.frames(), audio.len())?;
    header.extend(audio);
    Ok(header)
}
fn write_gapless(header: &mut [u8], frames: usize, audio_bytes: usize) -> Result<(), String> {
    let xing = header
        .windows(4)
        .position(|x| x == b"Info" || x == b"Xing")
        .ok_or("MP3 索引缺失。")?;
    let version = (header[1] >> 3) & 3;
    let samples_per_frame = if version == 3 { 1152 } else { 576 };
    // ISO analysis/synthesis filterbank plus MDCT latency, excluding decoder's 529 samples.
    let delay = 528usize;
    let count = ((frames + 1152).div_ceil(samples_per_frame)) as u32;
    let padding = count as usize * samples_per_frame - frames - delay;
    if padding > 4095 || xing + 52 > header.len() {
        return Err("此 MP3 配置不能写入无缝信息，请提高码率。".into());
    }
    header[xing + 8..xing + 12].copy_from_slice(&count.to_be_bytes());
    let total = header.len() + audio_bytes;
    header[xing + 12..xing + 16].copy_from_slice(&(total as u32).to_be_bytes());
    let tag = xing + 16;
    header[tag..tag + 9].copy_from_slice(b"LAME-Rust");
    header[tag + 21] = (delay >> 4) as u8;
    header[tag + 22] = ((delay & 15) << 4 | (padding >> 8)) as u8;
    header[tag + 23] = padding as u8;
    Ok(())
}
