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

// 启动字标（每次启动应用都显示）：屏幕正中一块无边框窗口，毛玻璃透出后面模糊的桌面与窗口，
// 四周由径向遮罩缓缓渐隐到透明，四角与边缘外透出原样的桌面与窗口。块内叠三团品牌色、青色与紫色的光晕
//（与引导窗用同一组 token 色值），正中「Coda.」字样，只有句点用品牌红。
// 字标只是一层画面：不接鼠标事件，点击照常落到后面的桌面与窗口上，由宿主在页面就绪后调用
// hideMacLaunchSplash 淡出（宿主在字标期间不显示主窗口，提前消掉只会露出空桌面）。减弱动效时只做淡入淡出。
static NSWindow *launchSplashWindow = nil;

// 渐隐曲线：从中心到 launchSplashSolidStop 保持不透明，之后按余弦缓入缓出一路降到边缘的 0。
// 起止两端斜率都是 0，看不出渐隐从哪里开始、在哪里结束；用多个节点分段近似，毛玻璃与光晕两层遮罩共用。
static const CGFloat launchSplashSolidStop = 0.18;
enum { launchSplashFadeSteps = 16, launchSplashFadeStops = launchSplashFadeSteps + 2 };

// 第 0 个节点在中心，第 1 个在 solidStop，其余在 solidStop 到 1 之间均分。
static CGFloat launchSplashFadeLocation(NSUInteger index) {
  return index == 0 ? 0 : launchSplashSolidStop + (1 - launchSplashSolidStop) * (CGFloat)(index - 1) / launchSplashFadeSteps;
}

static CGFloat launchSplashFadeAlpha(CGFloat location) {
  if (location <= launchSplashSolidStop) return 1;
  CGFloat progress = MIN((location - launchSplashSolidStop) / (1 - launchSplashSolidStop), 1);
  return 0.5 * (1 + cos(M_PI * progress));
}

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

// 毛玻璃用图片遮罩渐隐；光晕层用同一形状的径向渐变图层作遮罩，两者边缘一致：都是内切于这块的椭圆，
// 到四条边的中点刚好透明，椭圆外（四角）不画，同样透明。
// 不用 drawInRect:relativeCenterPosition:，它画的是包住整个矩形的外接圆，边的中点还没透明完，会留下直边。
static NSImage *launchSplashMaskImage(NSSize size) {
  return [NSImage imageWithSize:size flipped:NO drawingHandler:^BOOL(NSRect rect) {
    CGFloat locations[launchSplashFadeStops];
    NSMutableArray<NSColor *> *colors = [NSMutableArray arrayWithCapacity:launchSplashFadeStops];
    for (NSUInteger index = 0; index < launchSplashFadeStops; index++) {
      locations[index] = launchSplashFadeLocation(index);
      [colors addObject:[NSColor colorWithWhite:1 alpha:launchSplashFadeAlpha(locations[index])]];
    }
    NSGradient *gradient = [[NSGradient alloc] initWithColors:colors atLocations:locations colorSpace:[NSColorSpace genericRGBColorSpace]];
    // 以中心为原点把纵向压到 h/w，半径 w/2 的圆就成了半轴 w/2、h/2 的内切椭圆。
    NSAffineTransform *squash = [NSAffineTransform transform];
    [squash translateXBy:NSMidX(rect) yBy:NSMidY(rect)];
    [squash scaleXBy:1 yBy:NSHeight(rect) / NSWidth(rect)];
    [squash concat];
    [gradient drawFromCenter:NSZeroPoint radius:0 toCenter:NSZeroPoint radius:NSWidth(rect) / 2 options:0];
    return YES;
  }];
}

static CAGradientLayer *launchSplashMaskLayer(CGRect bounds) {
  CAGradientLayer *mask = [CAGradientLayer layer];
  mask.type = kCAGradientLayerRadial;
  mask.frame = bounds;
  NSMutableArray *colors = [NSMutableArray arrayWithCapacity:launchSplashFadeStops];
  NSMutableArray<NSNumber *> *locations = [NSMutableArray arrayWithCapacity:launchSplashFadeStops];
  for (NSUInteger index = 0; index < launchSplashFadeStops; index++) {
    CGFloat location = launchSplashFadeLocation(index);
    [locations addObject:@(location)];
    [colors addObject:(__bridge id)[NSColor colorWithWhite:1 alpha:launchSplashFadeAlpha(location)].CGColor];
  }
  mask.colors = colors;
  mask.locations = locations;
  mask.startPoint = CGPointMake(0.5, 0.5);
  mask.endPoint = CGPointMake(1, 1);
  return mask;
}

void hideMacLaunchSplash(void) {
  dispatch_async(dispatch_get_main_queue(), ^{
    NSWindow *window = launchSplashWindow;
    if (!window) return;
    launchSplashWindow = nil;
    BOOL reduceMotion = [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = reduceMotion ? 0.15 : 0.3;
      context.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.3 :0 :1 :1];
      window.animator.alphaValue = 0;
    } completionHandler:^{
      [window orderOut:nil];
      [window close];
    }];
  });
}

// 启动字标淡完后亮出主窗口：从透明淡入并从略低处浮到原位，只移动不改尺寸，网页不重排。
// 窗口已经可见（如字标期间点了 Dock 图标）时只置前，不再从透明重来。减弱动效时只淡入。
void revealMacWindow(void *windowPtr) {
  if (!windowPtr) return;
  NSWindow *window = (__bridge NSWindow *)windowPtr;
  dispatch_async(dispatch_get_main_queue(), ^{
    if (@available(macOS 14.0, *)) [NSApp activate];
    else [NSApp activateIgnoringOtherApps:YES];
    if (window.isMiniaturized) [window deminiaturize:nil];
    if (window.isVisible) {
      [window makeKeyAndOrderFront:nil];
      return;
    }
    BOOL reduceMotion = [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];
    NSRect target = window.frame;
    window.alphaValue = 0;
    if (!reduceMotion) [window setFrame:NSOffsetRect(target, 0, -14) display:NO];
    [window makeKeyAndOrderFront:nil];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = reduceMotion ? 0.15 : 0.35;
      context.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.16 :1 :0.3 :1];
      window.animator.alphaValue = 1;
      if (!reduceMotion) [window.animator setFrame:target display:YES];
    }];
  });
}

// appearance：1 深色、0 浅色、-1 跟随系统（与应用设置里的主题一致）。
void showMacLaunchSplash(int appearance) {
  dispatch_async(dispatch_get_main_queue(), ^{
    if (launchSplashWindow) return;
    NSScreen *screen = [NSScreen mainScreen] ?: [NSScreen screens].firstObject;
    if (!screen) return;
    // 正中一大块，随屏幕大小伸缩并留上限；内切椭圆渐隐到四条边的中点，四角与边缘外的桌面不受遮挡。
    NSRect screenFrame = screen.frame;
    CGFloat w = round(MIN(NSWidth(screenFrame) * 0.94, 2400));
    CGFloat h = round(MIN(NSHeight(screenFrame) * 0.92, 1500));
    NSRect frame = NSMakeRect(
      NSMinX(screenFrame) + round((NSWidth(screenFrame) - w) / 2),
      NSMinY(screenFrame) + round((NSHeight(screenFrame) - h) / 2),
      w, h);
    NSWindow *window = [[NSWindow alloc] initWithContentRect:frame styleMask:NSWindowStyleMaskBorderless backing:NSBackingStoreBuffered defer:NO];
    window.releasedWhenClosed = NO;
    window.opaque = NO;
    window.backgroundColor = [NSColor clearColor];
    window.hasShadow = NO;
    // 不接鼠标事件：这块几乎铺满屏幕，连几乎透明的渐隐区也会挡住点击，这里让点击照常落到后面。
    window.ignoresMouseEvents = YES;
    window.level = NSStatusWindowLevel;
    window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary
      | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;
    if (appearance >= 0) window.appearance = [NSAppearance appearanceNamed:appearance ? NSAppearanceNameDarkAqua : NSAppearanceNameAqua];
    BOOL dark = [[window.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] isEqualToString:NSAppearanceNameDarkAqua];
    window.alphaValue = 0;

    NSRect bounds = NSMakeRect(0, 0, w, h);
    NSVisualEffectView *blur = [[NSVisualEffectView alloc] initWithFrame:bounds];
    blur.material = NSVisualEffectMaterialFullScreenUI;
    blur.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    blur.state = NSVisualEffectStateActive;
    blur.maskImage = launchSplashMaskImage(NSMakeSize(w, h));
    window.contentView = blur;

    NSView *art = [[NSView alloc] initWithFrame:bounds];
    art.wantsLayer = YES;
    art.layer.mask = launchSplashMaskLayer(bounds);
    [blur addSubview:art];
    CALayer *root = art.layer;
    BOOL reduceMotion = [[NSWorkspace sharedWorkspace] accessibilityDisplayShouldReduceMotion];

    // 光晕色值对应 --uiBrand、--uiNode6Mid、--uiNode9Mid；图层原点在左下角。
    CGFloat m = MAX(w, h);
    CGFloat strength = dark ? 0.38 : 0.3;
    CALayer *warm = launchSplashGlow(codaColor(0xFF3D24, strength), CGRectMake(-0.3 * m, -0.34 * m, 0.92 * m, 0.92 * m));
    CALayer *cool = launchSplashGlow(codaColor(0x0197AC, strength), CGRectMake(w - 0.58 * m, h - 0.5 * m, 0.88 * m, 0.88 * m));
    CALayer *deep = launchSplashGlow(codaColor(0x817CC5, strength * 0.85), CGRectMake(w - 0.5 * m, -0.42 * m, 0.82 * m, 0.82 * m));
    CALayer *light = launchSplashGlow(codaColor(0xFFFFFF, dark ? 0.08 : 0.55), CGRectMake(w / 2 - 0.34 * m, h / 2 - 0.34 * m, 0.68 * m, 0.68 * m));
    for (CALayer *glow in @[warm, cool, deep, light]) [root addSublayer:glow];
    if (!reduceMotion) {
      driftLaunchSplashGlow(warm, 0.05 * m, 0.04 * m, 0);
      driftLaunchSplashGlow(cool, -0.05 * m, -0.03 * m, 3);
      driftLaunchSplashGlow(deep, -0.04 * m, 0.05 * m, 5.5);
    }

    // 字样画成图片放进图层，字号随这块的宽度在 52–104pt 之间；字距、字重与引导窗标题一致。
    // 它放在不受遮罩的一层里，始终清晰。
    CGFloat size = MIN(MAX(w * 0.1, 52), 104);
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
    NSView *label = [[NSView alloc] initWithFrame:bounds];
    label.wantsLayer = YES;
    [blur addSubview:label];
    CALayer *wordmark = [CALayer layer];
    wordmark.frame = CGRectMake(round((w - imageSize.width) / 2), round((h - imageSize.height) / 2), imageSize.width, imageSize.height);
    wordmark.contentsScale = [image recommendedLayerContentsScale:screen.backingScaleFactor];
    wordmark.contents = [image layerContentsForContentsScale:wordmark.contentsScale];
    [label.layer addSublayer:wordmark];

    launchSplashWindow = window;
    [window orderFrontRegardless];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
      context.duration = reduceMotion ? 0.15 : 0.25;
      context.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.16 :1 :0.3 :1];
      window.animator.alphaValue = 1;
    }];
    if (reduceMotion) return;
    // 字样随毛玻璃一起从下方浮起（OutExpo），只动透明度与变换；整段在 0.5 秒的最短停留内走完。
    CABasicAnimation *fade = [CABasicAnimation animationWithKeyPath:@"opacity"];
    fade.fromValue = @0;
    fade.toValue = @1;
    CABasicAnimation *rise = [CABasicAnimation animationWithKeyPath:@"transform"];
    rise.fromValue = [NSValue valueWithCATransform3D:CATransform3DScale(CATransform3DMakeTranslation(0, -0.28 * size, 0), 0.96, 0.96, 1)];
    rise.toValue = [NSValue valueWithCATransform3D:CATransform3DIdentity];
    CAAnimationGroup *enter = [CAAnimationGroup animation];
    enter.animations = @[fade, rise];
    enter.duration = 0.45;
    enter.beginTime = CACurrentMediaTime() + 0.05;
    enter.fillMode = kCAFillModeBackwards;
    enter.timingFunction = [CAMediaTimingFunction functionWithControlPoints:0.16 :1 :0.3 :1];
    [wordmark addAnimation:enter forKey:@"enter"];
  });
}
