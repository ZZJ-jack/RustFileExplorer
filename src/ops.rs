//! 文件操作与后台任务。
//!
//! 复制、剪切粘贴、删除（回收站）都在工作线程执行，结果通过通道回到界面线程，
//! 大文件操作不会卡住界面。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;

use crate::shell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardMode {
    Copy,
    Cut,
}

#[derive(Clone, Debug)]
pub struct Clipboard {
    pub paths: Vec<PathBuf>,
    pub mode: ClipboardMode,
}

/// 后台任务完成后回传给界面的消息。
#[derive(Debug)]
pub enum AppTask {
    PasteDone {
        dest_dir: PathBuf,
        moved: bool,
        result: Result<(), String>,
    },
    DeleteDone {
        count: usize,
        result: Result<(), String>,
    },
}

pub fn spawn_paste(tx: Sender<AppTask>, clipboard: Clipboard, dest_dir: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("file-paste".to_owned())
        .spawn(move || {
            shell::init_worker_com();
            let moved = clipboard.mode == ClipboardMode::Cut;
            let result = paste(&clipboard, &dest_dir);
            let _ = tx.send(AppTask::PasteDone {
                dest_dir,
                moved,
                result,
            });
        });
}

pub fn spawn_delete(tx: Sender<AppTask>, paths: Vec<PathBuf>) {
    let _ = std::thread::Builder::new()
        .name("file-delete".to_owned())
        .spawn(move || {
            shell::init_worker_com();
            let count = paths.len();
            let result = shell::delete_to_recycle_bin(&paths);
            let _ = tx.send(AppTask::DeleteDone { count, result });
        });
}

/// 判断路径是否已存在（包括断开的符号链接）。
fn path_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

/// 生成不冲突的新文件名：`name (2).ext` / `文件夹 (2)`。
pub fn unique_destination(dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let first = dir.join(name);
    if !path_exists(&first) {
        return first;
    }
    for index in 2u32..100_000 {
        let candidate_name = if is_dir {
            format!("{name} ({index})")
        } else if let Some(dot) = name.rfind('.') {
            if dot == 0 {
                format!("{name} ({index})")
            } else {
                format!("{} ({index}){}", &name[..dot], &name[dot..])
            }
        } else {
            format!("{name} ({index})")
        };
        let candidate = dir.join(candidate_name);
        if !path_exists(&candidate) {
            return candidate;
        }
    }
    first
}

/// 在目录中新建唯一的“新建文件夹”，返回其路径。
pub fn create_new_folder(dir: &Path) -> Result<PathBuf, String> {
    for index in 1u32..10_000 {
        let name = if index == 1 {
            "新建文件夹".to_owned()
        } else {
            format!("新建文件夹 ({index})")
        };
        let path = dir.join(name);
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建文件夹：{e}")),
        }
    }
    Err("无法创建文件夹：名称冲突过多".to_owned())
}

/// 在目录中新建唯一的“新建文本文档.txt”，返回其路径。
pub fn create_new_text_file(dir: &Path) -> Result<PathBuf, String> {
    for index in 1u32..10_000 {
        let name = if index == 1 {
            "新建文本文档.txt".to_owned()
        } else {
            format!("新建文本文档 ({index}).txt")
        };
        let path = dir.join(name);
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建文本文档：{e}")),
        }
    }
    Err("无法创建文本文档：名称冲突过多".to_owned())
}

/// 执行粘贴。复制时遇到重名自动生成 `(2)` 等后缀；剪切时优先原子重命名。
pub fn paste(clipboard: &Clipboard, dest_dir: &Path) -> Result<(), String> {
    if clipboard.paths.is_empty() {
        return Ok(());
    }
    let mut errors: Vec<String> = Vec::new();
    for src in &clipboard.paths {
        let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let is_dir = fs::metadata(src).map(|m| m.is_dir()).unwrap_or(false);

        if clipboard.mode == ClipboardMode::Cut {
            // 在同一目录内剪切粘贴没有意义，直接跳过。
            if src.parent().map(|p| same_path(p, dest_dir)).unwrap_or(false) {
                continue;
            }
            if is_dir && is_inside(src, dest_dir) {
                errors.push(format!("无法将“{name}”移动到自身内部"));
                continue;
            }
            let target = unique_destination(dest_dir, &name, is_dir);
            if let Err(e) = move_path(src, &target, is_dir) {
                errors.push(format!("移动“{name}”失败：{e}"));
            }
        } else {
            if is_dir && is_inside(src, dest_dir) {
                errors.push(format!("无法将“{name}”复制到自身内部"));
                continue;
            }
            let target = unique_destination(dest_dir, &name, is_dir);
            if let Err(e) = copy_path(src, &target, is_dir) {
                errors.push(format!("复制“{name}”失败：{e}"));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// `child` 是否位于 `ancestor` 内部（用于阻止复制/移动到自身）。
fn is_inside(ancestor: &Path, child: &Path) -> bool {
    let a = ancestor.to_string_lossy().to_ascii_lowercase();
    let c = child.to_string_lossy().to_ascii_lowercase();
    let a = a.trim_end_matches('\\');
    c == a || c.starts_with(&format!("{a}\\"))
}

fn copy_path(src: &Path, dst: &Path, is_dir: bool) -> Result<(), std::io::Error> {
    if !is_dir {
        fs::copy(src, dst)?;
        return Ok(());
    }
    copy_dir_recursive(src, dst)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    fs::create_dir_all(dst)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let file_type = item.file_type()?;
        let target = dst.join(item.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&item.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(item.path(), target)?;
        }
        // 符号链接目录跳过，避免循环复制。
    }
    Ok(())
}

fn move_path(src: &Path, dst: &Path, is_dir: bool) -> Result<(), std::io::Error> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            // 跨卷移动：先复制再删除源。
            copy_path(src, dst, is_dir)?;
            if is_dir {
                fs::remove_dir_all(src)
            } else {
                fs::remove_file(src)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_nested_paths() {
        assert!(is_inside(Path::new("C:\\A"), Path::new("C:\\A\\B")));
        assert!(is_inside(Path::new("C:\\A"), Path::new("c:\\a")));
        assert!(!is_inside(Path::new("C:\\A"), Path::new("C:\\AB")));
    }

    #[test]
    fn unique_name_appends_counter() {
        let dir = std::env::temp_dir().join(format!("rfe-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), b"x").unwrap();
        let next = unique_destination(&dir, "a.txt", false);
        assert_eq!(next.file_name().unwrap(), "a (2).txt");
        let _ = fs::remove_dir_all(&dir);
    }
}
