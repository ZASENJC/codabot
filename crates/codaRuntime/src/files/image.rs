use ::image::{
    DynamicImage, ImageFormat, codecs::jpeg::JpegEncoder, imageops::FilterType,
    metadata::Orientation,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::io::Cursor;

#[derive(Debug, Clone, Copy)]
pub struct ImageOptions {
    pub vision: bool,
    pub autoResize: bool,
    pub maxWidth: u32,
    pub maxHeight: u32,
    /// 限制 base64 编码后的长度，刚好等于上限也要继续压缩。
    pub maxBytes: usize,
    pub jpegQuality: u8,
}

impl Default for ImageOptions {
    fn default() -> Self {
        Self {
            vision: true,
            autoResize: true,
            maxWidth: 2000,
            maxHeight: 2000,
            maxBytes: 4_718_592,
            jpegQuality: 80,
        }
    }
}

fn field<const N: usize>(bytes: &[u8], pos: usize) -> Option<[u8; N]> {
    bytes.get(pos..)?.first_chunk().copied()
}

fn bmp(header: &[u8]) -> Option<ImageFormat> {
    let size = u32::from_le_bytes(field(header, 2)?);
    let pixels = u32::from_le_bytes(field(header, 10)?);
    let dib = u32::from_le_bytes(field(header, 14)?);
    let planes = match dib {
        12 => 22,
        40..=124 => 26,
        _ => return None,
    };
    if (size != 0 && (size < 26 || pixels >= size)) || pixels < 14 + dib {
        return None;
    }
    let depth = u16::from_le_bytes(field(header, planes + 2)?);
    (u16::from_le_bytes(field(header, planes)?) == 1 && matches!(depth, 1 | 4 | 8 | 16 | 24 | 32))
        .then_some(ImageFormat::Bmp)
}

fn imageType(bytes: &[u8]) -> Option<ImageFormat> {
    let header = &bytes[..bytes.len().min(4100)];
    if header.starts_with(&[0xff, 0xd8, 0xff]) {
        return (header.get(3) != Some(&0xf7)).then_some(ImageFormat::Jpeg);
    }
    if header.starts_with(b"GIF87a") || header.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if header.starts_with(b"RIFF") && header.get(8..12) == Some(b"WEBP") {
        return Some(ImageFormat::WebP);
    }
    if header.starts_with(b"BM") {
        return bmp(header);
    }
    if !header.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR") {
        return None;
    }
    let mut pos = 8;
    while let Some(chunk) = header.get(pos..).filter(|data| data.len() >= 8) {
        match &chunk[4..8] {
            b"acTL" => return None,
            b"IDAT" => break,
            _ => {}
        }
        let length = u32::from_be_bytes(field(chunk, 0)?) as usize;
        pos = pos.saturating_add(12).saturating_add(length);
    }
    Some(ImageFormat::Png)
}

fn exifData(bytes: &[u8], format: ImageFormat) -> Option<&[u8]> {
    // JPEG 和 WebP 的 TIFF 数据都只在本段内取值。WebP 的 Exif 前缀可选。
    if format == ImageFormat::Jpeg {
        let mut rest = bytes.get(2..)?;
        while rest.first() == Some(&0xff) {
            let marker = *rest.get(1)?;
            if marker == 0xff {
                rest = &rest[1..];
                continue;
            }
            if matches!(marker, 0xda | 0xd9) {
                break;
            }
            let size = usize::from(u16::from_be_bytes(field(rest, 2)?));
            let payload = rest.get(4..2 + size)?;
            if marker == 0xe1 && payload.starts_with(b"Exif\0\0") {
                return Some(&payload[6..]);
            }
            rest = &rest[2 + size..];
        }
    } else if format == ImageFormat::WebP {
        let mut rest = bytes.get(12..)?;
        while rest.len() >= 8 {
            let size = u32::from_le_bytes(field(rest, 4)?) as usize;
            let end = size.checked_add(8)?;
            let payload = rest.get(8..end)?;
            if &rest[..4] == b"EXIF" {
                return Some(payload.strip_prefix(b"Exif\0\0").unwrap_or(payload));
            }
            rest = rest.get(end.checked_add(size % 2)?..)?;
        }
    }
    None
}

struct InlineImage {
    data: String,
    format: ImageFormat,
    dimensions: Option<String>,
}

fn inline(bytes: &[u8], format: ImageFormat, dimensions: Option<String>) -> InlineImage {
    InlineImage {
        data: STANDARD.encode(bytes),
        format,
        dimensions,
    }
}

fn png(image: &DynamicImage) -> Option<Vec<u8>> {
    let mut output = Cursor::new(Vec::new());
    image.write_to(&mut output, ImageFormat::Png).ok()?;
    Some(output.into_inner())
}

fn jpeg(image: &DynamicImage, quality: u8) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    JpegEncoder::new_with_quality(&mut output, quality)
        .encode_image(image)
        .ok()?;
    Some(output)
}

fn encodedLength(bytes: &[u8]) -> usize {
    bytes.len().div_ceil(3).saturating_mul(4)
}

fn encodeWithinLimit(
    scaled: &DynamicImage,
    options: &ImageOptions,
) -> Option<(Vec<u8>, ImageFormat)> {
    let lossless = png(scaled)?;
    let firstJpeg = jpeg(scaled, options.jpegQuality)?;
    let (preferred, format) = if encodedLength(&firstJpeg) < encodedLength(&lossless) {
        (firstJpeg, ImageFormat::Jpeg)
    } else {
        (lossless, ImageFormat::Png)
    };
    if encodedLength(&preferred) < options.maxBytes {
        return Some((preferred, format));
    }
    for quality in [85, 70, 55, 40] {
        if quality != options.jpegQuality {
            let smaller = jpeg(scaled, quality)?;
            if encodedLength(&smaller) < options.maxBytes {
                return Some((smaller, ImageFormat::Jpeg));
            }
        }
    }
    None
}

fn resize(
    mut image: DynamicImage,
    orientation: Orientation,
    options: &ImageOptions,
) -> Option<InlineImage> {
    image.apply_orientation(orientation);
    let (originalWidth, originalHeight) = (image.width(), image.height());
    let (mut width, mut height) = (originalWidth, originalHeight);
    if width > options.maxWidth {
        height =
            (f64::from(height) * f64::from(options.maxWidth) / f64::from(width)).round() as u32;
        width = options.maxWidth;
    }
    if height > options.maxHeight {
        width =
            (f64::from(width) * f64::from(options.maxHeight) / f64::from(height)).round() as u32;
        height = options.maxHeight;
    }
    if width == 0 || height == 0 {
        return None;
    }
    let image = DynamicImage::ImageRgba8(image.into_rgba8());
    loop {
        let scaled = image.resize_exact(width, height, FilterType::Lanczos3);
        if let Some((bytes, format)) = encodeWithinLimit(&scaled, options) {
            let ratio = f64::from(originalWidth) / f64::from(width);
            // toFixed(2) 遇到恰好半分位时向上取整；这种二进制精确值是奇数个八分之一。
            let scale = if (ratio * 8.0).fract() == 0.0 {
                (ratio * 100.0).round() / 100.0
            } else {
                ratio
            };
            let note = format!(
                "[Image: original {originalWidth}x{originalHeight}, displayed at {width}x{height}. Multiply coordinates by {scale:.2} to map to original image.]"
            );
            return Some(inline(&bytes, format, Some(note)));
        }
        if width == 1 && height == 1 {
            return None;
        }
        width = (u64::from(width) * 3 / 4).max(1) as u32;
        height = (u64::from(height) * 3 / 4).max(1) as u32;
    }
}

const conversionFailed: &str =
    "[Image omitted: could not be converted to a supported inline image format.]";
const resizeFailed: &str =
    "[Image omitted: could not be resized below the inline image size limit.]";

fn prepareImage(
    bytes: &[u8],
    format: ImageFormat,
    options: &ImageOptions,
) -> Result<InlineImage, &'static str> {
    let convert = format == ImageFormat::Bmp;
    if !convert && !options.autoResize {
        return Ok(inline(bytes, format, None));
    }
    let image = ::image::load_from_memory_with_format(bytes, format).map_err(|_| {
        if convert {
            conversionFailed
        } else {
            resizeFailed
        }
    })?;
    let normalized;
    let (bytes, format) = if convert {
        normalized = png(&DynamicImage::ImageRgba8(image.to_rgba8())).ok_or(conversionFailed)?;
        (normalized.as_slice(), ImageFormat::Png)
    } else {
        (bytes, format)
    };
    let orientation = exifData(bytes, format)
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let (width, height) = if orientation.to_exif() >= 5 {
        (image.height(), image.width())
    } else {
        (image.width(), image.height())
    };
    // 未超限时直接传原字节，保留动画、色彩配置和方向元数据。
    if !options.autoResize
        || (width <= options.maxWidth
            && height <= options.maxHeight
            && encodedLength(bytes) < options.maxBytes)
    {
        return Ok(inline(bytes, format, None));
    }
    resize(image, orientation, options).ok_or(resizeFailed)
}

pub(super) fn read(bytes: &[u8], options: &ImageOptions) -> Result<Option<Value>, String> {
    let Some(format) = imageType(bytes) else {
        return Ok(None);
    };
    let image = prepareImage(bytes, format, options);
    let mime = image
        .as_ref()
        .map_or(format, |image| image.format)
        .to_mime_type();
    let mut lines = vec![format!("Read image file [{mime}]")];
    match &image {
        Ok(image) => {
            if format == ImageFormat::Bmp {
                lines.push(format!(
                    "[Image converted from {} to {mime}.]",
                    format.to_mime_type()
                ));
            }
            if let Some(note) = &image.dimensions {
                lines.push(note.clone());
            }
        }
        Err(reason) => lines.push((*reason).to_owned()),
    }
    if !options.vision {
        lines.push(
            "[Current model does not support images. The image will be omitted from this request.]"
                .into(),
        );
    }
    let text = lines.join("\n");
    let note = json!({ "type": "text", "text": text });
    let result = match image {
        Ok(image) => json!({
            "content": [note, { "type": "image", "data": image.data, "mimeType": mime }],
            "structuredContent": { "type": "image", "data": image.data, "mimeType": mime, "note": text }
        }),
        Err(_) => json!({ "content": [note], "structuredContent": text }),
    };
    Ok(Some(result))
}
