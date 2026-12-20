[CmdletBinding()]
param(
    [switch]$NoElevate,
    [switch]$SkipBuild
)

# RustFileExplorer 一键构建脚本：构建 Release 单文件并发布到 .\publish\RustFileExplorer.exe
# 构建过程需要写入 Cargo 的构建脚本输出目录；在受限终端中会被拒绝，因此默认自动请求管理员权限。

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $Root

$LogPath = Join-Path $env:TEMP 'RustFileExplorer-build.log'
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = New-Object Security.Principal.WindowsPrincipal($identity)
$isAdmin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)

if (-not $isAdmin -and -not $NoElevate) {
    Write-Host ''
    Write-Host ' [RustFileExplorer] 正在请求管理员权限以执行构建...' -ForegroundColor Yellow
    $argList = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ('"' + $PSCommandPath + '"'), '-NoElevate')
    if ($SkipBuild) { $argList += '-SkipBuild' }
    try {
        $proc = Start-Process -FilePath 'powershell.exe' -Verb RunAs -ArgumentList $argList -Wait -PassThru -ErrorAction Stop
    }
    catch {
        Write-Host " [错误] 提权失败：$($_.Exception.Message)" -ForegroundColor Red
        Write-Host '        请在管理员 PowerShell 中运行：powershell -ExecutionPolicy Bypass -File .\build.ps1 -NoElevate' -ForegroundColor DarkGray
        exit 1
    }
    if (Test-Path -LiteralPath $LogPath) {
        Get-Content -LiteralPath $LogPath -Encoding UTF8 -ErrorAction SilentlyContinue | ForEach-Object { Write-Host $_ }
    }
    exit $proc.ExitCode
}

$output = New-Object System.Collections.Generic.List[string]
function Write-Log([string]$Text, [string]$Color = 'Gray') {
    $output.Add($Text) | Out-Null
    Write-Host $Text -ForegroundColor $Color
}

$exitCode = 0
try {
    Write-Log ''
    Write-Log ' [RustFileExplorer] 正在构建 Release 单文件（opt-level=3 + MSVC 链接优化）...' 'Cyan'
    Write-Log ''

    # 定位 cargo（提权后 PATH 可能与普通终端不同，增加用户目录兜底）
    $cargoExe = $null
    $cargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargoCmd) { $cargoExe = $cargoCmd.Source }
    if (-not $cargoExe) {
        $fallback = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
        if (Test-Path -LiteralPath $fallback) { $cargoExe = $fallback }
    }
    if (-not $cargoExe) {
        throw '未找到 cargo，请先安装 Rust 工具链并把 %USERPROFILE%\.cargo\bin 加入 PATH。'
    }

    if (-not $SkipBuild) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        # PowerShell 5.1 在 ErrorActionPreference=Stop 时会把原生命令写入 stderr 的进度行当成终止错误，
        # 因此调用 cargo 期间临时改为 Continue，最终以 $LASTEXITCODE 判定成败。
        $previousEap = $ErrorActionPreference
        $ErrorActionPreference = 'Continue'
        & $cargoExe build --release --bin rust-file-explorer 2>&1 | ForEach-Object {
            $line = [string]$_
            Write-Host $line
            $output.Add($line) | Out-Null
        }
        $code = $LASTEXITCODE
        $ErrorActionPreference = $previousEap
        $sw.Stop()
        if ($code -ne 0) {
            throw "cargo build 失败（退出码 $code）。"
        }
        Write-Log (" 编译完成，用时 {0:N1} 秒。" -f $sw.Elapsed.TotalSeconds) 'DarkGray'
    }

    $sourceExe = Join-Path $Root 'target\release\rust-file-explorer.exe'
    if (-not (Test-Path -LiteralPath $sourceExe)) {
        throw "找不到构建产物：$sourceExe"
    }

    # 校验 PE：必须是 x64 GUI 子系统，避免发布成带控制台窗口的程序
    $bytes = [System.IO.File]::ReadAllBytes($sourceExe)
    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    $machine = [BitConverter]::ToUInt16($bytes, $peOffset + 4)
    $subsystem = [BitConverter]::ToUInt16($bytes, $peOffset + 0x5C)
    if ($machine -ne 0x8664) { throw ('产物不是 x64 可执行文件（Machine=0x{0:X4}）。' -f $machine) }
    if ($subsystem -ne 2) { throw "产物不是 Windows GUI 子系统（Subsystem=$subsystem）。" }

    $publishDir = Join-Path $Root 'publish'
    New-Item -ItemType Directory -Force -Path $publishDir | Out-Null
    $publishedExe = Join-Path $publishDir 'RustFileExplorer.exe'
    Copy-Item -LiteralPath $sourceExe -Destination $publishedExe -Force

    $info = Get-Item -LiteralPath $publishedExe
    $hash = (Get-FileHash -LiteralPath $publishedExe -Algorithm SHA256).Hash.ToLowerInvariant()
    $sizeMiB = [math]::Round($info.Length / 1MB, 2)

    Write-Log ''
    Write-Log (" [完成] 单文件已发布：{0}" -f $publishedExe) 'Green'
    Write-Log ("        大小：{0:N0} 字节（{1} MiB）" -f $info.Length, $sizeMiB) 'Gray'
    Write-Log ("        SHA256：{0}" -f $hash) 'DarkGray'
    Write-Log '        提示：程序不内嵌 Everything；搜索功能直接调用本机已安装并运行的 Everything。' 'DarkGray'
    Write-Log ''
}
catch {
    $exitCode = 1
    Write-Log ''
    Write-Log (" [错误] {0}" -f $_.Exception.Message) 'Red'
    Write-Log ''
}
finally {
    try {
        $output | Out-File -LiteralPath $LogPath -Encoding UTF8 -Force
    }
    catch { }
}

exit $exitCode
