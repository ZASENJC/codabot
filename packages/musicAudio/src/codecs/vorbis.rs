use super::Options;
use crate::dsp::Pcm;
use ogg::{PacketWriteEndInfo, PacketWriter};
pub fn encode(pcm: &Pcm, options: &Options) -> Result<Vec<u8>, String> {
    let quality = ((options.bitrate as f32 - 32.0) / 288.0).clamp(0.35, 1.0);
    let setup_bytes: &[u8] = if pcm.channels == 1 {
        include_bytes!("../../vendor/toneMusic/vorbisMonoSetup.bin")
    } else {
        rusty_vorbis::setup::SETUP_Q4_STEREO
    };
    let headers = vec![
        rusty_vorbis::write_ident_header(
            pcm.channels as u8,
            pcm.rate,
            8,
            11,
            (options.bitrate * 1000) as i32,
        ),
        rusty_vorbis::write_comment_header("Coda", &[]),
        setup_bytes.to_vec(),
    ];
    let setup = rusty_vorbis::setup::parse_setup(setup_bytes, pcm.channels as u8)
        .map_err(|_| "Vorbis 配置失败。")?;
    let mut writer = PacketWriter::new(Vec::new());
    for header in headers {
        writer
            .write_packet(header, 0x544f4e45, PacketWriteEndInfo::EndPage, 0)
            .map_err(|_| "Ogg 封装失败。")?;
    }
    // Include one priming window. Each subsequent packet contributes exactly 1024 frames.
    let count = pcm.frames().div_ceil(1024) + 1;
    for block in 0..count {
        let start = block as i64 * 1024 - 1024;
        let channels: Vec<Vec<f32>> = (0..pcm.channels)
            .map(|ch| {
                (0..2048)
                    .map(|i| {
                        let frame = start + i;
                        if frame >= 0 && (frame as usize) < pcm.frames() {
                            pcm.samples.at(frame as usize * pcm.channels + ch)
                        } else {
                            0.0
                        }
                    })
                    .collect()
            })
            .collect();
        let packet = rusty_vorbis::frame::encode_long_packet(&setup, &channels, pcm.rate, quality)
            .map_err(|_| "Vorbis 编码失败。")?;
        let last = block + 1 == count;
        writer
            .write_packet(
                packet,
                0x544f4e45,
                if last {
                    PacketWriteEndInfo::EndStream
                } else {
                    PacketWriteEndInfo::NormalPacket
                },
                if last {
                    pcm.frames() as u64
                } else {
                    block as u64 * 1024
                },
            )
            .map_err(|_| "Ogg 封装失败。")?;
        crate::progress::report("encode", block + 1, count);
    }
    Ok(writer.into_inner())
}
