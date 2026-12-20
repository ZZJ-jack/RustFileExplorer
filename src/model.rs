//! 后端与界面层共用的领域模型。
//!
//! 本模块不依赖任何界面代码，因此扫描、搜索与文件操作
//! 可以脱离渲染独立推演和测试。

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use windows_sys::Win32::UI::Shell::{
    FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_Videos,
};

// ---------------------------------------------------------------------------
// 导航位置
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    ThisPC,
    Home,
    Gallery,
    Folder(PathBuf),
    Network,
}

impl Location {
    pub fn title(&self) -> String {
        match self {
            Location::ThisPC => "此电脑".to_owned(),
            Location::Home => "主文件夹".to_owned(),
            Location::Gallery => "图库".to_owned(),
            Location::Network => "网络".to_owned(),
            Location::Folder(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        }
    }

    pub fn is_this_pc(&self) -> bool {
        matches!(self, Location::ThisPC)
    }

    pub fn folder(&self) -> Option<&Path> {
        match self {
            Location::Folder(path) => Some(path.as_path()),
            _ => None,
        }
    }
}

/// 侧边栏与默认位置使用的已知文件夹路径。
#[derive(Clone, Debug, Default)]
pub struct UserPaths {
    pub profile: PathBuf,
    pub desktop: PathBuf,
    pub downloads: PathBuf,
    pub documents: PathBuf,
    pub pictures: PathBuf,
    pub music: PathBuf,
    pub videos: PathBuf,
}

impl UserPaths {
    pub fn resolve() -> Self {
        let fallback_profile = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\"));
        let profile = known(&FOLDERID_Profile).unwrap_or(fallback_profile);
        let sub = |name: &str| profile.join(name);
        Self {
            desktop: known(&FOLDERID_Desktop).unwrap_or_else(|| sub("Desktop")),
            downloads: known(&FOLDERID_Downloads).unwrap_or_else(|| sub("Downloads")),
            documents: known(&FOLDERID_Documents).unwrap_or_else(|| sub("Documents")),
            pictures: known(&FOLDERID_Pictures).unwrap_or_else(|| sub("Pictures")),
            music: known(&FOLDERID_Music).unwrap_or_else(|| sub("Music")),
            videos: known(&FOLDERID_Videos).unwrap_or_else(|| sub("Videos")),
            profile,
        }
    }
}

fn known(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    crate::shell::known_folder_path(id)
}

// ---------------------------------------------------------------------------
// 条目模型
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryKind {
    Drive,
    Directory,
    File,
}

/// 图标缓存键。普通文件/文件夹的键刻意做得较粗，
/// 使成千上万个条目共用少量系统图标与纹理。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconKey {
    /// 具体路径对应的真实系统图标（驱动器、已知文件夹、exe/lnk 等）。
    Path(PathBuf),
    /// 仅按扩展名取图标（`SHGFI_USEFILEATTRIBUTES`，不访问磁盘）。
    FileType { ext: String, is_dir: bool },
    /// 不属于文件系统路径的特殊 Shell 命名空间图标。
    Known(KnownIcon),
    /// 通用驱动器图标（用于已断开的网络驱动器）。
    DriveGeneric,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum KnownIcon {
    ThisPc,
    Network,
}

#[derive(Clone, Debug)]
pub struct DriveInfo {
    pub letter: char,
    pub label: String,
    pub filesystem: String,
    pub total: u64,
    /// 当前用户可用的剩余字节数。
    pub free: u64,
    pub available: bool,
    pub is_network: bool,
}

impl DriveInfo {
    /// 例如 `Windows11 (C:)`；未知卷标时显示 `(Z:)`。
    pub fn display_name(&self) -> String {
        if self.label.is_empty() {
            format!("({}:)", self.letter)
        } else {
            format!("{} ({}:)", self.label, self.letter)
        }
    }

    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn used_fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used() as f64 / self.total as f64).clamp(0.0, 1.0) as f32
        }
    }

    /// `70.0 GB 可用，共 199 GB`
    pub fn summary(&self) -> String {
        format!(
            "{} 可用，共 {}",
            format_capacity(self.free),
            format_capacity(self.total)
        )
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub kind: EntryKind,
    pub drive: Option<DriveInfo>,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_hidden: bool,
    /// 小写扩展名，不含前导点。
    pub extension: String,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        matches!(self.kind, EntryKind::Directory | EntryKind::Drive)
    }

    pub fn is_drive(&self) -> bool {
        self.kind == EntryKind::Drive
    }

    pub fn is_unavailable_network_drive(&self) -> bool {
        matches!(&self.drive, Some(d) if d.is_network && !d.available)
    }

    pub fn icon_key(&self) -> IconKey {
        match self.kind {
            EntryKind::Drive => {
                if self.is_unavailable_network_drive() {
                    // 绝不向系统请求已断开共享的图标：
                    // 该调用可能等待网络而阻塞数秒。
                    IconKey::DriveGeneric
                } else {
                    IconKey::Path(self.path.clone())
                }
            }
            EntryKind::Directory => IconKey::FileType {
                ext: String::new(),
                is_dir: true,
            },
            EntryKind::File => {
                if uses_embedded_icon(&self.extension) {
                    IconKey::Path(self.path.clone())
                } else {
                    IconKey::FileType {
                        ext: self.extension.clone(),
                        is_dir: false,
                    }
                }
            }
        }
    }

    /// Friendly type label for the "类型" column.
    pub fn type_name(&self) -> String {
        match self.kind {
            EntryKind::Drive => match &self.drive {
                Some(d) if d.is_network => "网络驱动器".to_owned(),
                Some(d) if d.filesystem.eq_ignore_ascii_case("CDFS") => "CD 驱动器".to_owned(),
                _ => "本地磁盘".to_owned(),
            },
            EntryKind::Directory => "文件夹".to_owned(),
            EntryKind::File => {
                let ext = self.extension.as_str();
                let label = match ext {
                    "exe" => "应用程序",
                    "lnk" => "快捷方式",
                    "txt" => "文本文档",
                    "md" => "Markdown 源文件",
                    "rs" => "Rust 源文件",
                    "py" => "Python 源文件",
                    "c" => "C 源文件",
                    "h" | "hpp" => "C++ 头文件",
                    "cpp" | "cc" | "cxx" => "C++ 源文件",
                    "cs" => "C# 源文件",
                    "js" | "mjs" | "cjs" => "JavaScript 文件",
                    "ts" | "tsx" => "TypeScript 文件",
                    "json" => "JSON 文件",
                    "toml" => "TOML 文件",
                    "xml" => "XML 文档",
                    "html" | "htm" => "HTML 文档",
                    "css" => "CSS 样式表",
                    "pdf" => "PDF 文档",
                    "doc" | "docx" => "Microsoft Word 文档",
                    "xls" | "xlsx" => "Microsoft Excel 工作表",
                    "ppt" | "pptx" => "Microsoft PowerPoint 演示文稿",
                    "png" => "PNG 图像",
                    "jpg" | "jpeg" => "JPEG 图像",
                    "gif" => "GIF 图像",
                    "bmp" => "BMP 图像",
                    "webp" => "WebP 图像",
                    "svg" => "SVG 图像",
                    "ico" => "图标",
                    "zip" => "压缩(zipped)文件夹",
                    "7z" => "7z 压缩文件",
                    "rar" => "RAR 压缩文件",
                    "mp3" => "MP3 音频",
                    "wav" => "WAV 音频",
                    "flac" => "FLAC 音频",
                    "mp4" => "MP4 视频",
                    "mkv" => "MKV 视频",
                    "avi" => "AVI 视频",
                    "dll" => "应用程序扩展",
                    "sys" => "系统文件",
                    "ini" | "cfg" | "conf" => "配置设置",
                    "log" => "日志文件",
                    "bat" | "cmd" => "Windows 命令脚本",
                    "ps1" => "PowerShell 脚本",
                    "ttf" | "otf" | "ttc" => "字体文件",
                    "" => "文件",
                    _ => "",
                };
                if label.is_empty() {
                    format!("{} 文件", ext.to_ascii_uppercase())
                } else {
                    label.to_owned()
                }
            }
        }
    }
}

fn uses_embedded_icon(ext: &str) -> bool {
    matches!(
        ext,
        "exe" | "lnk" | "ico" | "cur" | "msi" | "cpl" | "scr" | "url" | "appref-ms"
    )
}

// ---------------------------------------------------------------------------
// 排序与视图
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Modified,
    Type,
    Size,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDir {
    Asc,
    Desc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    pub key: SortKey,
    pub dir: SortDir,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            dir: SortDir::Asc,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewMode {
    Details,
    LargeIcons,
}

/// 计算 `entries` 的可见顺序。除驱动器列表外，文件夹始终排在文件之前
/// （与资源管理器一致）；驱动器列表按盘符/卷标排序。
pub fn sort_indices(entries: &[Entry], spec: SortSpec) -> Vec<usize> {
    let mut indices: Vec<usize> = (0..entries.len()).collect();
    let is_drive_list = entries.iter().any(|e| e.is_drive());
    if is_drive_list {
        indices.sort_by(|&a, &b| compare_drives(&entries[a], &entries[b]));
        return indices;
    }
    indices.sort_by(|&a, &b| {
        let ea = &entries[a];
        let eb = &entries[b];
        // 文件夹始终排在前面。
        let group = eb.is_dir().cmp(&ea.is_dir());
        if group != Ordering::Equal {
            return group;
        }
        let ord = match spec.key {
            SortKey::Name => crate::shell::compare_logical(&ea.name, &eb.name),
            SortKey::Modified => ea.modified.cmp(&eb.modified),
            SortKey::Type => {
                let ta = ea.extension.to_ascii_lowercase();
                let tb = eb.extension.to_ascii_lowercase();
                ta.cmp(&tb)
                    .then_with(|| crate::shell::compare_logical(&ea.name, &eb.name))
            }
            SortKey::Size => ea.size.cmp(&eb.size),
        };
        let ord = match spec.dir {
            SortDir::Asc => ord,
            SortDir::Desc => ord.reverse(),
        };
        ord.then_with(|| crate::shell::compare_logical(&ea.name, &eb.name))
    });
    indices
}

fn compare_drives(a: &Entry, b: &Entry) -> Ordering {
    let da = a.drive.as_ref();
    let db = b.drive.as_ref();
    let net_a = da.map(|d| d.is_network).unwrap_or(false);
    let net_b = db.map(|d| d.is_network).unwrap_or(false);
    net_a
        .cmp(&net_b)
        .then_with(|| da.map(|d| d.letter).cmp(&db.map(|d| d.letter)))
}

// ---------------------------------------------------------------------------
// 格式化辅助函数
// ---------------------------------------------------------------------------

/// 格式化“大小”列，例如 `1.25 MB`、`12 KB`、`0 KB`。
pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if bytes == 0 {
        "0 KB".to_owned()
    } else {
        format!("{} KB", ((bytes + 1023) / 1024).max(1))
    }
}

/// 使用三位有效数字格式化磁盘容量，与 Windows 11 的显示方式一致：
/// 例如 `70.0 GB 可用，共 199 GB`。
pub fn format_capacity(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0usize;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let text = if value >= 100.0 || unit == 0 {
        format!("{value:.0}")
    } else if value >= 10.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.2}")
    };
    format!("{text} {}", UNITS[unit])
}

pub fn format_time(time: Option<SystemTime>) -> String {
    match time {
        Some(t) => crate::shell::format_system_time(t),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_uses_three_significant_digits() {
        let gb = 1024u64 * 1024 * 1024;
        assert_eq!(format_capacity(199 * gb), "199 GB");
        assert_eq!(format_capacity(70 * gb), "70.0 GB");
        assert_eq!(format_capacity(550 * gb), "550 GB");
        assert_eq!(format_capacity(9_500 * 1024 * 1024), "9.28 GB");
    }

    #[test]
    fn size_is_human_readable() {
        assert_eq!(format_size(0), "0 KB");
        assert_eq!(format_size(512), "1 KB");
        assert_eq!(format_size(1536), "2 KB");
        assert_eq!(format_size(5 * 1024 * 1024), "5.0 MB");
    }
}
