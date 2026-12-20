//! 异步系统图标缓存。
//!
//! 提取系统图标在慢速或网络路径上可能阻塞，因此绝不在界面线程执行。
//! 由一个小型工作线程池解析 `IconKey` 并上传纹理，
//! 之后每帧只需查询缓存的 `TextureId`。

use std::collections::{HashMap, HashSet};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use crate::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};

use crate::model::IconKey;
use crate::shell;

const ICON_WORKERS: usize = 4;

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
    tx: Sender<IconKey>,
    rx: Receiver<(IconKey, ColorImage)>,
}

impl IconManager {
    pub fn new(ctx: &egui::Context) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<IconKey>();
        let (done_tx, done_rx) = mpsc::channel::<(IconKey, ColorImage)>();
        let shared_rx = Arc::new(Mutex::new(job_rx));

        for index in 0..ICON_WORKERS {
            let rx = Arc::clone(&shared_rx);
            let tx = done_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name(format!("icon-worker-{index}"))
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

        Self {
            cache: HashMap::new(),
            cache_bytes: 0,
            pending: HashSet::new(),
            tick: 0,
            tx: job_tx,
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
        if self.pending.insert(key.clone()) {
            let _ = self.tx.send(key.clone());
        }
        None
    }
}
