//! 把 assets/icon.ico 编译进 exe 资源段，使任务栏/资源管理器显示自定义图标。
//! 直接调用 Windows SDK 的 rc.exe，避免引入额外构建依赖。
//! 若找不到 rc.exe（非 MSVC 环境），静默跳过，不影响编译。

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest.join("assets").join("icon.ico");
    if !icon.exists() {
        return;
    }

    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let rc_file = out_dir.join("authkey_icon.rc");
    let res_file = out_dir.join("authkey_icon.res");

    // rc.exe 的字符串转义：反斜杠需写成 \\，引号写成 ""
    let ico_escaped = icon.to_string_lossy().replace('\\', "\\\\");
    let rc_body = format!(
        "1 ICON \"{ico}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION 1,0,0,0\n\
         PRODUCTVERSION 1,0,0,0\n\
         FILEFLAGSMASK 0x3fL\n\
         FILEFLAGS 0x0L\n\
         FILEOS 0x40004L\n\
         FILETYPE 0x1L\n\
         FILESUBTYPE 0x0L\n\
         BEGIN\n\
         \x20 BLOCK \"StringFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   BLOCK \"080404b0\"\n\
         \x20   BEGIN\n\
         \x20     VALUE \"FileDescription\", \"AuthKey 2FA 验证码管理器\"\n\
         \x20     VALUE \"FileVersion\", \"1.0.0.0\"\n\
         \x20     VALUE \"InternalName\", \"authkey\"\n\
         \x20     VALUE \"OriginalFilename\", \"authkey.exe\"\n\
         \x20     VALUE \"ProductName\", \"AuthKey\"\n\
         \x20     VALUE \"ProductVersion\", \"1.0.0.0\"\n\
         \x20   END\n\
         \x20 END\n\
         \x20 BLOCK \"VarFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   VALUE \"Translation\", 0x804, 1200\n\
         \x20 END\n\
         END\n",
        ico = ico_escaped
    );

    // rc.exe 对 UTF-8 支持不稳，写成带 BOM 的 UTF-16LE 最保险（中文不乱码）
    if std::fs::write(&rc_file, to_utf16le_with_bom(&rc_body)).is_err() {
        return;
    }

    let Some(rc) = find_rc() else {
        println!("cargo:warning=未找到 rc.exe，跳过 exe 图标嵌入");
        return;
    };

    let output = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_file)
        .arg(&rc_file)
        .output();

    match output {
        Ok(o) if o.status.success() && res_file.exists() => {
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }
        Ok(o) => {
            let msg = String::from_utf8_lossy(&o.stderr);
            println!("cargo:warning=rc.exe 执行失败，跳过 exe 图标嵌入: {}", msg.trim());
        }
        Err(e) => {
            println!("cargo:warning=无法运行 rc.exe，跳过 exe 图标嵌入: {e}");
        }
    }
}

fn to_utf16le_with_bom(s: &str) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFE];
    for u in s.encode_utf16() {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// 在 Windows SDK 目录中查找 rc.exe（PATH 里通常没有）。
fn find_rc() -> Option<PathBuf> {
    // 1) PATH 里直接可用
    if let Ok(o) = Command::new("rc.exe").arg("/?").output() {
        if o.status.success() || o.status.code().is_some() {
            return Some(PathBuf::from("rc.exe"));
        }
    }
    // 2) Windows Kits\10\bin\<ver>\{x64,x86}\rc.exe，优先最高版本
    //    本机 ProgramFiles(x86) 变量值缺少空格，故同时枚举常见根目录。
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        roots.push(PathBuf::from(pf86).join("Windows Kits"));
    }
    roots.push(PathBuf::from(r"C:\Program Files (x86)\Windows Kits"));
    roots.push(PathBuf::from(r"C:\Program Files\Windows Kits"));

    for root in roots {
        let bin = root.join("10").join("bin");
        let Ok(entries) = std::fs::read_dir(&bin) else {
            continue;
        };
        let mut versions: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .collect();
        versions.sort();
        for v in versions.iter().rev() {
            for arch in ["x64", "x86"] {
                let candidate = v.join(arch).join("rc.exe");
                if candidate.exists() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}
