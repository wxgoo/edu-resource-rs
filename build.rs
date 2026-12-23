//! 为三个可执行程序嵌入 Windows 图标（调用 Windows SDK 的 rc.exe 生成 .res）。
//! 仅 Windows 目标生效，非 Windows 平台直接跳过。

use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("RC") {
        let p = PathBuf::from(p);
        if p.is_file() {
            return Some(p);
        }
    }
    // 从 PATH 查找
    if let Ok(paths) = std::env::var("PATH") {
        for dir in paths.split(';') {
            let candidate = Path::new(dir).join("rc.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    // 扫描 Windows Kits 10 的最新版本
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut found: Vec<PathBuf> = Vec::new();
    if let Ok(versions) = std::fs::read_dir(kits) {
        for v in versions.flatten() {
            let p = v.path().join("x64").join("rc.exe");
            if p.is_file() {
                found.push(p);
            }
        }
    }
    found.sort();
    found.pop()
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    println!("cargo:rerun-if-changed=assets");
    let Some(rc) = find_rc() else {
        println!("cargo:warning=未找到 rc.exe，跳过图标嵌入");
        return;
    };
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    for (bin, ico_name) in [
        ("edu-resource-rs", "edu-resource-rs.ico"),
        ("edu-launcher", "edu-launcher.ico"),
        ("seed_admin", "seed_admin.ico"),
    ] {
        let ico_src = assets.join(ico_name);
        println!("cargo:rerun-if-changed={}", ico_src.display());
        if !ico_src.is_file() {
            continue;
        }
        // 复制到 OUT_DIR，避免源路径中文或空格导致 rc.exe 解析失败
        let ico_copy = out.join(ico_name);
        if std::fs::copy(&ico_src, &ico_copy).is_err() {
            continue;
        }
        let ico_path = ico_copy.to_string_lossy().replace('\\', "/");
        let rc_src = out.join(format!("{bin}.rc"));
        let res = out.join(format!("{bin}.res"));
        if std::fs::write(&rc_src, format!("1 ICON \"{ico_path}\"\n")).is_err() {
            continue;
        }
        let status = Command::new(&rc)
            .args(["/nologo", "/fo"])
            .arg(&res)
            .arg(&rc_src)
            .status();
        match status {
            Ok(s) if s.success() && res.is_file() => {
                println!("cargo:rustc-link-arg-bin={bin}={}", res.display());
            }
            _ => println!("cargo:warning=图标资源编译失败: {bin}"),
        }
    }
}
