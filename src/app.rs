//! 应用状态与业务逻辑。
//!
//! 界面层只负责绘制和把用户输入转成方法调用；导航历史、扫描调度、Everything
//! 搜索、选择、文件操作、预览加载都在这里集中管理，方便维护与测试。

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::egui::{self, ColorImage, Pos2, Rect, TextureHandle, TextureOptions, ViewportCommand};

use crate::everything::{EverythingSearch, EverythingStatus, SearchRequest, SearchResponse};
use crate::icons::IconManager;
use crate::model::{
    sort_indices, Entry, EntryKind, Location, SortDir, SortKey, SortSpec, UserPaths, ViewMode,
};
use crate::ops::{self, AppTask, Clipboard, ClipboardMode};
use crate::scanner::{ScanJob, Scanner};
use crate::shell;

// ---------------------------------------------------------------------------
// 命令行参数（同时用于自动截图与本地验证）
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default)]
pub struct CliOptions {
    pub screenshot: Option<PathBuf>,
    pub start: Option<PathBuf>,
    pub select: Option<String>,
    pub search: Option<String>,
    pub width: f32,
    pub height: f32,
    pub delay_ms: u64,
}

impl CliOptions {
    pub fn parse() -> Self {
        let mut opts = CliOptions {
            width: 1440.0,
            height: 860.0,
            delay_ms: 1400,
            ..Default::default()
        };
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--screenshot" => opts.screenshot = args.next().map(PathBuf::from),
                "--start" => opts.start = args.next().map(PathBuf::from),
                "--select" => opts.select = args.next(),
                "--search" => opts.search = args.next(),
                "--size" => {
                    if let Some(value) = args.next() {
                        let mut parts = value.split(['x', 'X']);
                        if let (Some(w), Some(h)) = (parts.next(), parts.next()) {
                            if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
                                opts.width = w;
                                opts.height = h;
                            }
                        }
                    }
                }
                "--delay-ms" => {
                    if let Some(value) = args.next() {
                        opts.delay_ms = value.parse().unwrap_or(1400);
                    }
                }
                _ => {}
            }
        }
        opts
    }
}

// ---------------------------------------------------------------------------
// 标签页、搜索与预览状态
// ---------------------------------------------------------------------------

pub struct Tab {
    pub id: u64,
    pub location: Location,
    pub history: Vec<Location>,
    pub history_pos: usize,
    pub token: u64,
    pub loading: bool,
    /// 当前目录的完整扫描结果（未排序、未过滤）。
    pub base_entries: Vec<Entry>,
    /// Everything 搜索结果。
    pub search_entries: Vec<Entry>,
    pub error: Option<String>,
    pub elapsed_ms: f32,
    pub sort: SortSpec,
    pub view_mode: ViewMode,
    pub selected: BTreeSet<PathBuf>,
    /// Shift 连选的锚点（可见行下标）。
    pub anchor: Option<usize>,
    /// 排序、过滤后的可见行下标。
    pub view: Vec<usize>,
    pub view_dirty: bool,
    pub search: String,
    pub search_active: bool,
    pub search_pending_at: Option<Instant>,
    pub searching: bool,
    pub search_error: Option<String>,
    pub search_total: u32,
    pub search_ms: f32,
    pub search_token: u64,
    pub pending_select: Option<PathBuf>,
    pub pending_rename: Option<PathBuf>,
    pub scroll_to_selected: bool,
}

impl Tab {
    fn new(id: u64, location: Location) -> Self {
        Self {
            id,
            history: vec![location.clone()],
            location,
            history_pos: 0,
            token: 0,
            loading: false,
            base_entries: Vec::new(),
            search_entries: Vec::new(),
            error: None,
            elapsed_ms: 0.0,
            sort: SortSpec::default(),
            view_mode: ViewMode::Details,
            selected: BTreeSet::new(),
            anchor: None,
            view: Vec::new(),
            view_dirty: true,
            search: String::new(),
            search_active: false,
            search_pending_at: None,
            searching: false,
            search_error: None,
            search_total: 0,
            search_ms: 0.0,
            search_token: 0,
            pending_select: None,
            pending_rename: None,
            scroll_to_selected: false,
        }
    }

    /// 当前显示的条目集合：搜索时用索引结果，否则用目录扫描结果。
    pub fn entries(&self) -> &[Entry] {
        if self.search_active {
            &self.search_entries
        } else {
            &self.base_entries
        }
    }

    pub fn clear_search(&mut self) {
        self.search.clear();
        self.search_active = false;
        self.search_pending_at = None;
        self.searching = false;
        self.search_error = None;
        self.search_total = 0;
        self.search_ms = 0.0;
        self.search_token = 0;
        self.search_entries.clear();
        self.view_dirty = true;
    }

    pub fn can_go_back(&self) -> bool {
        self.history_pos > 0
    }

    pub fn can_go_forward(&self) -> bool {
        self.history_pos + 1 < self.history.len()
    }

    pub fn selected_entries(&self) -> Vec<&Entry> {
        let entries = self.entries();
        entries
            .iter()
            .filter(|e| self.selected.contains(&e.path))
            .collect()
    }

    pub fn single_selected(&self) -> Option<&Entry> {
        if self.selected.len() != 1 {
            return None;
        }
        let path = self.selected.iter().next()?;
        self.entries().iter().find(|e| &e.path == path)
    }
}

pub enum PreviewContent {
    None,
    Loading,
    Image {
        texture: TextureHandle,
        dimensions: [u32; 2],
    },
    Text(String),
    Unsupported(String),
    Error(String),
}

pub struct PreviewState {
    pub path: Option<PathBuf>,
    pub entry: Option<Entry>,
    pub content: PreviewContent,
    pub selected_count: usize,
    pub token: u64,
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            path: None,
            entry: None,
            content: PreviewContent::None,
            selected_count: 0,
            token: 0,
        }
    }
}

enum PreviewMsg {
    Image {
        token: u64,
        path: PathBuf,
        result: Result<(ColorImage, [u32; 2]), String>,
    },
    Text {
        token: u64,
        path: PathBuf,
        result: Result<String, String>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    New,
    Sort,
    View,
    More,
    ItemContext,
    BackgroundContext,
}

#[derive(Clone, Debug)]
pub struct MenuState {
    pub kind: MenuKind,
    pub pos: Pos2,
    /// 打开菜单时的帧号；用于忽略“打开菜单”的同一次点击，避免菜单闪一下就关闭。
    pub opened_frame: u64,
}

pub enum DialogState {
    ConfirmDelete {
        paths: Vec<PathBuf>,
        title: String,
        message: String,
        confirm_label: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub until: Instant,
}

/// 左键拖动框选状态。
#[derive(Clone, Debug)]
pub struct RubberBand {
    pub origin: Pos2,
    pub current: Pos2,
    pub active: bool,
    /// 框选开始前的选择（按住 Ctrl 时作为叠加基线）。
    pub base: BTreeSet<PathBuf>,
}

/// 地址栏编辑状态。
pub struct AddrEdit {
    pub text: String,
    pub focus_requested: bool,
}

pub struct RenameState {
    pub path: PathBuf,
    pub original: String,
    pub text: String,
    pub focus_requested: bool,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// 应用主体
// ---------------------------------------------------------------------------

pub struct ExplorerApp {
    pub icons: IconManager,
    pub scanner: Scanner,
    pub everything: EverythingSearch,
    pub paths: UserPaths,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub next_tab_id: u64,
    pub next_token: u64,
    /// 每帧递增的帧号，用于区分同一帧内的打开菜单点击。
    pub frame_no: u64,
    /// 侧边栏使用的驱动器缓存。
    pub drives: Vec<Entry>,
    pub show_preview: bool,
    pub show_hidden: bool,
    pub sidebar_expanded: bool,
    pub clipboard: Option<Clipboard>,
    pub menu: Option<MenuState>,
    pub dialog: Option<DialogState>,
    pub toast: Option<Toast>,
    pub renaming: Option<RenameState>,
    /// 左键拖动框选。
    pub rubber: Option<RubberBand>,
    /// 本帧是否屏蔽列表点击（框选进行中或刚结束）。
    pub rubber_suppress: bool,
    /// 地址栏编辑模式。
    pub addr_edit: Option<AddrEdit>,
    /// 搜索框是否处于输入态（原生 EDIT 拥有焦点）。
    pub search_input_active: bool,
    pub preview: PreviewState,
    preview_tx: Sender<PreviewMsg>,
    preview_rx: Receiver<PreviewMsg>,
    task_tx: Sender<AppTask>,
    task_rx: Receiver<AppTask>,
    pub cli: CliOptions,
    pub search_focus_request: bool,
    pub startup: Instant,
    everything_was_ready: bool,
    screenshot_requested: bool,
    screenshot_done: bool,
    cli_search_applied: bool,
    cli_select_pending: Option<String>,
}

impl ExplorerApp {
    pub fn new(ctx: &egui::Context) -> Self {
        crate::theme::install(ctx);

        let cli = CliOptions::parse();
        let startup = Instant::now();
        let icons = IconManager::new(ctx);
        let scanner = Scanner::new();
        let everything = EverythingSearch::new(ctx.clone());
        let paths = UserPaths::resolve();

        // 启动时同步枚举驱动器：本地 API，通常 1ms 内完成，让首帧就完整呈现“此电脑”。
        let drives = shell::list_drives();
        let mut first_tab = Tab::new(1, Location::ThisPC);
        first_tab.base_entries = drives.clone();
        first_tab.view_dirty = true;

        let (preview_tx, preview_rx) = mpsc::channel();
        let (task_tx, task_rx) = mpsc::channel();

        let mut app = Self {
            icons,
            scanner,
            everything,
            paths,
            tabs: vec![first_tab],
            active: 0,
            next_tab_id: 2,
            next_token: 1,
            frame_no: 0,
            drives,
            show_preview: true,
            show_hidden: false,
            sidebar_expanded: true,
            clipboard: None,
            menu: None,
            dialog: None,
            toast: None,
            renaming: None,
            rubber: None,
            rubber_suppress: false,
            addr_edit: None,
            search_input_active: false,
            preview: PreviewState::default(),
            preview_tx,
            preview_rx,
            task_tx,
            task_rx,
            cli: cli.clone(),
            search_focus_request: false,
            startup,
            everything_was_ready: false,
            screenshot_requested: false,
            screenshot_done: false,
            cli_search_applied: false,
            cli_select_pending: cli.select.clone(),
        };

        if let Some(path) = &cli.start {
            let location = Location::Folder(path.clone());
            app.enter_location(0, location);
        }
        if cli.select.is_some() {
            app.apply_cli_select();
        }
        app
    }

    // ------------------------------ 基础查询 ------------------------------

    pub fn alloc_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn listing_dir(&self, location: &Location) -> Option<PathBuf> {
        match location {
            Location::Home => Some(self.paths.profile.clone()),
            Location::Gallery => Some(self.paths.pictures.clone()),
            Location::Folder(path) => Some(path.clone()),
            Location::ThisPC | Location::Network => None,
        }
    }

    pub fn search_scope_dir(&self, location: &Location) -> Option<PathBuf> {
        self.listing_dir(location)
    }

    /// 位置标题：驱动器根目录显示卷标，例如“Windows11 (C:)”。
    pub fn location_title(&self, location: &Location) -> String {
        match location {
            Location::Folder(path) => {
                if let Some(drive) = self.drives.iter().find(|d| {
                    d.path
                        .to_string_lossy()
                        .eq_ignore_ascii_case(&path.to_string_lossy())
                }) {
                    if let Some(info) = &drive.drive {
                        return info.display_name();
                    }
                }
                location.title()
            }
            _ => location.title(),
        }
    }

    pub fn tab_title(&self, tab: &Tab) -> String {
        self.location_title(&tab.location)
    }

    /// 面包屑：从“此电脑”到当前目录，每一段都可点击。
    pub fn breadcrumbs(&self, location: &Location) -> Vec<(String, Location)> {
        match location {
            Location::ThisPC => vec![("此电脑".to_owned(), Location::ThisPC)],
            Location::Home => vec![("主文件夹".to_owned(), Location::Home)],
            Location::Gallery => vec![("图库".to_owned(), Location::Gallery)],
            Location::Network => vec![("网络".to_owned(), Location::Network)],
            Location::Folder(path) => {
                let mut segments = Vec::new();
                let text = path.to_string_lossy();
                let bytes = text.as_bytes();
                // 逐级计算每段的结束位置：
                // F:\Coding\1-Code → F:\ / F:\Coding / F:\Coding\1-Code
                let mut ends: Vec<usize> = Vec::new();
                if bytes.len() >= 3 && bytes[1] == b':' && bytes[2] == b'\\' {
                    ends.push(3);
                }
                for (i, b) in bytes.iter().enumerate() {
                    if *b == b'\\' && i > 2 {
                        ends.push(i);
                    }
                }
                let trimmed_len = text.trim_end_matches('\\').len();
                if trimmed_len > ends.last().copied().unwrap_or(0) {
                    ends.push(trimmed_len);
                }
                for end in ends {
                    let prefix = &text[..end];
                    let loc = Location::Folder(PathBuf::from(prefix));
                    segments.push((self.location_title(&loc), loc));
                }
                let mut result = vec![("此电脑".to_owned(), Location::ThisPC)];
                result.extend(segments);
                result
            }
        }
    }

    // ------------------------------ 导航 ------------------------------

    pub fn navigate(&mut self, location: Location) {
        let idx = self.active;
        let tab = &mut self.tabs[idx];
        if tab.location == location {
            return;
        }
        tab.history.truncate(tab.history_pos + 1);
        tab.history.push(location.clone());
        tab.history_pos = tab.history.len() - 1;
        self.enter_location(idx, location);
    }

    fn enter_location(&mut self, idx: usize, location: Location) {
        let token = self.alloc_token();
        let dir = self.listing_dir(&location);
        let tab = &mut self.tabs[idx];
        let tab_id = tab.id;
        tab.location = location.clone();
        tab.clear_search();
        tab.base_entries.clear();
        tab.selected.clear();
        tab.anchor = None;
        tab.view.clear();
        tab.view_dirty = true;
        tab.error = None;
        tab.loading = true;
        tab.token = token;
        tab.pending_select = None;
        tab.pending_rename = None;
        tab.scroll_to_selected = false;
        tab.elapsed_ms = 0.0;
        self.scanner.request(ScanJob {
            tab_id,
            token,
            location,
            dir,
        });
        self.reset_preview();
        self.renaming = None;
        self.menu = None;
    }

    pub fn go_back(&mut self) {
        let idx = self.active;
        let tab = &self.tabs[idx];
        if tab.history_pos == 0 {
            return;
        }
        let pos = tab.history_pos - 1;
        let location = tab.history[pos].clone();
        self.tabs[idx].history_pos = pos;
        self.enter_location(idx, location);
    }

    pub fn go_forward(&mut self) {
        let idx = self.active;
        let tab = &self.tabs[idx];
        if tab.history_pos + 1 >= tab.history.len() {
            return;
        }
        let pos = tab.history_pos + 1;
        let location = tab.history[pos].clone();
        self.tabs[idx].history_pos = pos;
        self.enter_location(idx, location);
    }

    pub fn go_up(&mut self) {
        let location = self.tabs[self.active].location.clone();
        let parent = match location {
            Location::Folder(path) => match path.parent() {
                Some(parent) if parent != path.as_path() && !parent.as_os_str().is_empty() => {
                    Some(Location::Folder(parent.to_path_buf()))
                }
                _ => Some(Location::ThisPC),
            },
            Location::ThisPC => None,
            Location::Home | Location::Gallery | Location::Network => Some(Location::ThisPC),
        };
        if let Some(parent) = parent {
            self.navigate(parent);
        }
    }

    pub fn refresh(&mut self) {
        self.refresh_tab(self.active);
    }

    pub fn refresh_tab(&mut self, idx: usize) {
        let Some(tab) = self.tabs.get_mut(idx) else {
            return;
        };
        if tab.search_active {
            tab.search_token = 0;
            tab.search_pending_at = Some(Instant::now());
            tab.searching = true;
            tab.search_error = None;
            return;
        }
        let token = self.alloc_token();
        let dir = self.listing_dir(&self.tabs[idx].location);
        let tab = &mut self.tabs[idx];
        let tab_id = tab.id;
        let location = tab.location.clone();
        tab.token = token;
        tab.loading = true;
        tab.error = None;
        self.scanner.request(ScanJob {
            tab_id,
            token,
            location,
            dir,
        });
    }


    pub fn new_tab(&mut self, location: Location) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        let mut tab = Tab::new(id, location.clone());
        tab.view_mode = self.tabs[self.active].view_mode;
        tab.sort = self.tabs[self.active].sort;
        tab.loading = true;
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
        let idx = self.active;
        self.enter_location(idx, location);
    }

    pub fn close_tab(&mut self, idx: usize, ctx: &egui::Context) {
        if self.tabs.len() <= 1 {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        self.tabs.remove(idx);
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        } else if idx < self.active {
            self.active -= 1;
        }
        self.renaming = None;
        self.menu = None;
        self.reset_preview();
        self.tabs[self.active].view_dirty = true;
    }

    // ------------------------------ 异步结果轮询 ------------------------------

    fn poll_scanner(&mut self) {
        let results = self.scanner.poll();
        for result in results {
            let Some(idx) = self.tabs.iter().position(|t| t.id == result.tab_id) else {
                continue;
            };
            if self.tabs[idx].token != result.token {
                continue;
            }
            let start_rename: Option<PathBuf>;
            {
                let tab = &mut self.tabs[idx];
                tab.loading = false;
                tab.elapsed_ms = result.elapsed_ms;
                tab.error = result.error;
                tab.base_entries = result.entries;
                tab.view_dirty = true;
                if tab.location.is_this_pc() {
                    self.drives = tab.base_entries.clone();
                }
                if let Some(path) = tab.pending_select.take() {
                    tab.selected.clear();
                    tab.selected.insert(path.clone());
                    tab.anchor = None;
                    tab.scroll_to_selected = true;
                }
                start_rename = tab.pending_rename.take();
            }
            self.ensure_view(idx);
            if let Some(path) = start_rename {
                self.start_rename(path);
            }
        }
    }

    fn poll_search(&mut self) {
        let responses: Vec<SearchResponse> = self.everything.poll();
        for response in responses {
            let Some(idx) = self.tabs.iter().position(|t| t.id == response.tab_id) else {
                continue;
            };
            let tab = &mut self.tabs[idx];
            if tab.search_token != response.token || !tab.search_active {
                continue;
            }
            tab.searching = false;
            tab.search_ms = response.elapsed_ms;
            if let Some(error) = response.error {
                tab.search_error = Some(error);
                tab.search_entries.clear();
                tab.search_total = 0;
            } else {
                tab.search_error = None;
                tab.search_total = response.total_results;
                tab.search_entries = response.entries;
            }
            tab.view_dirty = true;
            tab.anchor = None;
            tab.scroll_to_selected = false;
        }
    }

    fn poll_preview(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.preview_rx.try_recv() {
            match message {
                PreviewMsg::Image {
                    token,
                    path,
                    result,
                } => {
                    if self.preview.token != token || self.preview.path.as_ref() != Some(&path) {
                        continue;
                    }
                    self.preview.content = match result {
                        Ok((image, dimensions)) => {
                            let texture =
                                ctx.load_texture("preview-image", image, TextureOptions::LINEAR);
                            PreviewContent::Image {
                                texture,
                                dimensions,
                            }
                        }
                        Err(error) => PreviewContent::Error(error),
                    };
                }
                PreviewMsg::Text {
                    token,
                    path,
                    result,
                } => {
                    if self.preview.token != token || self.preview.path.as_ref() != Some(&path) {
                        continue;
                    }
                    self.preview.content = match result {
                        Ok(text) => PreviewContent::Text(text),
                        Err(error) => PreviewContent::Error(error),
                    };
                }
            }
        }
    }

    fn poll_tasks(&mut self) {
        while let Ok(task) = self.task_rx.try_recv() {
            match task {
                AppTask::PasteDone {
                    dest_dir,
                    moved,
                    result,
                } => match result {
                    Ok(()) => {
                        if moved {
                            self.clipboard = None;
                        }
                        self.toast(if moved {
                            "已完成移动".to_owned()
                        } else {
                            "已完成粘贴".to_owned()
                        });
                        self.refresh_after_fs_change(&dest_dir);
                    }
                    Err(error) => self.toast_error(format!("粘贴失败：{error}")),
                },
                AppTask::DeleteDone { count, result } => match result {
                    Ok(()) => {
                        self.toast(format!("已将 {count} 个项目移动到回收站"));
                        self.refresh();
                    }
                    Err(error) => self.toast_error(format!("删除失败：{error}")),
                },
            }
        }
    }

    /// 文件系统变化后刷新目标目录所在标签页；若当前不在目标目录则刷新当前页。
    fn refresh_after_fs_change(&mut self, dir: &Path) {
        let mut refreshed = false;
        for idx in 0..self.tabs.len() {
            if self.tabs[idx].search_active {
                continue;
            }
            if let Some(current) = self.listing_dir(&self.tabs[idx].location) {
                if current.to_string_lossy().eq_ignore_ascii_case(&dir.to_string_lossy()) {
                    self.refresh_tab(idx);
                    refreshed = true;
                }
            }
        }
        if !refreshed {
            self.refresh();
        }
    }

    fn tick_search(&mut self) {
        let now = Instant::now();
        let ready = self.everything.is_ready();
        let status_label = self.everything.status().label();
        let mut to_request: Vec<(u64, u64, String, Option<PathBuf>)> = Vec::new();
        let scope_dirs: Vec<Option<PathBuf>> = self
            .tabs
            .iter()
            .map(|t| self.search_scope_dir(&t.location))
            .collect();
        for (tab_index, tab) in self.tabs.iter_mut().enumerate() {
            if !tab.search_active {
                continue;
            }
            let Some(due) = tab.search_pending_at else {
                continue;
            };
            if now < due {
                continue;
            }
            tab.search_pending_at = None;
            if !ready {
                tab.searching = false;
                tab.search_error = Some(format!("搜索依赖 Everything：{status_label}"));
                tab.search_entries.clear();
                tab.search_total = 0;
                tab.view_dirty = true;
                continue;
            }
            let token = self.next_token + 1;
            self.next_token = token;
            tab.search_token = token;
            tab.searching = true;
            tab.search_error = None;
            to_request.push((
                tab.id,
                token,
                tab.search.clone(),
                scope_dirs[tab_index].clone(),
            ));
        }
        for (tab_id, token, query, scope_dir) in to_request {
            self.everything.request(SearchRequest {
                tab_id,
                token,
                query,
                scope_dir,
            });
        }
    }

    fn sync_everything_status(&mut self) {
        let ready = self.everything.is_ready();
        if ready && !self.everything_was_ready {
            let now = Instant::now();
            for tab in &mut self.tabs {
                if tab.search_active && tab.search_error.is_some() {
                    tab.search_pending_at = Some(now);
                    tab.searching = true;
                }
            }
        }
        self.everything_was_ready = ready;
    }

    // ------------------------------ 排序与视图 ------------------------------

    pub fn ensure_view(&mut self, idx: usize) {
        if !self.tabs[idx].view_dirty {
            return;
        }
        self.tabs[idx].view_dirty = false;
        let show_hidden = self.show_hidden;
        let tab = &mut self.tabs[idx];
        let entries = if tab.search_active {
            &tab.search_entries
        } else {
            &tab.base_entries
        };
        let mut view = sort_indices(entries, tab.sort);
        if !show_hidden {
            view.retain(|&i| !entries[i].is_hidden);
        }
        let valid: BTreeSet<PathBuf> = view.iter().map(|&i| entries[i].path.clone()).collect();
        let selected = std::mem::take(&mut tab.selected);
        for path in selected {
            if valid.contains(&path) {
                tab.selected.insert(path);
            }
        }
        if let Some(anchor) = tab.anchor {
            if anchor >= view.len() {
                tab.anchor = None;
            }
        }
        tab.view = view;
    }

    pub fn set_sort(&mut self, key: SortKey) {
        let tab = self.active_tab_mut();
        if tab.sort.key == key {
            tab.sort.dir = match tab.sort.dir {
                SortDir::Asc => SortDir::Desc,
                SortDir::Desc => SortDir::Asc,
            };
        } else {
            tab.sort.key = key;
            tab.sort.dir = SortDir::Asc;
        }
        tab.view_dirty = true;
        self.menu = None;
    }

    pub fn set_sort_dir(&mut self, dir: SortDir) {
        let tab = self.active_tab_mut();
        tab.sort.dir = dir;
        tab.view_dirty = true;
        self.menu = None;
    }

    pub fn set_view_mode(&mut self, mode: ViewMode) {
        self.active_tab_mut().view_mode = mode;
        self.menu = None;
    }

    pub fn toggle_preview(&mut self) {
        self.show_preview = !self.show_preview;
        self.menu = None;
        if !self.show_preview {
            self.reset_preview();
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.show_hidden = !self.show_hidden;
        self.menu = None;
        for idx in 0..self.tabs.len() {
            self.tabs[idx].view_dirty = true;
        }
    }

    // ------------------------------ 选择 ------------------------------

    pub fn select_only(&mut self, vis_index: usize) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        let Some(&entry_idx) = tab.view.get(vis_index) else {
            return;
        };
        let path = tab.entries()[entry_idx].path.clone();
        tab.selected.clear();
        tab.selected.insert(path);
        tab.anchor = Some(vis_index);
    }

    pub fn toggle_select(&mut self, vis_index: usize) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        let Some(&entry_idx) = tab.view.get(vis_index) else {
            return;
        };
        let path = tab.entries()[entry_idx].path.clone();
        if !tab.selected.remove(&path) {
            tab.selected.insert(path);
        }
        tab.anchor = Some(vis_index);
    }

    pub fn select_range(&mut self, vis_index: usize) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        if tab.view.is_empty() {
            return;
        }
        let anchor = tab.anchor.unwrap_or(vis_index).min(tab.view.len() - 1);
        let (lo, hi) = if anchor <= vis_index {
            (anchor, vis_index.min(tab.view.len() - 1))
        } else {
            (vis_index.min(tab.view.len() - 1), anchor)
        };
        tab.selected.clear();
        let paths: Vec<PathBuf> = (lo..=hi)
            .filter_map(|v| tab.view.get(v))
            .map(|&e| tab.entries()[e].path.clone())
            .collect();
        tab.selected.extend(paths);
    }

    pub fn select_all(&mut self) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        let paths: Vec<PathBuf> = tab
            .view
            .iter()
            .map(|&i| tab.entries()[i].path.clone())
            .collect();
        tab.selected.extend(paths);
    }

    /// 更新左键拖动框选状态；返回当前框选矩形与叠加基线。
    pub fn rubber_update(
        &mut self,
        area: Rect,
        pressed: bool,
        released: bool,
        down: bool,
        pos: Option<Pos2>,
        additive: bool,
    ) -> Option<(Rect, BTreeSet<PathBuf>)> {
        if pressed {
            if let Some(p) = pos {
                if area.contains(p) && self.renaming.is_none() && self.menu.is_none() {
                    let base = if additive {
                        self.tabs[self.active].selected.clone()
                    } else {
                        BTreeSet::new()
                    };
                    self.rubber = Some(RubberBand { origin: p, current: p, active: false, base });
                }
            }
        }
        let mut result = None;
        let mut suppress = false;
        if let Some(band) = self.rubber.as_mut() {
            if let Some(p) = pos {
                band.current = p;
            }
            if released || !down {
                suppress = band.active;
                self.rubber = None;
            } else {
                let dx = (band.current.x - band.origin.x).abs();
                let dy = (band.current.y - band.origin.y).abs();
                if !band.active && (dx > 4.0 || dy > 4.0) {
                    band.active = true;
                }
                suppress = band.active;
                if band.active {
                    let rect = Rect::from_min_max(
                        Pos2::new(band.origin.x.min(band.current.x), band.origin.y.min(band.current.y)),
                        Pos2::new(band.origin.x.max(band.current.x), band.origin.y.max(band.current.y)),
                    );
                    result = Some((rect, band.base.clone()));
                }
            }
        }
        self.rubber_suppress = suppress;
        result
    }

    /// 把框选命中的路径写入选择集合（基线 + 命中）。
    pub fn rubber_apply(&mut self, base: &BTreeSet<PathBuf>, hits: &[PathBuf]) {
        let idx = self.active;
        let mut sel = base.clone();
        sel.extend(hits.iter().cloned());
        self.tabs[idx].selected = sel;
    }

    /// 当前地址栏文本。
    pub fn address_text(&self) -> String {
        match &self.tabs[self.active].location {
            Location::Folder(path) => path.to_string_lossy().into_owned(),
            Location::ThisPC => "此电脑".to_owned(),
            Location::Network => "网络".to_owned(),
            Location::Home => self.paths.profile.to_string_lossy().into_owned(),
            Location::Gallery => self.paths.pictures.to_string_lossy().into_owned(),
        }
    }

    pub fn begin_address_edit(&mut self) {
        let text = self.address_text();
        self.addr_edit = Some(AddrEdit { text, focus_requested: false });
        self.menu = None;
    }

    pub fn commit_address(&mut self, text: String) {
        self.addr_edit = None;
        let trimmed = text.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        // 侧边栏/此电脑里的内置名称都当作合法位置。
        let builtin: Option<Location> = match trimmed.as_str() {
            "此电脑" | "这台电脑" => Some(Location::ThisPC),
            "网络" => Some(Location::Network),
            "主文件夹" | "主页" => Some(Location::Home),
            "图库" => Some(Location::Gallery),
            "桌面" => Some(Location::Folder(self.paths.desktop.clone())),
            "下载" | "下载内容" => Some(Location::Folder(self.paths.downloads.clone())),
            "文档" => Some(Location::Folder(self.paths.documents.clone())),
            "图片" => Some(Location::Folder(self.paths.pictures.clone())),
            "音乐" => Some(Location::Folder(self.paths.music.clone())),
            "视频" => Some(Location::Folder(self.paths.videos.clone())),
            _ => None,
        };
        if let Some(loc) = builtin {
            self.navigate(loc);
            return;
        }
        // 卷标当盘符用：数据 / 数据: / 数据:\ / 数据\子路径 / "数据 (F:)" 都合法。
        let by_label: Vec<(String, PathBuf)> = shell::list_drives()
            .into_iter()
            .filter_map(|e| {
                let d = e.drive?;
                if d.label.is_empty() { return None; }
                Some((d.label.to_ascii_lowercase(), PathBuf::from(format!("{}:\\", d.letter))))
            })
            .collect();
        let lower = trimmed.to_ascii_lowercase();
        for (label, root) in &by_label {
            let rest_opt = if lower == *label {
                Some("")
            } else if let Some(rest) = lower.strip_prefix(label) {
                // 允许 "数据:" / "数据:\" / "数据\xxx" / "数据:xxx"，拒绝 "数据库" 这种前缀误匹配。
                if rest.starts_with(':') || rest.starts_with('\\') || rest.starts_with('/') {
                    Some(rest)
                } else { None }
            } else { None };
            if let Some(rest) = rest_opt {
                let tail = rest.trim_start_matches([':', '\\', '/']);
                let path = if tail.is_empty() { root.clone() } else { root.join(tail) };
                if path.is_dir() { self.navigate(Location::Folder(path)); return; }
            }
        }
        // 驱动器名：C: / C:// / "Windows11 (C:)" 都合法，提取盘符补成根路径。
        let drive = {
            let t = trimmed.as_str();
            let letter = if t.len() == 2 && t.as_bytes()[1] == b':' && t.as_bytes()[0].is_ascii_alphabetic() {
                Some(t.as_bytes()[0] as char)
            } else if t.len() == 3 && t.as_bytes()[1] == b':' && (t.as_bytes()[2] == b'\\' || t.as_bytes()[2] == b'/') && t.as_bytes()[0].is_ascii_alphabetic() {
                Some(t.as_bytes()[0] as char)
            } else if let (Some(l), Some(r)) = (t.rfind('('), t.rfind(')')) {
                let inner = &t[l + 1..r];
                if inner.len() == 2 && inner.as_bytes()[1] == b':' && inner.as_bytes()[0].is_ascii_alphabetic() {
                    Some(inner.as_bytes()[0] as char)
                } else { None }
            } else { None };
            letter.map(|c| PathBuf::from(format!("{c}:\\")))
        };
        if let Some(path) = drive {
            self.navigate(Location::Folder(path));
            return;
        }
        let path = PathBuf::from(&trimmed);
        if path.is_dir() {
            self.navigate(Location::Folder(path));
        } else if path.exists() {
            self.toast_error("这不是文件夹，无法打开".to_owned());
        } else {
            self.toast_error(format!("路径不存在：{trimmed}"));
        }
    }

    /// 打开系统属性页（取第一个选中项）。
    pub fn show_properties_selected(&mut self) {
        self.menu = None;
        let path = self
            .active_tab()
            .selected_entries()
            .first()
            .map(|e| e.path.clone());
        match path {
            Some(path) => shell::show_properties(&path),
            None => self.toast("请先选择一个项目".to_owned()),
        }
    }

    pub fn clear_selection(&mut self) {
        let tab = self.active_tab_mut();
        tab.selected.clear();
        tab.anchor = None;
    }

    pub fn select_path(&mut self, path: &Path) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        let entries = tab.entries();
        if let Some(pos) = tab
            .view
            .iter()
            .position(|&i| entries[i].path == path)
        {
            let p = entries[tab.view[pos]].path.clone();
            tab.selected.clear();
            tab.selected.insert(p);
            tab.anchor = Some(pos);
            tab.scroll_to_selected = true;
        }
    }

    fn apply_cli_select(&mut self) {
        let Some(name) = self.cli_select_pending.take() else {
            return;
        };
        let idx = self.active;
        self.ensure_view(idx);
        let target = {
            let tab = &self.tabs[idx];
            tab.entries()
                .iter()
                .find(|e| e.name == name || e.path.file_name().map(|n| n.to_string_lossy() == name.as_str()).unwrap_or(false))
                .map(|e| e.path.clone())
        };
        if let Some(path) = target {
            self.select_path(&path);
        } else {
            self.cli_select_pending = Some(name);
        }
    }

    // ------------------------------ 打开与激活 ------------------------------

    pub fn open_visible(&mut self, vis_index: usize) {
        let idx = self.active;
        self.ensure_view(idx);
        let entry = {
            let tab = &self.tabs[idx];
            tab.view
                .get(vis_index)
                .and_then(|&i| tab.entries().get(i))
                .cloned()
        };
        if let Some(entry) = entry {
            self.open_entry(&entry);
        }
    }

    pub fn open_entry(&mut self, entry: &Entry) {
        if entry.is_dir() {
            self.navigate(Location::Folder(entry.path.clone()));
        } else if let Err(error) = shell::open_with_shell(&entry.path) {
            self.toast_error(error);
        }
    }

    pub fn open_selected(&mut self) {
        let entry = self.active_tab().single_selected().cloned();
        if let Some(entry) = entry {
            self.open_entry(&entry);
        }
    }

    // ------------------------------ 文件操作 ------------------------------

    pub fn new_folder(&mut self) {
        self.menu = None;
        let Some(dir) = self.listing_dir(&self.tabs[self.active].location.clone()) else {
            self.toast("此位置不能新建文件夹".to_owned());
            return;
        };
        match ops::create_new_folder(&dir) {
            Ok(path) => {
                let idx = self.active;
                self.tabs[idx].pending_select = Some(path.clone());
                self.tabs[idx].pending_rename = Some(path);
                self.refresh_tab(idx);
            }
            Err(error) => self.toast_error(error),
        }
    }

    pub fn new_text_file(&mut self) {
        self.menu = None;
        let Some(dir) = self.listing_dir(&self.tabs[self.active].location.clone()) else {
            self.toast("此位置不能新建文件".to_owned());
            return;
        };
        match ops::create_new_text_file(&dir) {
            Ok(path) => {
                let idx = self.active;
                self.tabs[idx].pending_select = Some(path.clone());
                self.tabs[idx].pending_rename = Some(path);
                self.refresh_tab(idx);
            }
            Err(error) => self.toast_error(error),
        }
    }

    pub fn start_rename_selected(&mut self) {
        let entry = self.active_tab().single_selected().cloned();
        if let Some(entry) = entry {
            self.start_rename(entry.path);
        }
    }

    pub fn start_rename(&mut self, path: PathBuf) {
        // 搜索结果跨目录，也可以重命名；此电脑 / 网络根视图没有可重命名的对象。
        if matches!(
            self.tabs[self.active].location,
            Location::ThisPC | Location::Network
        ) {
            return;
        }
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            return;
        };
        self.menu = None;
        self.renaming = Some(RenameState {
            path,
            original: name.clone(),
            text: name,
            focus_requested: false,
            error: None,
        });
    }

    pub fn cancel_rename(&mut self) {
        self.renaming = None;
    }

    pub fn commit_rename(&mut self) {
        let Some(state) = self.renaming.take() else {
            return;
        };
        let new_name = state.text.trim().to_owned();
        if new_name.is_empty() {
            self.renaming = Some(state);
            if let Some(r) = &mut self.renaming {
                r.error = Some("名称不能为空".to_owned());
            }
            return;
        }
        if new_name == state.original {
            return;
        }
        if new_name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            || new_name == "."
            || new_name == ".."
        {
            let mut state = state;
            state.error = Some("文件名不能包含下列任何字符：\\ / : * ? \" < > |".to_owned());
            self.renaming = Some(state);
            return;
        }
        let Some(parent) = state.path.parent() else {
            return;
        };
        let target = parent.join(&new_name);
        if target.exists() {
            let mut state = state;
            state.error = Some("此位置已经包含同名的文件或文件夹".to_owned());
            self.renaming = Some(state);
            return;
        }
        match std::fs::rename(&state.path, &target) {
            Ok(()) => {
                let idx = self.active;
                self.tabs[idx].pending_select = Some(target);
                self.refresh_tab(idx);
            }
            Err(error) => {
                let mut state = state;
                state.error = Some(format!("重命名失败：{error}"));
                self.renaming = Some(state);
            }
        }
    }

    pub fn request_delete_selected(&mut self) {
        self.menu = None;
        let entries: Vec<Entry> = self
            .active_tab()
            .selected_entries()
            .into_iter()
            .cloned()
            .collect();
        if entries.is_empty() {
            return;
        }
        if entries.iter().any(|e| e.is_drive()) {
            self.toast_error("不能删除驱动器".to_owned());
            return;
        }
        let paths: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        let (title, message, confirm_label) = if entries.len() == 1 {
            let entry = &entries[0];
            if entry.is_dir() {
                (
                    "删除文件夹".to_owned(),
                    format!("确定要将文件夹“{}”移动到回收站吗？", entry.name),
                    "删除文件夹".to_owned(),
                )
            } else {
                (
                    "删除文件".to_owned(),
                    format!("确定要将“{}”移动到回收站吗？", entry.name),
                    "删除文件".to_owned(),
                )
            }
        } else {
            (
                "删除多个项目".to_owned(),
                format!("确定要将这 {} 个项目移动到回收站吗？", entries.len()),
                format!("删除 {} 个项目", entries.len()),
            )
        };
        self.dialog = Some(DialogState::ConfirmDelete {
            paths,
            title,
            message,
            confirm_label,
        });
    }

    pub fn confirm_delete(&mut self) {
        let Some(DialogState::ConfirmDelete { paths, .. }) = self.dialog.take() else {
            return;
        };
        self.toast("正在移动到回收站…".to_owned());
        ops::spawn_delete(self.task_tx.clone(), paths);
    }

    pub fn copy_selection(&mut self, cut: bool) {
        self.menu = None;
        let paths: Vec<PathBuf> = self
            .active_tab()
            .selected_entries()
            .iter()
            .filter(|e| !e.is_drive())
            .map(|e| e.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len();
        self.clipboard = Some(Clipboard {
            paths,
            mode: if cut {
                ClipboardMode::Cut
            } else {
                ClipboardMode::Copy
            },
        });
        self.toast(if cut {
            format!("已剪切 {count} 个项目")
        } else {
            format!("已复制 {count} 个项目")
        });
    }

    pub fn can_paste(&self) -> bool {
        self.clipboard.is_some() && self.listing_dir(&self.tabs[self.active].location).is_some()
    }

    pub fn paste(&mut self) {
        self.menu = None;
        let Some(clipboard) = self.clipboard.clone() else {
            return;
        };
        let Some(dest_dir) = self.listing_dir(&self.tabs[self.active].location.clone()) else {
            self.toast("此位置不能粘贴文件".to_owned());
            return;
        };
        self.toast("正在粘贴…".to_owned());
        ops::spawn_paste(self.task_tx.clone(), clipboard, dest_dir);
    }

    pub fn copy_paths_of_selection(&mut self, ctx: &egui::Context) {
        self.menu = None;
        let entries = self.active_tab().selected_entries();
        if entries.is_empty() {
            return;
        }
        let text = entries
            .iter()
            .map(|e| e.path.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\r\n");
        ctx.copy_text(text);
        self.toast("已复制路径，可粘贴分享".to_owned());
    }



    // ------------------------------ 提示与菜单 ------------------------------

    pub fn toast(&mut self, text: String) {
        self.toast = Some(Toast {
            text,
            kind: ToastKind::Info,
            until: Instant::now() + Duration::from_secs(3),
        });
    }

    pub fn toast_error(&mut self, text: String) {
        self.toast = Some(Toast {
            text,
            kind: ToastKind::Error,
            until: Instant::now() + Duration::from_secs(4),
        });
    }

    pub fn open_menu(&mut self, kind: MenuKind, pos: Pos2) {
        self.menu = Some(MenuState { kind, pos, opened_frame: self.frame_no });
    }

    /// 点击同一工具条按钮时切换菜单开关；点击其他按钮时打开对应菜单。
    pub fn toggle_menu(&mut self, kind: MenuKind, pos: Pos2) {
        if matches!(&self.menu, Some(m) if m.kind == kind) {
            self.menu = None;
        } else {
            self.open_menu(kind, pos);
        }
    }

    // ------------------------------ 搜索 ------------------------------

    pub fn on_search_changed(&mut self) {
        let idx = self.active;
        let tab = &mut self.tabs[idx];
        if tab.search.trim().is_empty() {
            tab.clear_search();
            tab.anchor = None;
            tab.selected.clear();
            return;
        }
        tab.search_active = true;
        tab.search_token = 0;
        tab.searching = true;
        tab.search_error = None;
        tab.search_pending_at = Some(Instant::now() + Duration::from_millis(120));
        tab.anchor = None;
        tab.selected.clear();
        tab.scroll_to_selected = false;
        tab.view_dirty = true;
    }

    pub fn clear_search(&mut self) {
        let idx = self.active;
        self.tabs[idx].clear_search();
        self.tabs[idx].selected.clear();
        self.tabs[idx].anchor = None;
        self.tabs[idx].view_dirty = true;
    }

    pub fn search_placeholder(&self, tab: &Tab) -> String {
        if self.everything.is_ready() {
            format!("在 {} 中搜索", self.location_title(&tab.location))
        } else {
            "搜索需要 Everything（未运行）".to_owned()
        }
    }

    pub fn everything_status(&self) -> EverythingStatus {
        self.everything.status()
    }

    // ------------------------------ 预览 ------------------------------

    pub fn reset_preview(&mut self) {
        self.preview.path = None;
        self.preview.entry = None;
        self.preview.content = PreviewContent::None;
        self.preview.selected_count = 0;
        self.preview.token = self.alloc_token();
    }

    fn sync_preview(&mut self, ctx: &egui::Context) {
        if !self.show_preview {
            return;
        }
        let idx = self.active;
        self.ensure_view(idx);
        let count = self.tabs[idx].selected.len();
        self.preview.selected_count = count;
        let single: Option<Entry> = self.tabs[idx].single_selected().cloned();
        let new_path = single.as_ref().map(|e| e.path.clone());
        if self.preview.path == new_path {
            return;
        }
        self.reset_preview();
        self.preview.selected_count = count;
        self.preview.path = new_path;
        let Some(entry) = single else {
            return;
        };
        self.preview.entry = Some(entry.clone());
        if entry.is_dir() {
            return;
        }
        let token = self.alloc_token();
        self.preview.token = token;
        let path = entry.path.clone();
        if is_image_ext(&entry.extension) {
            self.preview.content = PreviewContent::Loading;
            let tx = self.preview_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("preview-image".to_owned())
                .spawn(move || {
                    let result = decode_image_preview(&path);
                    let _ = tx.send(PreviewMsg::Image { token, path, result });
                    ctx.request_repaint();
                });
        } else if is_text_ext(&entry.extension) {
            self.preview.content = PreviewContent::Loading;
            let tx = self.preview_tx.clone();
            let ctx = ctx.clone();
            let _ = std::thread::Builder::new()
                .name("preview-text".to_owned())
                .spawn(move || {
                    let result = read_text_preview(&path);
                    let _ = tx.send(PreviewMsg::Text { token, path, result });
                    ctx.request_repaint();
                });
        } else {
            self.preview.content = PreviewContent::Unsupported(format!(
                "此文件类型（{}）暂不支持预览。",
                if entry.extension.is_empty() {
                    "未知".to_owned()
                } else {
                    entry.extension.to_ascii_uppercase()
                }
            ));
        }
    }

    // ------------------------------ 快捷键 ------------------------------

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            let (enter, escape) = ctx.input(|i| {
                (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape))
            });
            if escape {
                self.dialog = None;
            } else if enter {
                self.confirm_delete();
            }
            return;
        }
        if self.renaming.is_some() {
            // 重命名输入框拥有焦点，Esc 取消；Enter 由输入框失焦逻辑提交。
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.cancel_rename();
            }
            return;
        }
        if ctx.wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.clear_selection();
            }
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.menu.take().is_none() {
                self.clear_selection();
            }
            return;
        }

        let (alt, ctrl, shift) = ctx.input(|i| (i.modifiers.alt, i.modifiers.command, i.modifiers.shift));
        let pressed = |key: egui::Key| ctx.input(|i| i.key_pressed(key));

        if alt && pressed(egui::Key::ArrowLeft) {
            self.go_back();
        } else if alt && pressed(egui::Key::ArrowRight) {
            self.go_forward();
        } else if alt && pressed(egui::Key::ArrowUp) {
            self.go_up();
        } else if pressed(egui::Key::F5) {
            self.refresh();
        } else if ctrl && shift && pressed(egui::Key::N) {
            self.new_folder();
        } else if ctrl && shift && pressed(egui::Key::C) {
            self.copy_paths_of_selection(ctx);
        } else if ctrl && pressed(egui::Key::C) {
            self.copy_selection(false);
        } else if ctrl && pressed(egui::Key::X) {
            self.copy_selection(true);
        } else if ctrl && pressed(egui::Key::V) {
            if self.can_paste() {
                self.paste();
            }
        } else if ctrl && pressed(egui::Key::A) {
            self.select_all();
        } else if ctrl && pressed(egui::Key::F) {
            self.search_focus_request = true;
        } else if ctrl && pressed(egui::Key::L) {
            self.search_focus_request = true;
        } else if alt && pressed(egui::Key::Enter) {
            self.show_properties_selected();
        } else if pressed(egui::Key::F2) {
            self.start_rename_selected();
        } else if pressed(egui::Key::Delete) {
            self.request_delete_selected();
        } else if pressed(egui::Key::Enter) {
            self.open_selected();
        } else if pressed(egui::Key::Backspace) {
            self.go_up();
        } else if pressed(egui::Key::ArrowDown) || pressed(egui::Key::ArrowUp) {
            self.move_selection(pressed(egui::Key::ArrowDown), shift);
        } else if pressed(egui::Key::Tab) && !shift {
            self.cycle_tab();
        } else if ctrl && pressed(egui::Key::W) {
            let active = self.active;
            self.close_tab(active, ctx);
        } else if ctrl && pressed(egui::Key::T) {
            self.new_tab(Location::ThisPC);
        }
    }

    fn move_selection(&mut self, down: bool, extend: bool) {
        let idx = self.active;
        self.ensure_view(idx);
        let tab = &mut self.tabs[idx];
        if tab.view.is_empty() {
            return;
        }
        let current = tab.anchor.unwrap_or(usize::MAX);
        let next = if current == usize::MAX {
            if down { 0 } else { tab.view.len() - 1 }
        } else if down {
            (current + 1).min(tab.view.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        if extend {
            if tab.anchor.is_none() {
                tab.anchor = Some(next);
            }
            self.select_range(next);
        } else {
            self.select_only(next);
        }
        self.tabs[idx].scroll_to_selected = true;
    }

    fn cycle_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active = (self.active + 1) % self.tabs.len();
            self.renaming = None;
            self.reset_preview();
        }
    }

    // ------------------------------ 自动截图 ------------------------------

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(target) = self.cli.screenshot.clone() else {
            return;
        };
        if self.screenshot_done {
            return;
        }
        let elapsed = self.startup.elapsed().as_millis() as u64;
        if elapsed < self.cli.delay_ms {
            ctx.request_repaint_after(Duration::from_millis(30));
            return;
        }
        self.screenshot_done = true;
        ctx.capture_and_close(target);
    }
}

// ---------------------------------------------------------------------------
// 预览辅助函数
// ---------------------------------------------------------------------------

fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp")
}

fn is_text_ext(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "md"
            | "rs"
            | "toml"
            | "json"
            | "jsonl"
            | "py"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cs"
            | "js"
            | "ts"
            | "tsx"
            | "html"
            | "htm"
            | "css"
            | "xml"
            | "yaml"
            | "yml"
            | "ini"
            | "cfg"
            | "conf"
            | "log"
            | "bat"
            | "cmd"
            | "ps1"
            | "sh"
            | "gitignore"
            | "lock"
            | "csv"
    )
}

fn decode_image_preview(path: &Path) -> Result<(ColorImage, [u32; 2]), String> {
    let img = image::open(path).map_err(|e| format!("无法解码图像：{e}"))?;
    let (width, height) = (img.width(), img.height());
    let thumb = if width > 560 || height > 420 {
        img.thumbnail(560, 420)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let size = [rgba.width() as usize, rgba.height() as usize];
    let color = ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
    Ok((color, [width, height]))
}

fn read_text_preview(path: &Path) -> Result<String, String> {
    let file = File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut buf = Vec::new();
    file.take(48 * 1024)
        .read_to_end(&mut buf)
        .map_err(|e| format!("无法读取文件：{e}"))?;
    if buf.contains(&0) {
        return Err("这是二进制文件，无法以文本方式预览。".to_owned());
    }
    let text = String::from_utf8_lossy(&buf);
    let text = text.trim_start_matches('\u{feff}');
    let mut result: String = text.chars().take(8000).collect();
    if text.chars().count() > 8000 {
        result.push_str("\n…（内容已截断）");
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// eframe 入口
// ---------------------------------------------------------------------------

impl ExplorerApp {
    pub fn frame(&mut self, ctx: &egui::Context) {
        self.frame_no = self.frame_no.wrapping_add(1);
        self.icons.poll(ctx);
        self.poll_scanner();
        self.sync_everything_status();
        self.poll_search();
        self.tick_search();
        self.poll_tasks();
        self.poll_preview(ctx);
        self.apply_cli_select();

        // 命令行搜索参数在启动后自动填入。
        if !self.cli_search_applied {
            if let Some(query) = self.cli.search.clone() {
                if !query.is_empty() {
                    let idx = self.active;
                    self.tabs[idx].search = query;
                    self.tabs[idx].search_active = true;
                    self.tabs[idx].searching = true;
                    self.tabs[idx].search_pending_at =
                        Some(Instant::now() + Duration::from_millis(500));
                    self.tabs[idx].view_dirty = true;
                }
            }
            self.cli_search_applied = true;
        }

        self.handle_shortcuts(ctx);
        self.sync_preview(ctx);
        self.ensure_view(self.active);

        crate::ui::draw(self, ctx);

        // 没有任何输入框处于编辑态时，隐藏原生 EDIT（点击别处/失焦）。
        let want_edit = self.renaming.is_some() || self.addr_edit.is_some() || self.search_input_active;
        if !want_edit { crate::platform::edit_end(); }

        self.handle_screenshot(ctx);

        let has_pending_work = self.tabs.iter().any(|t| {
            t.loading || t.searching || t.search_pending_at.is_some()
        }) || self.preview.path.is_some() && matches!(self.preview.content, PreviewContent::Loading);
        if has_pending_work {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if let Some(toast) = &self.toast {
            if Instant::now() >= toast.until {
                self.toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

}

#[allow(dead_code)]
fn _entry_kind_hint(_: EntryKind) {}
