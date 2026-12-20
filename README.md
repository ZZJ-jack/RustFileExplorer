# RustFileExplorer

用 Rust 编写的 Windows 11 风格文件资源管理器预览版。界面参考 Windows 11 文件资源管理器的深色主题，默认使用 OpenGL（Glow）GPU 渲染（低内存占用），可选 wgpu/DX12 后端，支持后台并行扫描、异步系统图标缓存与 Everything 索引搜索。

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
- 多标签页（`Ctrl+T` 新建、`Ctrl+W` 关闭、点击标签切换）
- 此电脑：本地磁盘 + 网络位置分组，容量进度条与三位有效数字容量显示，断开的网络驱动器显示红叉
- 文件夹浏览：详细信息视图（虚拟滚动）与大图标视图（虚拟网格），支持排序、隐藏项目开关
- 真实系统图标：通过 Windows Shell 接口提取图标（包含 C: 系统盘标识、网络驱动器、exe/lnk 内嵌图标等）
- Everything 索引搜索：搜索框直接调用本机已安装的 Everything，支持当前目录范围限定（`path:"目录" 关键词`）与全局搜索
- 预览窗格：文件信息、图片预览（PNG/JPG/BMP/GIF/WebP）、文本预览（源码/配置/日志等）
- 常用文件操作：新建文件夹、新建文本文档、内联重命名、复制、剪切、粘贴、删除到回收站（带确认）、复制路径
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

- **GPU 渲染（默认 OpenGL）**：egui 的 2D 自绘界面默认走 OpenGL（Glow）后端，常驻内存约 140 MB；设置环境变量 `RFE_RENDERER=wgpu` 可切换为 wgpu + DirectX 12（已配置 `MemoryHints::MemoryUsage`，避免默认的 256 MiB + 64 MiB 预留块），任一后端初始化失败会自动回退到另一个
- **后台并行扫描**：目录枚举在独立线程执行；条目数 ≥ 256 时按 CPU 核心数分块并行读取元数据
- **扫描结果带 token**：快速连续导航时，过期请求的结果会被直接丢弃，不会出现“旧目录覆盖新目录”
- **虚拟化列表**：详细信息视图使用 `ScrollArea::show_rows`，大图标视图只布局可视区域内的磁贴，十万级条目依然只绘制可见行
- **异步图标缓存（有界 LRU）**：Shell 图标由 4 个后台工作线程提取并转为纹理缓存，最多保留 384 个纹理、超出后按最近最少使用淘汰并释放；普通文件按扩展名共享图标，断开的网络驱动器不会调用可能阻塞的 Shell 图标接口
- **异步搜索**：Everything 查询在专用线程串行执行并做 120ms 输入防抖；单次最多生成 5000 条结果，同时显示真实命中总数与查询耗时
- **非阻塞文件操作**：复制、剪切粘贴、删除到回收站均在后台线程执行

## 代码结构

```text
src/
├── main.rs        入口：窗口配置、OpenGL 默认渲染与 wgpu 可选/自动回退
├── app.rs         应用状态、标签页、导航历史、选择、文件操作、快捷键、预览调度
├── model.rs       领域模型：位置、条目、驱动器、排序、容量/大小格式化
├── shell.rs       Win32 封装：图标提取、驱动器枚举、Shell 打开、回收站、自然排序、时间格式化
├── everything.rs  查找本机 Everything 组件并通过 IPC 搜索（独立工作线程）
├── icons.rs       异步图标工作线程池与纹理缓存
├── scanner.rs     后台目录扫描（大目录并行读取元数据）
├── ops.rs         新建/复制/移动/删除等文件操作与后台任务
├── theme.rs       配色、字体、Fluent 图标字形、布局常量、应用图标
└── ui/
    ├── mod.rs     顶层布局、标题/标签栏、导航栏、命令栏、状态栏、通用绘制辅助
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
- 暂不支持拖放移动文件、地址栏手工输入路径、标签页拖拽排序
- 删除默认进入回收站；新建/重命名/粘贴等操作未做撤销栈
