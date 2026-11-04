use super::Options;
use crate::dsp::{Pcm, MAX_SAMPLES};
use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};

const SERIAL: u32 = 0x544f4e45;
pub fn encode(pcm: &Pcm, options: &Options) -> Result<Vec<u8>, String> {
    let mut encoder =
        rusty_opus::OpusEncoder::new(48000, pcm.channels, rusty_opus::Application::Audio)
            .map_err(|_| "Opus 配置失败。")?;
    encoder.bitrate_bps = (options.bitrate.min(256) * 1000) as i32;
    let pre_skip = 312usize;
    let mut writer = PacketWriter::new(Vec::new());
    let mut head = b"OpusHead".to_vec();
    head.extend([1, pcm.channels as u8]);
    head.extend((pre_skip as u16).to_le_bytes());
    head.extend(pcm.rate.to_le_bytes());
    head.extend(0u16.to_le_bytes());
    head.push(0);
    writer
        .write_packet(head, SERIAL, PacketWriteEndInfo::EndPage, 0)
        .map_err(|_| "Opus 封装失败。")?;
    let mut tags = b"OpusTags".to_vec();
    tags.extend(4u32.to_le_bytes());
    tags.extend(b"Coda");
    tags.extend(0u32.to_le_bytes());
    writer
        .write_packet(tags, SERIAL, PacketWriteEndInfo::EndPage, 0)
        .map_err(|_| "Opus 封装失败。")?;
    let count = (pcm.frames() + pre_skip).div_ceil(960);
    let mut input = vec![0.0; 960 * pcm.channels];
    let mut packet = vec![0u8; 4000];
    for index in 0..count {
        crate::progress::report("encode", index, count);
        input.fill(0.0);
        let start = index * 960 * pcm.channels;
        if start < pcm.samples.len() {
            let n = (pcm.samples.len() - start).min(input.len());
            pcm.samples.copy(start, &mut input[..n]);
        }
        let n = encoder
            .encode(&input, 960, &mut packet)
            .map_err(|_| "Opus 编码失败。")?;
        let last = index + 1 == count;
        let end = if last {
            PacketWriteEndInfo::EndStream
        } else {
            PacketWriteEndInfo::NormalPacket
        };
        let granule = if last {
            pcm.frames() + pre_skip
        } else {
            (index + 1) * 960
        };
        writer
            .write_packet(packet[..n].to_vec(), SERIAL, end, granule as u64)
            .map_err(|_| "Opus 封装失败。")?;
    }
    Ok(writer.into_inner())
}
pub fn decode<R: std::io::Read + std::io::Seek>(source: R) -> Result<Pcm, String> {
    let mut reader = PacketReader::new(source);
    let head = reader
        .read_packet()
        .map_err(|_| "Opus 文件损坏。")?
        .ok_or("Opus 文件为空。")?;
    if head.data.len() < 19
        || &head.data[..8] != b"OpusHead"
        || head.data[8] > 15
        || head.data[18] != 0
    {
        return Err("暂不支持此 Opus 封装。".into());
    }
    let channels = head.data[9] as usize;
    if !(1..=2).contains(&channels) {
        return Err("仅支持单声道或立体声 Opus。".into());
    }
    let skip = u16::from_le_bytes([head.data[10], head.data[11]]) as usize;
    let gain = i16::from_le_bytes([head.data[16], head.data[17]]) as f32 / 256.0;
    let scale = 10.0f32.powf(gain / 20.0);
    let serial = head.stream_serial();
    let tags = reader
        .read_packet()
        .map_err(|_| "Opus 标签损坏。")?
        .ok_or("Opus 标签缺失。")?;
    if !tags.data.starts_with(b"OpusTags") || tags.stream_serial() != serial {
        return Err("Opus 标签无效。".into());
    }
    let mut decoder =
        rusty_opus::OpusDecoder::new(48000, channels).map_err(|_| "Opus 解码器不可用。")?;
    let mut samples = crate::samples::Samples::new();
    let mut scratch = vec![0.0; 5760 * channels];
    let mut end = None;
    while let Some(packet) = reader.read_packet().map_err(|_| "Opus 数据损坏。")? {
        if packet.stream_serial() != serial {
            return Err("暂不支持多段 Opus 流。".into());
        }
        let frames = decoder
            .decode(&packet.data, 5760, &mut scratch)
            .map_err(|_| "Opus 解码失败。")?;
        if samples.len() + frames * channels > MAX_SAMPLES + skip * channels {
            return Err("解码后音频超过 256 MiB。".into());
        }
        samples.extend(scratch[..frames * channels].iter().map(|s| s * scale));
        crate::block_store::check()?;
        if packet.last_in_stream() {
            end = usize::try_from(packet.absgp_page()).ok();
        }
    }
    let frames = samples.len() / channels;
    let end = end.ok_or("Opus 文件不完整。")?.min(frames);
    if end <= skip {
        return Err("Opus 音频长度无效。".into());
    }
    samples.truncate(end * channels);
    samples = samples.slice(skip * channels..samples.len());
    let mut pcm = Pcm {
        rate: 48000,
        channels,
        samples,
    };
    pcm.samples.seal_all();
    pcm.validate()?;
    Ok(pcm)
}
