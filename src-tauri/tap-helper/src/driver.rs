//! HID-over-GATT 驱动回调定位：让 agent 按**设备身份**（蓝牙 MAC）绑定，而不是按报文形状。
//!
//! 报告在驱动里产生：UMDF 驱动 `microsoft.bluetooth.profiles.hidovergatt.dll` 的
//! `HogpGattAdapter::OnReportValueChanged` 回调第一个参数是适配器对象（里面带 MAC），
//! 第三个参数是报告缓冲对象。回调地址按 RVA 定位：
//! 1. 先查已验证构建表（DLL 的 SHA-256 → RVA）；
//! 2. 否则读 PE 调试目录拿 PDB 标识，从微软公开符号服务器下载 PDB，用 dbghelp 枚举符号。
//!
//! 地址必须来自该构建本身的符号或实测，不能猜 —— 钩错函数会读到别人的报告。

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// 回调符号名（dbghelp 枚举出来的是未修饰名）。
const SYMBOL: &str =
    "Microsoft::Bluetooth::Profiles::HidOverGatt::HogpGattAdapter::OnReportValueChanged";

/// 已验证构建：DLL 的 SHA-256 → 回调 RVA（取自该构建的公开 PDB）。
const KNOWN_BUILD_RVAS: [(&str, u32); 3] = [
    ("8a18571ddfa447bd590354ccdf7800b815a098806359ab195d395158f9d07cc5", 0x12_FCC),
    ("63633289822aa0157adb32e0ec062bf0f3cb31db25bdfc92eb8e39cea0a5475a", 0x18_DAC),
    // 本机（Windows 11 26100）实测：RVA 由公开 PDB 解析得到，符号
    // Microsoft::Bluetooth::Profiles::HidOverGatt::HogpGattAdapter::OnReportValueChanged。
    ("d628c3a9c6b34e51d79f91c204a787ad6a598f863bf24395e612fbfd3bbe0b87", 0x15_7FC),
];

/// 公开符号服务器：`<pdb 名>/<GUID><Age>/<pdb 名>`。
const SYMBOL_SERVER: &str = "https://msdl.microsoft.com/download/symbols";
/// PDB 体积上限：hidovergatt 的 PDB 很小，超出就说明下到了别的东西。
const PDB_MAX_BYTES: u64 = 2 * 1024 * 1024;
const PDB_MIN_BYTES: u64 = 100 * 1024;
const PDB_MAGIC: &[u8] = b"Microsoft C/C++ MSF 7.00";

pub struct Callback {
    pub module: PathBuf,
    pub rva: u32,
    pub sha256: String,
    /// 地址来源：已验证构建表 / 公开 PDB。
    pub source: &'static str,
}

pub fn module_path() -> PathBuf {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
    PathBuf::from(root).join(r"System32\drivers\umdf\microsoft.bluetooth.profiles.hidovergatt.dll")
}

fn sha256_file(path: &Path) -> Result<String, String> {
    let data = std::fs::read(path).map_err(|error| format!("read_dll: {error}"))?;
    Ok(format!("{:x}", Sha256::digest(&data)))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..at + 4)
        .map(|bytes| u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    data.get(at..at + 2)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// PE 节区：虚拟地址 + 大小 + 原始数据位置 + 是否可执行。
struct Section {
    virtual_address: u32,
    virtual_size: u32,
    raw_pointer: u32,
    raw_size: u32,
    executable: bool,
}

struct Image {
    data: Vec<u8>,
    sections: Vec<Section>,
    /// 调试目录的 RVA + 长度。
    debug_directory: Option<(u32, u32)>,
}

impl Image {
    fn parse(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|error| format!("read_dll: {error}"))?;
        let pe = u32_at(&data, 0x3c).ok_or("not_pe")? as usize;
        if data.get(pe..pe + 4) != Some(b"PE\0\0") {
            return Err("not_pe".into());
        }
        let sections_count = u16_at(&data, pe + 6).ok_or("not_pe")? as usize;
        let optional_size = u16_at(&data, pe + 20).ok_or("not_pe")? as usize;
        let optional = pe + 24;
        let magic = u16_at(&data, optional).ok_or("not_pe")?;
        // PE32+ 的数据目录从可选头偏移 112 开始（PE32 是 96），第 6 项是调试目录。
        let directories = optional + if magic == 0x20b { 112 } else { 96 };
        let debug_directory = match (u32_at(&data, directories + 6 * 8), u32_at(&data, directories + 6 * 8 + 4)) {
            (Some(rva), Some(size)) if rva != 0 && size != 0 => Some((rva, size)),
            _ => None,
        };
        let table = optional + optional_size;
        let mut sections = Vec::with_capacity(sections_count);
        for index in 0..sections_count {
            let at = table + index * 40;
            let characteristics = u32_at(&data, at + 36).ok_or("not_pe")?;
            sections.push(Section {
                virtual_size: u32_at(&data, at + 8).ok_or("not_pe")?,
                virtual_address: u32_at(&data, at + 12).ok_or("not_pe")?,
                raw_size: u32_at(&data, at + 16).ok_or("not_pe")?,
                raw_pointer: u32_at(&data, at + 20).ok_or("not_pe")?,
                // IMAGE_SCN_MEM_EXECUTE
                executable: characteristics & 0x2000_0000 != 0,
            });
        }
        Ok(Self {
            data,
            sections,
            debug_directory,
        })
    }

    /// RVA → 文件偏移（只有落在原始数据范围内才算）。
    fn offset_of(&self, rva: u32) -> Option<usize> {
        self.sections.iter().find_map(|section| {
            let size = section.virtual_size.max(section.raw_size);
            if rva < section.virtual_address || rva >= section.virtual_address + size {
                return None;
            }
            let delta = rva - section.virtual_address;
            (delta < section.raw_size).then(|| (section.raw_pointer + delta) as usize)
        })
    }

    /// 回调地址必须落在可执行节里，否则就是钩错地方了。
    fn is_executable(&self, rva: u32) -> bool {
        self.sections.iter().any(|section| {
            let size = section.virtual_size.max(section.raw_size);
            section.executable
                && rva >= section.virtual_address
                && rva < section.virtual_address + size
        })
    }

    /// RSDS 调试记录 → (PDB 名, 符号服务器索引 = 规范 GUID 十六进制 + Age 十六进制)。
    fn pdb_identity(&self) -> Result<(String, String), String> {
        let (rva, size) = self.debug_directory.ok_or("no_debug_directory")?;
        let base = self.offset_of(rva).ok_or("debug_directory_unmapped")?;
        for index in 0..((size / 28).max(1) as usize) {
            let at = base + index * 28;
            // IMAGE_DEBUG_TYPE_CODEVIEW
            if u32_at(&self.data, at + 12) != Some(2) {
                continue;
            }
            // IMAGE_DEBUG_DIRECTORY：+16 SizeOfData，+20 AddressOfRawData，+24 PointerToRawData。
            let length = u32_at(&self.data, at + 16).ok_or("codeview_truncated")? as usize;
            let raw = u32_at(&self.data, at + 24).ok_or("codeview_truncated")? as usize;
            if length < 28 || self.data.len() < raw + length || &self.data[raw..raw + 4] != b"RSDS" {
                continue;
            }
            let guid = uuid::Uuid::from_bytes_le(
                self.data[raw + 4..raw + 20]
                    .try_into()
                    .map_err(|_| "codeview_truncated".to_string())?,
            );
            let age = u32_at(&self.data, raw + 20).ok_or("codeview_truncated")?;
            let name = self.data[raw + 24..raw + length]
                .split(|byte| *byte == 0)
                .next()
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .filter(|name| name.to_ascii_lowercase().ends_with(".pdb"))
                .ok_or("pdb_name_invalid")?;
            let index = format!("{}{:X}", guid.simple().to_string().to_uppercase(), age);
            return Ok((name.to_string(), index));
        }
        Err("no_codeview_record".into())
    }
}

fn cache_root() -> Result<PathBuf, String> {
    let local = std::env::var("LOCALAPPDATA").map_err(|_| "no_localappdata".to_string())?;
    Ok(PathBuf::from(local).join("VOXLINE").join("HidSymbols"))
}

/// 系统代理（代理软件常常只开「系统代理」，直连会超时）。
fn system_proxy() -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    };
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let path = wide(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    unsafe {
        let mut key: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut key) != ERROR_SUCCESS {
            return None;
        }
        let mut enabled = 0u32;
        let mut size = 4u32;
        let mut kind = 0u32;
        let enable_name = wide("ProxyEnable");
        let enabled_ok = RegQueryValueExW(
            key,
            enable_name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            (&mut enabled as *mut u32).cast(),
            &mut size,
        ) == ERROR_SUCCESS;
        let mut buffer = vec![0u8; 512];
        let mut length = buffer.len() as u32;
        let server_name = wide("ProxyServer");
        let server_ok = RegQueryValueExW(
            key,
            server_name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buffer.as_mut_ptr(),
            &mut length,
        ) == ERROR_SUCCESS;
        RegCloseKey(key);
        if !enabled_ok || enabled == 0 || !server_ok || length < 2 {
            return None;
        }
        let units: Vec<u16> = buffer[..length as usize]
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .take_while(|unit| *unit != 0)
            .collect();
        let server = String::from_utf16_lossy(&units);
        // `ProxyServer` 可能是 `host:port`，也可能是 `http=host:port;https=host:port`。
        let picked = server
            .split(';')
            .find_map(|part| {
                let (scheme, value) = part.split_once('=')?;
                (scheme.trim().eq_ignore_ascii_case("https")
                    || scheme.trim().eq_ignore_ascii_case("http"))
                .then(|| value.trim().to_string())
            })
            .unwrap_or_else(|| server.trim().to_string());
        (!picked.is_empty()).then(|| {
            if picked.contains("://") {
                picked
            } else {
                format!("http://{picked}")
            }
        })
    }
}

fn download_pdb(url: &str, target: &Path, proxy: Option<&str>) -> bool {
    let curl = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()))
        .join("System32")
        .join("curl.exe");
    let temporary = target.with_extension(format!("{}.tmp", std::process::id()));
    let mut command = std::process::Command::new(curl);
    if let Some(proxy) = proxy {
        command.arg("--proxy").arg(proxy);
    }
    let status = command
        .args([
            "--location",
            "--silent",
            "--show-error",
            "--connect-timeout",
            "4",
            "--max-time",
            "15",
            "--max-filesize",
            &PDB_MAX_BYTES.to_string(),
            "--output",
        ])
        .arg(&temporary)
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        // DETACHED_PROCESS：不要控制台，也就不会拉起 conhost。
        .creation_flags(0x0000_0008)
        .status();
    let good = status.map(|status| status.success()).unwrap_or(false)
        && temporary
            .metadata()
            .map(|meta| (PDB_MIN_BYTES..=PDB_MAX_BYTES).contains(&meta.len()))
            .unwrap_or(false)
        && std::fs::read(&temporary)
            .map(|data| data.len() >= PDB_MAGIC.len() && &data[..PDB_MAGIC.len()] == PDB_MAGIC)
            .unwrap_or(false);
    if good && std::fs::rename(&temporary, target).is_ok() {
        true
    } else {
        let _ = std::fs::remove_file(&temporary);
        false
    }
}

/// 备好 PDB：本地缓存里有就直接用，否则从公开符号服务器下（先系统代理，再直连）。
fn ensure_pdb(name: &str, index: &str) -> Result<PathBuf, String> {
    let target = cache_root()?.join(name).join(index).join(name);
    if target.is_file() {
        return Ok(target);
    }
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("pdb_cache: {error}"))?;
    }
    let url = format!("{SYMBOL_SERVER}/{name}/{index}/{name}");
    let proxy = system_proxy();
    for candidate in [proxy.as_deref(), None] {
        if download_pdb(&url, &target, candidate) {
            return Ok(target);
        }
    }
    Err("pdb_unavailable".into())
}

/// 用 dbghelp 枚举模块符号，找回调的 RVA。
fn symbol_rva(module: &Path, search_path: &Path) -> Result<u32, String> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::BOOL;
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SymCleanup, SymEnumSymbolsW, SymInitializeW, SymLoadModuleExW, SymSetOptions,
        PSYM_ENUMERATESYMBOLS_CALLBACKW, SYMBOL_INFOW, SYMOPT_DEFERRED_LOADS, SYMOPT_UNDNAME,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    unsafe extern "system" fn collect(
        info: *const SYMBOL_INFOW,
        _size: u32,
        context: *const c_void,
    ) -> BOOL {
        let matches = &mut *(context as *mut Vec<u64>);
        let info = &*info;
        let name = std::slice::from_raw_parts(info.Name.as_ptr(), info.NameLen as usize);
        // NameLen 有时把结尾的 NUL 算进去，比较前先去掉。
        let name = String::from_utf16_lossy(name);
        let name = name.trim_end_matches('\0');
        // 调试用：VOXLINE_DRIVER_SYMBOLS=1 时把相关符号名打出来，确认 PDB 里的真实名字。
        if std::env::var_os("VOXLINE_DRIVER_SYMBOLS").is_some()
            && (name.contains("Report") || name.contains("Hogp"))
        {
            eprintln!("[driver] symbol: {name} @ 0x{:X}", info.Address);
        }
        if name == SYMBOL {
            matches.push(info.Address);
        }
        1
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe {
        let process = GetCurrentProcess();
        SymSetOptions(SYMOPT_UNDNAME | SYMOPT_DEFERRED_LOADS);
        let search = wide(&search_path.to_string_lossy());
        if SymInitializeW(process, search.as_ptr(), 0) == 0 {
            return Err("sym_initialize_failed".into());
        }
        let image = wide(&module.to_string_lossy());
        let base = SymLoadModuleExW(
            process,
            std::ptr::null_mut(),
            image.as_ptr(),
            std::ptr::null(),
            0,
            0,
            std::ptr::null(),
            0,
        );
        if base == 0 {
            SymCleanup(process);
            return Err("sym_load_module_failed".into());
        }
        let mut matches: Vec<u64> = Vec::new();
        let callback: PSYM_ENUMERATESYMBOLS_CALLBACKW = Some(collect);
        SymEnumSymbolsW(
            process,
            base,
            std::ptr::null(),
            callback,
            (&mut matches as *mut Vec<u64>).cast(),
        );
        SymCleanup(process);
        // 同一个名字只应有一个实现；多个就说明符号名不够精确，宁可不钩。
        match matches.as_slice() {
            [address] => u32::try_from(address - base).map_err(|_| "rva_out_of_range".to_string()),
            [] => Err("symbol_not_found".into()),
            _ => Err("symbol_ambiguous".into()),
        }
    }
}

/// 定位回调：已验证构建表 → 公开 PDB。
pub fn resolve() -> Result<Callback, String> {
    let module = module_path();
    if !module.is_file() {
        return Err("driver_module_missing".into());
    }
    let sha256 = sha256_file(&module)?;
    let image = Image::parse(&module)?;

    if let Some((_, rva)) = KNOWN_BUILD_RVAS.iter().find(|(known, _)| *known == sha256) {
        if !image.is_executable(*rva) {
            return Err("known_rva_not_executable".into());
        }
        return Ok(Callback {
            module,
            rva: *rva,
            sha256,
            source: "known_build",
        });
    }

    let (name, index) = image.pdb_identity()?;
    let root = cache_root()?;
    ensure_pdb(&name, &index)?;
    let rva = symbol_rva(&module, &root)?;
    if !image.is_executable(rva) {
        return Err("pdb_rva_not_executable".into());
    }
    Ok(Callback {
        module,
        rva,
        sha256,
        source: "public_pdb",
    })
}
