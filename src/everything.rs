//! Everything 索引搜索集成。
//!
//! 搜索由本机已安装的 voidtools Everything（https://www.voidtools.com/）提供支持。
//! 本程序不内嵌任何 Everything 组件，而是在运行时自动查找系统中已安装的
//! `Everything64.dll`（Everything Toolbar / Everything 安装目录 / 注册表卸载项 / PATH），
//! 通过其 IPC 接口向正在运行的 Everything 发起查询。若 Everything 未安装或未运行，
//! 搜索框会提示搜索不可用。

use std::collections::HashSet;
use std::ffi::c_void;
use std::mem::transmute_copy;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::{
    FILETIME, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_HIDDEN;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegGetValueW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, RRF_RT_REG_SZ,
    RRF_SUBKEY_WOW6432KEY, RRF_SUBKEY_WOW6464KEY,
};

use crate::model::{Entry, EntryKind};

const EVERYTHING_OK: u32 = 0;
const EVERYTHING_ERROR_IPC: u32 = 2;

const REQUEST_FLAGS: u32 = 0x0001 // 文件名
    | 0x0002 // 路径
    | 0x0008 // 扩展名
    | 0x0010 // 大小
    | 0x0040 // 修改日期
    | 0x0100; // 文件属性

/// 单次搜索最多生成的条目数；`total_results` 仍会报告
/// Everything 返回的真实总数，保证状态栏显示准确。
const MAX_MATERIALISED_RESULTS: u32 = 5_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EverythingStatus {
    Ready { version: String },
    NotRunning,
    Unavailable(String),
}

impl EverythingStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, EverythingStatus::Ready { .. })
    }

    pub fn label(&self) -> String {
        match self {
            EverythingStatus::Ready { version } => format!("Everything {version}"),
            EverythingStatus::NotRunning => "Everything 未运行".to_owned(),
            EverythingStatus::Unavailable(reason) => reason.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SearchRequest {
    pub tab_id: u64,
    pub token: u64,
    pub query: String,
    /// 文件夹范围；`None` 表示搜索整个索引（此电脑）。
    pub scope_dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct SearchResponse {
    pub tab_id: u64,
    pub token: u64,
    pub entries: Vec<Entry>,
    pub total_results: u32,
    pub elapsed_ms: f32,
    pub error: Option<String>,
}

type FnSetSearchW = unsafe extern "system" fn(*const u16);
type FnSetRequestFlags = unsafe extern "system" fn(u32);
type FnSetMax = unsafe extern "system" fn(u32);
type FnQueryW = unsafe extern "system" fn(i32) -> i32;
type FnGetLastError = unsafe extern "system" fn() -> u32;
type FnGetNumResults = unsafe extern "system" fn() -> u32;
type FnGetTotResults = unsafe extern "system" fn() -> u32;
type FnIsFolderResult = unsafe extern "system" fn(u32) -> i32;
type FnIsVolumeResult = unsafe extern "system" fn(u32) -> i32;
type FnGetFullPath = unsafe extern "system" fn(u32, *mut u16, u32) -> u32;
type FnGetSize = unsafe extern "system" fn(u32, *mut i64) -> i32;
type FnGetDateModified = unsafe extern "system" fn(u32, *mut FILETIME) -> i32;
type FnGetAttributes = unsafe extern "system" fn(u32) -> u32;
type FnIsDbLoaded = unsafe extern "system" fn() -> i32;
type FnGetVersionPart = unsafe extern "system" fn() -> u32;

struct Api {
    set_search: FnSetSearchW,
    set_request_flags: FnSetRequestFlags,
    set_max: FnSetMax,
    query: FnQueryW,
    get_last_error: FnGetLastError,
    get_num_results: FnGetNumResults,
    get_total_results: FnGetTotResults,
    is_folder_result: FnIsFolderResult,
    is_volume_result: FnIsVolumeResult,
    get_full_path: FnGetFullPath,
    get_size: FnGetSize,
    get_date_modified: FnGetDateModified,
    get_attributes: FnGetAttributes,
    is_db_loaded: FnIsDbLoaded,
    major: FnGetVersionPart,
    minor: FnGetVersionPart,
    revision: FnGetVersionPart,
    build: FnGetVersionPart,
}

macro_rules! load_fn {
    ($module:expr, $name:literal, $ty:ty) => {{
        let proc = GetProcAddress($module, concat!($name, "\0").as_ptr());
        match proc {
            Some(f) => Some(transmute_copy::<_, $ty>(&f)),
            None => None,
        }
    }};
}

impl Api {
    unsafe fn load(module: *mut c_void) -> Result<Self, String> {
        let missing = |name: &str| format!("Everything64.dll 缺少导出函数 {name}");
        Ok(Self {
            set_search: load_fn!(module, "Everything_SetSearchW", FnSetSearchW)
                .ok_or_else(|| missing("Everything_SetSearchW"))?,
            set_request_flags: load_fn!(module, "Everything_SetRequestFlags", FnSetRequestFlags)
                .ok_or_else(|| missing("Everything_SetRequestFlags"))?,
            set_max: load_fn!(module, "Everything_SetMax", FnSetMax)
                .ok_or_else(|| missing("Everything_SetMax"))?,
            query: load_fn!(module, "Everything_QueryW", FnQueryW)
                .ok_or_else(|| missing("Everything_QueryW"))?,
            get_last_error: load_fn!(module, "Everything_GetLastError", FnGetLastError)
                .ok_or_else(|| missing("Everything_GetLastError"))?,
            get_num_results: load_fn!(module, "Everything_GetNumResults", FnGetNumResults)
                .ok_or_else(|| missing("Everything_GetNumResults"))?,
            get_total_results: load_fn!(module, "Everything_GetTotResults", FnGetTotResults)
                .ok_or_else(|| missing("Everything_GetTotResults"))?,
            is_folder_result: load_fn!(module, "Everything_IsFolderResult", FnIsFolderResult)
                .ok_or_else(|| missing("Everything_IsFolderResult"))?,
            is_volume_result: load_fn!(module, "Everything_IsVolumeResult", FnIsVolumeResult)
                .ok_or_else(|| missing("Everything_IsVolumeResult"))?,
            get_full_path: load_fn!(module, "Everything_GetResultFullPathNameW", FnGetFullPath)
                .ok_or_else(|| missing("Everything_GetResultFullPathNameW"))?,
            get_size: load_fn!(module, "Everything_GetResultSize", FnGetSize)
                .ok_or_else(|| missing("Everything_GetResultSize"))?,
            get_date_modified: load_fn!(
                module,
                "Everything_GetResultDateModified",
                FnGetDateModified
            )
            .ok_or_else(|| missing("Everything_GetResultDateModified"))?,
            get_attributes: load_fn!(module, "Everything_GetResultAttributes", FnGetAttributes)
                .ok_or_else(|| missing("Everything_GetResultAttributes"))?,
            is_db_loaded: load_fn!(module, "Everything_IsDBLoaded", FnIsDbLoaded)
                .ok_or_else(|| missing("Everything_IsDBLoaded"))?,
            major: load_fn!(module, "Everything_GetMajorVersion", FnGetVersionPart)
                .ok_or_else(|| missing("Everything_GetMajorVersion"))?,
            minor: load_fn!(module, "Everything_GetMinorVersion", FnGetVersionPart)
                .ok_or_else(|| missing("Everything_GetMinorVersion"))?,
            revision: load_fn!(module, "Everything_GetRevision", FnGetVersionPart)
                .ok_or_else(|| missing("Everything_GetRevision"))?,
            build: load_fn!(module, "Everything_GetBuildNumber", FnGetVersionPart)
                .ok_or_else(|| missing("Everything_GetBuildNumber"))?,
        })
    }

    fn version(&self) -> String {
        unsafe {
            format!(
                "{}.{}.{}.{}",
                (self.major)(),
                (self.minor)(),
                (self.revision)(),
                (self.build)()
            )
        }
    }

    fn db_loaded(&self) -> bool {
        unsafe { (self.is_db_loaded)() != 0 }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读取注册表字符串值；`flags` 可附加 32/64 位视图标志。
fn reg_string(root: HKEY, subkey: &str, value: &str, flags: u32) -> Option<String> {
    let sub = wide(subkey);
    let val = wide(value);
    unsafe {
        let mut size: u32 = 0;
        let status = RegGetValueW(
            root,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ | flags,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        );
        if status != ERROR_SUCCESS || size == 0 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize / 2) + 1];
        let status = RegGetValueW(
            root,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ | flags,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut c_void,
            &mut size,
        );
        if status != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }
}

/// 枚举卸载注册表项，从 Everything / EverythingToolbar 的安装目录定位 SDK 组件。
fn registry_everything_dlls() -> Vec<PathBuf> {
    const BASE: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let mut found = Vec::new();
    let roots: [(HKEY, u32, u32); 3] = [
        (HKEY_LOCAL_MACHINE, KEY_WOW64_64KEY, RRF_SUBKEY_WOW6464KEY),
        (HKEY_LOCAL_MACHINE, KEY_WOW64_32KEY, RRF_SUBKEY_WOW6432KEY),
        (HKEY_CURRENT_USER, KEY_WOW64_64KEY, RRF_SUBKEY_WOW6464KEY),
    ];
    for (root, view, rr_flag) in roots {
        let base_w = wide(BASE);
        let mut key: HKEY = std::ptr::null_mut();
        let status = unsafe { RegOpenKeyExW(root, base_w.as_ptr(), 0, KEY_READ | view, &mut key) };
        if status != ERROR_SUCCESS || key.is_null() {
            continue;
        }
        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            index += 1;
            if status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if status != ERROR_SUCCESS {
                continue;
            }
            let sub_name = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            let path = format!("{BASE}\\{sub_name}");
            let Some(display) = reg_string(root, &path, "DisplayName", rr_flag) else {
                continue;
            };
            if !display.to_ascii_lowercase().contains("everything") {
                continue;
            }
            if let Some(location) = reg_string(root, &path, "InstallLocation", rr_flag) {
                let dir = PathBuf::from(location.trim().trim_matches('"'));
                found.push(dir.join("Everything64.dll"));
                found.push(dir.join("Everything").join("Everything64.dll"));
            }
            if let Some(icon) = reg_string(root, &path, "DisplayIcon", rr_flag) {
                let cleaned = icon.split(',').next().unwrap_or("").trim().trim_matches('"');
                if let Some(dir) = Path::new(cleaned).parent() {
                    found.push(dir.join("Everything64.dll"));
                }
            }
        }
        unsafe {
            RegCloseKey(key);
        }
    }
    found
}

/// 按优先级列出系统中可能存在的 Everything SDK 组件路径。
fn locate_everything_dll() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("Everything64.dll"));
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(var) {
            let pf = PathBuf::from(pf);
            candidates.push(pf.join("EverythingToolbar").join("Everything64.dll"));
            candidates.push(pf.join("Everything").join("Everything64.dll"));
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(local)
                .join("Programs")
                .join("EverythingToolbar")
                .join("Everything64.dll"),
        );
    }
    candidates.extend(registry_everything_dlls());
    candidates.into_iter().find(|p| p.is_file())
}

/// 查找并加载本机已安装的 Everything SDK 组件，不向磁盘写入任何文件。
fn load_api() -> Result<Api, String> {
    let mut last_error: Option<String> = None;
    if let Some(dll_path) = locate_everything_dll() {
        let w = wide(&dll_path.to_string_lossy());
        let module = unsafe { LoadLibraryW(w.as_ptr()) };
        if module.is_null() {
            last_error = Some(format!("无法加载 {}", dll_path.display()));
        } else {
            match unsafe { Api::load(module) } {
                Ok(api) => return Ok(api),
                Err(err) => last_error = Some(err),
            }
        }
    }
    // 最后尝试按 PATH 搜索（用户可能把 Everything64.dll 放进了 PATH）。
    let name = wide("Everything64.dll");
    let module = unsafe { LoadLibraryW(name.as_ptr()) };
    if !module.is_null() {
        if let Ok(api) = unsafe { Api::load(module) } {
            return Ok(api);
        }
    }
    Err(last_error.unwrap_or_else(|| {
        "未找到已安装的 Everything 组件（Everything64.dll），请先安装 Everything（或 Everything Toolbar）。"
            .to_owned()
    }))
}

/// 把 Everything 的 FILETIME（UTC，1601 年起的 100ns 计数）转为 `SystemTime`。
fn filetime_to_system_time(ft: &FILETIME) -> Option<SystemTime> {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let ticks = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    if ticks < EPOCH_DIFF {
        return None;
    }
    let unix_ticks = ticks - EPOCH_DIFF;
    let secs = unix_ticks / 10_000_000;
    let nanos = ((unix_ticks % 10_000_000) * 100) as u32;
    Some(UNIX_EPOCH + Duration::new(secs, nanos))
}

fn build_query(query: &str, scope_dir: Option<&Path>) -> String {
    match scope_dir {
        Some(dir) => format!("path:\"{}\" {}", dir.display(), query.trim()),
        None => query.trim().to_owned(),
    }
}

fn execute_search(api: &Api, request: &SearchRequest) -> SearchResponse {
    let start = Instant::now();
    let mut response = SearchResponse {
        tab_id: request.tab_id,
        token: request.token,
        entries: Vec::new(),
        total_results: 0,
        elapsed_ms: 0.0,
        error: None,
    };

    if !api.db_loaded() {
        response.error = Some("Everything 未运行或索引尚未加载".to_owned());
        return response;
    }

    let search = build_query(&request.query, request.scope_dir.as_deref());
    let wide: Vec<u16> = search.encode_utf16().chain(std::iter::once(0)).collect();

    let mut entries = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let total;
    unsafe {
        (api.set_request_flags)(REQUEST_FLAGS);
        (api.set_max)(MAX_MATERIALISED_RESULTS);
        (api.set_search)(wide.as_ptr());
        let ok = (api.query)(1) != 0;
        let err = (api.get_last_error)();
        if !ok || err != EVERYTHING_OK {
            response.error = Some(if err == EVERYTHING_ERROR_IPC {
                "Everything 未运行，无法搜索".to_owned()
            } else {
                format!("Everything 查询失败（错误码 {err}）")
            });
            response.elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;
            return response;
        }
        total = (api.get_total_results)();
        let count = (api.get_num_results)().min(MAX_MATERIALISED_RESULTS);
        let mut buf = vec![0u16; 2048];
        for index in 0..count {
            if (api.is_volume_result)(index) != 0 {
                continue;
            }
            let len = (api.get_full_path)(index, buf.as_mut_ptr(), buf.len() as u32) as usize;
            if len == 0 {
                continue;
            }
            let end = len.min(buf.len()).saturating_sub(1);
            let full = String::from_utf16_lossy(&buf[..end]);
            if full.is_empty() {
                continue;
            }
            let path = PathBuf::from(&full);
            if !seen.insert(path.clone()) {
                continue;
            }
            let is_dir = (api.is_folder_result)(index) != 0;
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| full.clone());
            let mut size: i64 = 0;
            (api.get_size)(index, &mut size);
            let mut ft: FILETIME = std::mem::zeroed();
            let modified = if (api.get_date_modified)(index, &mut ft) != 0 {
                filetime_to_system_time(&ft)
            } else {
                None
            };
            let attributes = (api.get_attributes)(index);
            let extension = if is_dir {
                String::new()
            } else {
                path.extension()
                    .map(|e| e.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_default()
            };
            entries.push(Entry {
                name,
                path,
                kind: if is_dir {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                },
                drive: None,
                size: if is_dir { 0 } else { size.max(0) as u64 },
                modified,
                is_hidden: attributes & FILE_ATTRIBUTE_HIDDEN != 0,
                extension,
            });
        }
    }

    response.entries = entries;
    response.total_results = total;
    response.elapsed_ms = start.elapsed().as_secs_f32() * 1000.0;
    response
}

/// 持有 Everything 专用工作线程。由于 SDK 的查询状态是全局的，
/// 所有查询都在该线程中串行执行。
pub struct EverythingSearch {
    tx: Sender<SearchRequest>,
    rx: Receiver<SearchResponse>,
    status: Arc<Mutex<EverythingStatus>>,
}

impl EverythingSearch {
    pub fn new(ctx: eframe::egui::Context) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<SearchRequest>();
        let (res_tx, res_rx) = mpsc::channel::<SearchResponse>();
        let status = Arc::new(Mutex::new(EverythingStatus::NotRunning));
        let worker_status = Arc::clone(&status);

        let _ = std::thread::Builder::new()
            .name("everything-search".to_owned())
            .spawn(move || {
                let api = match load_api() {
                    Ok(api) => api,
                    Err(reason) => {
                        *worker_status.lock().unwrap() = EverythingStatus::Unavailable(reason.clone());
                        // 继续消费请求，保证调用方总能收到回复。
                        while let Ok(req) = req_rx.recv() {
                            let _ = res_tx.send(SearchResponse {
                                tab_id: req.tab_id,
                                token: req.token,
                                entries: Vec::new(),
                                total_results: 0,
                                elapsed_ms: 0.0,
                                error: Some(reason.clone()),
                            });
                        }
                        return;
                    }
                };

                let update_status = |next: EverythingStatus| -> bool {
                    let mut guard = worker_status.lock().unwrap();
                    if *guard != next {
                        *guard = next;
                        true
                    } else {
                        false
                    }
                };

                let version = api.version();
                let ready = EverythingStatus::Ready { version };
                if api.db_loaded() {
                    update_status(ready.clone());
                } else {
                    update_status(EverythingStatus::NotRunning);
                }
                ctx.request_repaint();

                loop {
                    match req_rx.recv_timeout(Duration::from_millis(1200)) {
                        Ok(request) => {
                            let response = execute_search(&api, &request);
                            if response.error.is_none() {
                                if update_status(ready.clone()) {
                                    ctx.request_repaint();
                                }
                            } else if !api.db_loaded() {
                                if update_status(EverythingStatus::NotRunning) {
                                    ctx.request_repaint();
                                }
                            }
                            let _ = res_tx.send(response);
                            ctx.request_repaint();
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            // 处理应用启动之后才启动 Everything 的情况。
                            let changed = if api.db_loaded() {
                                update_status(ready.clone())
                            } else {
                                update_status(EverythingStatus::NotRunning)
                            };
                            if changed {
                                ctx.request_repaint();
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                }
            });

        Self {
            tx: req_tx,
            rx: res_rx,
            status,
        }
    }

    pub fn status(&self) -> EverythingStatus {
        self.status.lock().unwrap().clone()
    }

    pub fn is_ready(&self) -> bool {
        self.status.lock().unwrap().is_ready()
    }

    pub fn request(&self, request: SearchRequest) {
        let _ = self.tx.send(request);
    }

    pub fn poll(&self) -> Vec<SearchResponse> {
        self.rx.try_iter().collect()
    }
}
