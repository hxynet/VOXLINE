//! 运行中的应用与图标：给「应用级映射」选应用用。
//!
//! - `running_apps`：枚举有可见窗口的进程（去重），带标题。
//! - `app_icon`：用 Shell 的小图标接口取 32×32 图标，转成 PNG data URL。

use std::collections::HashSet;

use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct RunningApp {
    pub process: String,
    pub path: String,
    pub title: String,
    /// 窗口面积：同一进程有多个窗口时，用它挑「主窗口」（悬浮球那类小窗会被排掉）
    #[serde(skip)]
    pub area: i64,
}

pub(crate) fn process_path(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buffer = [0u16; 512];
        let mut size = buffer.len() as u32;
        let ok =
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, buffer.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..size as usize]))
    }
}

/// 有可见顶层窗口的进程；同一个进程只留一条，优先留标题最长的那个。
pub fn running_apps() -> Vec<RunningApp> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible,
    };

    unsafe extern "system" fn callback(window: HWND, lparam: LPARAM) -> BOOL {
        let list = &mut *(lparam as *mut Vec<RunningApp>);
        if IsWindowVisible(window) == 0 {
            return 1;
        }
        let length = GetWindowTextLengthW(window);
        if length <= 0 {
            return 1;
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(window, buffer.as_mut_ptr(), buffer.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let title = String::from_utf16_lossy(&buffer[..copied as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(window, &mut pid);
        if pid == 0 {
            return 1;
        }
        let Some(path) = process_path(pid) else {
            return 1;
        };
        let process = path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(path.as_str())
            .to_ascii_lowercase();
        if process.is_empty() {
            return 1;
        }
        let mut rect = windows_sys::Win32::Foundation::RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let area = if GetWindowRect(window, &mut rect) != 0 {
            i64::from(rect.right - rect.left).max(0) * i64::from(rect.bottom - rect.top).max(0)
        } else {
            0
        };
        list.push(RunningApp {
            process,
            path,
            title: title.trim().to_string(),
            area,
        });
        1
    }

    let mut collected: Vec<RunningApp> = Vec::new();
    unsafe {
        EnumWindows(Some(callback), &mut collected as *mut Vec<RunningApp> as LPARAM);
    }

    let mut seen = HashSet::new();
    let mut result: Vec<RunningApp> = Vec::new();
    for app in collected {
        if app.title.is_empty() || app.title == "Program Manager" {
            continue;
        }
        if !seen.insert(app.process.clone()) {
            // 同一进程多个窗口：优先留面积最大的那个（主窗口），
            // 避免「程小帮」被「程小帮悬浮球」这种小窗顶掉。
            if let Some(existing) = result.iter_mut().find(|entry| entry.process == app.process) {
                if app.area > existing.area
                    || (app.area == existing.area && app.title.len() > existing.title.len())
                {
                    existing.title = app.title;
                    existing.area = app.area;
                }
            }
            continue;
        }
        result.push(app);
    }
    result.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    result
}

/// 取 exe 的图标，返回 PNG data URL（取不到返回 None）。
pub fn app_icon(path: &str) -> Option<String> {
    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, ICONINFO};

    if path.trim().is_empty() {
        return None;
    }
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut info: SHFILEINFOW = std::mem::zeroed();
        let ok = SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        );
        if ok == 0 || info.hIcon.is_null() {
            return None;
        }
        let icon = info.hIcon;
        let mut icon_info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon, &mut icon_info) == 0 {
            DestroyIcon(icon);
            return None;
        }
        let color = icon_info.hbmColor;
        let mask = icon_info.hbmMask;

        let mut bitmap: BITMAP = std::mem::zeroed();
        let got = GetObjectW(
            color as HGDIOBJ,
            std::mem::size_of::<BITMAP>() as i32,
            &mut bitmap as *mut BITMAP as *mut core::ffi::c_void,
        );
        if got == 0 {
            DeleteObject(color as HGDIOBJ);
            DeleteObject(mask as HGDIOBJ);
            DestroyIcon(icon);
            return None;
        }
        let width = bitmap.bmWidth.max(1);
        let height = bitmap.bmHeight.max(1);

        let mut header: BITMAPINFO = std::mem::zeroed();
        header.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        header.bmiHeader.biWidth = width;
        // 负高度：要自上而下的行序。
        header.bmiHeader.biHeight = -height;
        header.bmiHeader.biPlanes = 1;
        header.bmiHeader.biBitCount = 32;
        header.bmiHeader.biCompression = BI_RGB as u32;

        let mut buffer = vec![0u8; (width * height * 4) as usize];
        let dc = GetDC(std::ptr::null_mut());
        let lines = GetDIBits(
            dc,
            color,
            0,
            height as u32,
            buffer.as_mut_ptr() as *mut core::ffi::c_void,
            &mut header,
            DIB_RGB_COLORS,
        );
        ReleaseDC(std::ptr::null_mut(), dc);
        DeleteObject(color as HGDIOBJ);
        DeleteObject(mask as HGDIOBJ);
        DestroyIcon(icon);
        if lines == 0 {
            return None;
        }

        // BGRA → RGBA，同时把全透明的角落修成透明（图标底色多为纯黑）。
        let mut rgba = Vec::with_capacity(buffer.len());
        let mut any_alpha = false;
        for pixel in buffer.chunks_exact(4) {
            let (b, g, r, a) = (pixel[0], pixel[1], pixel[2], pixel[3]);
            if a != 0 {
                any_alpha = true;
            }
            rgba.extend_from_slice(&[r, g, b, a]);
        }
        if !any_alpha {
            for pixel in rgba.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }

        let image = image::RgbaImage::from_raw(width as u32, height as u32, rgba)?;
        let mut png = Vec::new();
        {
            use image::ImageEncoder;
            let encoder = image::codecs::png::PngEncoder::new(&mut png);
            encoder
                .write_image(
                    image.as_raw(),
                    width as u32,
                    height as u32,
                    image::ExtendedColorType::Rgba8,
                )
                .ok()?;
        }
        use base64::Engine;
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        Some(format!("data:image/png;base64,{encoded}"))
    }
}
