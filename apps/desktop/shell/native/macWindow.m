#import <Cocoa/Cocoa.h>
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
