use super::Options;
use crate::dsp::Pcm;
use std::io::Cursor;
pub fn encode(pcm: &Pcm, options: &Options) -> Result<Vec<u8>, String> {
    if options.bitrate * 1000 > pcm.rate * pcm.channels as u32 * 6 {
        return Err("所选 AAC 码率超过当前采样率和声道的合法上限。".into());
    }
    if options.format == "aac" {
        let mut bytes = Vec::new();
        encode_packets(pcm, options, |packet| {
            bytes.extend(rusty_aac::write_adts_header(&rusty_aac::AdtsHeader {
                object_type: 2,
                sample_rate: pcm.rate,
                channels: pcm.channels as u16,
                frame_length: 7 + packet.data.len(),
                header_len: 7,
            }));
            bytes.extend(packet.data);
            Ok(())
        })?;
        return Ok(bytes);
    }
    let freq = match pcm.rate {
        8000 => mp4::SampleFreqIndex::Freq8000,
        11025 => mp4::SampleFreqIndex::Freq11025,
        12000 => mp4::SampleFreqIndex::Freq12000,
        16000 => mp4::SampleFreqIndex::Freq16000,
        22050 => mp4::SampleFreqIndex::Freq22050,
        24000 => mp4::SampleFreqIndex::Freq24000,
        32000 => mp4::SampleFreqIndex::Freq32000,
        44100 => mp4::SampleFreqIndex::Freq44100,
        48000 => mp4::SampleFreqIndex::Freq48000,
        _ => return Err("M4A 采样率不受支持。".into()),
    };
    let config = mp4::Mp4Config {
        major_brand: "M4A ".parse().map_err(|_| "容器配置无效。")?,
        minor_version: 0,
        compatible_brands: vec!["isom".parse().map_err(|_| "容器配置无效。")?],
        timescale: pcm.rate,
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer =
            mp4::Mp4Writer::write_start(&mut cursor, &config).map_err(|_| "M4A 初始化失败。")?;
        let mut track = mp4::TrackConfig::from(mp4::AacConfig {
            bitrate: options.bitrate * 1000,
            profile: mp4::AudioObjectType::AacLowComplexity,
            freq_index: freq,
            chan_conf: if pcm.channels == 1 {
                mp4::ChannelConfig::Mono
            } else {
                mp4::ChannelConfig::Stereo
            },
        });
        track.timescale = pcm.rate;
        writer.add_track(&track).map_err(|_| "M4A 音轨创建失败。")?;
        let mut time = 0;
        encode_packets(pcm, options, |packet| {
            writer
                .write_sample(
                    1,
                    &mp4::Mp4Sample {
                        start_time: time,
                        duration: packet.duration,
                        rendering_offset: 0,
                        is_sync: true,
                        bytes: packet.data.into(),
                    },
                )
                .map_err(|_| "M4A 写入失败。")?;
            time += packet.duration as u64;
            Ok(())
        })?;
        writer.write_end().map_err(|_| "M4A 封装失败。")?;
    }
    gapless_m4a(cursor.into_inner(), pcm.frames())
}

pub fn decode_mp4<R: std::io::Read + std::io::Seek>(source: R, length: u64) -> Result<Pcm, String> {
    let mut reader = mp4::Mp4Reader::read_header(source, length).map_err(|_| "M4A 文件无效。")?;
    let track = reader
        .tracks()
        .values()
        .find(|t| t.media_type().ok() == Some(mp4::MediaType::AAC))
        .ok_or("没有可用的 AAC 音轨。")?;
    if track.audio_profile().ok() != Some(mp4::AudioObjectType::AacLowComplexity) {
        return Err("暂不支持此 AAC 配置。".into());
    }
    let edit = track
        .trak
        .edts
        .as_ref()
        .and_then(|e| e.elst.as_ref())
        .filter(|e| e.entries.len() == 1)
        .and_then(|e| e.entries.first())
        .filter(|e| {
            e.media_rate == 1 && e.media_rate_fraction == 0 && e.media_time < i64::MAX as u64
        })
        .map(|e| (e.media_time, e.segment_duration));
    let movie_scale = reader.timescale();
    let id = track.track_id();
    let channels = track.channel_config().map_err(|_| "M4A 声道无效。")? as usize;
    if !(1..=2).contains(&channels) {
        return Err("仅支持单声道或立体声音轨。".into());
    }
    let rate = track
        .sample_freq_index()
        .map_err(|_| "M4A 采样率无效。")?
        .freq();
    let count = track.sample_count();
    if count as usize > crate::dsp::MAX_SAMPLES / (1024 * channels) + 1 {
        return Err("音频超过内存限制。".into());
    }
    let config = rusty_aac::audio_specific_config_bytes(rate, channels as u16);
    let mut decoder =
        rusty_aac::AacDecoder::with_config_bytes(&config).map_err(|_| "AAC 参数无效。")?;
    let mut pcm = Pcm {
        rate,
        channels,
        samples: crate::samples::Samples::new(),
    };
    for index in 1..=count {
        let sample = reader
            .read_sample(id, index)
            .map_err(|_| "M4A 音轨读取失败。")?
            .ok_or("M4A 音轨不完整。")?;
        let frame = decoder
            .decode(&sample.bytes, None)
            .map_err(|_| "AAC 解码失败。")?;
        if frame.channels as usize != channels
            || frame.sample_rate != rate
            || pcm.samples.len() + frame.samples.len() > crate::dsp::MAX_SAMPLES
        {
            return Err("M4A 音轨参数变化或超过内存限制。".into());
        }
        pcm.samples.extend(frame.samples);
        crate::progress::report("decode", index as usize, count as usize);
        crate::block_store::check()?;
    }
    if let Some((skip, duration)) = edit {
        let start = usize::try_from(skip)
            .map_err(|_| "M4A 时间信息无效。")?
            .saturating_mul(channels);
        let frames = (duration as u128 * rate as u128 / movie_scale.max(1) as u128) as usize;
        let end = start
            .saturating_add(frames.saturating_mul(channels))
            .min(pcm.samples.len());
        if start >= end {
            return Err("M4A 时间信息超出音轨范围。".into());
        }
        pcm.samples = pcm.samples.slice(start..end);
    }
    pcm.samples.seal_all();
    pcm.validate()?;
    Ok(pcm)
}

// Encode bounded windows with four AAC frames of context on each side. The retained
// access units share their MDCT/window-transition context across window boundaries.
fn encode_packets(
    pcm: &Pcm,
    options: &Options,
    mut emit: impl FnMut(rusty_aac::EncodedPacket) -> Result<(), String>,
) -> Result<(), String> {
    let total = pcm.frames().div_ceil(1024) + 1;
    for start in (0..total).step_by(32) {
        let end = (start + 32).min(total);
        let first = start.saturating_sub(4);
        let last = ((end + 4) * 1024).min(pcm.frames());
        let first_sample = (first * 1024).min(pcm.frames());
        let block: Vec<f32> = (first_sample * pcm.channels..last * pcm.channels)
            .map(|i| pcm.samples.at(i))
            .collect();
        let factor = if options.vbr {
            let mut energy = 0.0f64;
            let mut difference = 0.0f64;
            for i in 0..block.len() {
                energy += (block[i] as f64).powi(2);
                if i >= pcm.channels {
                    difference += (block[i] - block[i - pcm.channels]).abs() as f64;
                }
            }
            if energy < 1e-10 {
                0.35
            } else {
                (0.65 + difference / (block.len().max(1) as f64) * 2.5).clamp(0.5, 1.4)
            }
        } else {
            1.0
        };
        let bitrate = (options.bitrate as f64 * 1000.0 * factor).clamp(
            16000.0,
            (pcm.rate * pcm.channels as u32 * 6).min(320000) as f64,
        ) as u32;
        let mut encoder = rusty_aac::AacEncoder::new(rusty_aac::AacEncoderConfig {
            bitrate_bps: bitrate,
            relative_transients: false,
            ..Default::default()
        });
        encoder
            .push_pcm(&block, pcm.channels as u16, pcm.rate)
            .map_err(|_| "AAC 编码失败。")?;
        encoder.finish();
        let mut index = 0;
        loop {
            match encoder.next_packet() {
                Ok(mut packet) => {
                    let global = first + index;
                    if global >= start && global < end {
                        if !options.vbr {
                            pad_cbr(&mut packet.data, options.bitrate, pcm.rate, global)?;
                        }
                        packet.pts = global as i64 * 1024;
                        emit(packet)?;
                        crate::progress::report("encode", global + 1, total);
                    }
                    index += 1;
                }
                Err(rusty_aac::Error::Eof) => break,
                Err(_) => return Err("AAC 编码未完成。".into()),
            }
        }
    }
    Ok(())
}
// AAC fill_element keeps constant-rate mode close to its exact transport budget.
fn pad_cbr(packet: &mut Vec<u8>, kbps: u32, rate: u32, index: usize) -> Result<(), String> {
    let budget = |n: usize| n as u64 * kbps as u64 * 1000 * 1024 / (rate as u64 * 8);
    let target = (budget(index + 1) - budget(index)).saturating_sub(7) as usize;
    if target <= packet.len() {
        return Ok(());
    }
    let mut bits = packet.len() * 8;
    while bits > 0 && packet[(bits - 1) / 8] & (1 << (7 - (bits - 1) % 8)) == 0 {
        bits -= 1;
    }
    if bits < 3 || (bits - 3..bits).any(|i| packet[i / 8] & (1 << (7 - i % 8)) == 0) {
        return Err("AAC 结束标记无效。".into());
    }
    bits -= 3;
    packet.truncate(bits.div_ceil(8));
    if !bits.is_multiple_of(8) {
        let last = packet.len() - 1;
        packet[last] &= 0xff << (8 - bits % 8);
    }
    fn put(out: &mut Vec<u8>, bits: &mut usize, value: u32, count: usize) {
        for i in (0..count).rev() {
            if (*bits).is_multiple_of(8) {
                out.push(0);
            }
            if value & (1 << i) != 0 {
                out[*bits / 8] |= 1 << (7 - *bits % 8);
            }
            *bits += 1;
        }
    }
    while (bits + 3).div_ceil(8) < target {
        let remaining = target * 8 - (bits + 3);
        let mut count = (remaining.saturating_sub(7) / 8).min(269);
        if count >= 15 {
            count = (remaining.saturating_sub(15) / 8).min(269);
            if count < 15 {
                count = 14;
            }
        }
        put(packet, &mut bits, 6, 3);
        if count < 15 {
            put(packet, &mut bits, count as u32, 4);
        } else {
            put(packet, &mut bits, 15, 4);
            put(packet, &mut bits, (count - 14) as u32, 8);
        }
        for _ in 0..count {
            put(packet, &mut bits, 0, 8);
        }
    }
    put(packet, &mut bits, 7, 3);
    Ok(())
}
fn gapless_m4a(mut bytes: Vec<u8>, frames: usize) -> Result<Vec<u8>, String> {
    use mp4::WriteBox;
    let reader = mp4::Mp4Reader::read_header(Cursor::new(bytes.as_slice()), bytes.len() as u64)
        .map_err(|_| "M4A 时间信息初始化失败。")?;
    let mut moov = reader.moov;
    moov.mvhd.duration = frames as u64;
    for track in &mut moov.traks {
        track.tkhd.duration = frames as u64;
        let edits = track
            .edts
            .get_or_insert_with(Default::default)
            .elst
            .get_or_insert_with(Default::default);
        edits.entries.clear();
        edits.entries.push(Default::default());
        let entry = &mut edits.entries[0];
        entry.media_time = 1024;
        entry.segment_duration = frames as u64;
        entry.media_rate = 1;
    }
    let mut position = 0;
    while position + 8 <= bytes.len() {
        let size = u32::from_be_bytes(
            bytes[position..position + 4]
                .try_into()
                .map_err(|_| "M4A 容器无效。")?,
        ) as usize;
        if size < 8 || position + size > bytes.len() {
            return Err("M4A 容器无效。".into());
        }
        if &bytes[position + 4..position + 8] == b"moov" {
            if position + size != bytes.len() {
                return Err("M4A 索引位置无效。".into());
            }
            bytes.truncate(position);
            moov.write_box(&mut bytes)
                .map_err(|_| "M4A 时间信息写入失败。")?;
            return Ok(bytes);
        }
        position += size;
    }
    Err("M4A 索引缺失。".into())
}
