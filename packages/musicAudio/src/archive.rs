//! Minimal ZIP STORE writer: no compression or runtime package required.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= *byte as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320u32 & 0u32.wrapping_sub(crc & 1));
        }
    }
    !crc
}
pub fn zip(files: &[(String, Vec<u8>)]) -> Option<Vec<u8>> {
    if files.is_empty() || files.len() > 16 {
        return None;
    }
    let mut bytes = Vec::new();
    let mut directory = Vec::new();
    for (name, data) in files {
        let name = name.as_bytes();
        let name_len = u16::try_from(name.len()).ok()?;
        let len = u32::try_from(data.len()).ok()?;
        let offset = u32::try_from(bytes.len()).ok()?;
        let crc = crc32(data);
        bytes.extend(0x04034b50u32.to_le_bytes());
        bytes.extend(20u16.to_le_bytes());
        bytes.extend(0x800u16.to_le_bytes());
        bytes.extend([0u8; 4]);
        bytes.extend(33u16.to_le_bytes());
        bytes.extend(crc.to_le_bytes());
        bytes.extend(len.to_le_bytes());
        bytes.extend(len.to_le_bytes());
        bytes.extend(name_len.to_le_bytes());
        bytes.extend(0u16.to_le_bytes());
        bytes.extend(name);
        bytes.extend(data);
        directory.extend(0x02014b50u32.to_le_bytes());
        directory.extend(20u16.to_le_bytes());
        directory.extend(20u16.to_le_bytes());
        directory.extend(0x800u16.to_le_bytes());
        directory.extend([0u8; 4]);
        directory.extend(33u16.to_le_bytes());
        directory.extend(crc.to_le_bytes());
        directory.extend(len.to_le_bytes());
        directory.extend(len.to_le_bytes());
        directory.extend(name_len.to_le_bytes());
        directory.extend([0u8; 12]);
        directory.extend(offset.to_le_bytes());
        directory.extend(name);
    }
    let start = u32::try_from(bytes.len()).ok()?;
    let length = u32::try_from(directory.len()).ok()?;
    bytes.extend(directory);
    bytes.extend(0x06054b50u32.to_le_bytes());
    bytes.extend([0u8; 4]);
    bytes.extend((files.len() as u16).to_le_bytes());
    bytes.extend((files.len() as u16).to_le_bytes());
    bytes.extend(length.to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    Some(bytes)
}

