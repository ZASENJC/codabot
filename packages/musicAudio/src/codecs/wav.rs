use crate::dsp::Pcm;
pub fn encode(pcm: &Pcm) -> Result<Vec<u8>, String> {
    pcm.validate()?;
    let length = u32::try_from(pcm.samples.len() * 2).map_err(|_| "音频过大。")?;
    let mut bytes = Vec::with_capacity(length as usize + 44);
    bytes.extend(b"RIFF");
    bytes.extend((length + 36).to_le_bytes());
    bytes.extend(b"WAVEfmt ");
    bytes.extend(16u32.to_le_bytes());
    bytes.extend(1u16.to_le_bytes());
    bytes.extend((pcm.channels as u16).to_le_bytes());
    bytes.extend(pcm.rate.to_le_bytes());
    bytes.extend((pcm.rate * pcm.channels as u32 * 2).to_le_bytes());
    bytes.extend((pcm.channels as u16 * 2).to_le_bytes());
    bytes.extend(16u16.to_le_bytes());
    bytes.extend(b"data");
    bytes.extend(length.to_le_bytes());
    for (i, s) in pcm.samples.iter().enumerate() {
        if i.is_multiple_of(crate::samples::BLOCK) {
            crate::progress::report("encode", i, pcm.samples.len());
        }
        let value = (s.clamp(-1.0, 1.0) * 32768.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        bytes.extend(value.to_le_bytes());
    }
    Ok(bytes)
}
