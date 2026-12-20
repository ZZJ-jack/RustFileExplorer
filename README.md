<p align="center">
  <img src="assets/logo.png" alt="RustFileExplorer logo" width="128" height="128">
</p>

# RustFileExplorer

用 Rust 编写的 Windows 11 风格文件资源管理器预览版。界面参考 Windows 11 文件资源管理器的深色主题，使用原生 Win32 窗体 + Direct2D 渲染 + DirectWrite 文本，事件驱动按需重绘；支持后台并行扫描、异步系统图标缓存与 Everything 索引搜索。

## 一键构建

在项目根目录执行：

```powershell
.\build
```

脚本会执行 `cargo build --release`，并把最终的单文件程序复制到：

```text
publish\RustFileExplorer.exe
```

`publish` 目录只包含这一个 exe，不需要携带任何 DLL 或资源文件。

## 功能预览

- Windows 11 深色外观：标签栏、导航栏、面包屑地址栏、命令栏、左侧导航、驱动器磁贴、预览窗格、状态栏
- 命令栏矢量图标：按设计稿（白 #dedede + 蓝 #47b8ff 双色）渲染为透明 PNG 并内嵌，覆盖新建/剪切/复制/粘贴/重命名/共享/删除/排序/查看/更多/预览/下拉箭头；所有悬浮提示在鼠标停留 600ms 后才显示
- 加载反馈只在左下角状态栏显示“正在扫描…”，切换目录时主内容区不再闪现居中提示
- 紧凑布局：此电脑驱动器磁贴（260×64）收紧行距与分组间距；侧边栏主文件夹/图库/固定文件夹的图标与文字统一右移，与“此电脑”“网络”对齐；详细信息视图去掉表头下方横线
- 专属 Logo 图标：`assets/logo.png` 由矢量源渲染，打包为多尺寸 `assets/logo.ico` 并由 `build.rs` 嵌入 exe，用作窗口 / 任务栏 / 文件图标
- 多标签页（`Ctrl+T` 新建、`Ctrl+W` 关闭、点击标签切换）
- 此电脑：本地磁盘 + 网络位置分组，容量进度条与三位有效数字容量显示，断开的网络驱动器显示红叉
- 文件夹浏览：详细信息视图（虚拟滚动）与大图标视图（虚拟网格），支持排序、隐藏项目开关
- 真实系统图标：通过 Windows Shell 接口提取图标（包含 C: 系统盘标识、网络驱动器、exe/lnk 内嵌图标等）
- Everything 索引搜索：搜索框直接调用本机已安装的 Everything，支持当前目录范围限定（`path:"目录" 关键词`）与全局搜索
- 预览窗格：文件信息、图片预览（PNG/JPG/BMP/GIF/WebP）、文本预览（源码/配置/日志等）
- 常用文件操作：新建文件夹、新建文本文档、内联重命名、复制、剪切、粘贴、删除到回收站（带确认）、复制路径
- 原生输入框：地址栏、搜索框、重命名框共用一个 Win32 原生 EDIT 子窗口，原生支持 `Ctrl+A/C/X/V`、中文输入法和右键菜单；进入编辑态自动全选，回车提交跳转、点击别处失焦只取消编辑不跳转；字体经 `GetTextFaceW` 校验，与 DirectWrite 渲染保持一致
- 智能地址栏：点击空白进入编辑并全选；内置名称（此电脑、网络、主文件夹、图库、桌面、下载、文档、图片、音乐、视频）、盘符（`C:`、`C:\`）、卷标（`数据`、`数据:\`，以及 `数据\子路径`）均可直接输入跳转
- 鼠标选择：详细信息 / 大图标 / 驱动器磁贴三处支持左键拖动框选（`Ctrl` 叠加），右键按下即时高亮选中并刷新预览与状态栏，点击空白处取消选择
- 右键菜单：文件/文件夹右键提供“属性（Alt+Enter）”，调用系统文件资源管理器的属性对话框
- 导航快捷键：`Alt+←` 后退、`Alt+→` 前进、`Alt+↑` / `Backspace` 上一级、`F5` 刷新、`Ctrl+F` 聚焦搜索、`Enter` 打开、`F2` 重命名、`Delete` 删除、`Ctrl+A` 全选、`Ctrl+C/X/V` 复制/剪切/粘贴、`Ctrl+Shift+N` 新建文件夹

## Everything 搜索说明

本程序**不内嵌** Everything，也不修改系统目录。运行时按以下顺序查找本机已安装的 Everything 组件 `Everything64.dll`，并通过 Everything IPC 查询正在运行的 Everything 索引：

1. exe 同目录
2. `%ProgramFiles%\EverythingToolbar`、`%ProgramFiles(x86)%\EverythingToolbar`
3. `%ProgramFiles%\Everything`、`%ProgramFiles(x86)%\Everything`
4. `%LOCALAPPDATA%\Programs\EverythingToolbar`
5. 注册表卸载项中 `Everything` / `EverythingToolbar` 的 `InstallLocation`、`DisplayIcon` 所在目录
6. 系统 `PATH`

因此使用搜索功能需要本机已安装并运行 Everything（与 EverythingToolbar 的依赖方式相同）。若 Everything 未运行或找不到其组件，搜索框会提示“搜索需要 Everything（未运行）”，其余文件管理功能不受影响。

## 性能设计

- **Direct2D / DirectWrite 渲染**：Win32 窗口 + `ID2D1HwndRenderTarget` 持久化设备上下文，空闲不重绘，输入/后台任务完成时按需 Invalidate；`EndDraw` 返回 `D2DERR_RECREATE_TARGET` 时丢弃并重建目标及全部位图/笔刷
- **原生 Win32 窗口**：使用系统标题栏、边框与最小化/最大化/关闭按钮（DWM 深色标题栏，标题栏背景 #0d0d0d 与标签栏同色连成一体），缩放、贴靠、最大化全部交给系统，不再自绘无边框窗口，彻底避免白框；标签栏右侧空白区域通过 WM_NCHITTEST 返回 HTCAPTION，与原生标题栏一样支持拖动、双击最大化/还原、拖到屏幕顶部贴靠最大化、从最大化拖出还原；内容布局随客户区尺寸、DPI 变化自动重排
- **后台并行扫描**：目录枚举在独立线程执行；条目数 ≥ 256 时按 CPU 核心数分块并行读取元数据
- **扫描结果带 token**：快速连续导航时，过期请求的结果会被直接丢弃，不会出现“旧目录覆盖新目录”
- **虚拟化列表**：详细信息视图使用 `ScrollArea::show_rows`，大图标视图只布局可视区域内的磁贴，十万级条目依然只绘制可见行
- **异步图标缓存（字节预算 + LRU）**：Shell 图标由快慢两条队列的工作线程提取（本地 6 / 网络 2）并转为 `ID2D1Bitmap`，按原始 RGBA 字节计费（8 MiB 上限），超出后淘汰最近最少使用的位图；位图创建后立即丢弃 CPU 端 RGBA 副本；一次性预热 Shell 缓存后无锁并行提取，滚动时预取视口外图标；映射网络盘根目录直接用系统内置网络驱动器图标，不访问网络
- **预览图独立管理**：右侧预览缩略图单独持有生命周期（最大 560×420），切换选中项即释放旧纹理，不混入图标缓存；文本预览走 DirectWrite 绘制
- **异步搜索**：Everything 查询在专用线程串行执行并做 120ms 输入防抖；单次最多生成 5000 条结果，同时显示真实命中总数与查询耗时
- **非阻塞文件操作**：复制、剪切粘贴、删除到回收站均在后台线程执行

## 代码结构

```text
assets/
├── logo.png       应用 Logo（512×512 RGBA 透明背景）
├── logo.ico       多尺寸图标（16/24/32/48/64/128/256），用于嵌入 exe 资源
└── cmd_icons/     命令栏双色矢量图标（SVG 源 + 透明 PNG，编译时 include_bytes! 内嵌）
build.rs           嵌入 Windows 清单与 Logo 图标资源
src/
├── main.rs        入口：解析命令行并启动平台层
├── platform.rs    Win32 原生窗口/消息循环（事件驱动）、DPI、截图、剪贴板、原生 EDIT 子窗口管理
├── egui.rs        兼容 egui 风格的立即模式 UI 薄层 + Direct2D/DirectWrite 后端
├── app.rs         应用状态、标签页、导航历史、选择、文件操作、快捷键、预览调度
├── model.rs       领域模型：位置、条目、驱动器、排序、容量/大小格式化
├── shell.rs       Win32 封装：图标提取、驱动器枚举、Shell 打开、回收站、自然排序、时间格式化
├── everything.rs  查找本机 Everything 组件并通过 IPC 搜索（独立工作线程）
├── icons.rs       异步图标工作线程池与按字节限制的 LRU 缓存
├── scanner.rs     后台目录扫描（大目录并行读取元数据）
├── ops.rs         新建/复制/移动/删除等文件操作与后台任务
├── theme.rs       配色、圆角、间距、字体大小、Fluent 图标字形
└── ui/
    ├── mod.rs     顶层布局、标题/标签栏、导航栏、命令栏、状态栏
    ├── sidebar.rs 左侧导航窗格
    ├── content.rs 此电脑磁贴、详细信息视图、大图标视图、搜索/空/错误状态
    ├── preview.rs 预览窗格
    └── overlays.rs 下拉/右键菜单、删除确认框、轻提示
```

全部源码注释均为中文。

## 预览版已知限制

- 仅支持 Windows 10/11 x64
- 复制/剪切使用程序内部剪贴板，暂未与资源管理器的系统剪贴板文件列表互通
- 搜索结果最多展示前 5000 条（状态栏会显示真实总数）
- 预览支持常见图片与文本文件，Office/PDF/视频缩略图暂未接入
- 分享按钮当前实现为“复制路径以便分享”
- 暂不支持拖放移动文件、标签页拖拽排序
- 删除默认进入回收站；新建/重命名/粘贴等操作未做撤销栈

## License

MIT License © 2026 ZZJ-JACK
