#![allow(non_snake_case, non_upper_case_globals)]

use super::{CapturePoll, CapturedFrame, DisplayDescriptor, ScreenCapturer};
use crate::cursor::{self, CursorShape, CursorSnapshot};
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HMODULE, LPARAM, LUID, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
    D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
    ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_MORE_DATA,
    DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    DXGI_OUTDUPL_POINTER_SHAPE_INFO, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR,
    DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR, DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME,
    IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DISPLAY_DEVICE_ACTIVE, DISPLAY_DEVICEW, DeleteDC,
    DeleteObject, EnumDisplayDevicesW, EnumDisplayMonitors, GetDC, GetDIBits, GetDeviceCaps,
    GetMonitorInfoW, GetObjectW, HBITMAP, HDC, HGDIOBJ, HMONITOR, LOGPIXELSX, MONITORINFO,
    MONITORINFOEXW, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, EDD_GET_DEVICE_INTERFACE_NAME,
    GetCursorInfo, GetIconInfo, HCURSOR, HICON, ICONINFO, MONITORINFOF_PRIMARY,
};
use windows::core::{BOOL, Interface, PCWSTR};

struct DisplayTarget {
    descriptor: DisplayDescriptor,
    monitor: HMONITOR,
    adapterIndex: Option<u32>,
    outputIndex: Option<u32>,
}

fn luidToU64(luid: LUID) -> u64 {
    ((luid.HighPart as u32 as u64) << 32) | (luid.LowPart as u64)
}

fn utf16ToString(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

// 输出序号会随热拔插重排。只暴露设备接口的摘要；没有接口的虚拟输出退到本次会话的句柄。
fn monitorId(name: &str, monitor: HMONITOR) -> String {
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut device = DISPLAY_DEVICEW {
        cb: size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    let mut key = format!("{name}-{:x}", monitor.0 as usize);
    for index in 0..32 {
        if !unsafe {
            EnumDisplayDevicesW(
                PCWSTR(wide.as_ptr()),
                index,
                &mut device,
                EDD_GET_DEVICE_INTERFACE_NAME,
            )
        }
        .as_bool()
        {
            break;
        }
        if device.StateFlags.contains(DISPLAY_DEVICE_ACTIVE) && device.DeviceID[0] != 0 {
            key = utf16ToString(&device.DeviceID);
            break;
        }
    }
    let digest = Sha256::digest(key.as_bytes());
    format!(
        "win-{:032x}",
        u128::from_le_bytes(digest[..16].try_into().unwrap())
    )
}

fn formatDisplayName(rawDeviceName: &str, index: usize) -> String {
    let trimmed = rawDeviceName.trim_start_matches("\\\\.\\").trim();
    if trimmed.is_empty() {
        format!("Display {}", index + 1)
    } else {
        trimmed.to_owned()
    }
}

fn rectSize(rc: RECT) -> (u32, u32) {
    let width = (rc.right - rc.left).max(0) as u32;
    let height = (rc.bottom - rc.top).max(0) as u32;
    (width, height)
}

/// 启用 Per-Monitor DPI 感知（V2），确保高 DPI 缩放屏返回真实物理分辨率并允许 DXGI Desktop Duplication 正常开启。
pub fn initProcessDpiAwareness() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn querySystemScale() -> f64 {
    unsafe {
        let hdc = GetDC(None);
        if hdc.is_invalid() {
            return 1.0;
        }
        let dpi = GetDeviceCaps(Some(hdc), LOGPIXELSX);
        let _ = ReleaseDC(None, hdc);
        if dpi > 0 {
            ((dpi as f64 / 96.0) * 100.0).round() / 100.0
        } else {
            1.0
        }
        .clamp(0.5, 4.0)
    }
}

fn queryMonitorScale(monitor: HMONITOR, fallback: f64) -> f64 {
    if !monitor.is_invalid() {
        let mut dpiX: u32 = 0;
        let mut dpiY: u32 = 0;
        if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpiX, &mut dpiY) }.is_ok()
            && dpiX > 0
        {
            return (((dpiX as f64 / 96.0) * 100.0).round() / 100.0).clamp(0.5, 4.0);
        }
    }
    fallback.clamp(0.5, 4.0)
}

fn queryMonitorInfo(monitor: HMONITOR) -> Option<(RECT, bool, String)> {
    if monitor.is_invalid() {
        return None;
    }
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok = GetMonitorInfoW(monitor, (&mut info as *mut MONITORINFOEXW).cast::<MONITORINFO>());
        if !ok.as_bool() {
            return None;
        }
        let primary = (info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY) != 0;
        let deviceName = utf16ToString(&info.szDevice);
        Some((info.monitorInfo.rcMonitor, primary, deviceName))
    }
}

unsafe extern "system" fn enumMonitorProc(
    monitor: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    let targets = unsafe { &mut *(data.0 as *mut Vec<DisplayTarget>) };
    if let Some((rc, primary, deviceName)) = queryMonitorInfo(monitor) {
        let (width, height) = rectSize(rc);
        if width > 0 && height > 0 {
            let idx = targets.len();
            targets.push(DisplayTarget {
                descriptor: DisplayDescriptor {
                    id: monitorId(&deviceName, monitor),
                    name: formatDisplayName(&deviceName, idx),
                    width,
                    height,
                    scale: queryMonitorScale(monitor, querySystemScale()),
                    primary,
                    adapterLuid: 0,
                    outputIndex: idx as u32,
                },
                monitor,
                adapterIndex: None,
                outputIndex: None,
            });
        }
    }
    BOOL(1)
}

fn enumerateDisplayTargets() -> Vec<DisplayTarget> {
    let scale = querySystemScale();
    let mut targets = Vec::new();

    unsafe {
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut adapterIdx: u32 = 0;
            loop {
                let adapter = match factory.EnumAdapters1(adapterIdx) {
                    Ok(a) => a,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(_) => break,
                };
                if let Ok(adapterDesc) = adapter.GetDesc1() {
                    let isSoftware =
                        (adapterDesc.Flags & (DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32)) != 0;
                    if !isSoftware {
                        let adapterLuid = luidToU64(adapterDesc.AdapterLuid);
                        let mut outputIdx: u32 = 0;
                        loop {
                            let output = match adapter.EnumOutputs(outputIdx) {
                                Ok(o) => o,
                                Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                                Err(_) => break,
                            };
                            if let Ok(outputDesc) = output.GetDesc()
                                && outputDesc.AttachedToDesktop.as_bool()
                            {
                                let monInfo = queryMonitorInfo(outputDesc.Monitor);
                                // DXGI DesktopCoordinates 始终为物理像素坐标
                                let dxgiRect = outputDesc.DesktopCoordinates;
                                let (dxgiW, dxgiH) = rectSize(dxgiRect);
                                let (rect, width, height) = if dxgiW > 0 && dxgiH > 0 {
                                    (dxgiRect, dxgiW, dxgiH)
                                } else if let Some((monRc, _, _)) = monInfo {
                                    let (mw, mh) = rectSize(monRc);
                                    (monRc, mw, mh)
                                } else {
                                    (dxgiRect, 0, 0)
                                };
                                if width > 0 && height > 0 {
                                    let displayScale = queryMonitorScale(outputDesc.Monitor, scale);
                                    let primary = monInfo
                                        .as_ref()
                                        .map(|(_, isPrimary, _)| *isPrimary)
                                        .unwrap_or(rect.left == 0 && rect.top == 0);
                                    let rawName = monInfo
                                        .as_ref()
                                        .map(|(_, _, n)| n.as_str())
                                        .filter(|n| !n.is_empty())
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| utf16ToString(&outputDesc.DeviceName));
                                    let idx = targets.len();
                                    targets.push(DisplayTarget {
                                        descriptor: DisplayDescriptor {
                                            id: monitorId(&rawName, outputDesc.Monitor),
                                            name: formatDisplayName(&rawName, idx),
                                            width,
                                            height,
                                            scale: displayScale.clamp(0.5, 4.0),
                                            primary,
                                            adapterLuid,
                                            outputIndex: outputIdx,
                                        },
                                        monitor: outputDesc.Monitor,
                                        adapterIndex: Some(adapterIdx),
                                        outputIndex: Some(outputIdx),
                                    });
                                }
                            }
                            outputIdx += 1;
                        }
                    }
                }
                adapterIdx += 1;
            }
        }

        if targets.is_empty() {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(enumMonitorProc),
                LPARAM((&mut targets as *mut Vec<DisplayTarget>) as isize),
            );
        }
    }

    let mut seen = std::collections::HashSet::new();
    targets.retain(|target| seen.insert(target.descriptor.id.clone()));
    targets
}

pub fn listDisplays() -> Vec<DisplayDescriptor> {
    enumerateDisplayTargets()
        .into_iter()
        .map(|target| target.descriptor)
        .collect()
}

pub fn openCapturer(displayId: Option<&str>) -> Result<Box<dyn ScreenCapturer>, String> {
    let targets = enumerateDisplayTargets();
    let selected = match displayId {
        Some(reqId) => targets
            .into_iter()
            .find(|t| {
                if t.descriptor.id == reqId {
                    return true;
                }
                // 兼容旧查看器的当前枚举序号。重建采集时始终使用采集对象报告的稳定标识。
                match (t.adapterIndex, t.outputIndex) {
                    (Some(a), Some(o)) => reqId == format!("dxgi-{a}-{o}"),
                    _ => reqId == format!("gdi-{}", t.descriptor.outputIndex),
                }
            })
            .ok_or_else(|| format!("未找到指定的显示器：{reqId}"))?,
        None => targets
            .into_iter()
            .max_by_key(|t| t.descriptor.primary)
            .ok_or_else(|| "未检测到可用的显示器".to_owned())?,
    };

    if let (Some(adapterIdx), Some(outputIdx)) = (selected.adapterIndex, selected.outputIndex)
        && let Ok(dxgi) = DxgiCapturer::open(adapterIdx, outputIdx, &selected)
    {
        return Ok(Box::new(dxgi));
    }

    Ok(Box::new(GdiCapturer::open(selected)?))
}

// ============================================================================
// Win32 光标缓存（DXGI 回退与 GDI 路径共用）
// ============================================================================

struct Win32CursorCache {
    handle: usize,
    shape: Option<Arc<CursorShape>>,
}

impl Win32CursorCache {
    fn new() -> Self {
        Self {
            handle: 0,
            shape: None,
        }
    }

    /// 读取当前系统光标；只有句柄变化时才重新读取位图。
    fn snapshot(&mut self, originX: i32, originY: i32, width: u32, height: u32) -> CursorSnapshot {
        unsafe {
            let mut cursorInfo = CURSORINFO {
                cbSize: size_of::<CURSORINFO>() as u32,
                ..Default::default()
            };
            if GetCursorInfo(&mut cursorInfo).is_err()
                || cursorInfo.flags != CURSOR_SHOWING
                || cursorInfo.hCursor.is_invalid()
            {
                return CursorSnapshot::hidden();
            }

            let hKey = cursorInfo.hCursor.0 as usize;
            if self.handle != hKey {
                self.handle = hKey;
                self.shape = win32CursorShape(cursorInfo.hCursor).map(Arc::new);
            }

            let x = cursorInfo.ptScreenPos.x - originX;
            let y = cursorInfo.ptScreenPos.y - originY;
            let visible = i64::from(x) >= 0
                && i64::from(x) < i64::from(width)
                && i64::from(y) >= 0
                && i64::from(y) < i64::from(height)
                && self.shape.is_some();

            CursorSnapshot {
                visible,
                x,
                y,
                shape: if visible { self.shape.clone() } else { None },
            }
        }
    }
}

fn win32CursorShape(hcursor: HCURSOR) -> Option<CursorShape> {
    unsafe {
        let mut iconInfo = ICONINFO::default();
        if GetIconInfo(HICON(hcursor.0), &mut iconInfo).is_err() {
            return None;
        }
        let _iconGuard = IconInfoGuard { info: iconInfo };

        let memDc = CreateCompatibleDC(None);
        if memDc.is_invalid() {
            return None;
        }
        let _dcGuard = TempDcGuard { hdc: memDc };

        if !iconInfo.hbmColor.is_invalid() {
            let mut bm = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(iconInfo.hbmColor.0),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast::<c_void>()),
            );
            if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
                return None;
            }
            let cw = bm.bmWidth as u32;
            let ch = bm.bmHeight as u32;
            if cw > cursor::maxCursorSide || ch > cursor::maxCursorSide {
                return None;
            }
            let mut colorPixels = readBitmapBgra32(memDc, iconInfo.hbmColor, bm.bmWidth, bm.bmHeight)?;
            let hasAlpha = colorPixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
            if hasAlpha {
                return cursor::fromStraightBgra(
                    cw,
                    ch,
                    cw * 4,
                    &colorPixels,
                    iconInfo.xHotspot,
                    iconInfo.yHotspot,
                );
            }
            if !iconInfo.hbmMask.is_invalid()
                && let Some(maskPixels) =
                    readBitmapBgra32(memDc, iconInfo.hbmMask, bm.bmWidth, bm.bmHeight)
            {
                for (cpx, mpx) in colorPixels
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(maskPixels.as_chunks::<4>().0.iter())
                {
                    let maskIsWhite = mpx[0] != 0 || mpx[1] != 0 || mpx[2] != 0;
                    cpx[3] = if maskIsWhite { 0xFF } else { 0x00 };
                }
            } else {
                for cpx in colorPixels.as_chunks_mut::<4>().0 {
                    cpx[3] = 0x00;
                }
            }
            cursor::fromMaskedBgra(
                cw,
                ch,
                cw * 4,
                &colorPixels,
                iconInfo.xHotspot,
                iconInfo.yHotspot,
            )
        } else if !iconInfo.hbmMask.is_invalid() {
            let mut bm = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(iconInfo.hbmMask.0),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast::<c_void>()),
            );
            if got == 0 || bm.bmWidth <= 0 || bm.bmHeight < 2 {
                return None;
            }
            let cw = bm.bmWidth as u32;
            let fullH = bm.bmHeight;
            let actualH = (fullH / 2) as u32;
            if cw > cursor::maxCursorSide || actualH > cursor::maxCursorSide {
                return None;
            }
            let maskPixels = readBitmapBgra32(memDc, iconInfo.hbmMask, bm.bmWidth, fullH)?;
            cursor::fromAndXor(cw, actualH, iconInfo.xHotspot, iconInfo.yHotspot, |x, y| {
                if x >= cw || y >= actualH {
                    return (true, false);
                }
                let andOff = ((y as usize) * (cw as usize) + (x as usize)) * 4;
                let xorOff = (((y + actualH) as usize) * (cw as usize) + (x as usize)) * 4;
                let andBit = maskPixels.get(andOff).is_some_and(|&v| v != 0);
                let xorBit = maskPixels.get(xorOff).is_some_and(|&v| v != 0);
                (andBit, xorBit)
            })
        } else {
            None
        }
    }
}

// ============================================================================
// DXGI Desktop Duplication 主路径
// ============================================================================

struct CachedPointerShape {
    shapeType: u32,
    width: u32,
    height: u32,
    pitch: u32,
    hotX: u32,
    hotY: u32,
    data: Vec<u8>,
}

struct FrameReleaseGuard {
    duplication: IDXGIOutputDuplication,
}

impl Drop for FrameReleaseGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = self.duplication.ReleaseFrame();
        }
    }
}

struct IconInfoGuard {
    info: ICONINFO,
}

impl Drop for IconInfoGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.info.hbmMask.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.info.hbmMask.0));
            }
            if !self.info.hbmColor.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.info.hbmColor.0));
            }
        }
    }
}

struct TempDcGuard {
    hdc: HDC,
}

impl Drop for TempDcGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.hdc.is_invalid() {
                let _ = DeleteDC(self.hdc);
            }
        }
    }
}

/// 仅合成光标或 GPU 路径不可用时分配 staging。禁止把 Map 返回的指针带出作用域。
#[derive(Default)]
pub(crate) struct DesktopReadback {
    staging: Option<ID3D11Texture2D>,
}

impl DesktopReadback {
    pub(crate) fn read<T>(
        &mut self,
        source: &ID3D11Texture2D,
        read: impl FnOnce(&[u8], usize) -> Result<T, String>,
    ) -> Result<T, String> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            source.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || desc.Width == 0 || desc.Height == 0 {
                return Err("无法读取桌面纹理格式".into());
            }
            let device = source.GetDevice().map_err(|e| e.to_string())?;
            let context = device.GetImmediateContext().map_err(|e| e.to_string())?;
            if let Some(staging) = &self.staging {
                let mut previous = D3D11_TEXTURE2D_DESC::default();
                staging.GetDesc(&mut previous);
                if previous.Width != desc.Width
                    || previous.Height != desc.Height
                    || staging.GetDevice().map_err(|e| e.to_string())? != device
                {
                    self.staging = None;
                }
            }
            if self.staging.is_none() {
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                desc.MiscFlags = 0;
                device
                    .CreateTexture2D(&desc, None, Some(&mut self.staging))
                    .map_err(|e| format!("创建 D3D11 staging 纹理失败：{e}"))?;
            }
            let staging = self.staging.as_ref().ok_or("缺少 D3D11 staging 纹理")?;
            context.CopyResource(staging, source);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(|e| format!("回读桌面纹理失败：{e}"))?;
            let stride = mapped.RowPitch as usize;
            let bytes = desc.Width as usize * 4;
            let result = if mapped.pData.is_null() || stride < bytes {
                Err("D3D11 staging 纹理映射指针或步长异常".to_owned())
            } else {
                let len = (desc.Height as usize - 1) * stride + bytes;
                read(
                    std::slice::from_raw_parts(mapped.pData.cast::<u8>(), len),
                    stride,
                )
            };
            context.Unmap(staging, 0);
            result
        }
    }
}

struct DxgiCapturer {
    displayId: String,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    duplication: IDXGIOutputDuplication,
    desktop: Option<ID3D11Texture2D>,
    readback: DesktopReadback,
    width: u32,
    height: u32,
    desktopLeft: i32,
    desktopTop: i32,
    forceFirstFrame: bool,
    seq: u64,
    cachedPointer: Option<CachedPointerShape>,
    pointerVisible: bool,
    pointerPos: POINT,
    lastDesktopBgra: Vec<u8>,
    pointerScratch: Vec<u8>,
    cursorSeparated: bool,
    recomposePending: bool,
    pointerKnown: bool,
    shapeDirty: bool,
    pointerShapeArc: Option<Arc<CursorShape>>,
    lastReportedCursor: Option<CursorSnapshot>,
    win32Cursor: Win32CursorCache,
}

impl DxgiCapturer {
    fn open(adapterIdx: u32, outputIdx: u32, target: &DisplayTarget) -> Result<Self, String> {
        unsafe {
            let factory = CreateDXGIFactory1::<IDXGIFactory1>()
                .map_err(|e| format!("创建 DXGI Factory 失败：{e}"))?;
            let adapter = factory
                .EnumAdapters1(adapterIdx)
                .map_err(|e| format!("枚举 DXGI 适配器 {adapterIdx} 失败：{e}"))?;
            let output = adapter
                .EnumOutputs(outputIdx)
                .map_err(|e| format!("枚举 DXGI 输出 {outputIdx} 失败：{e}"))?;
            let current = output.GetDesc().map_err(|e| e.to_string())?;
            let desktopRect = current.DesktopCoordinates;
            if !current.AttachedToDesktop.as_bool()
                || current.Monitor != target.monitor
                || monitorId(&utf16ToString(&current.DeviceName), current.Monitor)
                    != target.descriptor.id
                || !matches!(
                    current.Rotation,
                    DXGI_MODE_ROTATION_IDENTITY | DXGI_MODE_ROTATION_UNSPECIFIED
                )
            {
                // Duplication 的旋转表面未应用系统旋转，交给 GDI 采集所选屏的最终画面。
                return Err("显示器已变化或需要旋转".into());
            }
            let output1: IDXGIOutput1 = output
                .cast()
                .map_err(|e| format!("获取 IDXGIOutput1 接口失败：{e}"))?;

            let featureLevels = [
                D3D_FEATURE_LEVEL_11_1,
                D3D_FEATURE_LEVEL_11_0,
                D3D_FEATURE_LEVEL_10_1,
                D3D_FEATURE_LEVEL_10_0,
            ];
            let mut deviceOpt: Option<ID3D11Device> = None;
            let mut contextOpt: Option<ID3D11DeviceContext> = None;
            let createDevice = |flags, device: &mut Option<_>, context: &mut Option<_>| {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    HMODULE::default(),
                    flags,
                    Some(&featureLevels),
                    D3D11_SDK_VERSION,
                    Some(device),
                    None,
                    Some(context),
                )
            };
            createDevice(
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                &mut deviceOpt,
                &mut contextOpt,
            )
            .or_else(|_| {
                createDevice(
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    &mut deviceOpt,
                    &mut contextOpt,
                )
            })
            .map_err(|e| format!("创建 D3D11 设备失败：{e}"))?;

            let device = deviceOpt.ok_or_else(|| "D3D11 设备句柄为空".to_owned())?;
            let context = contextOpt.ok_or_else(|| "D3D11 上下文句柄为空".to_owned())?;

            if let Ok(mt) = context.cast::<ID3D11Multithread>() {
                let _ = mt.SetMultithreadProtected(true);
            }
            let duplication = output1
                .DuplicateOutput(&device)
                .map_err(|e| format!("DXGI DuplicateOutput 失败：{e}"))?;

            let duplDesc = duplication.GetDesc();
            let (rectW, rectH) = rectSize(desktopRect);
            let width = if duplDesc.ModeDesc.Width > 0 {
                duplDesc.ModeDesc.Width
            } else {
                rectW
            };
            let height = if duplDesc.ModeDesc.Height > 0 {
                duplDesc.ModeDesc.Height
            } else {
                rectH
            };
            if width == 0 || height == 0 {
                return Err("DXGI 输出分辨率无效".to_owned());
            }

            // 仅在 ReleaseFrame 前拷贝一次到自有 DEFAULT 纹理。采集与视频处理在同一
            // immediate context 上顺序执行，下一次覆盖时 MFT 持有的是单独的 NV12 样本。
            let mut desktop = None;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let _ = device.CreateTexture2D(&desc, None, Some(&mut desktop));
            Ok(Self {
                displayId: target.descriptor.id.clone(),
                device,
                context,
                duplication,
                desktop,
                readback: DesktopReadback::default(),
                width,
                height,
                desktopLeft: desktopRect.left,
                desktopTop: desktopRect.top,
                forceFirstFrame: true,
                seq: 0,
                cachedPointer: None,
                pointerVisible: false,
                pointerPos: POINT::default(),
                lastDesktopBgra: Vec::new(),
                pointerScratch: Vec::new(),
                cursorSeparated: false,
                recomposePending: false,
                pointerKnown: false,
                shapeDirty: false,
                pointerShapeArc: None,
                lastReportedCursor: None,
                win32Cursor: Win32CursorCache::new(),
            })
        }
    }

    fn updatePointerState(&mut self, frameInfo: &DXGI_OUTDUPL_FRAME_INFO) {
        if frameInfo.LastMouseUpdateTime != 0 {
            self.pointerKnown = true;
            self.pointerVisible = frameInfo.PointerPosition.Visible.as_bool();
            self.pointerPos = frameInfo.PointerPosition.Position;
        }

        if frameInfo.PointerShapeBufferSize > 0 {
            let mut bufSize = frameInfo.PointerShapeBufferSize;
            self.pointerScratch.resize(bufSize as usize, 0);
            let mut required: u32 = 0;
            let mut shapeInfo = DXGI_OUTDUPL_POINTER_SHAPE_INFO::default();

            unsafe {
                let mut res = self.duplication.GetFramePointerShape(
                    bufSize,
                    self.pointerScratch.as_mut_ptr().cast::<c_void>(),
                    &mut required,
                    &mut shapeInfo,
                );
                if let Err(ref e) = res
                    && e.code() == DXGI_ERROR_MORE_DATA
                    && required > bufSize
                {
                    bufSize = required;
                    self.pointerScratch.resize(bufSize as usize, 0);
                    res = self.duplication.GetFramePointerShape(
                        bufSize,
                        self.pointerScratch.as_mut_ptr().cast::<c_void>(),
                        &mut required,
                        &mut shapeInfo,
                    );
                }
                if res.is_ok() && required > 0 && shapeInfo.Width > 0 && shapeInfo.Height > 0 {
                    let validLen = (required as usize).min(self.pointerScratch.len());
                    self.cachedPointer = Some(CachedPointerShape {
                        shapeType: shapeInfo.Type,
                        width: shapeInfo.Width,
                        height: shapeInfo.Height,
                        pitch: shapeInfo.Pitch,
                        hotX: shapeInfo.HotSpot.x.max(0) as u32,
                        hotY: shapeInfo.HotSpot.y.max(0) as u32,
                        data: self.pointerScratch[..validLen].to_vec(),
                    });
                    self.shapeDirty = true;
                }
            }
        }
    }

    fn saveDesktop(&mut self, resource: IDXGIResource) -> Result<(u32, u32), String> {
        let texture: ID3D11Texture2D = resource.cast().map_err(|e| e.to_string())?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err("不支持的桌面纹理格式".into());
        }
        if (desc.Width, desc.Height) == (self.width, self.height) {
            self.lastDesktopBgra.clear();
            if let Some(desktop) = &self.desktop {
                unsafe { self.context.CopyResource(desktop, &texture) };
            } else {
                self.readDesktop(&texture)?;
            }
        }
        Ok((desc.Width, desc.Height))
    }

    fn readDesktop(&mut self, texture: &ID3D11Texture2D) -> Result<(), String> {
        let bytes = self.width as usize * 4;
        let output = &mut self.lastDesktopBgra;
        self.readback.read(texture, |pixels, stride| {
            output.reserve(bytes * self.height as usize);
            for row in pixels.chunks(stride) {
                output.extend_from_slice(&row[..bytes]);
            }
            Ok(())
        })
    }

    fn compositeCursor(&self, frameBgra: &mut [u8]) {
        let stride = (self.width as usize) * 4;
        if frameBgra.len() < stride * (self.height as usize) {
            return;
        }

        if let Some(shape) = &self.cachedPointer {
            if self.pointerVisible {
                blendDxgiPointerShape(
                    frameBgra,
                    self.width,
                    self.height,
                    stride,
                    self.pointerPos.x,
                    self.pointerPos.y,
                    shape,
                );
            }
            return;
        }

        // DXGI 尚未提供光标形状时（如首帧静止），回退使用 Win32 GetCursorInfo 合成
        compositeWin32CursorIntoBgra(
            frameBgra,
            self.width,
            self.height,
            stride,
            self.desktopLeft,
            self.desktopTop,
        );
    }

    fn emitFromLastDesktop(&mut self) -> Result<CapturePoll, String> {
        let mut bgra = Vec::new();
        let desktopTexture = if self.cursorSeparated {
            self.desktop.clone()
        } else {
            None
        };
        if desktopTexture.is_none() {
            if self.lastDesktopBgra.is_empty() {
                let texture = self.desktop.clone().ok_or("尚未采集到桌面")?;
                self.readDesktop(&texture)?;
            }
            bgra.clone_from(&self.lastDesktopBgra);
            if !self.cursorSeparated {
                self.compositeCursor(&mut bgra);
            }
        }
        self.forceFirstFrame = false;
        self.recomposePending = false;
        self.seq += 1;
        Ok(CapturePoll::Frame(CapturedFrame {
            width: self.width,
            height: self.height,
            stride: self.width * 4,
            bgra,
            desktopTexture,
            capturedAt: Instant::now(),
            seq: self.seq,
            isDxgi: true,
        }))
    }
}

fn convertDxgiPointerShape(shape: &CachedPointerShape) -> Option<CursorShape> {
    if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32 {
        cursor::fromStraightBgra(
            shape.width,
            shape.height,
            shape.pitch,
            &shape.data,
            shape.hotX,
            shape.hotY,
        )
    } else if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
        cursor::fromMaskedBgra(
            shape.width,
            shape.height,
            shape.pitch,
            &shape.data,
            shape.hotX,
            shape.hotY,
        )
    } else if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32 {
        let actualHeight = shape.height / 2;
        if actualHeight == 0 {
            return None;
        }
        let pitch = shape.pitch as usize;
        let minRowBytes = (shape.width as usize).div_ceil(8);
        if pitch < minRowBytes {
            return None;
        }
        cursor::fromAndXor(shape.width, actualHeight, shape.hotX, shape.hotY, |x, y| {
            if x >= shape.width || y >= actualHeight {
                return (true, false);
            }
            let andRowOff = (y as usize).saturating_mul(pitch);
            let xorRowOff = ((y + actualHeight) as usize).saturating_mul(pitch);
            let byteIdx = (x as usize) >> 3;
            let bitShift = 7 - ((x as usize) & 7);
            match (
                shape.data.get(andRowOff + byteIdx),
                shape.data.get(xorRowOff + byteIdx),
            ) {
                (Some(&andByte), Some(&xorByte)) => {
                    (((andByte >> bitShift) & 1) != 0, ((xorByte >> bitShift) & 1) != 0)
                }
                _ => (true, false),
            }
        })
    } else {
        None
    }
}

impl ScreenCapturer for DxgiCapturer {
    fn displayId(&self) -> Option<String> {
        Some(self.displayId.clone())
    }

    fn d3dDevice(&self) -> Option<&ID3D11Device> {
        Some(&self.device)
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn desktopRect(&self) -> (i32, i32, u32, u32) {
        (self.desktopLeft, self.desktopTop, self.width, self.height)
    }

    fn backendName(&self) -> &'static str {
        "dxgi"
    }

    fn setCursorSeparated(&mut self, separated: bool) {
        if self.cursorSeparated == separated {
            return;
        }
        self.cursorSeparated = separated;
        self.recomposePending = true;
        self.lastReportedCursor = None;
    }

    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        if !self.cursorSeparated {
            return None;
        }
        let snapshot = if self.pointerKnown && self.cachedPointer.is_some() {
            if self.shapeDirty {
                self.shapeDirty = false;
                self.pointerShapeArc = self
                    .cachedPointer
                    .as_ref()
                    .and_then(convertDxgiPointerShape)
                    .map(Arc::new);
            }
            let (hotX, hotY) = self
                .pointerShapeArc
                .as_ref()
                .map(|s| (s.hotX, s.hotY))
                .or_else(|| self.cachedPointer.as_ref().map(|c| (c.hotX, c.hotY)))
                .unwrap_or((0, 0));
            let visible = self.pointerVisible && self.pointerShapeArc.is_some();
            CursorSnapshot {
                visible,
                x: self.pointerPos.x + hotX as i32,
                y: self.pointerPos.y + hotY as i32,
                shape: if visible {
                    self.pointerShapeArc.clone()
                } else {
                    None
                },
            }
        } else {
            self.win32Cursor
                .snapshot(self.desktopLeft, self.desktopTop, self.width, self.height)
        };

        if self
            .lastReportedCursor
            .as_ref()
            .is_some_and(|prev| prev.sameAs(&snapshot))
        {
            return None;
        }
        self.lastReportedCursor = Some(snapshot.clone());
        Some(snapshot)
    }

    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        let timeoutMs = timeout.as_millis().min(u32::MAX as u128) as u32;
        let mut frameInfo = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut desktopResource: Option<IDXGIResource> = None;

        unsafe {
            if let Err(e) =
                self.duplication
                    .AcquireNextFrame(timeoutMs, &mut frameInfo, &mut desktopResource)
            {
                let code = e.code();
                if code == DXGI_ERROR_WAIT_TIMEOUT {
                    if self.recomposePending && !self.forceFirstFrame {
                        return self.emitFromLastDesktop();
                    }
                    return Ok(CapturePoll::Unchanged);
                }
                if code == DXGI_ERROR_ACCESS_LOST {
                    return Ok(CapturePoll::ModeChanged {
                        width: self.width,
                        height: self.height,
                    });
                }
                return Err(format!("DXGI AcquireNextFrame 失败：{e}"));
            }
        }

        // 确保本次 AcquireNextFrame 必然配对 ReleaseFrame；先声明守卫再接管 desktopResource，
        // 保证无论正常路径还是提前返回/报错，都会先释放 IDXGIResource 再调用 ReleaseFrame()。
        let releaseGuard = FrameReleaseGuard {
            duplication: self.duplication.clone(),
        };
        let mut acquiredResource = desktopResource;

        self.updatePointerState(&frameInfo);

        let desktopUpdated = frameInfo.LastPresentTime != 0;
        let pointerUpdated = frameInfo.LastMouseUpdateTime != 0;

        if !desktopUpdated && !pointerUpdated && !self.forceFirstFrame && !self.recomposePending {
            return Ok(CapturePoll::Unchanged);
        }
        if self.cursorSeparated
            && !desktopUpdated
            && !self.forceFirstFrame
            && !self.recomposePending
        {
            return Ok(CapturePoll::Unchanged);
        }

        if desktopUpdated || self.forceFirstFrame {
            if let Some(resource) = acquiredResource.take() {
                let prevW = self.width;
                let prevH = self.height;
                let (actualW, actualH) = self.saveDesktop(resource)?;
                if actualW != prevW || actualH != prevH {
                    return Ok(CapturePoll::ModeChanged {
                        width: actualW,
                        height: actualH,
                    });
                }
            } else {
                return Ok(CapturePoll::Unchanged);
            }
        }

        // 显式先释放剩余 DXGI 帧资源引用，再释放守卫调用 ReleaseFrame()
        drop(acquiredResource);
        drop(releaseGuard);

        self.emitFromLastDesktop()
    }
}

fn blendDxgiPointerShape(
    dst: &mut [u8],
    frameWidth: u32,
    frameHeight: u32,
    dstStride: usize,
    posX: i32,
    posY: i32,
    shape: &CachedPointerShape,
) {
    let fw = frameWidth as i32;
    let fh = frameHeight as i32;
    let pitch = shape.pitch as usize;

    if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_COLOR.0 as u32 {
        let sw = shape.width as i32;
        let sh = shape.height as i32;
        for sy in 0..sh {
            let dy = posY + sy;
            if dy < 0 || dy >= fh {
                continue;
            }
            let srcRowOff = (sy as usize).saturating_mul(pitch);
            let dstRowOff = (dy as usize).saturating_mul(dstStride);
            for sx in 0..sw {
                let dx = posX + sx;
                if dx < 0 || dx >= fw {
                    continue;
                }
                let sp = srcRowOff + (sx as usize) * 4;
                let dp = dstRowOff + (dx as usize) * 4;
                if sp + 4 > shape.data.len() || dp + 4 > dst.len() {
                    continue;
                }
                let sb = shape.data[sp] as u32;
                let sg = shape.data[sp + 1] as u32;
                let sr = shape.data[sp + 2] as u32;
                let sa = shape.data[sp + 3] as u32;
                if sa == 0 {
                    continue;
                }
                if sa == 255 {
                    dst[dp] = sb as u8;
                    dst[dp + 1] = sg as u8;
                    dst[dp + 2] = sr as u8;
                    dst[dp + 3] = 255;
                } else {
                    let inv = 255 - sa;
                    dst[dp] = ((sb * sa + dst[dp] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 1] = ((sg * sa + dst[dp + 1] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 2] = ((sr * sa + dst[dp + 2] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 3] = 255;
                }
            }
        }
    } else if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MASKED_COLOR.0 as u32 {
        let sw = shape.width as i32;
        let sh = shape.height as i32;
        for sy in 0..sh {
            let dy = posY + sy;
            if dy < 0 || dy >= fh {
                continue;
            }
            let srcRowOff = (sy as usize).saturating_mul(pitch);
            let dstRowOff = (dy as usize).saturating_mul(dstStride);
            for sx in 0..sw {
                let dx = posX + sx;
                if dx < 0 || dx >= fw {
                    continue;
                }
                let sp = srcRowOff + (sx as usize) * 4;
                let dp = dstRowOff + (dx as usize) * 4;
                if sp + 4 > shape.data.len() || dp + 4 > dst.len() {
                    continue;
                }
                let sb = shape.data[sp];
                let sg = shape.data[sp + 1];
                let sr = shape.data[sp + 2];
                let mask = shape.data[sp + 3];
                if mask == 0xFF {
                    dst[dp] ^= sb;
                    dst[dp + 1] ^= sg;
                    dst[dp + 2] ^= sr;
                    dst[dp + 3] = 255;
                } else if mask == 0x00 {
                    dst[dp] = sb;
                    dst[dp + 1] = sg;
                    dst[dp + 2] = sr;
                    dst[dp + 3] = 255;
                } else {
                    let sa = mask as u32;
                    let inv = 255 - sa;
                    dst[dp] = ((sb as u32 * sa + dst[dp] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 1] = ((sg as u32 * sa + dst[dp + 1] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 2] = ((sr as u32 * sa + dst[dp + 2] as u32 * inv + 127) / 255) as u8;
                    dst[dp + 3] = 255;
                }
            }
        }
    } else if shape.shapeType == DXGI_OUTDUPL_POINTER_SHAPE_TYPE_MONOCHROME.0 as u32 {
        let sw = shape.width as i32;
        let actualHeight = (shape.height / 2) as i32;
        for sy in 0..actualHeight {
            let dy = posY + sy;
            if dy < 0 || dy >= fh {
                continue;
            }
            let andRowOff = (sy as usize).saturating_mul(pitch);
            let xorRowOff = ((sy + actualHeight) as usize).saturating_mul(pitch);
            let dstRowOff = (dy as usize).saturating_mul(dstStride);
            for sx in 0..sw {
                let dx = posX + sx;
                if dx < 0 || dx >= fw {
                    continue;
                }
                let byteIdx = (sx as usize) >> 3;
                let bitShift = 7 - ((sx as usize) & 7);
                let andIdx = andRowOff + byteIdx;
                let xorIdx = xorRowOff + byteIdx;
                let dp = dstRowOff + (dx as usize) * 4;
                if andIdx >= shape.data.len() || xorIdx >= shape.data.len() || dp + 4 > dst.len() {
                    continue;
                }
                let andBit = (shape.data[andIdx] >> bitShift) & 1;
                let xorBit = (shape.data[xorIdx] >> bitShift) & 1;
                let andMask = if andBit != 0 { 0xFFu8 } else { 0x00u8 };
                let xorMask = if xorBit != 0 { 0xFFu8 } else { 0x00u8 };
                dst[dp] = (dst[dp] & andMask) ^ xorMask;
                dst[dp + 1] = (dst[dp + 1] & andMask) ^ xorMask;
                dst[dp + 2] = (dst[dp + 2] & andMask) ^ xorMask;
                dst[dp + 3] = 255;
            }
        }
    }
}

fn readBitmapBgra32(hdc: HDC, hbm: HBITMAP, width: i32, height: i32) -> Option<Vec<u8>> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB.0;

    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbm,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast::<c_void>()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        None
    } else {
        Some(pixels)
    }
}

fn compositeWin32CursorIntoBgra(
    dst: &mut [u8],
    frameWidth: u32,
    frameHeight: u32,
    dstStride: usize,
    desktopLeft: i32,
    desktopTop: i32,
) {
    unsafe {
        let mut cursorInfo = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut cursorInfo).is_err()
            || cursorInfo.flags != CURSOR_SHOWING
            || cursorInfo.hCursor.is_invalid()
        {
            return;
        }

        let mut iconInfo = ICONINFO::default();
        if GetIconInfo(HICON(cursorInfo.hCursor.0), &mut iconInfo).is_err() {
            return;
        }
        let _iconGuard = IconInfoGuard { info: iconInfo };

        let drawX = cursorInfo.ptScreenPos.x - desktopLeft - iconInfo.xHotspot as i32;
        let drawY = cursorInfo.ptScreenPos.y - desktopTop - iconInfo.yHotspot as i32;

        let memDc = CreateCompatibleDC(None);
        if memDc.is_invalid() {
            return;
        }
        let _dcGuard = TempDcGuard { hdc: memDc };

        let fw = frameWidth as i32;
        let fh = frameHeight as i32;

        if !iconInfo.hbmColor.is_invalid() {
            let mut bm = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(iconInfo.hbmColor.0),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast::<c_void>()),
            );
            if got == 0 || bm.bmWidth <= 0 || bm.bmHeight <= 0 {
                return;
            }
            let cw = bm.bmWidth;
            let ch = bm.bmHeight;
            let Some(colorPixels) = readBitmapBgra32(memDc, iconInfo.hbmColor, cw, ch) else {
                return;
            };
            let hasAlpha = colorPixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
            let maskPixels = if !hasAlpha && !iconInfo.hbmMask.is_invalid() {
                readBitmapBgra32(memDc, iconInfo.hbmMask, cw, ch)
            } else {
                None
            };

            for sy in 0..ch {
                let dy = drawY + sy;
                if dy < 0 || dy >= fh {
                    continue;
                }
                let dstRowOff = (dy as usize) * dstStride;
                for sx in 0..cw {
                    let dx = drawX + sx;
                    if dx < 0 || dx >= fw {
                        continue;
                    }
                    let sp = ((sy as usize) * (cw as usize) + (sx as usize)) * 4;
                    let dp = dstRowOff + (dx as usize) * 4;
                    if sp + 4 > colorPixels.len() || dp + 4 > dst.len() {
                        continue;
                    }
                    let sb = colorPixels[sp];
                    let sg = colorPixels[sp + 1];
                    let sr = colorPixels[sp + 2];
                    let sa = colorPixels[sp + 3] as u32;

                    if hasAlpha {
                        if sa == 0 {
                            continue;
                        }
                        if sa == 255 {
                            dst[dp] = sb;
                            dst[dp + 1] = sg;
                            dst[dp + 2] = sr;
                            dst[dp + 3] = 255;
                        } else {
                            let inv = 255 - sa;
                            dst[dp] = ((sb as u32 * sa + dst[dp] as u32 * inv + 127) / 255) as u8;
                            dst[dp + 1] =
                                ((sg as u32 * sa + dst[dp + 1] as u32 * inv + 127) / 255) as u8;
                            dst[dp + 2] =
                                ((sr as u32 * sa + dst[dp + 2] as u32 * inv + 127) / 255) as u8;
                            dst[dp + 3] = 255;
                        }
                    } else if let Some(ref mask) = maskPixels {
                        if sp + 4 > mask.len() {
                            continue;
                        }
                        let maskIsWhite = mask[sp] != 0 || mask[sp + 1] != 0 || mask[sp + 2] != 0;
                        if maskIsWhite {
                            dst[dp] ^= sb;
                            dst[dp + 1] ^= sg;
                            dst[dp + 2] ^= sr;
                            dst[dp + 3] = 255;
                        } else {
                            dst[dp] = sb;
                            dst[dp + 1] = sg;
                            dst[dp + 2] = sr;
                            dst[dp + 3] = 255;
                        }
                    }
                }
            }
        } else if !iconInfo.hbmMask.is_invalid() {
            let mut bm = BITMAP::default();
            let got = GetObjectW(
                HGDIOBJ(iconInfo.hbmMask.0),
                size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast::<c_void>()),
            );
            if got == 0 || bm.bmWidth <= 0 || bm.bmHeight < 2 {
                return;
            }
            let cw = bm.bmWidth;
            let fullH = bm.bmHeight;
            let actualH = fullH / 2;
            let Some(maskPixels) = readBitmapBgra32(memDc, iconInfo.hbmMask, cw, fullH) else {
                return;
            };
            for sy in 0..actualH {
                let dy = drawY + sy;
                if dy < 0 || dy >= fh {
                    continue;
                }
                let dstRowOff = (dy as usize) * dstStride;
                for sx in 0..cw {
                    let dx = drawX + sx;
                    if dx < 0 || dx >= fw {
                        continue;
                    }
                    let andOff = ((sy as usize) * (cw as usize) + (sx as usize)) * 4;
                    let xorOff = (((sy + actualH) as usize) * (cw as usize) + (sx as usize)) * 4;
                    let dp = dstRowOff + (dx as usize) * 4;
                    if andOff + 4 > maskPixels.len()
                        || xorOff + 4 > maskPixels.len()
                        || dp + 4 > dst.len()
                    {
                        continue;
                    }
                    let andMask = if maskPixels[andOff] != 0 { 0xFFu8 } else { 0x00u8 };
                    let xorMask = if maskPixels[xorOff] != 0 { 0xFFu8 } else { 0x00u8 };
                    dst[dp] = (dst[dp] & andMask) ^ xorMask;
                    dst[dp + 1] = (dst[dp + 1] & andMask) ^ xorMask;
                    dst[dp + 2] = (dst[dp + 2] & andMask) ^ xorMask;
                    dst[dp + 3] = 255;
                }
            }
        }
    }
}

// ============================================================================
// GDI BitBlt + 帧差异判定回退路径（严格保持静止 0 fps）
// ============================================================================

struct GdiCapturer {
    displayId: String,
    deviceName: String,
    screenDc: HDC,
    memDc: HDC,
    bitmap: HBITMAP,
    oldObj: HGDIOBJ,
    bitsPtr: *mut u8,
    byteLen: usize,
    originX: i32,
    originY: i32,
    width: u32,
    height: u32,
    monitor: HMONITOR,
    lastBgra: Vec<u8>,
    hasSentFirstFrame: bool,
    lastGrabAt: Option<Instant>,
    seq: u64,
    cursorSeparated: bool,
    lastReportedCursor: Option<CursorSnapshot>,
    win32Cursor: Win32CursorCache,
}

impl Drop for GdiCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.memDc.is_invalid() && !self.oldObj.is_invalid() {
                let _ = SelectObject(self.memDc, self.oldObj);
            }
            if !self.bitmap.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(self.bitmap.0));
            }
            if !self.memDc.is_invalid() {
                let _ = DeleteDC(self.memDc);
            }
            if !self.screenDc.is_invalid() {
                let _ = ReleaseDC(None, self.screenDc);
            }
        }
    }
}

impl GdiCapturer {
    fn open(target: DisplayTarget) -> Result<Self, String> {
        let monitor = target.monitor;
        let (rect, _, deviceName) = queryMonitorInfo(monitor).ok_or("指定显示器已断开")?;
        if monitorId(&deviceName, monitor) != target.descriptor.id {
            return Err("指定显示器已变化，请重新选择".into());
        }
        let (width, height) = rectSize(rect);
        if width == 0 || height == 0 {
            return Err("GDI 采集目标显示器尺寸无效".to_owned());
        }

        unsafe {
            let screenDc = GetDC(None);
            if screenDc.is_invalid() {
                return Err("无法采集宿主机桌面（可能处于锁屏或 UAC 安全桌面）".to_owned());
            }

            let memDc = CreateCompatibleDC(Some(screenDc));
            if memDc.is_invalid() {
                let _ = ReleaseDC(None, screenDc);
                return Err("创建 GDI 兼容内存 DC 失败".to_owned());
            }

            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = width as i32;
            bmi.bmiHeader.biHeight = -(height as i32);
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB.0;

            let mut bitsVoid: *mut c_void = std::ptr::null_mut();
            let bitmap = match CreateDIBSection(
                Some(memDc),
                &bmi,
                DIB_RGB_COLORS,
                &mut bitsVoid,
                None,
                0,
            ) {
                Ok(hb) if !hb.is_invalid() && !bitsVoid.is_null() => hb,
                Ok(hb) => {
                    if !hb.is_invalid() {
                        let _ = DeleteObject(HGDIOBJ(hb.0));
                    }
                    let _ = DeleteDC(memDc);
                    let _ = ReleaseDC(None, screenDc);
                    return Err("创建 GDI DIBSection 失败".to_owned());
                }
                Err(e) => {
                    let _ = DeleteDC(memDc);
                    let _ = ReleaseDC(None, screenDc);
                    return Err(format!("创建 GDI DIBSection 失败：{e}"));
                }
            };

            let oldObj = SelectObject(memDc, HGDIOBJ(bitmap.0));
            if oldObj.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                let _ = DeleteDC(memDc);
                let _ = ReleaseDC(None, screenDc);
                return Err("选入 GDI 位图对象失败".to_owned());
            }

            let byteLen = (width as usize) * (height as usize) * 4;
            Ok(Self {
                displayId: target.descriptor.id,
                deviceName,
                screenDc,
                memDc,
                bitmap,
                oldObj,
                bitsPtr: bitsVoid.cast::<u8>(),
                byteLen,
                originX: rect.left,
                originY: rect.top,
                width,
                height,
                monitor,
                lastBgra: Vec::new(),
                hasSentFirstFrame: false,
                lastGrabAt: None,
                seq: 0,
                cursorSeparated: false,
                lastReportedCursor: None,
                win32Cursor: Win32CursorCache::new(),
            })
        }
    }

    fn grabIntoDib(&self) -> Result<(), String> {
        unsafe {
            BitBlt(
                self.memDc,
                0,
                0,
                self.width as i32,
                self.height as i32,
                Some(self.screenDc),
                self.originX,
                self.originY,
                SRCCOPY | CAPTUREBLT,
            )
            .map_err(|_| "无法采集宿主机桌面（可能处于锁屏或 UAC 安全桌面）".to_owned())?;

            if !self.cursorSeparated {
                let mut cursorInfo = CURSORINFO {
                    cbSize: size_of::<CURSORINFO>() as u32,
                    ..Default::default()
                };
                if GetCursorInfo(&mut cursorInfo).is_ok()
                    && cursorInfo.flags == CURSOR_SHOWING
                    && !cursorInfo.hCursor.is_invalid()
                {
                    let mut iconInfo = ICONINFO::default();
                    if GetIconInfo(HICON(cursorInfo.hCursor.0), &mut iconInfo).is_ok() {
                        let _iconGuard = IconInfoGuard { info: iconInfo };
                        let drawX = cursorInfo.ptScreenPos.x - self.originX - iconInfo.xHotspot as i32;
                        let drawY = cursorInfo.ptScreenPos.y - self.originY - iconInfo.yHotspot as i32;
                        let _ = DrawIconEx(
                            self.memDc,
                            drawX,
                            drawY,
                            HICON(cursorInfo.hCursor.0),
                            0,
                            0,
                            0,
                            None,
                            DI_NORMAL,
                        );
                    }
                }
            }

            Ok(())
        }
    }
}

impl ScreenCapturer for GdiCapturer {
    fn displayId(&self) -> Option<String> {
        Some(self.displayId.clone())
    }

    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn desktopRect(&self) -> (i32, i32, u32, u32) {
        (self.originX, self.originY, self.width, self.height)
    }

    fn backendName(&self) -> &'static str {
        "gdi-fallback"
    }

    fn setCursorSeparated(&mut self, separated: bool) {
        if self.cursorSeparated == separated {
            return;
        }
        self.cursorSeparated = separated;
        self.hasSentFirstFrame = false;
        self.lastReportedCursor = None;
    }

    fn takeCursorUpdate(&mut self) -> Option<CursorSnapshot> {
        if !self.cursorSeparated {
            return None;
        }
        let snapshot = self
            .win32Cursor
            .snapshot(self.originX, self.originY, self.width, self.height);
        if self
            .lastReportedCursor
            .as_ref()
            .is_some_and(|prev| prev.sameAs(&snapshot))
        {
            return None;
        }
        self.lastReportedCursor = Some(snapshot.clone());
        Some(snapshot)
    }

    fn nextFrame(&mut self, timeout: Duration) -> Result<CapturePoll, String> {
        let deadline = Instant::now() + timeout;
        let pollSlice = Duration::from_millis(16);
        let cursorPollSlice = Duration::from_millis(4);
        let bitsPtr = self.bitsPtr;
        let byteLen = self.byteLen;
        // 无论上次因桌面帧还是光标变化返回，整屏 BitBlt 始终严格遵守 pollSlice 节奏，
        // 避免背压或短超时期间反复全屏拷贝与比对。
        let mut nextGrabAt = self.lastGrabAt.map(|prev| prev + pollSlice);

        loop {
            let grabDue =
                !self.hasSentFirstFrame || nextGrabAt.is_none_or(|at| Instant::now() >= at);
            if grabDue {
                // 在每次 BitBlt 前重新核对，避免热拔插后继续抓取已交给其他屏幕的旧坐标。
                let (rc, _, name) = queryMonitorInfo(self.monitor).ok_or("指定显示器已断开")?;
                let (newW, newH) = rectSize(rc);
                if name != self.deviceName
                    || rc.left != self.originX
                    || rc.top != self.originY
                    || newW != self.width
                    || newH != self.height
                {
                    return Ok(CapturePoll::ModeChanged {
                        width: newW,
                        height: newH,
                    });
                }
                self.grabIntoDib()?;
                let grabbedAt = Instant::now();
                self.lastGrabAt = Some(grabbedAt);
                nextGrabAt = Some(grabbedAt + pollSlice);
                let grabbed = unsafe { std::slice::from_raw_parts(bitsPtr, byteLen) };
                let changed = !self.hasSentFirstFrame || self.lastBgra.as_slice() != grabbed;

                if changed {
                    if self.lastBgra.len() != grabbed.len() {
                        self.lastBgra = grabbed.to_vec();
                    } else {
                        self.lastBgra.copy_from_slice(grabbed);
                    }
                    self.hasSentFirstFrame = true;
                    self.seq += 1;

                    return Ok(CapturePoll::Frame(CapturedFrame {
                        width: self.width,
                        height: self.height,
                        stride: self.width * 4,
                        bgra: self.lastBgra.clone(),
                        desktopTexture: None,
                        capturedAt: Instant::now(),
                        seq: self.seq,
                        isDxgi: false,
                    }));
                }
            }

            if self.cursorSeparated {
                let snap = self
                    .win32Cursor
                    .snapshot(self.originX, self.originY, self.width, self.height);
                if self
                    .lastReportedCursor
                    .as_ref()
                    .is_none_or(|prev| !prev.sameAs(&snap))
                {
                    return Ok(CapturePoll::Unchanged);
                }
            }

            let now = Instant::now();
            if now >= deadline {
                return Ok(CapturePoll::Unchanged);
            }
            let mut wakeAt = nextGrabAt.unwrap_or(now).min(deadline);
            if self.cursorSeparated {
                wakeAt = wakeAt.min(now + cursorPollSlice);
            }
            let sleepDur = wakeAt.saturating_duration_since(now);
            if !sleepDur.is_zero() {
                std::thread::sleep(sleepDur);
            }
        }
    }
}
