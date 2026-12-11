//! 仅改变编码像素数。鼠标映射始终使用采集源的完整输入矩形。
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Viewport {
    pub width: u32,
    pub height: u32,
    pub original: bool,
}

impl Viewport {
    pub fn fromCss(width: u32, height: u32, dpr: f64, original: bool) -> Option<Self> {
        if !(64..=16384).contains(&width)
            || !(64..=16384).contains(&height)
            || !dpr.is_finite()
            || !(0.5..=8.0).contains(&dpr)
        {
            return None;
        }
        Some(Self {
            width: (f64::from(width) * dpr.min(4.0)).round() as u32,
            height: (f64::from(height) * dpr.min(4.0)).round() as u32,
            original,
        })
    }
}

pub(crate) struct Resolution {
    view: Viewport,
    pending: Option<(Viewport, Instant)>,
    tier: u32,
    nextTier: Option<(u32, Instant)>,
}

fn tier(bps: u32) -> u32 {
    match bps {
        ..=799_999 => 480,
        800_000..=1_599_999 => 720,
        1_600_000..=2_999_999 => 1080,
        3_000_000..=4_999_999 => 1440,
        _ => 0,
    }
}

impl Resolution {
    pub fn new(view: Viewport, bps: u32) -> Self {
        Self {
            view,
            pending: None,
            tier: tier(bps),
            nextTier: None,
        }
    }

    pub fn update(&mut self, view: Viewport, bps: u32) {
        let now = Instant::now();
        if view == self.view {
            self.pending = None;
        } else if let Some((pending, since)) = self.pending
            && pending == view
        {
            if since.elapsed() >= Duration::from_millis(450) {
                self.view = view;
                self.pending = None;
            }
        } else {
            self.pending = Some((view, now));
        }
        let desired = tier(bps);
        if desired == self.tier {
            self.nextTier = None;
        } else if let Some((next, since)) = self.nextTier
            && next == desired
        {
            let shrinking = desired != 0 && (self.tier == 0 || desired < self.tier);
            if since.elapsed() >= Duration::from_secs(if shrinking { 2 } else { 6 }) {
                self.tier = desired;
                self.nextTier = None;
            }
        } else {
            self.nextTier = Some((desired, now));
        }
    }

    pub fn dimensions(&self, width: u32, height: u32) -> (u32, u32) {
        let w = f64::from(width.max(1));
        let h = f64::from(height.max(1));
        let mut scale = 1.0_f64;
        if !self.view.original {
            scale = scale
                .min(f64::from(self.view.width) / w)
                .min(f64::from(self.view.height) / h);
        }
        if self.tier != 0 {
            let pixels = f64::from(self.tier).powi(2) * 16.0 / 9.0;
            scale = scale.min((pixels / (w * h)).sqrt());
        }
        // 保持源宽高比，避免拖动边界时按单像素频繁重启编码器。
        let long = w.max(h);
        if scale < 1.0 {
            scale = ((scale * long / 64.0).ceil() * 64.0 / long).min(1.0);
        }
        scale = scale.max(64.0 / w.min(h)).min(1.0);
        (
            ((w * scale).round() as u32 & !1).max(64),
            ((h * scale).round() as u32 & !1).max(64),
        )
    }
}
