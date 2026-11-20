#import <Cocoa/Cocoa.h>
#import <QuartzCore/QuartzCore.h>
#import <objc/runtime.h>
#include <dlfcn.h>

static NSEvent *lastMouseDownEvent = nil;
static id mouseDownMonitor = nil;
static __weak NSWindow *trackedWindow = nil;
static __weak NSWindow *trackedOverlayWindow = nil;
static void (*originalSetFrameOrigin)(id, SEL, NSPoint) = NULL;
static void (*stopWindowMoveFn)(void) = NULL;
static BOOL isSwizzled = NO;

static void codaSetFrameOrigin(id self, SEL cmd, NSPoint newOrigin) {
  NSEvent *current = [NSApp currentEvent];
  if (
    (self == trackedWindow || self == trackedOverlayWindow) &&
    lastMouseDownEvent &&
    [lastMouseDownEvent window] == self &&
    current &&
    (current.type == NSEventTypeLeftMouseDragged || current.type == NSEventTypeMouseMoved)
  ) {
    if (!stopWindowMoveFn) {
      stopWindowMoveFn = (void (*)(void))dlsym(RTLD_DEFAULT, "stopWindowMove");
    }
    if (stopWindowMoveFn) {
      stopWindowMoveFn();
    }
    if (current.type == NSEventTypeLeftMouseDragged) {
      NSEvent *downEvent = lastMouseDownEvent;
      lastMouseDownEvent = nil;
      NSWindow *window = (NSWindow *)self;
      dispatch_async(dispatch_get_main_queue(), ^{
        [window performWindowDragWithEvent:downEvent];
      });
    } else {
      lastMouseDownEvent = nil;
    }
    return;
  }
  if (originalSetFrameOrigin) {
    originalSetFrameOrigin(self, cmd, newOrigin);
  }
}

static void attachWindowsMenu(void) {
  NSMenu *mainMenu = [NSApp mainMenu];
  if (!mainMenu) return;
  for (NSMenuItem *topItem in [mainMenu itemArray]) {
    NSMenu *submenu = [topItem submenu];
    if (!submenu) continue;
    for (NSMenuItem *subItem in [submenu itemArray]) {
      if ([subItem action] == @selector(performZoom:) || [subItem action] == @selector(performMiniaturize:)) {
        [submenu setAutoenablesItems:YES];
        if ([NSApp windowsMenu] != submenu) {
          [NSApp setWindowsMenu:submenu];
        }
        return;
      }
    }
  }
}

void configureMacWindow(void *windowPtr, double minWidth, double minHeight) {
  if (!windowPtr) return;
  NSWindow *window = (__bridge NSWindow *)windowPtr;
  dispatch_async(dispatch_get_main_queue(), ^{
    trackedWindow = window;
    NSSize minContentSize = NSMakeSize(minWidth, minHeight);
    [window setContentMinSize:minContentSize];
    NSRect minFrame = [window frameRectForContentRect:NSMakeRect(0, 0, minWidth, minHeight)];
    [window setMinSize:minFrame.size];

    NSRect currentContent = [window contentRectForFrameRect:[window frame]];
    if (currentContent.size.width < minWidth || currentContent.size.height < minHeight) {
      NSSize clampedSize = NSMakeSize(
        MAX(currentContent.size.width, minWidth),
        MAX(currentContent.size.height, minHeight)
      );
      [window setContentSize:clampedSize];
    }

    NSWindowCollectionBehavior behavior = [window collectionBehavior];
    behavior &= ~(NSWindowCollectionBehaviorFullScreenNone | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorFullScreenDisallowsTiling);
    behavior |= (NSWindowCollectionBehaviorFullScreenPrimary | NSWindowCollectionBehaviorManaged | NSWindowCollectionBehaviorFullScreenAllowsTiling);
    [window setCollectionBehavior:behavior];

    if (!mouseDownMonitor) {
      mouseDownMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown
                                                               handler:^NSEvent *(NSEvent *event) {
        if ([event window] == trackedWindow || [event window] == trackedOverlayWindow) {
          lastMouseDownEvent = event;
        }
        return event;
      }];
    }

    if (!isSwizzled) {
      Class cls = [window class];
      Method superMethod = class_getInstanceMethod([NSWindow class], @selector(setFrameOrigin:));
      if (superMethod) {
        originalSetFrameOrigin = (void (*)(id, SEL, NSPoint))method_getImplementation(superMethod);
        if (!class_addMethod(cls, @selector(setFrameOrigin:), (IMP)codaSetFrameOrigin, method_getTypeEncoding(superMethod))) {
          Method ownMethod = class_getInstanceMethod(cls, @selector(setFrameOrigin:));
          if (ownMethod) {
            originalSetFrameOrigin = (void (*)(id, SEL, NSPoint))method_getImplementation(ownMethod);
            method_setImplementation(ownMethod, (IMP)codaSetFrameOrigin);
          }
        }
        isSwizzled = YES;
      }
    }

    attachWindowsMenu();
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(100 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
      attachWindowsMenu();
    });
  });
}

void performMacTitlebarDoubleClick(void *windowPtr) {
  if (!windowPtr) return;
  NSWindow *window = (__bridge NSWindow *)windowPtr;
  dispatch_async(dispatch_get_main_queue(), ^{
    NSString *action = [[NSUserDefaults standardUserDefaults] stringForKey:@"AppleActionOnDoubleClick"];
    if ([action isEqualToString:@"Minimize"]) {
      [window performMiniaturize:nil];
    } else if ([action isEqualToString:@"None"]) {
      return;
    } else {
      [window performZoom:nil];
    }
  });
}

static void applyClearWebViewBackground(NSView *view) {
  if (!view) return;
  @try {
    [view setWantsLayer:YES];
    if (view.layer) {
      view.layer.backgroundColor = [[NSColor clearColor] CGColor];
    }
    if ([view respondsToSelector:NSSelectorFromString(@"_setDrawsBackground:")] ||
        [view respondsToSelector:NSSelectorFromString(@"setDrawsBackground:")]) {
      [view setValue:@NO forKey:@"drawsBackground"];
    }
  } @catch (NSException *exception) {
  }
  for (NSView *subview in [view subviews]) {
    applyClearWebViewBackground(subview);
  }
}

void configureMacOverlayWindow(void *windowPtr) {
  if (!windowPtr) return;
  NSWindow *window = (__bridge NSWindow *)windowPtr;
  dispatch_async(dispatch_get_main_queue(), ^{
    trackedOverlayWindow = window;
    [window setOpaque:NO];
    [window setBackgroundColor:[NSColor clearColor]];
    [window setHasShadow:NO];
    [window setTitleVisibility:NSWindowTitleHidden];
    [window setTitlebarAppearsTransparent:YES];
    [[window standardWindowButton:NSWindowCloseButton] setHidden:YES];
    [[window standardWindowButton:NSWindowMiniaturizeButton] setHidden:YES];
    [[window standardWindowButton:NSWindowZoomButton] setHidden:YES];
    [window setLevel:NSFloatingWindowLevel];
    NSWindowCollectionBehavior behavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorStationary;
    [window setCollectionBehavior:behavior];
    if ([window contentView]) {
      applyClearWebViewBackground([window contentView]);
    }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(120 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
      [[window standardWindowButton:NSWindowCloseButton] setHidden:YES];
      [[window standardWindowButton:NSWindowMiniaturizeButton] setHidden:YES];
      [[window standardWindowButton:NSWindowZoomButton] setHidden:YES];
      if ([window contentView]) {
        applyClearWebViewBackground([window contentView]);
      }
    });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(400 * NSEC_PER_MSEC)), dispatch_get_main_queue(), ^{
      if ([window contentView]) {
        applyClearWebViewBackground([window contentView]);
      }
    });
  });
}

// 首次启动的屏幕级启动字标（设置引导第一屏）：无边框窗口铺满主屏，毛玻璃透出后面的桌面与窗口，
// 叠三团品牌色、青色与紫色的径向光晕（与引导窗用同一组 token 色值），正中「Coda.」字样，只有句点用品牌红。
// 页面就绪后由宿主调用 hideMacLaunchSplash 淡出；点击启动窗也会提前淡出。减弱动效时只做淡入淡出。
static NSWindow *launchSplashWindow = nil;
static id launchSplashClickMonitor = nil;

static NSColor *codaColor(unsigned int hex, CGFloat alpha) {
  return [NSColor colorWithSRGBRed:((hex >> 16) & 0xFF) / 255.0 green:((hex >> 8) & 0xFF) / 255.0 blue:(hex & 0xFF) / 255.0 alpha:alpha];
}

static CAGradientLayer *launchSplashGlow(NSColor *color, CGRect frame) {
  CAGradientLayer *glow = [CAGradientLayer layer];
  glow.type = kCAGradientLayerRadial;
  glow.frame = frame;
  glow.colors = @[(__bridge id)color.CGColor, (__bridge id)[color colorWithAlphaComponent:0].CGColor];
  glow.startPoint = CGPointMake(0.5, 0.5);
  glow.endPoint = CGPointMake(1, 1);
  return glow;
}

static void driftLaunchSplashGlow(CALayer *glow, CGFloat dx, CGFloat dy, CFTimeInterval offset) {
  CABasicAnimation *drift = [CABasicAnimation animationWithKeyPath:@"transform.translation"];
  drift.byValue = [NSValue valueWithSize:NSMakeSize(dx, dy)];
  drift.duration = 8;
  drift.autoreverses = YES;
  drift.repeatCount = HUGE_VALF;
  drift.timeOffset = offset;
  drift.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.65 :0 :0.35 :1];
  [glow addAnimation:drift forKey:@"drift"];
}

void hideMacLaunchSplash(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = launchSplashWindow;
    if (!window) return;
    launchSplashWindow = nil;
    if (launchSplashClickMonitor) {
      [NSEvent removeMonitor:launchSplashClickMonitor];
      launchSplashClickMonitor = nil;
    }
    BOOL reduceMotion = [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = reduceMotion ? 0.15 : 0.45;
      context.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.3 :0 :1 :1];
      window.animator.alphaValue = 0;
    } completionHandler:^{
      [window orderOut:nil];
      [window close];
    }];
  });
}

// appearance：1 深色、0 浅色、-1 跟随系统（与应用设置里的主题一致）。
void showMacLaunchSplash(int appearance) {
  dispatch_async(dispatch_get_main_queue(), ^{
    if (launchSplashWindow) return;
    NSScreen *screen = [NSScreen screens].firstObject ?: [NSScreen mainScreen];
    if (!screen) return;
    NSRect frame = screen.frame;
    NSWindow *window = [[NSWindow alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    window.releasedWhenClosed = NO;
    window.opaque = NO;
    window.backgroundColor = [NSColor clearColor];
    window.hasShadow = NO;
    window.level = NSStatusWindowLevel;
    window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary
      | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;
    if (appearance >= 0) window.appearance = [NSAppearance appearanceNamed:appearance ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    BOOL dark = [[window.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] isEqualToString:NSAppearanceNameDarkAqua];
    window.alphaValue = 0;

    NSVisualEffectView *blur = [[NSVisualEffectView alloc] initWithFrame:NSMakeRect(0, 0, NSWidth(frame), NSHeight(frame))];
    blur.material = NSVisualEffectMaterialFullScreenUI;
    blur.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    blur.state = NSVisualEffectStateActive;
    blur.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    window.contentView = blur;

    NSView *art = [[NSView alloc] initWithFrame:blur.bounds];
    art.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    art.wantsLayer = YES;
    [blur addSubview:art];
    CALayer *root = art.layer;
    BOOL reduceMotion = [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];

    // 光晕色值对应 --uiBrand、--uiNode6Mid、--uiNode9Mid；图层原点在左下角。
    CGFloat w = NSWidth(frame), h = NSHeight(frame), m = MAX(w, h);
    CGFloat strength = dark ? 0.34 : 0.28;
    CALayer *warm = launchSplashGlow(codaColor(0xFF3D24, strength), CGRectMake(-0.42 * m, -0.55 * m, 1.05 * m, 1.05 * m));
    CALayer *cool = launchSplashGlow(codaColor(0x0197AC, strength), CGRectMake(w - 0.6 * m, h - 0.5 * m, m, m));
    CALayer *deep = launchSplashGlow(codaColor(0x817CC5, strength * 0.85), CGRectMake(w - 0.5 * m, -0.62 * m, 0.95 * m, 0.95 * m));
    CALayer *light = launchSplashGlow(codaColor(0xFFFFFF, dark ? 0.07 : 0.5), CGRectMake(w / 2 - 0.36 * m, h / 2 - 0.36 * m, 0.72 * m, 0.72 * m));
    for (CALayer *glow in @[warm, cool, deep, light]) [root addSublayer:glow];
    if (!reduceMotion) {
      driftLaunchSplashGlow(warm, 0.05 * m, 0.04 * m, 0);
      driftLaunchSplashGlow(cool, -0.05 * m, -0.03 * m, 3);
      driftLaunchSplashGlow(deep, -0.04 * m, 0.05 * m, 5.5);
    }

    // 字样画成图片放进图层，字号随屏宽在 64–120pt 之间；字距、字重与引导窗标题一致。
    CGFloat size = MIN(MAX(w * 0.055, 64), 120);
    NSFont *font = [NSFont systemFontOfSize:size weight:NSFontWeightSemibold];
    NSMutableAttributedString *text = [[NSMutableAttributedString alloc] initWithString:@"Coda." attributes:@{
      NSFontAttributeName: font,
      NSForegroundColorAttributeName: dark ? codaColor(0xF4F4F5, 1) : codaColor(0x18181B, 1),
      NSKernAttributeName: @(-0.045 * size),
    }];
    [text addAttribute:NSForegroundColorAttributeName value:codaColor(0xFF3D24, 1) range:NSMakeRange(4, 1)];
    NSSize textSize = [text size];
    NSSize imageSize = NSMakeSize(ceil(textSize.width) + 8, ceil(textSize.height));
    NSImage *image = [NSImage imageWithSize:imageSize flipped:NO drawingHandler:^BOOL(NSRect rect) {
      [text drawAtPoint:NSMakePoint(4, 0)];
      return YES;
    }];
    CALayer *wordmark = [CALayer layer];
    wordmark.frame = CGRectMake(round((w - imageSize.width) / 2), round((h - imageSize.height) / 2), imageSize.width, imageSize.height);
    wordmark.contentsScale = [image recommendedLayerContentsScale:screen.backingScaleFactor];
    wordmark.contents = [image layerContentsForContentsScale:wordmark.contentsScale];
    [root addSublayer:wordmark];

    launchSplashWindow = window;
    launchSplashClickMonitor = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskLeftMouseDown handler:^NSEvent *(NSEvent *event) {
      if (event.window != launchSplashWindow) return event;
      hideMacLaunchSplash();
      return nil;
    }];
    [window orderFrontRegardless];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = reduceMotion ? 0.2 : 0.6;
      context.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.16 :1 :0.3 :1];
      window.animator.alphaValue = 1;
    }];
    if (reduceMotion) return;
    // 字样在毛玻璃起来后从下方浮起（OutExpo），只动透明度与变换。
    CABasicAnimation *fade = [CABasicAnimation animationWithKeyPath:@"opacity"];
    fade.fromValue = @0;
    fade.toValue = @1;
    CABasicAnimation *rise = [CABasicAnimation animationWithKeyPath:@"transform"];
    rise.fromValue = [NSValue valueWithCATransform3D:CATransform3DScale(CATransform3DMakeTranslation(0, -0.28 * size, 0), 0.96, 0.96, 1)];
    rise.toValue = [NSValue valueWithCATransform3D:CATransform3DIdentity];
    CAAnimationGroup *enter = [CAAnimationGroup animation];
    enter.animations = @[fade, rise];
    enter.duration = 0.9;
    enter.beginTime = CACurrentMediaTime() + 0.35;
    enter.fillMode = kCAFillModeBackwards;
    enter.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.16 :1 :0.3 :1];
    [wordmark addAnimation:enter forKey:@"enter"];
  });
}
