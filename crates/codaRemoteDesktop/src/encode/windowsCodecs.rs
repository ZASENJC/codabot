//! Windows MFT 输出校验。每次重建编码器都使用新的参数集缓存。
use super::VideoCodec;
use windows::Win32::Media::MediaFoundation::{
    MFVideoFormat_AV1, MFVideoFormat_H264, MFVideoFormat_HEVC, eAVEncAV1VProfile_Main_420_8,
    eAVEncH264VProfile_Base, eAVEncH265VProfile_Main_420_8,
};
use windows::core::GUID;

pub(super) fn subtype(codec: VideoCodec) -> GUID {
    match codec {
        VideoCodec::H264 => MFVideoFormat_H264,
        VideoCodec::Hevc => MFVideoFormat_HEVC,
        VideoCodec::Av1 => MFVideoFormat_AV1,
    }
}

pub(super) fn profile(codec: VideoCodec) -> u32 {
    match codec {
        VideoCodec::H264 => eAVEncH264VProfile_Base.0 as u32,
        VideoCodec::Hevc => eAVEncH265VProfile_Main_420_8.0 as u32,
        VideoCodec::Av1 => eAVEncAV1VProfile_Main_420_8.0 as u32,
    }
}

#[derive(Default)]
pub(super) struct Bitstream {
    // H.264 的 SPS/PPS 或 HEVC 的 VPS/SPS/PPS，AV1 仅使用首槽缓存带长度的序列头。
    headers: [Vec<u8>; 3],
    started: bool,
}

impl Bitstream {
    pub(super) fn sequenceHeader(&mut self, codec: VideoCodec, bytes: &[u8]) {
        // 部分驱动只在媒体类型上给出参数集。无法解析时仍可从首个独立帧读取。
        let mut cache = Self::default();
        let parsed = if codec == VideoCodec::Av1 {
            // AV1CodecConfigurationRecord 带 4 字节前缀，其后为 configOBUs。
            let obus = if bytes.first() == Some(&0x81) {
                bytes.get(4..).unwrap_or_default()
            } else {
                bytes
            };
            cache.inspectAv1(obus)
        } else {
            cache.inspectAnnexB(codec, bytes)
        };
        if parsed.is_some_and(|(_, _, complete)| complete) {
            self.headers = cache.headers;
        }
    }

    pub(super) fn finish(
        &mut self,
        codec: VideoCodec,
        rawData: Vec<u8>,
        cleanPoint: bool,
    ) -> Result<(Vec<u8>, bool), String> {
        let (picture, key, complete) = match codec {
            VideoCodec::Av1 => self.inspectAv1(&rawData),
            _ => self.inspectAnnexB(codec, &rawData),
        }
        .ok_or_else(|| format!("{} 编码帧格式异常", codec.asStr()))?;
        // MFT 的 CleanPoint 只能辅助诊断。关键帧必须实际包含随机访问图像。
        if !picture || (!self.started && !key) {
            return Err(if cleanPoint {
                "编码器标记的独立帧缺少有效图像".into()
            } else {
                "编码器未返回可解码的首帧或图像数据".into()
            });
        }
        if !key || complete {
            self.started = true;
            return Ok((rawData, key));
        }
        let headers = &self.headers[..codec.parameterCount().max(1)];
        if headers.iter().any(Vec::is_empty) {
            return Err(format!("{} 关键帧缺少序列头或参数集", codec.asStr()));
        }
        let mut frame =
            Vec::with_capacity(rawData.len() + headers.iter().map(Vec::len).sum::<usize>());
        for header in headers {
            frame.extend_from_slice(header);
        }
        frame.extend_from_slice(&rawData);
        self.started = true;
        Ok((frame, true))
    }

    // 返回是否有图像、是否为随机访问帧、是否已在图像之前带齐参数集。
    fn inspectAnnexB(&mut self, codec: VideoCodec, data: &[u8]) -> Option<(bool, bool, bool)> {
        let mut picture = false;
        let mut key = false;
        let mut present = 0;
        let mut offset = startCode(data, 0)?;
        if data[..offset - 3].iter().any(|&byte| byte != 0) {
            return None;
        }
        while offset < data.len() {
            let next = startCode(data, offset);
            let mut end = next.map_or(data.len(), |pos| pos - 3);
            while end > offset && data[end - 1] == 0 {
                end -= 1;
            }
            let nal = &data[offset..end];
            let kind = codec.nalKind(nal)?;
            if let Some(index) = codec.parameterIndex(kind) {
                if nal.len() > 65535 || picture {
                    return None;
                }
                let header = &mut self.headers[index];
                header.clear();
                header.extend_from_slice(&[0, 0, 0, 1]);
                header.extend_from_slice(nal);
                present |= 1 << index;
            }
            picture |= codec.isPicture(kind);
            key |= codec.isRandomAccess(kind);
            offset = next.unwrap_or(data.len());
        }
        Some((picture, key, present == (1 << codec.parameterCount()) - 1))
    }

    fn inspectAv1(&mut self, mut data: &[u8]) -> Option<(bool, bool, bool)> {
        let mut sequence = false;
        let mut key = false;
        let mut frameHeader = false;
        let mut picture = false;
        while !data.is_empty() {
            let start = data;
            let (&header, tail) = data.split_first()?;
            // 禁止位、保留位为 0。低开销 OBU 要携带长度，便于 str0m 按边界分片。
            if header & 0x83 != 2 {
                return None;
            }
            data = tail;
            if header & 4 != 0 {
                let (&extension, tail) = data.split_first()?;
                if extension & 7 != 0 {
                    return None;
                }
                data = tail;
            }
            let len = readLeb128(&mut data)?;
            let (body, rest) = data.split_at_checked(len)?;
            data = rest;
            match (header >> 3) & 15 {
                1 => {
                    // 仅接受 Main 的常规视频序列，排除 reduced_still_picture_header。
                    if !(3..=65535).contains(&body.len()) || body[0] & 0xe8 != 0 || frameHeader {
                        return None;
                    }
                    let cached = &mut self.headers[0];
                    cached.clear();
                    cached.extend_from_slice(&start[..start.len() - rest.len()]);
                    sequence = true;
                }
                3 | 6 => {
                    if frameHeader {
                        return None;
                    }
                    // show_existing_frame=0、frame_type=KEY_FRAME、show_frame=1。
                    key = body.first()? & 0xf0 == 0x10;
                    frameHeader = true;
                    picture = (header >> 3) & 15 == 6;
                }
                4 if frameHeader && !body.is_empty() => picture = true,
                2 | 5 | 7 | 15 => {}
                _ => return None,
            }
        }
        Some((picture, key, sequence))
    }
}

fn readLeb128(input: &mut &[u8]) -> Option<usize> {
    let mut value = 0u64;
    for shift in (0..56).step_by(7) {
        let (&byte, rest) = input.split_first()?;
        *input = rest;
        value |= u64::from(byte & 127) << shift;
        if byte & 128 == 0 {
            return usize::try_from(value).ok();
        }
    }
    None
}

// 对三字节、四字节起始码都返回 NAL 头位置。
fn startCode(bytes: &[u8], from: usize) -> Option<usize> {
    bytes[from..]
        .windows(3)
        .position(|window| window == [0, 0, 1])
        .map(|pos| from + pos + 3)
}
