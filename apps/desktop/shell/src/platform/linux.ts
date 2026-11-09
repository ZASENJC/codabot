import { dlopen, FFIType } from "bun:ffi";
import type { BrowserWindow } from "electrobun/main";

export function configureLinuxMainWindow(mainWindow: BrowserWindow, minWidth: number, minHeight: number) {
  const ptr = mainWindow.ptr;
  if (!ptr) return;
  try {
    const gtk = dlopen("libgtk-3.so.0", {
      gtk_widget_set_size_request: { args: [FFIType.ptr, FFIType.i32, FFIType.i32], returns: FFIType.void },
    });
    gtk.symbols.gtk_widget_set_size_request(ptr, minWidth, minHeight);
  } catch {
    // 非 GTK 渲染回退到通用 resize 钳制。
  }
}
