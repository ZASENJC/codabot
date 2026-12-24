//! 虚拟屏的 EDID。系统靠它认出是哪一块屏，可用分辨率由驱动另行登记。
use crate::protocol::Plug;

pub const length: usize = 128;
const serialAt: usize = 12;

/// 占位的首选时序 1920×1080@60。
const timing: [u8; 18] = [
    0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0x00, 0, 0, 0, 0, 0, 0x1e,
];

pub fn build(plug: &Plug) -> [u8; length] {
    let mut data = [0u8; length];
    data[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    // 厂商 CDA，每个字母占 5 位。
    data[8..10].copy_from_slice(&(3u16 << 10 | 4 << 5 | 1).to_be_bytes());
    data[10..12].copy_from_slice(&0x4453u16.to_le_bytes());
    data[serialAt..16].copy_from_slice(&plug.serial.to_le_bytes());
    // 2026 年，EDID 1.4，8 位 HDMI 输入。
    data[16..21].copy_from_slice(&[0, 36, 1, 4, 0xa2]);
    let centimeters = |millimeters: u32| (millimeters / 10).clamp(1, 255) as u8;
    data[21] = centimeters(plug.widthMillimeters);
    data[22] = centimeters(plug.heightMillimeters);
    // 伽马 2.2，sRGB，首选时序有效。
    data[23..25].copy_from_slice(&[120, 0x06]);
    data[25..35].copy_from_slice(&[0xee, 0x91, 0xa3, 0x54, 0x4c, 0x99, 0x26, 0x0f, 0x50, 0x54]);
    data[38..54].fill(1);
    data[54..72].copy_from_slice(&timing);
    let (width, height) = (plug.widthMillimeters.min(4095), plug.heightMillimeters.min(4095));
    data[66] = width as u8;
    data[67] = height as u8;
    data[68] = (width >> 8 << 4 | height >> 8) as u8;
    data[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
    let name = plug.name.iter().position(|&byte| byte == 0).unwrap_or(plug.name.len());
    data[77..90].fill(b' ');
    data[77..77 + name].copy_from_slice(&plug.name[..name]);
    if name < plug.name.len() {
        data[77 + name] = b'\n';
    }
    // 其余两个描述符留空。
    data[93] = 0x10;
    data[111] = 0x10;
    let sum = data[..127].iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte));
    data[127] = sum.wrapping_neg();
    data
}

pub fn serial(data: &[u8]) -> Option<u32> {
    let bytes = data.get(serialAt..serialAt + 4)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}
