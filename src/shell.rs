//! 对 Windows Shell / GDI API 的轻量安全封装。
//!
//! 项目中与 Win32 打交道的 `unsafe` 代码全部集中在这里（另有
//! `everything.rs` 中的动态加载器）。其余模块只接触 Rust 类型。

use std::cmp::Ordering;
use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::egui::ColorImage;
use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::{FILETIME, HWND, SYSTEMTIME};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
};
use windows_sys::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, SHFileOperationW, SHGetFileInfoW, SHGetKnownFolderIDList,
    SHObjectProperties, SHOP_FILEPATH,
    SHGetKnownFolderPath, SHGetStockIconInfo, SHFILEINFOW, SHFILEOPSTRUCTW, SHSTOCKICONINFO,
    FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHGFI_ICON,
    SHGFI_LARGEICON, SHGFI_PIDL, SHGFI_USEFILEATTRIBUTES, SHGSI_ICON, SHGSI_LARGEICON,
    SIID_DRIVEFIXED, SIID_DRIVENET, SIID_DRIVENETDISABLED, StrCmpLogicalW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, ICONINFO, SW_SHOWNORMAL,
};

use crate::model::{DriveInfo, Entry, EntryKind, IconKey, KnownIcon};

const DRIVE_REMOTE: u32 = 4;

// ---------------------------------------------------------------------------
// 小型辅助函数
// ---------------------------------------------------------------------------

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide_buf(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

fn ptr_to_string(ptr: *const u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
    }
}

// ---------------------------------------------------------------------------
// 已知文件夹与自然排序
// ---------------------------------------------------------------------------

pub fn known_folder_path(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let mut raw: *mut u16 = std::ptr::null_mut();
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw);
        if hr < 0 || raw.is_null() {
            return None;
        }
        let path = ptr_to_string(raw);
        CoTaskMemFree(raw as *const c_void);
        if path.is_empty() {
            None
        } else {
            Some(PathBuf::from(path))
        }
    }
}

/// 与资源管理器一致的自然排序（不区分大小写）。
pub fn compare_logical(a: &str, b: &str) -> Ordering {
    let wa = wide(a);
    let wb = wide(b);
    let r = unsafe { StrCmpLogicalW(wa.as_ptr(), wb.as_ptr()) };
    r.cmp(&0)
}

// ---------------------------------------------------------------------------
// HICON 转 ColorImage
// ---------------------------------------------------------------------------

/// 将 HICON 转换为 RGBA 图像并销毁图标句柄。
///
/// 通过 `GetDIBits` 读取图标的彩色位图，并对没有 Alpha 通道的旧图标
/// 使用 AND 掩码计算透明度。
unsafe fn hicon_to_image(hicon: *mut c_void) -> Option<ColorImage> {
    if hicon.is_null() {
        return None;
    }
    let result = (|| {
        let mut info: ICONINFO = zeroed();
        if GetIconInfo(hicon, &mut info) == 0 {
            return None;
        }
        let cleanup = |info: &ICONINFO| {
            if !info.hbmColor.is_null() {
                DeleteObject(info.hbmColor as _);
            }
            if !info.hbmMask.is_null() {
                DeleteObject(info.hbmMask as _);
            }
        };
        if info.hbmColor.is_null() {
            cleanup(&info);
            return None;
        }
        let mut bmp: BITMAP = zeroed();
        if GetObjectW(
            info.hbmColor as _,
            size_of::<BITMAP>() as i32,
            &mut bmp as *mut _ as *mut c_void,
        ) == 0
        {
            cleanup(&info);
            return None;
        }
        let w = bmp.bmWidth.max(0) as usize;
        let h = bmp.bmHeight.max(0) as usize;
        if w == 0 || h == 0 || w > 512 || h > 512 {
            cleanup(&info);
            return None;
        }

        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            cleanup(&info);
            return None;
        }

        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut pixels = vec![0u8; w * h * 4];
        let lines = GetDIBits(
            hdc,
            info.hbmColor as _,
            0,
            h as u32,
            pixels.as_mut_ptr() as *mut c_void,
            &mut bi,
            DIB_RGB_COLORS,
        );

        if lines == 0 {
            ReleaseDC(std::ptr::null_mut(), hdc);
            cleanup(&info);
            return None;
        }

        // BGRA 转 RGBA，同时检查图标是否带有 Alpha 通道。
        let has_alpha = pixels.chunks_exact(4).any(|p| p[3] != 0);
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        if !has_alpha && !info.hbmMask.is_null() {
            let mut bi_mask: BITMAPINFO = zeroed();
            bi_mask.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            };
            let mut mask = vec![0u8; w * h * 4];
            let ok = GetDIBits(
                hdc,
                info.hbmMask as _,
                0,
                h as u32,
                mask.as_mut_ptr() as *mut c_void,
                &mut bi_mask,
                DIB_RGB_COLORS,
            );
            if ok != 0 {
                for i in 0..w * h {
                    let transparent = mask[i * 4] != 0 || mask[i * 4 + 1] != 0 || mask[i * 4 + 2] != 0;
                    pixels[i * 4 + 3] = if transparent { 0 } else { 255 };
                }
            } else {
                for px in pixels.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }
        } else if !has_alpha {
            for px in pixels.chunks_exact_mut(4) {
                px[3] = 255;
            }
        }

        ReleaseDC(std::ptr::null_mut(), hdc);
        cleanup(&info);
        Some(ColorImage::from_rgba_unmultiplied([w, h], &pixels))
    })();
    DestroyIcon(hicon);
    result
}

/// Shell 图标缓存预热：进程内第一次 `SHGetFileInfoW` 会初始化系统图标缓存，
/// 多线程冷启动并发调用时偶尔返回空图标。所有工作线程在首次提取前都经过这里，
/// `OnceLock` 保证只串行化这一次，之后的提取完全并行。
static ICON_CACHE_WARM: OnceLock<()> = OnceLock::new();

fn warm_icon_cache() {
    ICON_CACHE_WARM.get_or_init(|| unsafe {
        // 用不访问磁盘的伪路径预热，避免在网络路径上卡住。
        let w = wide("folder");
        let mut sfi: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            w.as_ptr(),
            FILE_ATTRIBUTE_DIRECTORY,
            &mut sfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok != 0 && !sfi.hIcon.is_null() {
            DestroyIcon(sfi.hIcon);
        }
    });
}

/// 加载真实文件系统路径的系统图标（32×32 大图标）。
///
/// 不再持有全局锁：提取完全并行，失败时做两次短重试（5ms / 10ms），
/// 失败路径不再用长睡眠拖慢整条管线。
pub fn icon_for_path(path: &Path) -> Option<ColorImage> {
    warm_icon_cache();
    let w = wide(&path.to_string_lossy());
    unsafe {
        let mut sfi: SHFILEINFOW = zeroed();
        for attempt in 0..3 {
            sfi = zeroed();
            let ok = SHGetFileInfoW(
                w.as_ptr(),
                0,
                &mut sfi,
                size_of::<SHFILEINFOW>() as u32,
                SHGFI_ICON | SHGFI_LARGEICON,
            );
            if ok != 0 && !sfi.hIcon.is_null() {
                if let Some(image) = hicon_to_image(sfi.hIcon) {
                    return Some(image);
                }
            }
            if attempt < 2 {
                std::thread::sleep(std::time::Duration::from_millis(5 * (attempt + 1) as u64));
            }
        }
        None
    }
}

/// 通过 PIDL 加载已知文件夹（如“此电脑”“网络”）的系统图标。
fn icon_for_known_folder(id: &GUID) -> Option<ColorImage> {
    warm_icon_cache();
    unsafe {
        let mut pidl: *mut windows_sys::Win32::UI::Shell::Common::ITEMIDLIST = std::ptr::null_mut();
        let hr = SHGetKnownFolderIDList(id, 0, std::ptr::null_mut(), &mut pidl);
        if hr < 0 || pidl.is_null() {
            return None;
        }
        let mut sfi: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            pidl as *const u16,
            0,
            &mut sfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_PIDL | SHGFI_ICON | SHGFI_LARGEICON,
        );
        CoTaskMemFree(pidl as *const c_void);
        if ok == 0 || sfi.hIcon.is_null() {
            return None;
        }
        hicon_to_image(sfi.hIcon)
    }
}

/// 路径查询失败时的兜底：若路径对应某个系统已知文件夹（主文件夹 / 桌面 /
/// 文档 / 下载 / 图片 / 音乐 / 视频），改用已知文件夹 PIDL 直接取图标。
fn icon_for_known_folder_path(path: &Path) -> Option<ColorImage> {
    use windows_sys::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music,
        FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos,
    };
    let norm = |p: &Path| {
        p.to_string_lossy()
            .trim_end_matches(|c| c == '\\' || c == '/')
            .to_ascii_lowercase()
    };
    let target = norm(path);
    let ids = [
        &FOLDERID_Profile,
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Pictures,
        &FOLDERID_Music,
        &FOLDERID_Videos,
    ];
    for id in ids {
        if let Some(known_path) = known_folder_path(id) {
            if norm(&known_path) == target {
                return icon_for_known_folder(id);
            }
        }
    }
    None
}

/// 仅按扩展名查询图标，不访问文件系统。
pub fn icon_for_file_type(ext: &str, is_dir: bool) -> Option<ColorImage> {
    let dummy = if is_dir {
        "folder".to_owned()
    } else if ext.is_empty() {
        "file".to_owned()
    } else {
        format!("file.{ext}")
    };
    let w = wide(&dummy);
    let attrs = if is_dir {
        FILE_ATTRIBUTE_DIRECTORY
    } else {
        FILE_ATTRIBUTE_NORMAL
    };
    warm_icon_cache();
    unsafe {
        let mut sfi: SHFILEINFOW = zeroed();
        let ok = SHGetFileInfoW(
            w.as_ptr(),
            attrs,
            &mut sfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        );
        if ok == 0 || sfi.hIcon.is_null() {
            return None;
        }
        hicon_to_image(sfi.hIcon)
    }
}

fn icon_stock(siid: i32) -> Option<ColorImage> {
    unsafe {
        let mut info: SHSTOCKICONINFO = zeroed();
        info.cbSize = size_of::<SHSTOCKICONINFO>() as u32;
        let hr = SHGetStockIconInfo(siid, SHGSI_ICON | SHGSI_LARGEICON, &mut info);
        if hr < 0 || info.hIcon.is_null() {
            return None;
        }
        hicon_to_image(info.hIcon)
    }
}

fn icon_stock_drive() -> Option<ColorImage> {
    icon_stock(SIID_DRIVEFIXED)
}

// ---------------------------------------------------------------------------
// 网络驱动器识别（避免向可能阻塞的网络路径请求图标）
// ---------------------------------------------------------------------------

/// 已知的映射网络驱动器盘符，由 `list_drives` 填充。
static NETWORK_DRIVES: Mutex<[bool; 26]> = Mutex::new([false; 26]);

fn set_network_drive(letter: char, is_network: bool) {
    let idx = (letter as u8).to_ascii_uppercase().wrapping_sub(b'A') as usize;
    if idx < 26 {
        NETWORK_DRIVES.lock().unwrap_or_else(|e| e.into_inner())[idx] = is_network;
    }
}

fn is_network_letter(letter: char) -> bool {
    let idx = (letter as u8).to_ascii_uppercase().wrapping_sub(b'A') as usize;
    idx < 26 && NETWORK_DRIVES.lock().unwrap_or_else(|e| e.into_inner())[idx]
}

/// 是否为驱动器根目录（`Z://` 或 `Z:`）。
fn is_drive_root(path: &Path) -> bool {
    match drive_letter_prefix(path) {
        Some(_) => {
            let rest = &path.to_string_lossy()[2..];
            rest.is_empty() || rest == "\\" || rest == "/"
        }
        None => false,
    }
}

/// 路径开头的盘符（如 `Z:`），UNC 路径返回 `None`。
fn drive_letter_prefix(path: &Path) -> Option<char> {
    let s = path.to_string_lossy();
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        Some((bytes[0] as char).to_ascii_uppercase())
    } else {
        None
    }
}

fn is_unc_path(path: &Path) -> bool {
    path.to_string_lossy().starts_with("\\\\")
}

/// 该路径的图标查询是否可能阻塞（UNC 共享或映射网络驱动器）。
/// 界面线程用它把请求放进“慢队列”，不阻塞本地图标。
pub fn is_slow_icon_path(path: &Path) -> bool {
    if is_unc_path(path) {
        return true;
    }
    drive_letter_prefix(path).map(is_network_letter).unwrap_or(false)
}

/// 路径查询失败时的兜底：目录用通用文件夹图标，文件按扩展名取图标。
fn icon_fallback_for_path(path: &Path) -> Option<ColorImage> {
    if path.is_dir() {
        icon_for_file_type("", true)
    } else {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        icon_for_file_type(&ext, false)
    }
}

/// 将任意 `IconKey` 解析为 32×32 RGBA 图像，在图标工作线程中执行。
pub fn load_icon(key: &IconKey) -> ColorImage {
    let image = match key {
        IconKey::Path(path) => {
            // 映射网络驱动器的根目录：优先取真实系统图标（走慢队列，不会拖住本地图标），
            // 失败再退回内置网络驱动器图标；绝不再退回“黄色文件夹”。
            if is_drive_root(path) && drive_letter_prefix(path).map(is_network_letter).unwrap_or(false) {
                icon_for_path(path)
                    .or_else(|| icon_stock(SIID_DRIVENET))
                    .or_else(|| icon_stock(SIID_DRIVENETDISABLED))
                    .or_else(icon_stock_drive)
                    .or_else(|| icon_for_file_type("", true))
            } else {
                icon_for_path(path)
                    .or_else(|| icon_for_known_folder_path(path))
                    .or_else(|| icon_fallback_for_path(path))
            }
        }
        IconKey::FileType { ext, is_dir } => icon_for_file_type(ext, *is_dir),
        IconKey::Known(KnownIcon::ThisPc) => {
            icon_for_known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_ComputerFolder)
        }
        IconKey::Known(KnownIcon::Network) => {
            icon_for_known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_NetworkFolder)
        }
        IconKey::DriveGeneric => icon_stock_drive().or_else(|| icon_for_path(Path::new("C:\\"))),
    };
    image.unwrap_or_else(fallback_icon)
}

/// 系统无法返回图标时使用的 32×32 占位图：圆角蓝白渐变，避免在深色界面上
/// 出现刺眼的纯白方块。
fn fallback_icon() -> ColorImage {
    let mut rgba = vec![0u8; 32 * 32 * 4];
    const LEFT: i32 = 4;
    const RIGHT: i32 = 27;
    const TOP: i32 = 4;
    const BOTTOM: i32 = 27;
    const R: f32 = 6.0;
    for y in TOP..=BOTTOM {
        for x in LEFT..=RIGHT {
            // 圆角裁剪：离矩形角超过半径的像素跳过
            let corner_x = (LEFT + R as i32).min(RIGHT - R as i32);
            let corner_y = (TOP + R as i32).min(BOTTOM - R as i32);
            let dx = if x < corner_x { (corner_x - x) as f32 } else if x > RIGHT - R as i32 { (x - (RIGHT - R as i32)) as f32 } else { 0.0 };
            let dy = if y < corner_y { (corner_y - y) as f32 } else if y > BOTTOM - R as i32 { (y - (BOTTOM - R as i32)) as f32 } else { 0.0 };
            if dx * dx + dy * dy > R * R { continue; }
            let t = (y - TOP) as f32 / (BOTTOM - TOP) as f32;
            let r = (0xe9 as f32 * (1.0 - t) + 0x9d as f32 * t).round() as u8;
            let g = (0xf4 as f32 * (1.0 - t) + 0xc4 as f32 * t).round() as u8;
            let b = (0xff as f32 * (1.0 - t) + 0xef as f32 * t).round() as u8;
            let i = (y as usize * 32 + x as usize) * 4;
            rgba[i..i + 4].copy_from_slice(&[r, g, b, 255]);
        }
    }
    ColorImage::from_rgba_unmultiplied([32, 32], &rgba)
}

/// 在工作线程初始化 COM（线程常驻，无需反初始化）。
pub fn init_worker_com() {
    unsafe {
        CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED as u32);
    }
}

// ---------------------------------------------------------------------------
// 驱动器
// ---------------------------------------------------------------------------

fn reg_string(subkey: &str, value: &str) -> Option<String> {
    let sub = wide(subkey);
    let val = wide(value);
    unsafe {
        let mut size: u32 = 0;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        );
        if status != 0 || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        );
        if status != 0 {
            return None;
        }
        let s = from_wide_buf(&buf);
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
}

/// Windows 会把映射网络驱动器的卷标缓存在 MountPoints2 中，
/// 因此即使共享已断开也能显示“OECT-SSD (Z:)”。
fn cached_network_label(letter: char) -> Option<String> {
    let remote = reg_string(&format!("Network\\{letter}"), "RemotePath")?;
    let key = format!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\MountPoints2\\{}",
        remote.replace('\\', "#")
    );
    reg_string(&key, "_LabelFromReg")
}

fn drive_entry(letter: char) -> Option<Entry> {
    let root = format!("{}:\\", letter);
    let root_w = wide(&root);
    let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
    // 已断开的映射网络驱动器会被 GetDriveTypeW 识别为 DRIVE_NO_ROOT_DIR，
    // 但 HKCU\Network 下仍有映射记录，需要一并显示为“网络位置”。
    let mapped_remote = reg_string(&format!("Network\\{letter}"), "RemotePath").is_some();
    // 0 = 未知，1 = 无根目录；2..=6 为可用驱动器类型。
    let usable_type = (2..=6).contains(&dtype);
    if !usable_type && !mapped_remote {
        set_network_drive(letter, false);
        return None;
    }
    let is_network = dtype == DRIVE_REMOTE || (mapped_remote && !usable_type);
    set_network_drive(letter, is_network);

    let mut free_to_caller: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    let available = usable_type
        && unsafe {
            GetDiskFreeSpaceExW(
                root_w.as_ptr(),
                &mut free_to_caller,
                &mut total,
                &mut total_free,
            ) != 0
        };

    let mut label = String::new();
    let mut filesystem = String::new();
    if available {
        let mut label_buf = [0u16; 261];
        let mut fs_buf = [0u16; 32];
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                label_buf.as_mut_ptr(),
                label_buf.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            )
        };
        if ok != 0 {
            label = from_wide_buf(&label_buf);
            filesystem = from_wide_buf(&fs_buf);
        }
    }
    if label.is_empty() && is_network {
        if let Some(cached) = cached_network_label(letter) {
            label = cached;
        }
    }
    // 条目路径保留驱动器根目录的反斜杠，Win32 API 与显示逻辑
    // 均兼容带反斜杠的形式。
    let path = PathBuf::from(format!("{letter}:\\"));
    let info = DriveInfo {
        letter,
        label,
        filesystem,
        total,
        free: free_to_caller,
        available,
        is_network,
    };
    Some(Entry {
        name: info.display_name(),
        path,
        kind: EntryKind::Drive,
        drive: Some(info),
        size: total,
        modified: None,
        is_hidden: false,
        extension: String::new(),
    })
}

/// 枚举所有逻辑驱动器：本地磁盘在前，网络驱动器在后。
pub fn list_drives() -> Vec<Entry> {
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();
    let mut seen = [false; 26];
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        if let Some(entry) = drive_entry(letter) {
            drives.push(entry);
            seen[i as usize] = true;
        }
    }
    // 某些已断开的映射网络驱动器不会出现在 GetLogicalDrives 中，补充枚举 HKCU\Network。
    for i in 0..26u32 {
        if seen[i as usize] {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        if reg_string(&format!("Network\\{letter}"), "RemotePath").is_some() {
            if let Some(entry) = drive_entry(letter) {
                drives.push(entry);
            }
        }
    }
    drives.sort_by(|a, b| {
        let da = a.drive.as_ref();
        let db = b.drive.as_ref();
        let net_a = da.map(|d| d.is_network).unwrap_or(false);
        let net_b = db.map(|d| d.is_network).unwrap_or(false);
        net_a.cmp(&net_b).then_with(|| {
            da.map(|d| d.letter)
                .cmp(&db.map(|d| d.letter))
        })
    });
    drives
}

// ---------------------------------------------------------------------------
// Shell 操作
// ---------------------------------------------------------------------------

/// 使用默认程序打开文件，或在资源管理器中打开文件夹。
pub fn open_with_shell(path: &Path) -> Result<(), String> {
    let verb = wide("open");
    let file = wide(&path.to_string_lossy());
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if (result as isize) > 32 {
        Ok(())
    } else {
        Err(format!("无法打开“{}”", path.display()))
    }
}

/// 打开系统文件资源管理器的“属性”对话框。
pub fn show_properties(path: &Path) {
    let file = wide(&path.to_string_lossy());
    unsafe {
        SHObjectProperties(
            std::ptr::null_mut(),
            SHOP_FILEPATH as u32,
            file.as_ptr(),
            std::ptr::null(),
        );
    }
}

/// 将文件/文件夹移动到回收站（可撤销），同步执行。
pub fn delete_to_recycle_bin(paths: &[PathBuf]) -> Result<(), String> {
    if paths.is_empty() {
        return Ok(());
    }
    // SHFileOperation 要求路径列表以双 NUL 结尾。
    let mut list: Vec<u16> = Vec::new();
    for path in paths {
        list.extend(path.as_os_str().encode_wide());
        list.push(0);
    }
    list.push(0);
    let flags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT) as u16;
    let mut op: SHFILEOPSTRUCTW = unsafe { zeroed() };
    op.wFunc = FO_DELETE;
    op.pFrom = list.as_ptr();
    op.fFlags = flags;
    let code = unsafe { SHFileOperationW(&mut op) };
    if code == 0 && op.fAnyOperationsAborted == 0 {
        Ok(())
    } else {
        Err(format!("删除失败（错误码 {code}）"))
    }
}

// ---------------------------------------------------------------------------
// 时间格式化
// ---------------------------------------------------------------------------

/// 将 `SystemTime` 转为本地时间并格式化为 `YYYY/MM/DD HH:MM`。
pub fn format_system_time(time: SystemTime) -> String {
    let Ok(dur) = time.duration_since(UNIX_EPOCH) else {
        return String::new();
    };
    // 1601-01-01 到 1970-01-01 之间的 100 纳秒间隔数。
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let ticks = dur.as_secs().saturating_mul(10_000_000) + (dur.subsec_nanos() as u64) / 100;
    let ft = FILETIME {
        dwLowDateTime: (ticks.wrapping_add(EPOCH_DIFF) & 0xFFFF_FFFF) as u32,
        dwHighDateTime: ((ticks.wrapping_add(EPOCH_DIFF)) >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = zeroed();
        if FileTimeToSystemTime(&ft, &mut utc) == 0 {
            return String::new();
        }
        let mut local: SYSTEMTIME = zeroed();
        if SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0 {
            return String::new();
        }
        format!(
            "{:04}/{:02}/{:02} {:02}:{:02}",
            local.wYear, local.wMonth, local.wDay, local.wHour, local.wMinute
        )
    }
}

#[allow(dead_code)]
fn _assert_hwnd_type(_: HWND) {}
