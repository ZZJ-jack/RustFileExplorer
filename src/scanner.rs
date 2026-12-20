//! 后台目录扫描器。
//!
//! 目录枚举与元数据读取全部在工作线程完成；条目较多时按 CPU 并行读取元数据，
//! 界面线程只接收最终结果，保证导航和滚动始终流畅。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use windows_sys::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

use crate::model::{Entry, EntryKind, Location};
use crate::shell;

/// 一次扫描任务。`dir` 是 `Home` / `Gallery` 解析后的真实目录。
#[derive(Clone, Debug)]
pub struct ScanJob {
    pub tab_id: u64,
    pub token: u64,
    pub location: Location,
    pub dir: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ScanResult {
    pub tab_id: u64,
    pub token: u64,
    pub entries: Vec<Entry>,
    pub error: Option<String>,
    pub elapsed_ms: f32,
}

/// 扫描调度器：每个请求一个独立线程，慢目录不会阻塞后续导航；
/// 旧请求的结果通过 token 丢弃。
pub struct Scanner {
    tx: Sender<ScanResult>,
    rx: Receiver<ScanResult>,
}

impl Scanner {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx }
    }

    pub fn request(&self, job: ScanJob) {
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("dir-scan".to_owned())
            .spawn(move || {
                let start = Instant::now();
                let (entries, error) = scan(&job);
                let result = ScanResult {
                    tab_id: job.tab_id,
                    token: job.token,
                    entries,
                    error,
                    elapsed_ms: start.elapsed().as_secs_f32() * 1000.0,
                };
                let _ = tx.send(result);
            });
    }

    pub fn poll(&self) -> Vec<ScanResult> {
        self.rx.try_iter().collect()
    }
}

fn scan(job: &ScanJob) -> (Vec<Entry>, Option<String>) {
    match &job.location {
        Location::ThisPC => (shell::list_drives(), None),
        Location::Network => {
            let drives = shell::list_drives()
                .into_iter()
                .filter(|e| e.drive.as_ref().map(|d| d.is_network).unwrap_or(false))
                .collect();
            (drives, None)
        }
        Location::Home | Location::Gallery | Location::Folder(_) => match &job.dir {
            Some(dir) => match scan_directory(dir) {
                Ok(entries) => (entries, None),
                Err(message) => (Vec::new(), Some(message)),
            },
            None => (Vec::new(), Some("无法确定此位置的目录。".to_owned())),
        },
    }
}

/// 把系统错误码转换为资源管理器风格的中文提示。
pub fn friendly_io_error(err: &std::io::Error) -> String {
    match err.raw_os_error() {
        Some(5) => "拒绝访问。".to_owned(),
        Some(2) | Some(3) => "系统找不到指定的路径。".to_owned(),
        Some(53) | Some(67) | Some(1231) => "找不到网络路径。".to_owned(),
        Some(21) | Some(1117) => "设备未就绪。".to_owned(),
        _ => err.to_string(),
    }
}

/// 目录枚举：先收集 `DirEntry`，再并行读取元数据。
/// 小目录（< 256 项）走顺序路径，避免线程创建开销。
fn scan_directory(dir: &Path) -> Result<Vec<Entry>, String> {
    let reader = fs::read_dir(dir).map_err(|e| {
        format!("无法访问“{}”。\n{}", dir.display(), friendly_io_error(&e))
    })?;
    let raw: Vec<fs::DirEntry> = reader.filter_map(Result::ok).collect();
    if raw.len() < 256 {
        return Ok(raw
            .iter()
            .filter_map(entry_from_dir_entry)
            .collect::<Vec<_>>());
    }

    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let workers = cpus.min(8).min(raw.len().div_ceil(256)).max(1);
    let chunk_size = raw.len().div_ceil(workers);
    let entries = std::thread::scope(|scope| {
        let handles: Vec<_> = raw
            .chunks(chunk_size)
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .iter()
                        .filter_map(entry_from_dir_entry)
                        .collect::<Vec<Entry>>()
                })
            })
            .collect();
        let mut all = Vec::with_capacity(raw.len());
        for handle in handles {
            if let Ok(part) = handle.join() {
                all.extend(part);
            }
        }
        all
    });
    Ok(entries)
}

fn entry_from_dir_entry(de: &fs::DirEntry) -> Option<Entry> {
    let file_type = de.file_type().ok()?;
    let is_dir = file_type.is_dir();
    // DirEntry::metadata 在 Windows 上不会追踪符号链接，速度快且安全。
    let metadata = de.metadata().ok()?;
    let path = de.path();
    let name = de.file_name().to_string_lossy().into_owned();
    let attrs = std::os::windows::fs::MetadataExt::file_attributes(&metadata);
    let is_hidden = attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0;
    let extension = if is_dir {
        String::new()
    } else {
        path.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    Some(Entry {
        name,
        path,
        kind: if is_dir {
            EntryKind::Directory
        } else {
            EntryKind::File
        },
        drive: None,
        size: if is_dir { 0 } else { metadata.len() },
        modified: metadata.modified().ok(),
        is_hidden,
        extension,
    })
}

#[allow(dead_code)]
fn _duration_type_hint(_: Duration) {}
