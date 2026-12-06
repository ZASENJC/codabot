use super::Navigation;
use crate::layout::Layout;
use block2::RcBlock;
use objc2::{
    AnyThread, Message,
    rc::Retained,
    runtime::{AnyObject, Bool},
};
use objc2_app_kit::{
    NSAffineTransformNSAppKitAdditions, NSAnimatablePropertyContainer, NSAnimationContext, NSApp,
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAttributedStringNSStringDrawing, NSBackingStoreType, NSColor, NSColorSpace, NSFont,
    NSFontAttributeName, NSFontWeightSemibold, NSForegroundColorAttributeName, NSGradient,
    NSGradientDrawingOptions, NSImage, NSKernAttributeName, NSScreen, NSStatusWindowLevel, NSView,
    NSVisualEffectBlendingMode, NSVisualEffectMaterial, NSVisualEffectState, NSVisualEffectView,
    NSWindow, NSWindowAnimationBehavior, NSWindowCollectionBehavior, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_core_foundation::{CGFloat, CGPoint, CGRect, CGSize};
use objc2_core_graphics::CGColor;
use objc2_foundation::{
    MainThreadMarker, NSAffineTransform, NSArray, NSDictionary, NSMutableAttributedString,
    NSNumber, NSPoint, NSProcessInfo, NSRange, NSRect, NSSize, NSString, NSValue, ns_string,
};
use objc2_quartz_core::{
    CAAnimation, CAAnimationGroup, CABasicAnimation, CACurrentMediaTime, CAGradientLayer, CALayer,
    CAMediaTiming, CAMediaTimingFunction, CATransform3D, CATransform3DIdentity,
    NSValueCATransform3DAdditions, kCAFillModeBackwards, kCAGradientLayerRadial,
};
use serde_json::Value;
use std::{
    cell::RefCell,
    f64::consts::PI,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::NonNull,
    sync::{Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager};

// 啟動字標至少停留 0.5 秒（入場動畫在此內走完），頁面就緒後淡出 0.28 秒並於 90ms 時原地交叉淡入主視窗，最長 20 秒兜底。
const LAUNCH_SPLASH_MINIMUM: Duration = Duration::from_millis(500);
const LAUNCH_SPLASH_MAXIMUM: Duration = Duration::from_secs(20);
const LAUNCH_SPLASH_CROSSFADE_LEAD: Duration = Duration::from_millis(90);

// 漸隱曲線：從中心到 18% 保持不透明，之後按餘弦緩入緩出一路降到邊緣的 0（16 段共 18 個節點）。
const LAUNCH_SPLASH_SOLID_STOP: CGFloat = 0.18;
const LAUNCH_SPLASH_FADE_STEPS: usize = 16;
const LAUNCH_SPLASH_FADE_STOPS: usize = LAUNCH_SPLASH_FADE_STEPS + 2;

thread_local! {
    static LAUNCH_SPLASH_WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) };
}

#[derive(Default)]
struct SplashState {
    shown_at: Option<Instant>,
    holding_window: bool,
    dismissed: bool,
    revealing_allowed: bool,
    revealed: bool,
}

#[derive(Default)]
pub struct Splash {
    state: Mutex<SplashState>,
    condvar: Condvar,
}

impl Splash {
    pub fn start(&self, app: &AppHandle, layout: &Layout) {
        let appearance = read_startup_appearance(layout);
        {
            let mut state = self.state.lock().unwrap();
            if state.holding_window || state.shown_at.is_some() {
                return;
            }
            state.holding_window = true;
            state.dismissed = false;
            state.revealing_allowed = true;
            state.revealed = false;
        }
        // 延後到主 RunLoop 開始泵送後再建立並淡入字標，避免 setup 階段同步啟動子程序吞掉前 0.25s 入場動畫。
        let handle = app.clone();
        if app
            .run_on_main_thread(move || {
                let splash = handle.state::<Splash>();
                {
                    let state = splash.state.lock().unwrap();
                    if state.dismissed || !state.revealing_allowed {
                        return;
                    }
                }
                if !show_on_main(appearance) {
                    let should_reveal = {
                        let mut state = splash.state.lock().unwrap();
                        state.dismissed = true;
                        state.holding_window = false;
                        if state.revealing_allowed {
                            state.revealed = true;
                            true
                        } else {
                            false
                        }
                    };
                    if should_reveal {
                        schedule_reveal_main(&handle);
                    }
                    return;
                }
                let should_watch = {
                    let mut state = splash.state.lock().unwrap();
                    if state.dismissed || !state.revealing_allowed {
                        false
                    } else {
                        state.shown_at = Some(Instant::now());
                        true
                    }
                };
                if !should_watch {
                    close_now_on_main();
                    return;
                }
                let watcher = handle.clone();
                thread::spawn(move || {
                    let splash = watcher.state::<Splash>();
                    let deadline = Instant::now() + LAUNCH_SPLASH_MAXIMUM;
                    let mut state = splash.state.lock().unwrap();
                    while !state.dismissed {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        if remaining.is_zero() {
                            break;
                        }
                        let (next, _) = splash.condvar.wait_timeout(state, remaining).unwrap();
                        state = next;
                    }
                    if state.dismissed {
                        return;
                    }
                    drop(state);
                    splash.finish(&watcher);
                });
            })
            .is_err()
        {
            let mut state = self.state.lock().unwrap();
            state.dismissed = true;
            state.holding_window = false;
            state.revealed = true;
        }
    }

    pub fn is_holding_window(&self) -> bool {
        self.state.lock().unwrap().holding_window
    }

    // 防止極端競態：主視窗剛以 visible(false) 建好時，若 20 秒兜底或就緒揭幕恰巧已執行過，立刻補揭幕。
    pub fn ensure_visible_if_revealed(&self, app: &AppHandle) {
        let should_reveal = {
            let state = self.state.lock().unwrap();
            state.revealed && state.revealing_allowed
        };
        if should_reveal {
            schedule_reveal_main(app);
        }
    }

    pub fn finish(&self, app: &AppHandle) {
        let shown_at = {
            let mut state = self.state.lock().unwrap();
            if state.dismissed {
                return;
            }
            if !state.holding_window && state.shown_at.is_none() {
                return;
            }
            state.dismissed = true;
            self.condvar.notify_all();
            let Some(shown_at) = state.shown_at else {
                // 極端情況：Ready 早於字標實際上屏，直接放行並揭幕主視窗。
                state.holding_window = false;
                let reveal = state.revealing_allowed;
                if reveal {
                    state.revealed = true;
                }
                drop(state);
                if reveal {
                    schedule_reveal_main(app);
                }
                return;
            };
            shown_at
        };
        let delay = LAUNCH_SPLASH_MINIMUM.saturating_sub(shown_at.elapsed());
        let handle = app.clone();
        thread::spawn(move || {
            let splash = handle.state::<Splash>();
            if !splash.wait_unless_cancelled(delay) {
                return;
            }
            let should_reveal = {
                let mut state = splash.state.lock().unwrap();
                // 開始淡出即放開主視窗建立限制：之後才建好的視窗直接顯示，不再等待 reveal。
                state.holding_window = false;
                state.revealing_allowed
            };
            if !should_reveal {
                return;
            }
            schedule_hide(&handle);
            if !splash.wait_unless_cancelled(LAUNCH_SPLASH_CROSSFADE_LEAD) {
                return;
            }
            let should_reveal = {
                let mut state = splash.state.lock().unwrap();
                if !state.revealing_allowed {
                    false
                } else {
                    state.revealed = true;
                    true
                }
            };
            if should_reveal {
                schedule_reveal_main(&handle);
            }
        });
    }

    pub fn cancel_now(&self, app: &AppHandle) {
        let had_splash = {
            let mut state = self.state.lock().unwrap();
            let active = state.holding_window || state.shown_at.is_some();
            state.dismissed = true;
            state.holding_window = false;
            state.revealing_allowed = false;
            self.condvar.notify_all();
            active
        };
        if !had_splash {
            return;
        }
        if MainThreadMarker::new().is_some() {
            close_now_on_main();
        } else {
            let _ = app.run_on_main_thread(close_now_on_main);
        }
    }

    fn wait_unless_cancelled(&self, duration: Duration) -> bool {
        if duration.is_zero() {
            return self.state.lock().unwrap().revealing_allowed;
        }
        let deadline = Instant::now() + duration;
        let mut state = self.state.lock().unwrap();
        while state.revealing_allowed {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let (next, _) = self.condvar.wait_timeout(state, remaining).unwrap();
            state = next;
        }
        state.revealing_allowed
    }
}

// appearance：1 深色、0 淺色、-1 跟隨系統（與應用設定 ui.theme 一致，缺省深色）。
pub(crate) fn read_startup_appearance(layout: &Layout) -> i32 {
    let Ok((roots, _, _)) = layout.resolve_data_roots() else {
        return 1;
    };
    let Ok(raw) = fs::read_to_string(roots.data.join("settings.json")) else {
        return 1;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return 1;
    };
    match parsed
        .get("settings")
        .and_then(|s| s.get("ui"))
        .and_then(|u| u.get("theme"))
        .and_then(Value::as_str)
    {
        Some("light") => 0,
        Some("system") => -1,
        _ => 1,
    }
}

fn fade_location(index: usize) -> CGFloat {
    if index == 0 {
        0.0
    } else {
        (LAUNCH_SPLASH_SOLID_STOP
            + (1.0 - LAUNCH_SPLASH_SOLID_STOP) * (index - 1) as CGFloat
                / LAUNCH_SPLASH_FADE_STEPS as CGFloat)
            .min(1.0)
    }
}

fn fade_alpha(location: CGFloat) -> CGFloat {
    if location <= LAUNCH_SPLASH_SOLID_STOP {
        return 1.0;
    }
    let progress =
        ((location - LAUNCH_SPLASH_SOLID_STOP) / (1.0 - LAUNCH_SPLASH_SOLID_STOP)).min(1.0);
    0.5 * (1.0 + (PI * progress).cos())
}

fn coda_color(hex: u32, alpha: CGFloat) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        ((hex >> 16) & 0xFF) as CGFloat / 255.0,
        ((hex >> 8) & 0xFF) as CGFloat / 255.0,
        (hex & 0xFF) as CGFloat / 255.0,
        alpha,
    )
}

fn cg_color_array(colors: &[Retained<CGColor>]) -> Retained<NSArray<AnyObject>> {
    let refs: Vec<&AnyObject> = colors.iter().map(|color| color.as_ref()).collect();
    NSArray::from_slice(&refs)
}

fn launch_splash_glow(color: &NSColor, frame: CGRect) -> Retained<CAGradientLayer> {
    let glow = CAGradientLayer::layer();
    glow.setType(unsafe { kCAGradientLayerRadial });
    glow.setFrame(frame);
    let clear = color.colorWithAlphaComponent(0.0);
    let cg_colors = [color.CGColor(), clear.CGColor()];
    let colors = cg_color_array(&cg_colors);
    unsafe {
        glow.setColors(Some(&colors));
    }
    glow.setStartPoint(CGPoint::new(0.5, 0.5));
    glow.setEndPoint(CGPoint::new(1.0, 1.0));
    glow
}

fn drift_launch_splash_glow(glow: &CALayer, dx: CGFloat, dy: CGFloat, offset: f64) {
    let drift = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform.translation")));
    let delta = unsafe { NSValue::valueWithSize(NSSize::new(dx, dy)) };
    unsafe {
        drift.setByValue(Some(&delta));
    }
    drift.setDuration(8.0);
    drift.setAutoreverses(true);
    drift.setRepeatCount(f32::INFINITY);
    drift.setTimeOffset(offset);
    let timing = CAMediaTimingFunction::functionWithControlPoints(0.65, 0.0, 0.35, 1.0);
    drift.setTimingFunction(Some(&timing));
    glow.addAnimation_forKey(&drift, Some(ns_string!("drift")));
}

// 毛玻璃遮罩：內切於視窗的橢圓形徑向漸變，從中心 18% 按餘弦緩入緩出漸隱至四邊中點剛好透明。
fn launch_splash_mask_image(size: NSSize) -> Retained<NSImage> {
    let handler = RcBlock::new(|rect: NSRect| -> Bool {
        let ok = catch_unwind(AssertUnwindSafe(|| {
            objc2::exception::catch(AssertUnwindSafe(|| {
                let mut locations = [0.0 as CGFloat; LAUNCH_SPLASH_FADE_STOPS];
                let mut color_list = Vec::with_capacity(LAUNCH_SPLASH_FADE_STOPS);
                for (index, slot) in locations.iter_mut().enumerate() {
                    let loc = fade_location(index);
                    *slot = loc;
                    color_list.push(NSColor::colorWithWhite_alpha(1.0, fade_alpha(loc)));
                }
                let colors = NSArray::from_retained_slice(&color_list);
                let color_space = NSColorSpace::genericRGBColorSpace();
                if let Some(gradient) = unsafe {
                    NSGradient::initWithColors_atLocations_colorSpace(
                        NSGradient::alloc(),
                        &colors,
                        locations.as_ptr(),
                        &color_space,
                    )
                } && rect.size.width > 0.0
                    && rect.size.height > 0.0
                {
                    let squash = NSAffineTransform::transform();
                    squash.translateXBy_yBy(
                        rect.origin.x + rect.size.width / 2.0,
                        rect.origin.y + rect.size.height / 2.0,
                    );
                    squash.scaleXBy_yBy(1.0, rect.size.height / rect.size.width);
                    squash.concat();
                    gradient.drawFromCenter_radius_toCenter_radius_options(
                        NSPoint::ZERO,
                        0.0,
                        NSPoint::ZERO,
                        rect.size.width / 2.0,
                        NSGradientDrawingOptions::empty(),
                    );
                }
            }))
            .is_ok()
        }))
        .unwrap_or(false);
        Bool::new(ok)
    });
    NSImage::imageWithSize_flipped_drawingHandler(size, false, &handler)
}

fn launch_splash_mask_layer(bounds: CGRect) -> Retained<CAGradientLayer> {
    let mask = CAGradientLayer::layer();
    mask.setType(unsafe { kCAGradientLayerRadial });
    mask.setFrame(bounds);
    let mut cg_colors = Vec::with_capacity(LAUNCH_SPLASH_FADE_STOPS);
    let mut locations = Vec::with_capacity(LAUNCH_SPLASH_FADE_STOPS);
    for index in 0..LAUNCH_SPLASH_FADE_STOPS {
        let loc = fade_location(index);
        locations.push(NSNumber::new_f64(loc));
        cg_colors.push(NSColor::colorWithWhite_alpha(1.0, fade_alpha(loc)).CGColor());
    }
    let colors = cg_color_array(&cg_colors);
    let locs = NSArray::from_retained_slice(&locations);
    unsafe {
        mask.setColors(Some(&colors));
    }
    mask.setLocations(Some(&locs));
    mask.setStartPoint(CGPoint::new(0.5, 0.5));
    mask.setEndPoint(CGPoint::new(1.0, 1.0));
    mask
}

fn should_reduce_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

fn show_on_main(appearance: i32) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    catch_unwind(AssertUnwindSafe(|| {
        objc2::exception::catch(AssertUnwindSafe(|| show_splash_window(mtm, appearance)))
            .unwrap_or(false)
    }))
    .unwrap_or(false)
}

fn show_splash_window(mtm: MainThreadMarker, appearance: i32) -> bool {
    let already_open = LAUNCH_SPLASH_WINDOW.with(|slot| slot.borrow().is_some());
    if already_open {
        return false;
    }
    let Some(screen) = NSScreen::mainScreen(mtm).or_else(|| NSScreen::screens(mtm).firstObject())
    else {
        return false;
    };
    let screen_frame = screen.frame();
    let w = (screen_frame.size.width * 0.94).min(2400.0).round();
    let h = (screen_frame.size.height * 0.92).min(1500.0).round();
    if w <= 0.0 || h <= 0.0 {
        return false;
    }
    let frame = NSRect::new(
        NSPoint::new(
            screen_frame.origin.x + ((screen_frame.size.width - w) / 2.0).round(),
            screen_frame.origin.y + ((screen_frame.size.height - h) / 2.0).round(),
        ),
        NSSize::new(w, h),
    );
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            frame,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe {
        window.setReleasedWhenClosed(false);
    }
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setAnimationBehavior(NSWindowAnimationBehavior::None);
    // 不接收滑鼠事件：點擊照常落到後方的桌面與視窗上。
    window.setIgnoresMouseEvents(true);
    window.setLevel(NSStatusWindowLevel);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    if appearance >= 0 {
        let name = unsafe {
            if appearance != 0 {
                NSAppearanceNameDarkAqua
            } else {
                NSAppearanceNameAqua
            }
        };
        if let Some(target) = NSAppearance::appearanceNamed(name) {
            window.setAppearance(Some(&target));
        }
    }
    let dark = unsafe {
        let names = NSArray::from_slice(&[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]);
        window
            .effectiveAppearance()
            .bestMatchFromAppearancesWithNames(&names)
            .is_some_and(|matched| matched.isEqualToString(NSAppearanceNameDarkAqua))
    };
    window.setAlphaValue(0.0);

    let bounds = NSRect::new(NSPoint::ZERO, NSSize::new(w, h));
    let blur = NSVisualEffectView::initWithFrame(mtm.alloc(), bounds);
    blur.setMaterial(NSVisualEffectMaterial::FullScreenUI);
    blur.setBlendingMode(NSVisualEffectBlendingMode::BehindWindow);
    blur.setState(NSVisualEffectState::Active);
    let mask_image = launch_splash_mask_image(NSSize::new(w, h));
    blur.setMaskImage(Some(&mask_image));
    window.setContentView(Some(&blur));

    let art = NSView::initWithFrame(mtm.alloc(), bounds);
    art.setWantsLayer(true);
    let reduce_motion = should_reduce_motion();
    if let Some(root) = art.layer() {
        let mask_layer = launch_splash_mask_layer(bounds);
        unsafe {
            root.setMask(Some(&mask_layer));
        }
        // 光暈色值對應 Coda Blue 光源（淺色 500、深色 400，與 --uiGlow* 同源）、--uiNode6Mid、--uiNode9Mid；圖層原點在左下角。
        let m = w.max(h);
        let strength = if dark { 0.38 } else { 0.30 };
        let brand = launch_splash_glow(
            &coda_color(if dark { 0x86C5FA } else { 0x5AABF1 }, strength),
            CGRect::new(
                CGPoint::new(-0.3 * m, -0.34 * m),
                CGSize::new(0.92 * m, 0.92 * m),
            ),
        );
        let cool = launch_splash_glow(
            &coda_color(0x0197AC, strength),
            CGRect::new(
                CGPoint::new(w - 0.58 * m, h - 0.5 * m),
                CGSize::new(0.88 * m, 0.88 * m),
            ),
        );
        let deep = launch_splash_glow(
            &coda_color(0x817CC5, strength * 0.85),
            CGRect::new(
                CGPoint::new(w - 0.5 * m, -0.42 * m),
                CGSize::new(0.82 * m, 0.82 * m),
            ),
        );
        let light = launch_splash_glow(
            &coda_color(0xFFFFFF, if dark { 0.08 } else { 0.55 }),
            CGRect::new(
                CGPoint::new(w / 2.0 - 0.34 * m, h / 2.0 - 0.34 * m),
                CGSize::new(0.68 * m, 0.68 * m),
            ),
        );
        for glow in [&brand, &cool, &deep, &light] {
            root.addSublayer(glow);
        }
        if !reduce_motion {
            drift_launch_splash_glow(&brand, 0.05 * m, 0.04 * m, 0.0);
            drift_launch_splash_glow(&cool, -0.05 * m, -0.03 * m, 3.0);
            drift_launch_splash_glow(&deep, -0.04 * m, 0.05 * m, 5.5);
        }
    }
    blur.addSubview(&art);

    // 字樣放在不受遮罩的一層裡，始終清晰；字號 52–104pt、Semibold、字距 -0.045em、僅句點用品牌藍。
    let size = (w * 0.1).clamp(52.0, 104.0);
    let font = NSFont::systemFontOfSize_weight(size, unsafe { NSFontWeightSemibold });
    let text_color = if dark {
        coda_color(0xE7E9EE, 1.0)
    } else {
        coda_color(0x14171D, 1.0)
    };
    let kern = NSNumber::new_f64(-0.045 * size);
    let dot_color = coda_color(if dark { 0x86C5FA } else { 0x2F8ADC }, 1.0);
    let text = unsafe {
        let keys: [&NSString; 3] = [
            NSFontAttributeName,
            NSForegroundColorAttributeName,
            NSKernAttributeName,
        ];
        let font_obj: &AnyObject = &font;
        let color_obj: &AnyObject = &text_color;
        let kern_obj: &AnyObject = &kern;
        let attrs = NSDictionary::from_slices(&keys, &[font_obj, color_obj, kern_obj]);
        let attributed = NSMutableAttributedString::initWithString_attributes(
            NSMutableAttributedString::alloc(),
            ns_string!("Coda."),
            Some(&attrs),
        );
        attributed.addAttribute_value_range(
            NSForegroundColorAttributeName,
            &dot_color,
            NSRange {
                location: 4,
                length: 1,
            },
        );
        attributed
    };
    let text_size = text.size();
    let image_size = NSSize::new(text_size.width.ceil() + 8.0, text_size.height.ceil());
    let draw_text = RcBlock::new(move |_rect: NSRect| -> Bool {
        let ok = catch_unwind(AssertUnwindSafe(|| {
            objc2::exception::catch(AssertUnwindSafe(|| {
                text.drawAtPoint(NSPoint::new(4.0, 0.0));
            }))
            .is_ok()
        }))
        .unwrap_or(false);
        Bool::new(ok)
    });
    let image = NSImage::imageWithSize_flipped_drawingHandler(image_size, false, &draw_text);
    let label = NSView::initWithFrame(mtm.alloc(), bounds);
    label.setWantsLayer(true);
    blur.addSubview(&label);
    let wordmark = CALayer::layer();
    wordmark.setFrame(CGRect::new(
        CGPoint::new(
            ((w - image_size.width) / 2.0).round(),
            ((h - image_size.height) / 2.0).round(),
        ),
        image_size,
    ));
    let scale = image.recommendedLayerContentsScale(screen.backingScaleFactor());
    wordmark.setContentsScale(scale);
    let contents = image.layerContentsForContentsScale(scale);
    unsafe {
        wordmark.setContents(Some(&contents));
    }
    if let Some(label_layer) = label.layer() {
        label_layer.addSublayer(&wordmark);
    }

    let fade_window = window.clone();
    LAUNCH_SPLASH_WINDOW.with(|slot| {
        *slot.borrow_mut() = Some(window.clone());
    });
    window.orderFrontRegardless();
    let fade_in = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
        let context = unsafe { context.as_ref() };
        context.setDuration(if reduce_motion { 0.15 } else { 0.25 });
        let timing = CAMediaTimingFunction::functionWithControlPoints(0.16, 1.0, 0.3, 1.0);
        context.setTimingFunction(Some(&timing));
        fade_window.animator().setAlphaValue(1.0);
    });
    NSAnimationContext::runAnimationGroup(&fade_in);

    if !reduce_motion {
        let fade = CABasicAnimation::animationWithKeyPath(Some(ns_string!("opacity")));
        let zero = NSNumber::new_f64(0.0);
        let one = NSNumber::new_f64(1.0);
        unsafe {
            fade.setFromValue(Some(&zero));
            fade.setToValue(Some(&one));
        }
        let rise = CABasicAnimation::animationWithKeyPath(Some(ns_string!("transform")));
        let from_transform =
            CATransform3D::new_translation(0.0, -0.28 * size, 0.0).scale(0.96, 0.96, 1.0);
        let from_value = unsafe { NSValue::valueWithCATransform3D(from_transform) };
        let to_value = unsafe { NSValue::valueWithCATransform3D(CATransform3DIdentity) };
        unsafe {
            rise.setFromValue(Some(&from_value));
            rise.setToValue(Some(&to_value));
        }
        let enter = CAAnimationGroup::animation();
        let fade_anim: Retained<CAAnimation> = Retained::into_super(Retained::into_super(fade));
        let rise_anim: Retained<CAAnimation> = Retained::into_super(Retained::into_super(rise));
        let anims = NSArray::from_retained_slice(&[fade_anim, rise_anim]);
        enter.setAnimations(Some(&anims));
        enter.setDuration(0.45);
        enter.setBeginTime(CACurrentMediaTime() + 0.05);
        enter.setFillMode(unsafe { kCAFillModeBackwards });
        let timing = CAMediaTimingFunction::functionWithControlPoints(0.16, 1.0, 0.3, 1.0);
        enter.setTimingFunction(Some(&timing));
        wordmark.addAnimation_forKey(&enter, Some(ns_string!("enter")));
    }
    true
}

fn schedule_hide(app: &AppHandle) {
    let _ = app.run_on_main_thread(hide_on_main);
}

fn hide_on_main() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = objc2::exception::catch(AssertUnwindSafe(|| {
            let Some(window) = LAUNCH_SPLASH_WINDOW.with(|slot| slot.borrow().clone()) else {
                return;
            };
            let reduce_motion = should_reduce_motion();
            let anim_window = window.clone();
            let close_window = window;
            let changes = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
                let context = unsafe { context.as_ref() };
                context.setDuration(if reduce_motion { 0.15 } else { 0.28 });
                let timing = CAMediaTimingFunction::functionWithControlPoints(0.25, 0.1, 0.25, 1.0);
                context.setTimingFunction(Some(&timing));
                anim_window.animator().setAlphaValue(0.0);
            });
            let completion = RcBlock::new(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| {
                    let _ = objc2::exception::catch(AssertUnwindSafe(|| {
                        let target_ptr = Retained::as_ptr(&close_window);
                        let still_current = LAUNCH_SPLASH_WINDOW.with(|slot| {
                            let mut guard = slot.borrow_mut();
                            if guard
                                .as_ref()
                                .is_some_and(|w| Retained::as_ptr(w) == target_ptr)
                            {
                                guard.take();
                                true
                            } else {
                                false
                            }
                        });
                        if still_current {
                            close_window.orderOut(None);
                            close_window.close();
                        }
                    }));
                }));
            });
            NSAnimationContext::runAnimationGroup_completionHandler(&changes, Some(&completion));
        }));
    }));
}

fn close_now_on_main() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let _ = objc2::exception::catch(AssertUnwindSafe(|| {
            if let Some(window) = LAUNCH_SPLASH_WINDOW.with(|slot| slot.borrow_mut().take()) {
                window.orderOut(None);
                window.close();
            }
        }));
    }));
}

fn schedule_reveal_main(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || reveal_main_on_main(&handle));
}

fn dispatch_window_reveal(app: &AppHandle, main: &tauri::WebviewWindow) {
    let port = app.state::<Navigation>().port();
    if port == 0 {
        return;
    }
    let origin = format!("http://127.0.0.1:{port}");
    let _ = main.eval(format!(
        "(()=>{{const q=new URLSearchParams(location.search);if(location.origin!=='{origin}'||location.pathname!=='/'||q.get('desktop')!=='1')return;window.dispatchEvent(new CustomEvent('coda:window-reveal'));}})();"
    ));
}

// 啟動字標開始淡出後即原地交叉亮出主視窗（停用 macOS 預設開窗縮放、僅原地淡入 0.16 秒），並於亮窗後派發 coda:window-reveal 銜接快速馬賽克模糊漸清晰揭幕；
// 視窗已可見（如字標期間點擊 Dock 圖標）時僅置前並同樣通知頁面放行。減弱動效時僅淡入 0.15 秒。
fn reveal_main_on_main(app: &AppHandle) {
    if !app
        .state::<Splash>()
        .state
        .lock()
        .unwrap()
        .revealing_allowed
    {
        return;
    }
    let Some(main) = app.get_webview_window("main") else {
        return;
    };
    let _ = main.with_webview(|view| {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let _ = objc2::exception::catch(AssertUnwindSafe(|| {
                let Some(mtm) = MainThreadMarker::new() else {
                    return;
                };
                let ns_window_ptr = view.ns_window() as *mut NSWindow;
                if ns_window_ptr.is_null() {
                    return;
                }
                let ns_window = unsafe { &*ns_window_ptr };
                let ns_app = NSApp(mtm);
                if NSProcessInfo::processInfo()
                    .operatingSystemVersion()
                    .majorVersion
                    >= 14
                {
                    ns_app.activate();
                } else {
                    #[allow(deprecated)]
                    ns_app.activateIgnoringOtherApps(true);
                }
                if ns_window.isMiniaturized() {
                    ns_window.deminiaturize(None);
                }
                if ns_window.isVisible() {
                    ns_window.makeKeyAndOrderFront(None);
                    return;
                }
                let reduce_motion = should_reduce_motion();
                let previous_behavior = ns_window.animationBehavior();
                ns_window.setAnimationBehavior(NSWindowAnimationBehavior::None);
                ns_window.setAlphaValue(0.0);
                ns_window.makeKeyAndOrderFront(None);
                let fade_window = ns_window.retain();
                let restore_window = ns_window.retain();
                let changes = RcBlock::new(move |context: NonNull<NSAnimationContext>| {
                    let context = unsafe { context.as_ref() };
                    context.setDuration(if reduce_motion { 0.15 } else { 0.16 });
                    let timing =
                        CAMediaTimingFunction::functionWithControlPoints(0.16, 1.0, 0.3, 1.0);
                    context.setTimingFunction(Some(&timing));
                    fade_window.animator().setAlphaValue(1.0);
                });
                let completion = RcBlock::new(move || {
                    let _ = catch_unwind(AssertUnwindSafe(|| {
                        let _ = objc2::exception::catch(AssertUnwindSafe(|| {
                            restore_window.setAnimationBehavior(previous_behavior);
                        }));
                    }));
                });
                NSAnimationContext::runAnimationGroup_completionHandler(
                    &changes,
                    Some(&completion),
                );
            }));
        }));
    });
    dispatch_window_reveal(app, &main);
}
