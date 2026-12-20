//! 异步系统图标缓存。
//!
//! 提取系统图标在慢速或网络路径上可能阻塞，因此绝不在界面线程执行。
//! 由两条工作线程池解析 `IconKey` 并上传纹理：
//!
//! * **快队列**（多数线程）：本地图标、按扩展名的图标、已知文件夹图标。
//! * **慢队列**（少量线程）：UNC 共享与映射网络驱动器上的路径。
//!   这些查询可能阻塞数秒，放进独立队列后不会拖住本地图标。
//!
//! 之后每帧只需查询缓存的 `TextureId`。

use std::collections::{HashMap, HashSet};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};

use crate::model::IconKey;
use crate::shell;

/// 快队列工作线程数（本地图标提取完全并行）。
const ICON_WORKERS: usize = 6;
/// 慢队列工作线程数（网络路径可能阻塞，线程数刻意少）。
const ICON_SLOW_WORKERS: usize = 2;

/// 图标缓存字节上限（8 MiB）。普通文件/文件夹按扩展名共享少量纹理，但
/// exe/lnk/ico 等使用内嵌图标的文件每个都对应独立纹理；缓存按原始 RGBA
/// 字节数计费，超出预算后按最近最少使用（LRU）淘汰并释放纹理。
const ICON_CACHE_BUDGET_BYTES: usize = 8 * 1024 * 1024;

struct CachedIcon {
    texture: TextureHandle,
    last_used: u64,
    bytes: usize,
}

pub struct IconManager {
    cache: HashMap<IconKey, CachedIcon>,
    cache_bytes: usize,
    pending: HashSet<IconKey>,
    tick: u64,
    tx_fast: Sender<IconKey>,
    tx_slow: Sender<IconKey>,
    rx: Receiver<(IconKey, ColorImage)>,
}

fn spawn_workers(
    count: usize,
    prefix: &str,
    job_rx: Receiver<IconKey>,
    done_tx: Sender<(IconKey, ColorImage)>,
    ctx: &egui::Context,
) {
    let shared_rx = Arc::new(Mutex::new(job_rx));
    for index in 0..count {
        let rx = Arc::clone(&shared_rx);
        let tx = done_tx.clone();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name(format!("{prefix}-{index}"))
            .spawn(move || {
                shell::init_worker_com();
                loop {
                    let job = {
                        let guard = rx.lock().unwrap();
                        guard.recv()
                    };
                    let Ok(key) = job else { break };
                    let image = shell::load_icon(&key);
                    if tx.send((key, image)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
    }
}

impl IconManager {
    pub fn new(ctx: &egui::Context) -> Self {
        let (fast_tx, fast_rx) = mpsc::channel::<IconKey>();
        let (slow_tx, slow_rx) = mpsc::channel::<IconKey>();
        let (done_tx, done_rx) = mpsc::channel::<(IconKey, ColorImage)>();

        spawn_workers(ICON_WORKERS, "icon-worker", fast_rx, done_tx.clone(), ctx);
        spawn_workers(ICON_SLOW_WORKERS, "icon-slow", slow_rx, done_tx, ctx);

        Self {
            cache: HashMap::new(),
            cache_bytes: 0,
            pending: HashSet::new(),
            tick: 0,
            tx_fast: fast_tx,
            tx_slow: slow_tx,
            rx: done_rx,
        }
    }

    /// 上传工作线程完成的结果，每帧调用一次。
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, image)) = self.rx.try_recv() {
            let bytes = image.size[0] * image.size[1] * 4;
            let mut hasher = DefaultHasher::new();
            key.hash(&mut hasher);
            let name = format!("icon-{:x}", hasher.finish());
            let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
            self.tick = self.tick.wrapping_add(1);
            if let Some(old) = self.cache.insert(
                key.clone(),
                CachedIcon {
                    texture,
                    last_used: self.tick,
                    bytes,
                },
            ) {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes);
            }
            self.cache_bytes += bytes;
            self.pending.remove(&key);
        }
        self.evict_overflow();
    }

    fn evict_overflow(&mut self) {
        while self.cache_bytes > ICON_CACHE_BUDGET_BYTES {
            let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, icon)| icon.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            // 从缓存移除后 TextureHandle 被丢弃，后端会在下一帧释放对应位图。
            if let Some(old) = self.cache.remove(&oldest) {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes);
            }
        }
    }

    /// 命中缓存时返回图标纹理，否则调度后台提取。
    pub fn texture(&mut self, key: &IconKey) -> Option<TextureId> {
        if let Some(icon) = self.cache.get_mut(key) {
            self.tick = self.tick.wrapping_add(1);
            icon.last_used = self.tick;
            return Some(icon.texture.id());
        }
        self.request(key.clone());
        None
    }

    /// 预取尚未进入视口的图标（滚动时不出现占位方块）。
    pub fn prefetch(&mut self, key: &IconKey) {
        if !self.cache.contains_key(key) {
            self.request(key.clone());
        }
    }

    fn request(&mut self, key: IconKey) {
        if !self.pending.insert(key.clone()) {
            return;
        }
        let slow = matches!(&key, IconKey::Path(path) if shell::is_slow_icon_path(path));
        let tx = if slow { &self.tx_slow } else { &self.tx_fast };
        if tx.send(key.clone()).is_err() {
            self.pending.remove(&key);
        }
    }
}
