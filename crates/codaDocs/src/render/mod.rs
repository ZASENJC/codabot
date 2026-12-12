//! 2D 光栅化与 Tile 缓存调度底座（随 D1 建立）。
//!
//! 遵循 `docs/codaDocsCoreDesign.md` §8.1 与 `docs/codaDocsDesign.md` §4.2：
//! - `Rasterizer` trait：隔离底层光栅化库，当前实现为 `VelloRasterizer`（`vello_cpu 0.4`，SIMD + 零 C）；
//! - `DisplayList`：供 PPT / Word 分页等绘制链路复用的通用 2D 显示列表；
//! - `TileCache`：默认 128 MiB 按字节预算 LRU 淘汰的 Tile 缓存；
//! - 编码：本机直连支持直出 RGBA，或按内容在 PNG / JPEG 之间选择（拒绝有损 WebP）。

pub mod tileCache;
pub mod velloRasterizer;

use crate::error::DocError;
use kurbo::{Affine, BezPath, Point, Rect};
use std::sync::Arc;

pub use tileCache::{
    RenderedTile, TileCache, TileFormat, TileKey, defaultTileCacheBytes, renderTilesParallel,
    tileWorkerThreads,
};
pub use velloRasterizer::{VelloRasterizer, chooseOptimalTileFormat, encodeTileBytes};

/// 8-bit 线性 RGBA 颜色（非预乘）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba8 {
    pub const WHITE: Self = Self {
        r: 255,
        g: 255,
        b: 255,
        a: 255,
    };
    pub const BLACK: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
}

/// 填充规则。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

/// 常见混合模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
}

/// 渐变色标。
#[derive(Debug, Clone, Copy)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Rgba8,
}

/// 画刷定义（纯色、线性渐变、径向渐变）。
#[derive(Debug, Clone)]
pub enum Paint {
    Solid(Rgba8),
    LinearGradient {
        start: Point,
        end: Point,
        stops: Vec<GradientStop>,
    },
    RadialGradient {
        center: Point,
        radius: f32,
        stops: Vec<GradientStop>,
    },
}

/// 描边样式。
#[derive(Debug, Clone)]
pub struct StrokeStyle {
    pub width: f64,
    pub miterLimit: f64,
    pub dashPattern: Vec<f64>,
    pub dashOffset: f64,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            miterLimit: 4.0,
            dashPattern: Vec::new(),
            dashOffset: 0.0,
        }
    }
}

/// 单条绘制指令。
#[derive(Debug, Clone)]
pub enum DisplayCommand {
    PushClip {
        path: BezPath,
        transform: Affine,
    },
    PopClip,
    PushLayer {
        opacity: f32,
        blendMode: BlendMode,
    },
    PopLayer,
    FillPath {
        path: BezPath,
        transform: Affine,
        paint: Paint,
        fillRule: FillRule,
    },
    StrokePath {
        path: BezPath,
        transform: Affine,
        paint: Paint,
        stroke: StrokeStyle,
    },
    FillRect {
        rect: Rect,
        transform: Affine,
        paint: Paint,
    },
    /// 预先展开轮廓的字形串（配合 `text::Shaper::glyphOutline`）。
    DrawGlyphOutlines {
        glyphs: Vec<(Arc<BezPath>, Point)>,
        transform: Affine,
        paint: Paint,
    },
    DrawRgbaImage {
        width: u32,
        height: u32,
        rgba: Arc<Vec<u8>>,
        destRect: Rect,
        transform: Affine,
        opacity: f32,
    },
}

/// 与具体光栅化后端解耦的 2D 显示列表。
#[derive(Debug, Clone, Default)]
pub struct DisplayList {
    pub commands: Vec<DisplayCommand>,
}

impl DisplayList {
    pub fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    pub fn push(&mut self, cmd: DisplayCommand) {
        self.commands.push(cmd);
    }
}

/// 原始未预乘 RGBA 像素缓冲。
#[derive(Debug, Clone)]
pub struct RgbaSurface {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// 2D 光栅化抽象（后端固定在 trait 之后，便于切换 `vello_cpu` / `tiny-skia`）。
pub trait Rasterizer: Send + Sync {
    fn rasterize(
        &self,
        list: &DisplayList,
        width: u32,
        height: u32,
        background: Rgba8,
        viewportTransform: Affine,
    ) -> Result<RgbaSurface, DocError>;
}
