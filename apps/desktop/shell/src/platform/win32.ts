import { dlopen, FFIType, ptr, toArrayBuffer } from "bun:ffi";
import type { BrowserWindow } from "electrobun/main";

export function configureWin32MainWindow(mainWindow: BrowserWindow, minWidth: number, minHeight: number) {
  const hwnd = mainWindow.ptr;
  if (!hwnd) return;
  try {
    const user32 = dlopen("user32.dll", {
      GetDpiForWindow: { args: [FFIType.ptr], returns: FFIType.u32 },
      GetWindowLongW: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.i32 },
      AdjustWindowRectExForDpi: { args: [FFIType.ptr, FFIType.u32, FFIType.i32, FFIType.u32, FFIType.u32], returns: FFIType.i32 },
      GetWindowLongPtrW: { args: [FFIType.ptr, FFIType.i32], returns: FFIType.u64 },
      SetWindowLongPtrW: { args: [FFIType.ptr, FFIType.i32, FFIType.ptr], returns: FFIType.u64 },
    });
    const kernel32 = dlopen("kernel32.dll", {
      VirtualAlloc: { args: [FFIType.ptr, FFIType.u64, FFIType.u32, FFIType.u32], returns: FFIType.ptr },
    });
    const origWndProc = BigInt(user32.symbols.GetWindowLongPtrW(hwnd, -4));
    if (!origWndProc) return;
    // memCommit | memReserve = 0x3000, pageExecuteReadWrite = 0x40
    const stubPtr = kernel32.symbols.VirtualAlloc(null, 64n, 0x3000, 0x40);
    if (!stubPtr) return;
    const code = new Uint8Array(toArrayBuffer(stubPtr, 0, 64));
    const view = new DataView(code.buffer, code.byteOffset, code.byteLength);
    let offset = 0;
    // cmp edx, 0x24 (WM_GETMINMAXINFO); je handle_minmax (+12)
    code.set([0x83, 0xfa, 0x24, 0x74, 0x0c], offset); offset += 5;
    // mov rax, origWndProc; jmp rax
    code.set([0x48, 0xb8], offset); offset += 2;
    view.setBigUint64(offset, origWndProc, true); offset += 8;
    code.set([0xff, 0xe0], offset); offset += 2;
    // handle_minmax: sub rsp, 40; mov [rsp+32], r9
    code.set([0x48, 0x83, 0xec, 0x28, 0x4c, 0x89, 0x4c, 0x24, 0x20], offset); offset += 9;
    // mov rax, origWndProc; call rax
    code.set([0x48, 0xb8], offset); offset += 2;
    view.setBigUint64(offset, origWndProc, true); offset += 8;
    code.set([0xff, 0xd0], offset); offset += 2;
    // mov r9, [rsp+32]; mov dword ptr [r9+24], minTrackW; mov dword ptr [r9+28], minTrackH
    code.set([0x4c, 0x8b, 0x4c, 0x24, 0x20, 0x41, 0xc7, 0x41, 0x18], offset); offset += 9;
    const minWOffset = offset;
    offset += 4;
    code.set([0x41, 0xc7, 0x41, 0x1c], offset); offset += 4;
    const minHOffset = offset;
    offset += 4;
    // add rsp, 40; ret
    code.set([0x48, 0x83, 0xc4, 0x28, 0xc3], offset);

    let lastDpi = 0;
    const updateMinTrackSize = () => {
      const dpi = user32.symbols.GetDpiForWindow(hwnd) || 96;
      if (dpi === lastDpi) return;
      lastDpi = dpi;
      const scale = dpi / 96;
      const rect = new Int32Array([0, 0, Math.round(minWidth * scale), Math.round(minHeight * scale)]);
      const style = user32.symbols.GetWindowLongW(hwnd, -16) >>> 0;
      const exStyle = user32.symbols.GetWindowLongW(hwnd, -20) >>> 0;
      user32.symbols.AdjustWindowRectExForDpi(ptr(rect), style, 0, exStyle, dpi);
      const minTrackW = Math.max(rect[2]! - rect[0]!, Math.round(minWidth * scale));
      const minTrackH = Math.max(rect[3]! - rect[1]!, Math.round(minHeight * scale));
      view.setInt32(minWOffset, minTrackW, true);
      view.setInt32(minHOffset, minTrackH, true);
    };
    updateMinTrackSize();
    user32.symbols.SetWindowLongPtrW(hwnd, -4, stubPtr);
    mainWindow.on("move", updateMinTrackSize);
    mainWindow.on("resize", updateMinTrackSize);
  } catch (error) {
    console.error("设置 Windows 窗口最小尺寸失败：", error);
  }
}
