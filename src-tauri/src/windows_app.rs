//! Windows 入口：自绘标题栏、托盘、语音链路装配与命令注册。
//! macOS 版在 `macos.rs` 里提供对应的空壳实现。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::{
    app_icons, app_profiles, app_update, asr, audio_defaults, commands, device_input, hid_collection, ime,
    key_dispatch, key_shield, overlay, platform, system_mic, uia, uia_probe, voice, voice_audio,
    voice_detect, voice_detect_cmds, voice_diagnostics, voice_gatt, voice_hid, voice_mute,
};

pub fn run_voice_diagnostics() {
    let path = voice_diagnostics::start().expect("could not open the voice diagnostics log");
    eprintln!("[voxline] voice diagnostics: {}", path.display());
    run();
}

/// 自绘标题栏的拖动区域（CSS 像素）：顶部 57px 是标题栏；右上角 112px 留给窗口按钮
/// （两个 40px 按钮 + 6px 间距 + 20px 右内边距），那一块不参与拖动。
const TITLEBAR_HEIGHT: f64 = 57.0;
const TITLEBAR_BUTTONS: f64 = 112.0;

/// 主窗口的过程：拖动期间处理鼠标移动和结束（鼠标被捕获到主窗口，见 `begin_drag`）。
static mut PREVIOUS_WNDPROC: isize = 0;
static mut MAIN_WINDOW: *mut core::ffi::c_void = std::ptr::null_mut();

/// 拖动状态：按下时记下光标和窗口的位置，之后每次鼠标移动都按差值挪窗口。
static mut DRAGGING: bool = false;
static mut DRAG_CURSOR: (i32, i32) = (0, 0);
static mut DRAG_WINDOW: (i32, i32) = (0, 0);
/// 拖动开始后由主窗口定时检查物理左键，防止抬起消息丢失时永久持有鼠标捕获。
const DRAG_WATCHDOG_TIMER: usize = 0x564c;

/// 窗口当前的缩放比例（物理像素 / CSS 像素）；取不到时按 100% 算。
fn dpi_scale(hwnd: *mut core::ffi::c_void) -> f64 {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC, LOGPIXELSX};
    unsafe {
        let hdc = GetDC(hwnd);
        if hdc.is_null() {
            return 1.0;
        }
        let dpi = GetDeviceCaps(hdc, LOGPIXELSX as i32);
        ReleaseDC(hwnd, hdc);
        if dpi <= 0 {
            1.0
        } else {
            dpi as f64 / 96.0
        }
    }
}

/// 开始拖动：把鼠标捕获到主窗口，之后的移动和抬起都由主窗口的过程处理。
///
/// 不要用系统的移动循环（`WM_NCLBUTTONDOWN` + HTCAPTION，或 Tauri 的 `start_dragging()`）：
/// 主线程一忙，按下消息被延后处理时鼠标已经松开，移动循环会一直等下一次按下，主线程就永远
/// 卡在里面（后端调用全部超时、页面停在加载一半）；tao 还会把 `dragging` 标志永久置位，
/// 之后再也拖不动。自己捕获鼠标就没有这些问题：抬起或失去捕获时一定会结束。
pub(crate) unsafe fn begin_drag(main: *mut core::ffi::c_void) {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, SetCapture, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, SetTimer,
    };

    // 鼠标已经松开就别开始：这条按下消息可能是主线程忙的时候攒下来的。
    if (GetAsyncKeyState(VK_LBUTTON as i32) as u16) & 0x8000 == 0 {
        return;
    }
    let mut cursor = POINT { x: 0, y: 0 };
    GetCursorPos(&mut cursor);
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetWindowRect(main, &mut rect);
    DRAG_CURSOR = (cursor.x, cursor.y);
    DRAG_WINDOW = (rect.left, rect.top);
    DRAGGING = true;
    SetCapture(main);
    // 这里只启动定时器，不在按下/捕获后的第一条消息里判断键状态：那条路径曾把
    // 捕获后的正常消息误判成已松手，导致标题栏又完全拖不动。50ms 后若左键确实
    // 已松开（抬起消息丢了、窗口切走等），由 WM_TIMER 兜底结束捕获。
    SetTimer(main, DRAG_WATCHDOG_TIMER, 50, None);
}

unsafe fn end_drag() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::KillTimer;
    if DRAGGING {
        DRAGGING = false;
        if !MAIN_WINDOW.is_null() {
            KillTimer(MAIN_WINDOW, DRAG_WATCHDOG_TIMER);
        }
        ReleaseCapture();
    }
}

unsafe extern "system" fn titlebar_wndproc(
    hwnd: *mut core::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, GetCursorPos, SetWindowPos, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER,
        WM_CANCELMODE, WM_CAPTURECHANGED, WM_LBUTTONUP, WM_MOUSEMOVE, WM_TIMER,
    };
    if DRAGGING {
        match message {
            WM_TIMER if wparam == DRAG_WATCHDOG_TIMER => {
                // Asynchronous button state does not depend on receiving WM_LBUTTONUP.
                // This timer only runs after the drag is already established.
                if (GetAsyncKeyState(VK_LBUTTON as i32) as u16) & 0x8000 == 0 {
                    end_drag();
                }
                return 0;
            }
            WM_MOUSEMOVE => {
                let mut cursor = POINT { x: 0, y: 0 };
                GetCursorPos(&mut cursor);
                let x = DRAG_WINDOW.0 + (cursor.x - DRAG_CURSOR.0);
                let y = DRAG_WINDOW.1 + (cursor.y - DRAG_CURSOR.1);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    x,
                    y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                return 0;
            }
            WM_LBUTTONUP => {
                end_drag();
                return 0;
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => end_drag(),
            _ => {}
        }
    }
    let previous: windows_sys::Win32::UI::WindowsAndMessaging::WNDPROC =
        std::mem::transmute(PREVIOUS_WNDPROC);
    CallWindowProcW(previous, hwnd, message, wparam, lparam)
}

/// WebView 子窗口上的标题栏拖动：鼠标在标题栏区域按下时，自己接管这次拖动。
///
/// 主窗口的 `WM_NCHITTEST` 收不到 WebView 区域的消息（系统发给子窗口），前端 mousedown
/// 再调后端又有 IPC 延迟，所以直接在子窗口的 `WM_LBUTTONDOWN` 里判断并开始拖动。
static WEBVIEW_HOOKS: OnceLock<Mutex<HashMap<isize, isize>>> = OnceLock::new();

fn webview_hooks() -> &'static Mutex<HashMap<isize, isize>> {
    WEBVIEW_HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
}

unsafe extern "system" fn webview_titlebar_wndproc(
    hwnd: *mut core::ffi::c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, GetClientRect, WM_LBUTTONDOWN,
    };

    if message == WM_LBUTTONDOWN && !MAIN_WINDOW.is_null() {
        // lparam 是子窗口客户区坐标：先换到屏幕，再换到主窗口客户区。
        let mut point = POINT {
            x: (lparam & 0xffff) as u16 as i16 as i32,
            y: ((lparam >> 16) & 0xffff) as u16 as i16 as i32,
        };
        if ClientToScreen(hwnd, &mut point) != 0 && ScreenToClient(MAIN_WINDOW, &mut point) != 0 {
            let mut client = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(MAIN_WINDOW, &mut client);
            let scale = dpi_scale(MAIN_WINDOW);
            let strip = (TITLEBAR_HEIGHT * scale) as i32;
            let buttons = (TITLEBAR_BUTTONS * scale) as i32;
            if point.y >= 0
                && point.y < strip
                && point.x >= 0
                && point.x < client.right - buttons
            {
                begin_drag(MAIN_WINDOW);
                // 这一次按下不交给 WebView，免得选中文字。
                return 0;
            }
        }
    }

    let previous = webview_hooks()
        .lock()
        .ok()
        .and_then(|hooks| hooks.get(&(hwnd as isize)).copied());
    match previous {
        Some(previous) => {
            let previous: windows_sys::Win32::UI::WindowsAndMessaging::WNDPROC =
                std::mem::transmute(previous);
            CallWindowProcW(previous, hwnd, message, wparam, lparam)
        }
        None => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// 把标题栏拖动钩子挂到 WebView 的子窗口上，返回这次新挂上的窗口数。
fn hook_webview_children(main: *mut core::ffi::c_void) -> usize {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, GetClassNameW, GetWindowLongPtrW, SetWindowLongPtrW, GWLP_WNDPROC,
    };

    unsafe extern "system" fn collect(hwnd: *mut core::ffi::c_void, lparam: isize) -> i32 {
        let list = &mut *(lparam as *mut Vec<*mut core::ffi::c_void>);
        list.push(hwnd);
        1
    }

    let mut children: Vec<*mut core::ffi::c_void> = Vec::new();
    unsafe {
        EnumChildWindows(main, Some(collect), &mut children as *mut _ as isize);
    }

    let mut installed = 0;
    for child in children {
        let mut name = [0u16; 64];
        let len = unsafe { GetClassNameW(child, name.as_mut_ptr(), name.len() as i32) };
        if len <= 0 {
            continue;
        }
        let class = String::from_utf16_lossy(&name[..len as usize]);
        if !class.starts_with("Chrome_") {
            continue;
        }
        let Ok(mut hooks) = webview_hooks().lock() else {
            continue;
        };
        if hooks.contains_key(&(child as isize)) {
            continue;
        }
        let previous = unsafe { GetWindowLongPtrW(child, GWLP_WNDPROC) };
        if previous == 0 {
            continue;
        }
        unsafe {
            SetWindowLongPtrW(child, GWLP_WNDPROC, webview_titlebar_wndproc as usize as isize);
        }
        hooks.insert(child as isize, previous);
        installed += 1;
    }
    installed
}

/// 安装标题栏拖动：主窗口挂拖动过程（移动/结束），WebView 子窗口挂按下钩子。
fn install_titlebar_drag(hwnd: *mut core::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetWindowLongPtrW, GWLP_WNDPROC,
    };
    unsafe {
        let previous = GetWindowLongPtrW(hwnd, GWLP_WNDPROC);
        PREVIOUS_WNDPROC = previous;
        MAIN_WINDOW = hwnd;
        SetWindowLongPtrW(hwnd, GWLP_WNDPROC, titlebar_wndproc as usize as isize);
    }
    // WebView 的子窗口要等 wry 建好才出现：后台轮询挂上，之后再补扫几次，防止子窗口重建。
    let handle = hwnd as isize;
    std::thread::spawn(move || {
        let hwnd = handle as *mut core::ffi::c_void;
        let mut hooked = false;
        for _ in 0..60 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            if hook_webview_children(hwnd) > 0 {
                hooked = true;
                break;
            }
        }
        if hooked {
            for _ in 0..3 {
                std::thread::sleep(std::time::Duration::from_secs(2));
                hook_webview_children(hwnd);
            }
        }
    });
}

/// 托盘菜单文字跟着界面语言走；前端切换语言时通过 `kd_set_language` 更新。
static TRAY_ENGLISH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tray_labels() -> (&'static str, &'static str) {
    if TRAY_ENGLISH.load(std::sync::atomic::Ordering::Relaxed) {
        ("Open settings", "Quit completely")
    } else {
        ("打开设置", "完全退出")
    }
}

fn build_tray_menu<R: tauri::Runtime, M: tauri::Manager<R>>(
    app: &M,
) -> tauri::Result<tauri::menu::Menu<R>> {
    use tauri::menu::{Menu, MenuItem};
    let (open_label, quit_label) = tray_labels();
    let open = MenuItem::with_id(app, "open", open_label, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", quit_label, true, None::<&str>)?;
    Menu::with_items(app, &[&open, &quit])
}

/// 前端切换语言时调用：记住语言并重建托盘菜单。
#[tauri::command]
pub fn kd_set_language(app: tauri::AppHandle, lang: String) {
    use std::sync::atomic::Ordering;
    use tauri::Manager;
    TRAY_ENGLISH.store(lang == "en", Ordering::Relaxed);
    let Ok(menu) = build_tray_menu(&app) else { return };
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_menu(Some(menu));
    }
}

/// 界面首屏是否已经完成加载：前端渲染完成后调用 `kd_app_ready` 置位。
static TRAY_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// 加载动效最多转这么久，界面异常时也不要一直停在动效上。
const TRAY_LOADING_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);
/// 加载动效的帧：像把品牌符号逐笔敲出来一样，循环显示。
const TRAY_LOADING_FRAMES: [&str; 4] = ["(", "((", "((>", "((>."];

/// 前端首屏渲染完成后调用：托盘图标从加载动效切回正常图标。
#[tauri::command]
pub fn kd_app_ready() {
    TRAY_LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn distance_to_segment(px: f32, py: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let (vx, vy) = (b.0 - a.0, b.1 - a.1);
    let length2 = vx * vx + vy * vy;
    let t = if length2 > 0.0 {
        (((px - a.0) * vx + (py - a.1) * vy) / length2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = px - (a.0 + vx * t);
    let dy = py - (a.1 + vy * t);
    (dx * dx + dy * dy).sqrt()
}

fn distance_to_arc(px: f32, py: f32, cx: f32, cy: f32, radius: f32, from: f32, to: f32) -> f32 {
    let dx = px - cx;
    let dy = py - cy;
    let mut angle = dy.atan2(dx);
    while angle < from {
        angle += std::f32::consts::TAU;
    }
    while angle > from + std::f32::consts::TAU {
        angle -= std::f32::consts::TAU;
    }
    if angle <= to {
        ((dx * dx + dy * dy).sqrt() - radius).abs()
    } else {
        let start = (cx + radius * from.cos(), cy + radius * from.sin());
        let end = (cx + radius * to.cos(), cy + radius * to.sin());
        let d0 = ((px - start.0).powi(2) + (py - start.1).powi(2)).sqrt();
        let d1 = ((px - end.0).powi(2) + (py - end.1).powi(2)).sqrt();
        d0.min(d1)
    }
}

/// 按距离场画一笔：把覆盖度合成到画布上。
fn paint_stroke(
    canvas: &mut image::RgbaImage,
    color: [u8; 3],
    thickness: f32,
    opacity: f32,
    distance: impl Fn(f32, f32) -> f32,
) {
    let (width, height) = canvas.dimensions();
    let half = thickness / 2.0;
    for y in 0..height {
        for x in 0..width {
            let cover = (half + 0.5 - distance(x as f32 + 0.5, y as f32 + 0.5)).clamp(0.0, 1.0)
                * opacity;
            if cover <= 0.0 {
                continue;
            }
            let pixel = canvas.get_pixel_mut(x, y);
            let dst_alpha = f32::from(pixel[3]) / 255.0;
            let out_alpha = cover + dst_alpha * (1.0 - cover);
            if out_alpha <= 0.0 {
                continue;
            }
            for channel in 0..3 {
                let value = (f32::from(color[channel]) * cover
                    + f32::from(pixel[channel]) * dst_alpha * (1.0 - cover))
                    / out_alpha;
                pixel[channel] = value.round().clamp(0.0, 255.0) as u8;
            }
            pixel[3] = (out_alpha * 255.0).round() as u8;
        }
    }
}

/// 深色圆角底（同品牌图标底色）：有符号距离场，边缘做一像素抗锯齿。
fn paint_rounded_background(canvas: &mut image::RgbaImage) {
    let (width, height) = canvas.dimensions();
    let radius = width as f32 * 0.24;
    let half_w = width as f32 / 2.0;
    let half_h = height as f32 / 2.0;
    for y in 0..height {
        for x in 0..width {
            let qx = (x as f32 + 0.5 - half_w).abs() - (half_w - radius);
            let qy = (y as f32 + 0.5 - half_h).abs() - (half_h - radius);
            let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt();
            let signed = outside + qx.max(qy).min(0.0) - radius;
            let cover = (0.5 - signed).clamp(0.0, 1.0);
            if cover > 0.0 {
                canvas.put_pixel(
                    x,
                    y,
                    image::Rgba([0x1E, 0x22, 0x2B, (cover * 255.0).round() as u8]),
                );
            }
        }
    }
}

/// 画一个加载动效字符，返回它占的宽度。'(' 用品牌橙、'>' 用暖白、'.' 用品牌橙。
fn draw_loading_glyph(canvas: &mut image::RgbaImage, ch: char, x: f32, top: f32, height: f32) -> f32 {
    const ORANGE: [u8; 3] = [0xFF, 0x6B, 0x3D];
    const LIGHT: [u8; 3] = [0xF6, 0xF1, 0xE8];
    let stroke = height * 0.16;
    match ch {
        '(' => {
            let radius = height * 0.55;
            let cx = x + radius;
            let cy = top + height / 2.0;
            let from = 115f32.to_radians();
            let to = 245f32.to_radians();
            paint_stroke(canvas, ORANGE, stroke, 1.0, |px, py| {
                distance_to_arc(px, py, cx, cy, radius, from, to)
            });
            radius * (1.0 + from.cos()) + stroke * 0.5
        }
        '>' => {
            let width = height * 0.5;
            let start = (x + stroke * 0.5, top + stroke * 0.5);
            let tip = (x + width, top + height / 2.0);
            let end = (x + stroke * 0.5, top + height - stroke * 0.5);
            paint_stroke(canvas, LIGHT, stroke, 1.0, |px, py| {
                distance_to_segment(px, py, start, tip).min(distance_to_segment(px, py, tip, end))
            });
            width + stroke
        }
        '.' => {
            let dot = (x + stroke * 0.45, top + height - stroke * 0.45);
            paint_stroke(canvas, ORANGE, stroke * 1.15, 1.0, |px, py| {
                ((px - dot.0).powi(2) + (py - dot.1).powi(2)).sqrt()
            });
            stroke * 0.9
        }
        _ => 0.0,
    }
}

fn loading_frame_width(text: &str, height: f32) -> f32 {
    let stroke = height * 0.16;
    let mut width = 0.0;
    for (index, ch) in text.chars().enumerate() {
        if index > 0 {
            width += 1.0;
        }
        width += match ch {
            '(' => height * 0.55 * (1.0 + 115f32.to_radians().cos()) + stroke * 0.5,
            '>' => height * 0.5 + stroke,
            '.' => stroke * 0.9,
            _ => 0.0,
        };
    }
    width
}

/// 「加载中」的一帧：深色圆角底（同正常图标底色），叠上当前帧的字符。
fn tray_loading_frame(base: &image::RgbaImage, step: usize) -> tauri::image::Image<'static> {
    let (width, height) = base.dimensions();
    let mut canvas = image::RgbaImage::new(width, height);
    paint_rounded_background(&mut canvas);
    let text = TRAY_LOADING_FRAMES[step % TRAY_LOADING_FRAMES.len()];
    let glyph_height = height as f32 * 0.46;
    let top = (height as f32 - glyph_height) / 2.0;
    // 左端固定：字符像被逐字敲出来，而不是每帧重新居中。
    let longest = TRAY_LOADING_FRAMES
        .iter()
        .map(|frame| loading_frame_width(frame, glyph_height))
        .fold(0.0f32, f32::max);
    let mut x = (width as f32 - longest) / 2.0;
    for (index, ch) in text.chars().enumerate() {
        if index > 0 {
            x += 1.0;
        }
        x += draw_loading_glyph(&mut canvas, ch, x, top, glyph_height);
    }
    tauri::image::Image::new_owned(canvas.into_raw(), width, height)
}

/// 正常状态的托盘图标：按品牌设计稿的 512 坐标等比缩小重画。
/// 自带的 32x32.png 最左边外圈弧被画布裁掉了一截，这里画完整的括号。
fn tray_normal_frame(base: &image::RgbaImage) -> tauri::image::Image<'static> {
    let (width, height) = base.dimensions();
    let mut canvas = image::RgbaImage::new(width, height);
    paint_rounded_background(&mut canvas);
    const ORANGE: [u8; 3] = [0xFF, 0x6B, 0x3D];
    const LIGHT: [u8; 3] = [0xF6, 0xF1, 0xE8];
    let scale = width as f32 / 512.0;
    // 外圈弧：M110 116 A 184 184 0 0 0 110 396，描边 25，不透明度 38%。
    let outer_cx = (110.0 + (184.0f32.powi(2) - 140.0f32.powi(2)).sqrt()) * scale;
    let (outer_from, outer_to) = (130.5f32.to_radians(), 229.5f32.to_radians());
    paint_stroke(&mut canvas, ORANGE, 25.0 * scale, 0.38, |px, py| {
        distance_to_arc(
            px,
            py,
            outer_cx,
            256.0 * scale,
            184.0 * scale,
            outer_from,
            outer_to,
        )
    });
    // 内圈弧：M172 168 A 108 108 0 0 0 172 344，描边 30。
    let inner_cx = (172.0 + (108.0f32.powi(2) - 88.0f32.powi(2)).sqrt()) * scale;
    let (inner_from, inner_to) = (125.4f32.to_radians(), 234.6f32.to_radians());
    paint_stroke(&mut canvas, ORANGE, 30.0 * scale, 1.0, |px, py| {
        distance_to_arc(
            px,
            py,
            inner_cx,
            256.0 * scale,
            108.0 * scale,
            inner_from,
            inner_to,
        )
    });
    // 箭头：M258 170 L352 256 L258 342，描边 44。
    let start = (258.0 * scale, 170.0 * scale);
    let tip = (352.0 * scale, 256.0 * scale);
    let end = (258.0 * scale, 342.0 * scale);
    paint_stroke(&mut canvas, LIGHT, 44.0 * scale, 1.0, |px, py| {
        distance_to_segment(px, py, start, tip).min(distance_to_segment(px, py, tip, end))
    });
    // 圆点：(380, 342)，直径 30。
    paint_stroke(&mut canvas, ORANGE, 30.0 * scale, 1.0, |px, py| {
        ((px - 380.0 * scale).powi(2) + (py - 342.0 * scale).powi(2)).sqrt()
    });
    tauri::image::Image::new_owned(canvas.into_raw(), width, height)
}

/// 托盘图标：双击打开主窗体，右键菜单可打开设置或完全退出。
/// 加载期间循环显示字符动效，前端首屏和语音链路都就绪（或超时）后换回正常图标。
fn install_tray(app: &mut tauri::App) -> tauri::Result<()> {
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    use tauri::Manager;

    let menu = build_tray_menu(app)?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("VOXLINE")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
            "quit" => {
                // 退出前把可能压着的修饰键抬起来，别让用户之后打字变成快捷键。
                crate::commands::release_stuck_modifiers();
                app.exit(0)
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                use tauri::Manager;
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }
        });

    let base = image::load_from_memory(include_bytes!("../icons/32x32.png"))
        .ok()
        .map(|png| png.to_rgba8());
    if let Some(base) = base.as_ref() {
        builder = builder.icon(tray_loading_frame(base, 0));
    }
    builder.build(app)?;
    if let Some(base) = base {
        let handle = app.handle().clone();
        let _ = std::thread::Builder::new()
            .name("voxline-tray-loading".into())
            .spawn(move || {
                use std::sync::atomic::Ordering;
                let started = std::time::Instant::now();
                let loaded = || TRAY_LOADED.load(Ordering::Relaxed) && voice::startup_voice_ready();
                let mut step = 0usize;
                while !loaded() && started.elapsed() < TRAY_LOADING_TIMEOUT {
                    if step > 0 {
                        if let Some(tray) = handle.tray_by_id("main-tray") {
                            let _ = tray.set_icon(Some(tray_loading_frame(&base, step)));
                        }
                    }
                    step += 1;
                    std::thread::sleep(std::time::Duration::from_millis(180));
                }
                crate::voice_diagnostics::voice_trace!(
                    "tray_loading_finished",
                    serde_json::json!({
                        "elapsed_ms": started.elapsed().as_millis(),
                        "frontend_ready": TRAY_LOADED.load(Ordering::Relaxed),
                        "voice_ready": voice::startup_voice_ready(),
                        "timed_out": !loaded(),
                    })
                );
                if let Some(tray) = handle.tray_by_id("main-tray") {
                    let _ = tray.set_icon(Some(tray_normal_frame(&base)));
                }
            });
    }
    Ok(())
}

/// 从打包资源里的 icon.ico 设置窗口图标（任务栏/Alt+Tab 都跟着变）。
fn set_window_icon(hwnd: *mut core::ffi::c_void) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        LoadImageW, SendMessageW, IMAGE_ICON, LR_LOADFROMFILE, WM_SETICON,
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("icons")
        .join("icon.ico");
    let Some(text) = path.to_str() else { return };
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let big = LoadImageW(std::ptr::null_mut(), wide.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE);
        let small = LoadImageW(std::ptr::null_mut(), wide.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE);
        if !big.is_null() {
            SendMessageW(hwnd, WM_SETICON, 1, big as isize);
        }
        if !small.is_null() {
            SendMessageW(hwnd, WM_SETICON, 0, small as isize);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // 排查用：设了 VOXLINE_VOICE_DIAGNOSTICS=1 就把语音/按键链路时间线写到 %TEMP%\VOXLIN\voice-diagnostics-*.jsonl。
    if std::env::var_os("VOXLINE_VOICE_DIAGNOSTICS").is_some() {
        if let Ok(path) = voice_diagnostics::start() {
            eprintln!("[voxline] voice diagnostics: {}", path.display());
        }
    }
    // 子进程启动失败时只回错误码，不弹「应用程序无法正常启动 (0xc0000043)」这类系统弹窗。
    crate::platform::suppress_hard_error_dialogs();
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // 托盘最早建出来：加载期间先转圈，等前端首屏就绪再换正常图标。
            install_tray(app)?;
            crate::app_update::initialize(app.handle().clone());
            std::thread::spawn(crate::commands::warm_autostart_cache);
        // 清掉上次异常退出可能残留的修饰键（会影响输入法中英文状态）。
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(800));
            crate::commands::release_stuck_modifiers();
        });
            // 开机自启登记的命令行带 --tray：登录后直接待在托盘里，不弹主窗口。
            let start_in_tray = std::env::args().any(|arg| arg == "--tray");
            // 调试端口按设置决定：只绑 127.0.0.1；改动后需要重启应用。
            let mut builder = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("VOXLINE")
            // 自绘标题栏：原生边框去掉，标题栏跟着主题走。
            .decorations(false)
            .transparent(false)
            // 和原项目设置窗口同一尺寸，固定不可缩放。
            .inner_size(880.0, 720.0)
            .visible(!start_in_tray)
            .resizable(false);
            let main = builder.build()?;
            // 运行时再设一次图标：开发构建不会把 .ico 编进 exe，任务栏要它。
            set_window_icon(main.hwnd()?.0.cast());
            install_titlebar_drag(main.hwnd()?.0.cast());
            if let Err(error) = voice_hid::install(main.hwnd()?.0.cast()) {
                eprintln!("[voxline] RC003 Raw Input unavailable; ATVV fallback only: {error}");
            }
            // 键盘集合 HidHide 拦不住，靠低层钩子吞；没屏蔽目标时钩子直接放行。
            key_shield::install();
            // 上次屏蔽过的设备：隐藏列表在驱动里，守护线程、钩子和直读要重新拉起。
            // 只恢复选中的 HID 设备，不回退到别的设备。
            let shield_handle = app.handle().clone();
            std::thread::spawn(move || {
                crate::commands::restore_hidhide();
                crate::commands::restore_hid_device(&shield_handle);
            });
            // 关闭主窗体只是隐藏；真正退出走托盘菜单的「完全退出」。
            let handle = app.handle().clone();
            main.on_window_event(move |event| {
                use tauri::Manager;
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        if let Some(window) = handle.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                    tauri::WindowEvent::Destroyed => {
                        use tauri::Manager;
                        if let Some(simulator) = handle.get_webview_window("simulator") {
                            let _ = simulator.close();
                        }
                    }
                    _ => {}
                }
            });
            crate::overlay::start();
            // 语音待命（连接、退避重试、按醒抢连）在 Rust 侧跑，窗口只是配置界面。
            voice::start_standby_if_allowed(app.handle().clone());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            kd_set_language,
            kd_app_ready,
            app_update::kd_update_state,
            app_update::kd_update_check,
            app_update::kd_update_install,
            commands::read_bindings,
            commands::kd_send_keys,
            commands::kd_model_id,
            commands::kd_last_signal_device,
            commands::kd_adopt_device_model,
            commands::kd_image_data_url,
            uia_probe::kd_probe_start,
            uia_probe::kd_probe_stop,
            commands::kd_send_text,
            commands::kd_launch_app,
            commands::kd_start_drag,
            commands::kd_key_event,
            commands::kd_open_simulator,
            commands::kd_close_simulator,
            commands::kd_check_environment,
            commands::kd_set_binding,
            commands::kd_clear_binding,
            commands::kd_install_hidhide,
            commands::kd_hidhide_needed,
            commands::kd_get_app_settings,
            commands::kd_ime_list,
            commands::kd_ime_current,
            commands::kd_ime_switch,
            commands::kd_save_app_settings,
            commands::kd_backup_config,
            commands::kd_restore_config,
            commands::kd_list_custom_devices,
            commands::kd_add_custom_device,
            commands::kd_delete_custom_device,
            commands::kd_device_photo,
            commands::kd_set_custom_device_buttons,
            commands::kd_device_input,
            commands::kd_set_device_input,
            commands::kd_rename_custom_device,
            commands::kd_set_device_photo,
            commands::kd_set_device_photo_data,
            voice::kd_voice_devices,
            voice::kd_bluetooth_cycle,
            voice::kd_voice_start,
            voice::kd_voice_stop,
            voice::kd_voice_standby,
            voice::kd_voice_standby_start,
            voice::kd_voice_open_mic,
            voice::kd_voice_close_mic,
            voice::kd_voice_extend,
            voice::kd_voice_status,
            voice::kd_voice_selftest,
            commands::kd_start_signal_watch,
            commands::kd_stop_signal_watch,
            commands::kd_start_raw_signal_watch,
            commands::kd_stop_raw_signal_watch,
            commands::kd_list_scripts,
            commands::kd_rename_script,
            commands::kd_delete_script,
            commands::kd_set_dispatch_muted,
            commands::kd_app_profiles,
            commands::kd_save_app_profile,
            commands::kd_delete_app_profile,
            commands::kd_app_bindings,
            commands::kd_set_app_binding,
            commands::kd_foreground_process,
            commands::kd_trace,
            commands::kd_read_event_log,
            commands::kd_clear_event_log,
            commands::kd_running_apps,
            commands::kd_app_icon,
            commands::kd_system_mic_toggle,
            commands::kd_remote_voice_toggle,
            commands::kd_audio_bus_state,
            commands::kd_voice_input_toggle,
            commands::kd_release_modifiers,
            commands::kd_modifier_state,
            commands::kd_mic_inputs,
            commands::kd_asr_status,
            commands::kd_recording_overlay,
            commands::kd_asr_install,
            commands::kd_asr_install_status,
            commands::kd_asr_uninstall,
            commands::kd_hid_devices,
            commands::kd_hid_connect,
            commands::kd_hid_status,
            commands::kd_hid_stop,
            commands::kd_stop_listening,
            commands::kd_hid_reconnect,
            commands::kd_hid_disconnect,
            commands::kd_local_asr_toggle,
            commands::kd_hidhide_status,
            commands::kd_hidhide_instance,
            commands::kd_hidhide_shield,
            commands::kd_hidhide_uninstall,
            commands::kd_set_default_mic,
            commands::kd_use_virtual_mic,
            commands::kd_audio_endpoints,
            commands::kd_output_devices,
            commands::kd_take_installer_language,
            commands::kd_audio_install_cable,
            commands::kd_open_mic_privacy,
            commands::kd_open_uninstall_settings,
            commands::kd_open_preset_url,
            commands::kd_find_uninstaller,
            commands::kd_run_uninstaller,
            commands::kd_input_devices,
            commands::kd_autostart_state,
            commands::kd_set_autostart,
            commands::kd_system_mic_state,
            uia::kd_ui_buttons,
            uia::kd_ui_click,
            uia::kd_foreground_title,
            uia::kd_uia_dump,
            uia::kd_uia_tree,
            uia::kd_uia_from_point,
            uia::kd_uia_find,
            uia::kd_uia_invoke,
            uia::kd_uia_focus,
            uia::kd_uia_alive,
            voice_detect_cmds::voice_detect_start,
            voice_detect_cmds::voice_detect_status,
            voice_detect_cmds::voice_detect_cancel,
            voice_detect_cmds::voice_key_apply,
            uia::kd_uia_window,
            uia::kd_uia_find_in,
            uia::kd_uia_value,
            uia::kd_uia_find_type,
            uia::kd_uia_find_all,
            uia::kd_uia_children,
            uia::kd_uia_windows,
            uia::kd_uia_click,
            uia::kd_uia_parent,
            uia::kd_uia_rect,
            uia::kd_uia_expand_state,
            uia::kd_uia_set_expanded,
            commands::kd_read_script,
            commands::kd_write_script,
            commands::kd_run_script,
            commands::kd_stop_script
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|_, event| {
            if matches!(event, tauri::RunEvent::Exit) {
                voice::shutdown();
                // 「系统拾音」按住模式下可能还压着 ctrl+win：退出前抬起来，
                // 否则用户之后打字会变成各种系统快捷键。
                crate::commands::release_stuck_modifiers();
            }
        });
}

#[cfg(test)]
mod tray_loading_tests {
    use super::*;

    #[test]
    fn render_tray_loading_frames() {
        let base = image::load_from_memory(include_bytes!("../icons/32x32.png"))
            .expect("icon")
            .to_rgba8();
        for step in 0..TRAY_LOADING_FRAMES.len() {
            let frame = tray_loading_frame(&base, step);
            let path = std::env::temp_dir().join(format!("voxline-tray-frame-{step}.png"));
            image::save_buffer(
                &path,
                frame.rgba(),
                frame.width(),
                frame.height(),
                image::ColorType::Rgba8,
            )
            .expect("save frame");
            eprintln!("{} -> {}", TRAY_LOADING_FRAMES[step], path.display());
        }
        let normal = tray_normal_frame(&base);
        let path = std::env::temp_dir().join("voxline-tray-frame-normal.png");
        image::save_buffer(
            &path,
            normal.rgba(),
            normal.width(),
            normal.height(),
            image::ColorType::Rgba8,
        )
        .expect("save normal frame");
        eprintln!("normal -> {}", path.display());
    }
}
