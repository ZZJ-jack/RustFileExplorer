use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    // 嵌入 Windows 清单文件，使应用支持每显示器 DPI 感知，并在由 Windows 托管时
    // 使用现代通用控件与深色标题栏行为。
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=build.rs");
        let manifest = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="RustFileExplorer" type="win32"/>
  <description>Rust File Explorer</description>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>"#;
        let out_dir = std::env::var("OUT_DIR").unwrap();
        let manifest_path = Path::new(&out_dir).join("rust_file_explorer.manifest");
        std::fs::write(&manifest_path, manifest).unwrap();
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}", manifest_path.display());
        println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");

        // 将 assets/logo.ico 作为资源 1 嵌入 exe（资源管理器图标 + 窗口/任务栏图标）。
        // 通过 Windows SDK 的 rc.exe 编译 .rc；找不到 rc.exe 时跳过，不影响运行时加载。
        let ico = Path::new("assets/logo.ico");
        println!("cargo:rerun-if-changed=assets/logo.ico");
        if ico.exists() {
            if let Some(rc_exe) = find_rc() {
                let ico_abs = std::fs::canonicalize(ico).unwrap_or_else(|_| ico.to_path_buf());
                let ico_str = ico_abs.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
                let res_rc = Path::new(&out_dir).join("rust_file_explorer.rc");
                let res_out = Path::new(&out_dir).join("rust_file_explorer.res");
                // RC 字符串里反斜杠是转义符，路径中的每个 \ 都必须写成 \\。
                let rc_text = format!("1 ICON \"{}\"\n", ico_str.replace('\\', "\\\\"));
                std::fs::write(&res_rc, rc_text).unwrap();
                match Command::new(&rc_exe)
                    .arg("/nologo")
                    .arg("/fo")
                    .arg(&res_out)
                    .arg(&res_rc)
                    .status()
                {
                    Ok(status) if status.success() => {
                        println!("cargo:rustc-link-arg-bins={}", res_out.display());
                    }
                    other => {
                        println!("cargo:warning=rc.exe 编译图标资源失败：{:?}，跳过嵌入图标", other);
                    }
                }
            }
        }
    }
}

/// 查找 Windows SDK 自带的资源编译器 rc.exe（取最高版本 x64）。
#[cfg(target_os = "windows")]
fn find_rc() -> Option<PathBuf> {
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for dir in versions.into_iter().rev() {
        let candidate = dir.join("x64").join("rc.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}
