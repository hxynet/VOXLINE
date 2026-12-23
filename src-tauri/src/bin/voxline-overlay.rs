//! 录音动效浮层：独立进程，自带 DPI 感知，避免主进程 DPI 上下文把窗口放到屏幕外。
//!
//! 窗口是分层窗口（WS_EX_LAYERED + UpdateLayeredWindow）：胶囊以外完全透明，
//! 胶囊本身半透明；竖条高度跟随主进程上报的音量变化。
//!
//! 用法：
//! - 无参数：常驻，隐藏等待指令（`WM_APP + 1` 显示，`WM_APP + 2` 隐藏，
//!   `WM_APP + 3` 上报音量，lparam = 0..100）；
//! - `--show <毫秒>`：直接显示一段时间，便于单独验证。

use std::sync::atomic::{AtomicU32, Ordering};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject,
    DrawTextW, FillRect, GetMonitorInfoW, MonitorFromPoint, RoundRect, SelectObject, SetBkMode,
    SetTextColor, AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, HDC,
    MONITORINFO, MONITOR_DEFAULTTOPRIMARY, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect, GetDesktopWindow,
    GetMessageW, GetWindowRect, PostQuitMessage, RegisterClassW, SetTimer, ShowWindow,
    TranslateMessage, UpdateLayeredWindow, HWND_TOPMOST, MSG, SW_HIDE, SW_SHOW, ULW_ALPHA,
    WM_CREATE, WM_DESTROY, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    HTTRANSPARENT, MA_NOACTIVATE,
};

const SHOW_MSG: u32 = 0x8001;
const HIDE_MSG: u32 = 0x8002;
const LEVEL_MSG: u32 = 0x8003;

const LOGICAL_W: i32 = 200;
const LOGICAL_H: i32 = 44;
const TIMER_ID: usize = 1;

/// 胶囊底色（COLORREF）与它在 32bpp DIB 里的像素值、透明度。
const PILL_COLORREF: u32 = 0x00202424;
const PILL_RGB: u32 = 0x00242020;
const PILL_ALPHA: u32 = 120;
const BAR_COLORREF: u32 = 0x0078E64A;

static PHASE: AtomicU32 = AtomicU32::new(0);
static LEVEL: AtomicU32 = AtomicU32::new(0);
static SMOOTHED: AtomicU32 = AtomicU32::new(0);
static POS_X: AtomicU32 = AtomicU32::new(0);
static POS_Y: AtomicU32 = AtomicU32::new(0);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 在创建任何窗口之前声明 PerMonitorV2，保证后面拿到的都是物理像素。
fn enable_per_monitor_v2() {
    unsafe {
        let user32 = LoadLibraryW(wide("user32.dll").as_ptr());
        if user32.is_null() {
            return;
        }
        if let Some(addr) = GetProcAddress(user32, b"SetProcessDpiAwarenessContext\0".as_ptr()) {
            let call: unsafe extern "system" fn(isize) -> i32 = std::mem::transmute(addr);
            // -4 = DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
            let _ = call(-4);
        }
    }
}

/// 桌面高度按 1080p 基准折算 UI 比例：2K/4K 屏上胶囊不会显得过小。
fn ui_factor() -> i32 {
    unsafe {
        let mut desk: RECT = std::mem::zeroed();
        GetWindowRect(GetDesktopWindow(), &mut desk);
        let height = (desk.bottom - desk.top).max(1);
        (height / 1080).max(1)
    }
}

/// 分层窗口的绘制表面：一块 32bpp 顶向 DIB。
struct Surface {
    dc: HDC,
    bitmap: isize,
    bits: *mut u32,
    width: i32,
    height: i32,
}

impl Surface {
    fn new(width: i32, height: i32) -> Option<Self> {
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = width;
            info.bmiHeader.biHeight = -height; // 顶向
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            info.bmiHeader.biCompression = 0; // BI_RGB
            let mut bits: *mut core::ffi::c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                std::ptr::null_mut(),
                &info,
                0,
                &mut bits,
                std::ptr::null_mut(),
                0,
            );
            if bitmap.is_null() || bits.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            if dc.is_null() {
                DeleteObject(bitmap);
                return None;
            }
            SelectObject(dc, bitmap);
            Some(Self {
                dc,
                bitmap: bitmap as isize,
                bits: bits as *mut u32,
                width,
                height,
            })
        }
    }

    /// 清成全透明。
    fn clear(&self) {
        unsafe {
            let rect = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            let black = CreateSolidBrush(0);
            FillRect(self.dc, &rect, black);
            DeleteObject(black);
        }
    }

    /// GDI 只会写 RGB，alpha 通道要自己补：胶囊半透明，图形不透明，其余全透明。
    fn fix_alpha(&self) {
        let count = (self.width * self.height) as usize;
        let pixels = unsafe { std::slice::from_raw_parts_mut(self.bits, count) };
        for pixel in pixels.iter_mut() {
            let rgb = *pixel & 0x00FF_FFFF;
            *pixel = if rgb == 0 {
                0
            } else if rgb == PILL_RGB {
                rgb | (PILL_ALPHA << 24)
            } else {
                rgb | 0xFF00_0000
            };
        }
    }
}

unsafe fn place(hwnd: HWND) {
    // 桌面窗口的矩形和我们的窗口矩形一定在同一个坐标空间
    let mut desk: RECT = std::mem::zeroed();
    GetWindowRect(GetDesktopWindow(), &mut desk);
    let mut rect: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut rect);
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let screen_w = desk.right - desk.left;
    let screen_h = desk.bottom - desk.top;
    let x = desk.left + (screen_w - width) / 2;
    let y = desk.top + screen_h - height - screen_h / 20;
    POS_X.store(x as u32, Ordering::Relaxed);
    POS_Y.store(y as u32, Ordering::Relaxed);
    let _ = (MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY),);
}

unsafe fn draw_and_present(hwnd: HWND, surface: &Surface) {
    let factor = ui_factor();
    let width = surface.width;
    let height = surface.height;
    surface.clear();

    // 胶囊底
    let pill = CreateSolidBrush(PILL_COLORREF);
    let previous = SelectObject(surface.dc, pill);
    RoundRect(surface.dc, 0, 0, width, height, height, height);
    SelectObject(surface.dc, previous);
    DeleteObject(pill);

    // 竖条：高度跟随音量（平滑后），再叠一点相位波动
    let level = SMOOTHED.load(Ordering::Relaxed) as f32 / 100.0;
    let phase = PHASE.load(Ordering::Relaxed) as f32;
    let bar_width = 4 * factor;
    let gap = 5 * factor;
    let min_h = 3 * factor;
    let max_h = (height / 2).max(min_h + 1);
    let bars_width = bar_width * 5 + gap * 4;
    let mut x = (width - bars_width) / 2 - 34 * factor;
    let center_y = height / 2;
    let bar_brush = CreateSolidBrush(BAR_COLORREF);
    let previous = SelectObject(surface.dc, bar_brush);
    for index in 0..5 {
        let wobble = ((phase * 0.5 + index as f32 * 1.1).sin() * 0.5 + 0.5) * 0.45 + 0.55;
        let bar_height =
            min_h + ((max_h - min_h) as f32 * level * wobble).round() as i32;
        let top = center_y - bar_height / 2;
        RoundRect(
            surface.dc,
            x,
            top,
            x + bar_width,
            top + bar_height,
            bar_width,
            bar_width,
        );
        x += bar_width + gap;
    }
    SelectObject(surface.dc, previous);
    DeleteObject(bar_brush);

    // 文案
    let font = CreateFontW(
        -13 * factor,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        wide("Microsoft YaHei").as_ptr(),
    );
    let previous_font = SelectObject(surface.dc, font);
    SetBkMode(surface.dc, TRANSPARENT as i32);
    SetTextColor(surface.dc, 0x00FFFFFF);
    let mut text: Vec<u16> = "正在聆听…".encode_utf16().collect();
    let mut text_rect = RECT {
        left: (width - bars_width) / 2 - 34 * factor + bars_width + 8 * factor,
        top: 0,
        right: width - 10 * factor,
        bottom: height,
    };
    DrawTextW(
        surface.dc,
        text.as_mut_ptr(),
        text.len() as i32,
        &mut text_rect,
        0x0020 | 0x0004 | 0x0001 | 0x0010,
    );
    SelectObject(surface.dc, previous_font);
    DeleteObject(font);

    surface.fix_alpha();

    let position = POINT {
        x: POS_X.load(Ordering::Relaxed) as i32,
        y: POS_Y.load(Ordering::Relaxed) as i32,
    };
    let size = SIZE {
        cx: width,
        cy: height,
    };
    let source = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    UpdateLayeredWindow(
        hwnd,
        std::ptr::null_mut(),
        &position,
        &size,
        surface.dc,
        &source,
        0,
        &blend,
        ULW_ALPHA,
    );
}

unsafe extern "system" fn wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // 浮层只是录音动效，绝不能截获点击。透明分层窗口在部分 Windows
        // 版本里仍会参与命中测试，所以同时设置 WS_EX_TRANSPARENT 并明确
        // 返回 HTTRANSPARENT，鼠标事件继续传给下面的窗口。
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_CREATE => {
            SetTimer(hwnd, TIMER_ID, 50, None);
            0
        }
        WM_TIMER => {
            PHASE.fetch_add(1, Ordering::Relaxed);
            let target = LEVEL.load(Ordering::Relaxed);
            let previous = SMOOTHED.load(Ordering::Relaxed);
            SMOOTHED.store(previous * 6 / 10 + target * 4 / 10, Ordering::Relaxed);
            if windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd) != 0 {
                let surface_ptr = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
                    hwnd,
                    windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
                );
                if surface_ptr != 0 {
                    draw_and_present(hwnd, &*(surface_ptr as *const Surface));
                }
            }
            0
        }
        SHOW_MSG => {
            place(hwnd);
            let surface_ptr = windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(
                hwnd,
                windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
            );
            if surface_ptr != 0 {
                draw_and_present(hwnd, &*(surface_ptr as *const Surface));
            }
            ShowWindow(hwnd, SW_SHOW);
            0
        }
        HIDE_MSG => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        LEVEL_MSG => {
            LEVEL.store((lparam as u32).min(100), Ordering::Relaxed);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let auto_show_ms: Option<u64> = if args.first().map(String::as_str) == Some("--show") {
        Some(args.get(1).and_then(|value| value.parse().ok()).unwrap_or(8000))
    } else {
        None
    };

    enable_per_monitor_v2();
    let factor = ui_factor();
    let width = LOGICAL_W * factor;
    let height = LOGICAL_H * factor;
    let Some(surface) = Surface::new(width, height) else {
        return;
    };
    let surface = Box::leak(Box::new(surface));

    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let class_name = wide("VoxlineOverlayHost");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: instance,
            hIcon: std::ptr::null_mut(),
            hCursor: std::ptr::null_mut(),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class_name.as_ptr(),
            wide("voxline-overlay").as_ptr(),
            WS_POPUP,
            0,
            0,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        );
        if hwnd.is_null() {
            return;
        }
        windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(
            hwnd,
            windows_sys::Win32::UI::WindowsAndMessaging::GWLP_USERDATA,
            surface as *const Surface as isize,
        );
        ShowWindow(hwnd, SW_HIDE);

        if let Some(ms) = auto_show_ms {
            place(hwnd);
            draw_and_present(hwnd, surface);
            ShowWindow(hwnd, SW_SHOW);
            let raw = hwnd as isize;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(ms));
                unsafe {
                    ShowWindow(raw as HWND, SW_HIDE);
                }
            });
        }

        // 主程序退出后自己也退出，避免残留一个不可见进程
        if let Ok(pid) = std::env::var("VOXLINE_OVERLAY_PARENT") {
            if let Ok(pid) = pid.parse::<u32>() {
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let handle = windows_sys::Win32::System::Threading::OpenProcess(
                        0x00100000, // SYNCHRONIZE
                        0,
                        pid,
                    );
                    if handle.is_null() {
                        std::process::exit(0);
                    }
                    let state = windows_sys::Win32::System::Threading::WaitForSingleObject(handle, 0);
                    windows_sys::Win32::Foundation::CloseHandle(handle);
                    if state == 0 {
                        std::process::exit(0);
                    }
                });
            }
        }

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    unsafe {
        let _ = DeleteDC(surface.dc);
        let _ = DeleteObject(surface.bitmap as _);
    }
}
