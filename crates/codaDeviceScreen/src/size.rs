//! 由控制设备的屏幕算出虚拟屏的尺寸与各档宽度。
use crate::protocol::{Device, DeviceKind};

const step: u32 = 10;
/// 长边、短边低于此值时，系统不提供可用的 2 倍模式。
const minLongSide: u32 = 800;
const minShortSide: u32 = 525;
const minPhoneWidth: u32 = 540;
/// UU 手机端工具栏占去的边：竖屏上下合计、横屏左右合计。
const phonePortraitInset: f64 = 182.0;
const phoneLandscapeInset: f64 = 154.0;
/// 平板上一个设备点对应的桌面点数，字号大小合适。
const tabletScale: f64 = 1.24;

/// 一块虚拟屏的比例，以及同比例下可切换的各档宽度。第一档为基准，最宽约两倍。
#[derive(Clone, Debug, PartialEq)]
pub struct Ladder {
    ratio: f64,
    pub portrait: bool,
    pub widths: Vec<u32>,
}

impl Ladder {
    pub fn new(device: &Device, landscape: bool) -> Self {
        let (short, long) = (
            f64::from(device.width.min(device.height)),
            f64::from(device.width.max(device.height)),
        );
        let (across, down) = match device.kind {
            DeviceKind::Computer => (f64::from(device.width), f64::from(device.height)),
            _ if landscape => (long, short),
            _ => (short, long),
        };
        let portrait = down >= across;
        let (width, ratio) = match device.kind {
            DeviceKind::Phone if portrait => {
                (f64::from(minPhoneWidth), (down - phonePortraitInset) / across)
            }
            DeviceKind::Phone => (0.0, down / (across - phoneLandscapeInset)),
            DeviceKind::Tablet => (across / tabletScale, down / across),
            DeviceKind::Computer => (across, down / across),
        };
        let ratio = if portrait { ratio.clamp(1.0, 2.0) } else { ratio.clamp(0.3, 1.0) };
        let (pixelsWide, pixelsHigh) = pixelLimit(portrait);
        let widest = (pixelsWide / 2).min((f64::from(pixelsHigh / 2) / ratio) as u32);
        let (minWidth, minHeight) =
            if portrait { (minShortSide, minLongSide) } else { (minLongSide, minShortSide) };
        // 高度四舍五入，差半点即可达标。
        let narrowest = minWidth.max(((f64::from(minHeight) - 0.5) / ratio).ceil() as u32);
        let base = (width.round() as u32).max(narrowest).min(widest);
        let widths = (base..=widest.min(base * 2))
            .step_by(step as usize)
            // 恰好是另一档两倍少 1 点时，系统会把那一档的 2 倍模式标为不可用。
            .filter(|w| w % 2 == 0 || w.div_ceil(2) < base || !(w.div_ceil(2) - base).is_multiple_of(step))
            .collect();
        Self { ratio, portrait, widths }
    }

    pub fn base(&self) -> u32 {
        self.widths[0]
    }

    pub fn height(&self, width: u32) -> u32 {
        (f64::from(width) * self.ratio).round() as u32
    }

    /// 内容比可用区域大 `factor` 倍时应换到的一档：装得下的最窄一档，都装不下则取最宽。
    pub fn widthFor(&self, current: u32, factor: f64) -> u32 {
        let needed = (f64::from(current) * factor - 0.01).ceil() as u32;
        self.widths.iter().copied().find(|&w| w >= needed).unwrap_or(self.widths[self.widths.len() - 1])
    }
}

/// 登记给系统的像素上限。横竖各固定一份，换尺寸时屏幕身份不变。
pub fn pixelLimit(portrait: bool) -> (u32, u32) {
    if portrait { (2160, 4320) } else { (6144, 3840) }
}
