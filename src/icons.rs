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

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};

use crate::model::IconKey;
use crate::shell;

const ICON_WORKERS: usize = 4;

pub struct IconManager {
    cache: HashMap<IconKey, TextureHandle>,
    pending: HashSet<IconKey>,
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
            pending: HashSet::new(),
            tx: job_tx,
            rx: done_rx,
        }
    }

    /// 上传工作线程完成的结果，每帧调用一次。
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok((key, image)) = self.rx.try_recv() {
            let mut hasher = DefaultHasher::new();
            key.hash(&mut hasher);
            let name = format!("icon-{:x}", hasher.finish());
            let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
            self.cache.insert(key.clone(), texture);
            self.pending.remove(&key);
        }
    }

    /// 命中缓存时返回图标纹理，否则调度后台提取。
    pub fn texture(&mut self, key: &IconKey) -> Option<TextureId> {
        if let Some(texture) = self.cache.get(key) {
            return Some(texture.id());
        }
        if self.pending.insert(key.clone()) {
            let _ = self.tx.send(key.clone());
        }
        None
    }
}
