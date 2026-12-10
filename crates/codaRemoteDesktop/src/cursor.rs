//! 光标形状转换、内容寻址与 PNG 编码（RD1c-1 光标分离，见 docs/remoteDesktopDesign.md §10.2）。
#![allow(non_snake_case, non_upper_case_globals)]

use base64::{Engine, engine::general_purpose::STANDARD as base64Std};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::sync::Arc;

pub const maxCursorSide: u32 = 256;
pub const maxShapeMessageBytes: usize = 60 * 1024;
const shapeCacheCapacity: usize = 32;
const shapeMessageHeaderReserveBytes: usize = 256;
/// 查看端形状缓存容量（`remoteCursor.ts` 的 `maxCachedShapes`，按插入顺序淘汰最早项）。
/// 宿主机按同一容量镜像已发记录，两端必须一致（设计 §10.2.2）。
pub const viewerShapeCacheCapacity: usize = 64;

/// 直通 Alpha 的 RGBA 光标位图：行优先、无行填充，热点已夹到形状内。
#[derive(Debug, PartialEq, Eq)]
pub struct CursorShape {
    pub width: u32,
    pub height: u32,
    pub hotX: u32,
    pub hotY: u32,
    pub rgba: Vec<u8>,
}

/// 采集器上报的光标快照；`x`、`y` 为热点在当前采集画面中的像素坐标。
#[derive(Clone, Debug)]
pub struct CursorSnapshot {
    pub visible: bool,
    pub x: i32,
    pub y: i32,
    pub shape: Option<Arc<CursorShape>>,
}

impl CursorSnapshot {
    pub fn hidden() -> Self {
        Self {
            visible: false,
            x: 0,
            y: 0,
            shape: None,
        }
    }

    /// 判等：双方都不可见时视为相同；否则比较可见性、坐标，形状用 `Arc::ptr_eq`
    /// （采集器在形状未变时复用同一个 `Arc`）。
    pub fn sameAs(&self, other: &Self) -> bool {
        if !self.visible && !other.visible {
            return true;
        }
        if self.visible != other.visible || self.x != other.x || self.y != other.y {
            return false;
        }
        match (&self.shape, &other.shape) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// 已编码、可直接下发的形状。
#[derive(Debug)]
pub struct EncodedCursorShape {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub hotX: u32,
    pub hotY: u32,
    pub pngBase64: String,
}

fn validateDimensionsAndHotspot(
    width: u32,
    height: u32,
    hotX: u32,
    hotY: u32,
) -> Option<(u32, u32)> {
    if width == 0 || height == 0 || width > maxCursorSide || height > maxCursorSide {
        return None;
    }
    Some((hotX.min(width - 1), hotY.min(height - 1)))
}

fn validateBgraBuffer(width: u32, height: u32, pitch: u32, bgraLen: usize) -> Option<usize> {
    let rowBytes = (width as usize).checked_mul(4)?;
    let pitchBytes = pitch as usize;
    if pitchBytes < rowBytes {
        return None;
    }
    let lastRowOffset = (height as usize).checked_sub(1)?.checked_mul(pitchBytes)?;
    let minLen = lastRowOffset.checked_add(rowBytes)?;
    if bgraLen < minLen {
        return None;
    }
    Some(pitchBytes)
}

/// 将直通 Alpha 的 BGRA 位图转换为 RGBA 光标形状（用于 DXGI `COLOR` 与 Win32 带 Alpha 彩色位图）。
pub fn fromStraightBgra(
    width: u32,
    height: u32,
    pitch: u32,
    bgra: &[u8],
    hotX: u32,
    hotY: u32,
) -> Option<CursorShape> {
    let (clampedHotX, clampedHotY) = validateDimensionsAndHotspot(width, height, hotX, hotY)?;
    let pitchBytes = validateBgraBuffer(width, height, pitch, bgra.len())?;

    let pixelCount = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixelCount * 4];
    let inverted = vec![false; pixelCount];

    for y in 0..height as usize {
        let srcRow = y * pitchBytes;
        let dstRow = y * (width as usize) * 4;
        for x in 0..width as usize {
            let sp = srcRow + x * 4;
            let dp = dstRow + x * 4;
            rgba[dp] = bgra[sp + 2];
            rgba[dp + 1] = bgra[sp + 1];
            rgba[dp + 2] = bgra[sp];
            rgba[dp + 3] = bgra[sp + 3];
        }
    }

    finishWithInverted(width, height, clampedHotX, clampedHotY, rgba, inverted)
}

/// 将带掩码的 BGRA 位图转换为 RGBA 光标形状（用于 DXGI `MASKED_COLOR` 与 Win32 无 Alpha 彩色位图）。
///
/// Alpha `0x00` 视为不透明原色；`0xFF` 且 RGB 全 0 视为透明；`0xFF` 且 RGB 非 0 视为反色。
pub fn fromMaskedBgra(
    width: u32,
    height: u32,
    pitch: u32,
    bgra: &[u8],
    hotX: u32,
    hotY: u32,
) -> Option<CursorShape> {
    let (clampedHotX, clampedHotY) = validateDimensionsAndHotspot(width, height, hotX, hotY)?;
    let pitchBytes = validateBgraBuffer(width, height, pitch, bgra.len())?;

    let pixelCount = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixelCount * 4];
    let mut inverted = vec![false; pixelCount];

    for y in 0..height as usize {
        let srcRow = y * pitchBytes;
        let dstRowIdx = y * (width as usize);
        for x in 0..width as usize {
            let sp = srcRow + x * 4;
            let idx = dstRowIdx + x;
            let dp = idx * 4;
            let b = bgra[sp];
            let g = bgra[sp + 1];
            let r = bgra[sp + 2];
            let mask = bgra[sp + 3];

            if mask == 0xFF {
                if r != 0 || g != 0 || b != 0 {
                    inverted[idx] = true;
                }
            } else if mask == 0x00 {
                rgba[dp] = r;
                rgba[dp + 1] = g;
                rgba[dp + 2] = b;
                rgba[dp + 3] = 255;
            } else {
                rgba[dp] = r;
                rgba[dp + 1] = g;
                rgba[dp + 2] = b;
                rgba[dp + 3] = mask;
            }
        }
    }

    finishWithInverted(width, height, clampedHotX, clampedHotY, rgba, inverted)
}

/// 由 `(AND, XOR)` 位掩码生成 RGBA 光标形状（用于 DXGI `MONOCHROME` 与 Win32 仅掩码位图）。
pub fn fromAndXor(
    width: u32,
    height: u32,
    hotX: u32,
    hotY: u32,
    bits: impl Fn(u32, u32) -> (bool, bool),
) -> Option<CursorShape> {
    let (clampedHotX, clampedHotY) = validateDimensionsAndHotspot(width, height, hotX, hotY)?;

    let pixelCount = (width as usize) * (height as usize);
    let mut rgba = vec![0u8; pixelCount * 4];
    let mut inverted = vec![false; pixelCount];

    for y in 0..height {
        let rowBase = (y as usize) * (width as usize);
        for x in 0..width {
            let (andBit, xorBit) = if x < width && y < height {
                bits(x, y)
            } else {
                (true, false)
            };
            let idx = rowBase + (x as usize);
            let dp = idx * 4;
            match (andBit, xorBit) {
                (false, false) => {
                    rgba[dp + 3] = 255;
                }
                (false, true) => {
                    rgba[dp] = 255;
                    rgba[dp + 1] = 255;
                    rgba[dp + 2] = 255;
                    rgba[dp + 3] = 255;
                }
                (true, false) => {}
                (true, true) => {
                    inverted[idx] = true;
                }
            }
        }
    }

    finishWithInverted(width, height, clampedHotX, clampedHotY, rgba, inverted)
}

fn finishWithInverted(
    width: u32,
    height: u32,
    hotX: u32,
    hotY: u32,
    mut rgba: Vec<u8>,
    inverted: Vec<bool>,
) -> Option<CursorShape> {
    let w = width as usize;
    let h = height as usize;
    let mut hasInverted = false;

    for (idx, &isInv) in inverted.iter().enumerate() {
        if isInv {
            hasInverted = true;
            let dp = idx * 4;
            rgba[dp] = 0;
            rgba[dp + 1] = 0;
            rgba[dp + 2] = 0;
            rgba[dp + 3] = 255;
        }
    }

    if hasInverted {
        for y in 0..h {
            let yMin = y.saturating_sub(1);
            let yMax = (y + 1).min(h - 1);
            for x in 0..w {
                let dp = (y * w + x) * 4;
                if rgba[dp + 3] != 0 {
                    continue;
                }
                let xMin = x.saturating_sub(1);
                let xMax = (x + 1).min(w - 1);
                let mut nearInverted = false;
                'neighbors: for ny in yMin..=yMax {
                    for nx in xMin..=xMax {
                        if inverted[ny * w + nx] {
                            nearInverted = true;
                            break 'neighbors;
                        }
                    }
                }
                if nearInverted {
                    rgba[dp] = 255;
                    rgba[dp + 1] = 255;
                    rgba[dp + 2] = 255;
                    rgba[dp + 3] = 255;
                }
            }
        }
    }

    if !rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0) {
        return None;
    }

    Some(CursorShape {
        width,
        height,
        hotX,
        hotY,
        rgba,
    })
}

fn computeShapeId(shape: &CursorShape) -> String {
    let mut hasher = Sha256::new();
    hasher.update(shape.width.to_le_bytes());
    hasher.update(shape.height.to_le_bytes());
    hasher.update(shape.hotX.to_le_bytes());
    hasher.update(shape.hotY.to_le_bytes());
    hasher.update(&shape.rgba);
    let digest = hasher.finalize();

    let mut id = String::with_capacity(32);
    for byte in &digest[..16] {
        let _ = write!(&mut id, "{byte:02x}");
    }
    id
}

fn encodeRgbaPngBase64(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    let mut buf = Vec::new();
    let mut encoder = png::Encoder::new(&mut buf, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Balanced);
    let mut writer = encoder.write_header().ok()?;
    writer.write_image_data(rgba).ok()?;
    writer.finish().ok()?;
    Some(base64Std.encode(&buf))
}

fn downscaleHalfNearest(width: u32, height: u32, rgba: &[u8]) -> (u32, u32, Vec<u8>) {
    let newW = width.div_ceil(2).max(1);
    let newH = height.div_ceil(2).max(1);
    let mut out = vec![0u8; (newW as usize) * (newH as usize) * 4];

    for y in 0..newH {
        let sy = (y * 2).min(height - 1) as usize;
        let srcRow = sy * (width as usize) * 4;
        let dstRow = (y as usize) * (newW as usize) * 4;
        for x in 0..newW {
            let sx = (x * 2).min(width - 1) as usize;
            let sp = srcRow + sx * 4;
            let dp = dstRow + (x as usize) * 4;
            out[dp..dp + 4].copy_from_slice(&rgba[sp..sp + 4]);
        }
    }

    (newW, newH, out)
}

fn encodeShapeWithId(shape: &CursorShape, id: String) -> Option<EncodedCursorShape> {
    if shape.width == 0 || shape.height == 0 {
        return None;
    }
    let expectedLen = (shape.width as usize)
        .checked_mul(shape.height as usize)?
        .checked_mul(4)?;
    if shape.rgba.len() != expectedLen {
        return None;
    }

    let mut curW = shape.width;
    let mut curH = shape.height;
    let mut curRgba: Cow<'_, [u8]> = Cow::Borrowed(&shape.rgba);

    loop {
        let pngBase64 = encodeRgbaPngBase64(curW, curH, &curRgba)?;
        if pngBase64.len() + shapeMessageHeaderReserveBytes <= maxShapeMessageBytes {
            return Some(EncodedCursorShape {
                id,
                width: shape.width,
                height: shape.height,
                hotX: shape.hotX,
                hotY: shape.hotY,
                pngBase64,
            });
        }
        if curW == 1 && curH == 1 {
            return None;
        }
        let (nextW, nextH, nextRgba) = downscaleHalfNearest(curW, curH, &curRgba);
        curW = nextW;
        curH = nextH;
        curRgba = Cow::Owned(nextRgba);
    }
}

/// 计算内容 id，编码 PNG（必要时最近邻对半缩小）并做 Base64；缩到 1×1 仍超限时返回 None。
pub fn encodeShape(shape: &CursorShape) -> Option<EncodedCursorShape> {
    if shape.width == 0 || shape.height == 0 {
        return None;
    }
    let expectedLen = (shape.width as usize)
        .checked_mul(shape.height as usize)?
        .checked_mul(4)?;
    if shape.rgba.len() != expectedLen {
        return None;
    }
    let id = computeShapeId(shape);
    encodeShapeWithId(shape, id)
}

/// 采集线程内的编码缓存：同一个 Arc 直接复用上次结果；否则按 id 查表，未命中才编码；超过 32 项清空重建。
#[derive(Default)]
pub struct ShapeEncoder {
    lastSource: Option<Arc<CursorShape>>,
    lastEncoded: Option<Arc<EncodedCursorShape>>,
    byId: HashMap<String, Arc<EncodedCursorShape>>,
}

impl ShapeEncoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn encode(&mut self, shape: &Arc<CursorShape>) -> Option<Arc<EncodedCursorShape>> {
        if let (Some(prevSrc), Some(prevEnc)) = (&self.lastSource, &self.lastEncoded)
            && Arc::ptr_eq(prevSrc, shape)
        {
            return Some(Arc::clone(prevEnc));
        }

        if shape.width == 0 || shape.height == 0 {
            return None;
        }
        let expectedLen = (shape.width as usize)
            .checked_mul(shape.height as usize)?
            .checked_mul(4)?;
        if shape.rgba.len() != expectedLen {
            return None;
        }

        let id = computeShapeId(shape);
        let encoded = if let Some(cached) = self.byId.get(&id) {
            Arc::clone(cached)
        } else {
            let newlyEncoded = Arc::new(encodeShapeWithId(shape, id.clone())?);
            if self.byId.len() >= shapeCacheCapacity {
                self.byId.clear();
            }
            self.byId.insert(id, Arc::clone(&newlyEncoded));
            newlyEncoded
        };

        self.lastSource = Some(Arc::clone(shape));
        self.lastEncoded = Some(Arc::clone(&encoded));
        Some(encoded)
    }
}

/// 宿主机「查看端已缓存的形状」记录，镜像查看端的 FIFO 缓存：只在新 id 写入成功后登记，
/// 满 [`viewerShapeCacheCapacity`] 项时淘汰最早登记的 id。`cursor` 通道有序可靠、查看端只在收到新 id 时按到达顺序插入，
/// 因此这里登记的 id 一定还在查看端缓存里；被查看端淘汰的形状再次出现时会重新下发，不会永久缺图。
#[derive(Default)]
pub struct SentShapeIds {
    order: VecDeque<String>,
    ids: HashSet<String>,
}

impl SentShapeIds {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.ids.contains(id)
    }

    pub fn insert(&mut self, id: String) {
        if self.ids.contains(&id) {
            return;
        }
        while self.order.len() >= viewerShapeCacheCapacity {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.ids.remove(&oldest);
        }
        self.ids.insert(id.clone());
        self.order.push_back(id);
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.ids.clear();
    }
}
