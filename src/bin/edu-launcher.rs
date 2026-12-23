//! edu-launcher.exe —— 教学资源库图形启动器（Windows 原生窗口，无控制台黑框）
//! 把 start.ps1 / install-service.ps1 / uninstall-service.ps1 三份脚本合并为一个可执行文件。
//! 所有参数既可手工输入，也可自动读取/生成；配置持久化到 data/launcher.json。

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::env;
use std::ffi::{c_void, OsStr};
use std::fs;
use std::iter::once;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::ptr;

use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetStockObject, UpdateWindow, COLOR_WINDOW, DEFAULT_GUI_FONT, HBRUSH, HGDIOBJ,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegDeleteValueW, RegQueryValueExW,
    RegSetValueExW, HKEY_LOCAL_MACHINE, KEY_WRITE, REG_MULTI_SZ,
};
use windows_sys::Win32::UI::Controls::{EM_REPLACESEL, EM_SETSEL};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetDlgItem, GetMessageW,
    GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, LoadCursorW, MessageBoxW, PostQuitMessage,
    RegisterClassW, SendMessageW, SetWindowTextW, ShowWindow, TranslateMessage,
    WNDCLASSW, WM_COMMAND, WM_CREATE, WM_DESTROY, WM_SETFONT, WS_BORDER, WS_CHILD,
    WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_TABSTOP, WS_VISIBLE, WS_VSCROLL, ES_AUTOHSCROLL,
    ES_MULTILINE, ES_PASSWORD, ES_READONLY, BS_PUSHBUTTON, CW_USEDEFAULT, SW_SHOW,
    MB_ICONINFORMATION, MB_ICONERROR, MB_ICONWARNING, MB_YESNO, IDYES,
};

// ---------- 控件 ID ----------
const ID_PORT: i32 = 101;
const ID_KEY: i32 = 102;
const ID_MEDIA: i32 = 103;
const ID_ELIB: i32 = 104;
const ID_USER: i32 = 105;
const ID_PASS: i32 = 106;
const ID_STATUS: i32 = 200;
const BTN_GENKEY: i32 = 301;
const BTN_SAVE: i32 = 304;
const BTN_START: i32 = 305;
const BTN_INSTALL: i32 = 306;
const BTN_UNINSTALL: i32 = 307;
const BTN_ADMIN: i32 = 308;
const BTN_OPEN: i32 = 309;
const BTN_QUIT: i32 = 310;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const SERVICE_NAME: &str = "EduResourceRs";

// ---------- 配置 ----------
#[derive(Clone, Debug)]
struct Config {
    port: String,
    session_key: String,
    media_dir: String,
    elib_root: String,
    username: String,
}

fn root_dir() -> PathBuf {
    env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_path() -> PathBuf {
    root_dir().join("data").join("launcher.json")
}

fn key_path() -> PathBuf {
    root_dir().join("data").join("session.key")
}

fn default_config() -> Config {
    let root = root_dir();
    Config {
        port: env::var("PORT").unwrap_or_else(|_| "3100".into()),
        session_key: String::new(),
        media_dir: env::var("MEDIA_DIR")
            .unwrap_or_else(|_| root.join("media").to_string_lossy().into_owned()),
        elib_root: env::var("ELIB_ROOT")
            .unwrap_or_else(|_| root.join("elib").to_string_lossy().into_owned()),
        username: env::var("ADMIN_USER").unwrap_or_else(|_| "admin".into()),
    }
}

fn load_config() -> Config {
    let mut cfg = default_config();
    if let Ok(text) = fs::read_to_string(config_path()) {
        // 极简 key=value 逐行解析，避免额外依赖
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "PORT" => cfg.port = v.trim().to_string(),
                    "SESSION_KEY" => cfg.session_key = v.trim().to_string(),
                    "MEDIA_DIR" => cfg.media_dir = v.trim().to_string(),
                    "ELIB_ROOT" => cfg.elib_root = v.trim().to_string(),
                    "ADMIN_USER" => cfg.username = v.trim().to_string(),
                    _ => {}
                }
            }
        }
    }
    // 会话密钥：优先环境变量 → 配置文件 → 密钥文件 → 自动生成并落盘
    if cfg.session_key.len() != 128 {
        if let Ok(k) = env::var("SESSION_KEY") {
            if k.len() == 128 {
                cfg.session_key = k;
            }
        }
    }
    if cfg.session_key.len() != 128 {
        if let Ok(k) = fs::read_to_string(key_path()) {
            let k = k.trim().to_string();
            if k.len() == 128 {
                cfg.session_key = k;
            }
        }
    }
    if cfg.session_key.len() != 128 {
        cfg.session_key = generate_key();
        let _ = save_key_file(&cfg.session_key);
    }
    cfg
}

fn save_config(cfg: &Config) -> std::io::Result<()> {
    let path = config_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let body = format!(
        "# 教学资源库启动器配置（由 edu-launcher.exe 维护）\n\
         PORT={}\nSESSION_KEY={}\nMEDIA_DIR={}\nELIB_ROOT={}\nADMIN_USER={}\n",
        cfg.port, cfg.session_key, cfg.media_dir, cfg.elib_root, cfg.username
    );
    fs::write(path, body)?;
    save_key_file(&cfg.session_key)
}

fn save_key_file(key: &str) -> std::io::Result<()> {
    let path = key_path();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, key)
}

/// 若存在 edu-resource-rs.exe.new，则用其替换主程序。
/// 服务停止后 exe 不再被占用，此时替换最可靠；失败时记录状态，不影响后续操作。
fn replace_exe_if_newer() {
    let root = root_dir();
    let exe = root.join("edu-resource-rs.exe");
    let new_exe = root.join("edu-resource-rs.exe.new");
    if !new_exe.exists() {
        return;
    }
    match fs::rename(&new_exe, &exe) {
        Ok(_) => {
            let _ = append_status("已替换为主程序新版本。");
        }
        Err(e) => {
            let _ = append_status(&format!("主程序更新失败（可能被占用）：{}", e));
        }
    }
}

fn generate_key() -> String {
    // 系统 CSPRNG 输出 64 字节 = 128 个 hex 字符
    let mut bytes = [0u8; 64];
    getrandom_bytes(&mut bytes);
    hex_encode(&bytes)
}

// Windows 下通过 RtlGenRandom 获取密码学安全随机字节，避免额外依赖
fn getrandom_bytes(out: &mut [u8]) {
    #[link(name = "advapi32")]
    extern "system" {
        #[link_name = "SystemFunction036"]
        fn rtl_gen_random(buffer: *mut c_void, length: u32) -> u8;
    }
    unsafe {
        let ok = rtl_gen_random(out.as_mut_ptr() as *mut c_void, out.len() as u32);
        if ok == 0 {
            // 兜底：用时间 + 地址混合（仅极端情况）
            let seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
                ^ (out.as_ptr() as u64);
            let mut x = seed;
            for b in out.iter_mut() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                *b = x as u8;
            }
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const H: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(H[(b >> 4) as usize] as char);
        s.push(H[(b & 0x0f) as usize] as char);
    }
    s
}

// ---------- Win32 辅助 ----------
fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    std::ffi::OsString::from_wide(&buf[..end]).to_string_lossy().into_owned()
}

unsafe fn set_text(hwnd: HWND, s: &str) {
    let w = to_wide(s);
    SetWindowTextW(hwnd, w.as_ptr());
}

unsafe fn get_text(hwnd: HWND) -> String {
    let len = GetWindowTextLengthW(hwnd);
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; len as usize + 1];
    GetWindowTextW(hwnd, buf.as_mut_ptr(), len + 1);
    from_wide(&buf)
}

fn append_status(msg: &str) {
    unsafe {
        let edit = GetDlgItem(MAIN_HWND, ID_STATUS);
        if edit == 0 {
            return;
        }
        let len = GetWindowTextLengthW(edit);
        SendMessageW(edit, EM_SETSEL, len as WPARAM, len as LPARAM);
        let line = format!("{}\r\n", msg);
        let w = to_wide(&line);
        SendMessageW(edit, EM_REPLACESEL, 0, w.as_ptr() as LPARAM);
    }
}

unsafe fn message_box(title: &str, text: &str, kind: u32) {
    let t = to_wide(title);
    let b = to_wide(text);
    MessageBoxW(MAIN_HWND, b.as_ptr(), t.as_ptr(), kind);
}

static mut MAIN_HWND: HWND = 0;
static mut FONT: HGDIOBJ = 0;

unsafe fn make_control(
    class: &str,
    text: &str,
    style: u32,
    ex_style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    id: i32,
) -> HWND {
    let c = to_wide(class);
    let t = to_wide(text);
    let hwnd = CreateWindowExW(
        ex_style,
        c.as_ptr(),
        t.as_ptr(),
        style,
        x,
        y,
        w,
        h,
        MAIN_HWND,
        id as isize,
        GetModuleHandleW(ptr::null()),
        ptr::null(),
    );
    if hwnd != 0 && FONT != 0 {
        SendMessageW(hwnd, WM_SETFONT, FONT as WPARAM, 1);
    }
    hwnd
}

fn label(text: &str, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        make_control("STATIC", text, WS_CHILD | WS_VISIBLE, 0, x, y, w, h, 0);
    }
}

fn edit(id: i32, value: &str, x: i32, y: i32, w: i32, h: i32, extra: u32) {
    unsafe {
        make_control(
            "EDIT",
            value,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | (ES_AUTOHSCROLL as u32) | extra,
            WS_EX_CLIENTEDGE,
            x,
            y,
            w,
            h,
            id,
        );
    }
}

fn button(id: i32, text: &str, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        make_control(
            "BUTTON",
            text,
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | (BS_PUSHBUTTON as u32),
            0,
            x,
            y,
            w,
            h,
            id,
        );
    }
}

// ---------- 业务逻辑 ----------
fn collect_config() -> Config {
    unsafe {
        Config {
            port: get_text(GetDlgItem(MAIN_HWND, ID_PORT)).trim().to_string(),
            session_key: get_text(GetDlgItem(MAIN_HWND, ID_KEY)).trim().to_string(),
            media_dir: get_text(GetDlgItem(MAIN_HWND, ID_MEDIA)).trim().to_string(),
            elib_root: get_text(GetDlgItem(MAIN_HWND, ID_ELIB)).trim().to_string(),
            username: get_text(GetDlgItem(MAIN_HWND, ID_USER)).trim().to_string(),
        }
    }
}

fn valid_key(cfg: &Config) -> bool {
    cfg.session_key.len() == 128 && cfg.session_key.chars().all(|c| c.is_ascii_hexdigit())
}

fn run_hidden(cmd: &mut Command) -> Result<String, String> {
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| e.to_string())?;
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    let err = String::from_utf8_lossy(&out.stderr);
    if !err.trim().is_empty() {
        s.push_str(&err);
    }
    if out.status.success() {
        Ok(s.trim().to_string())
    } else {
        Err(if s.trim().is_empty() {
            format!("命令退出码 {:?}", out.status.code())
        } else {
            s.trim().to_string()
        })
    }
}

fn is_admin() -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn IsUserAnAdmin() -> i32;
    }
    unsafe { IsUserAnAdmin() != 0 }
}

fn write_service_environment(cfg: &Config) -> Result<(), String> {
    let root = root_dir();
    let values = [
        format!("SESSION_KEY={}", cfg.session_key),
        format!("DATABASE_URL={}", root.join("data").join("edu.db").display()),
        format!("MEDIA_DIR={}", cfg.media_dir),
        format!("ELIB_ROOT={}", cfg.elib_root),
        format!("STATIC_DIR={}", root.join("static").display()),
        format!("UPLOAD_DIR={}", root.join("uploads").display()),
        format!("TLS_DIR={}", root.join("data").join("tls").display()),
        format!("PORT={}", cfg.port),
        "RUST_LOG=edu_resource_rs=info".to_string(),
    ];
    let subkey = to_wide(&format!(
        "SYSTEM\\CurrentControlSet\\Services\\{}",
        SERVICE_NAME
    ));
    let value_name = to_wide("Environment");
    let mut data: Vec<u16> = Vec::new();
    for v in &values {
        data.extend(v.encode_utf16());
        data.push(0);
    }
    data.push(0); // REG_MULTI_SZ 双结尾
    unsafe {
        let mut hkey = 0isize;
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        );
        if rc != 0 {
            return Err(format!("打开服务注册表失败（错误码 {}）", rc));
        }
        let rc = RegSetValueExW(
            hkey,
            value_name.as_ptr(),
            0,
            REG_MULTI_SZ,
            data.as_ptr() as *const u8,
            (data.len() * 2) as u32,
        );
        RegCloseKey(hkey);
        if rc != 0 {
            return Err(format!("写入服务环境变量失败（错误码 {}）", rc));
        }
    }
    Ok(())
}

fn delete_service_environment() {
    let subkey = to_wide(&format!(
        "SYSTEM\\CurrentControlSet\\Services\\{}",
        SERVICE_NAME
    ));
    let value_name = to_wide("Environment");
    unsafe {
        let mut hkey = 0isize;
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        );
        if rc == 0 {
            RegDeleteValueW(hkey, value_name.as_ptr());
            RegCloseKey(hkey);
        }
    }
}

/// 清理残留的服务注册表空壳键（无 ImagePath 时会让 create_service 失败）。
fn clean_orphan_service_key() {
    let subkey = to_wide(&format!(
        "SYSTEM\\CurrentControlSet\\Services\\{}",
        SERVICE_NAME
    ));
    unsafe {
        let mut hkey = 0isize;
        let rc = RegCreateKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey.as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_WRITE,
            ptr::null(),
            &mut hkey,
            ptr::null_mut(),
        );
        if rc != 0 {
            return;
        }
        let mut buf = [0u16; 1024];
        let mut len = (buf.len() * 2) as u32;
        let qrc = RegQueryValueExW(
            hkey,
            to_wide("ImagePath").as_ptr(),
            ptr::null(),
            ptr::null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut len,
        );
        RegCloseKey(hkey);
        if qrc != 0 {
            // 无 ImagePath，说明只是写环境变量时留下的空壳键
            RegDeleteTreeW(HKEY_LOCAL_MACHINE, subkey.as_ptr());
        }
    }
}

/// 安装后连续确认服务稳定运行，避免主程序启动即崩溃却提示成功。
fn service_stable() -> bool {
    let mut running = 0;
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        match run_hidden(&mut Command::new("sc.exe").args(["query", SERVICE_NAME])) {
            Ok(out) if out.contains("RUNNING") => {
                running += 1;
                if running >= 4 {
                    return true;
                }
            }
            _ => return false,
        }
    }
    false
}

fn on_command(id: i32) {
    let cfg = collect_config();
    match id {
        BTN_GENKEY => {
            let key = generate_key();
            unsafe {
                set_text(GetDlgItem(MAIN_HWND, ID_KEY), &key);
                message_box("已生成", "已生成新的 128 字符会话密钥。\r\n请点击“保存配置”生效。", MB_ICONINFORMATION);
            }
        }
        BTN_SAVE => {
            if !valid_key(&cfg) {
                unsafe {
                    message_box(
                        "密钥无效",
                        "会话密钥必须是 128 个十六进制字符（0-9a-f）。\r\n请点击“生成密钥”。",
                        MB_ICONERROR,
                    );
                }
                return;
            }
            match save_config(&cfg) {
                Ok(_) => {
                    let _ = append_status("配置已保存。");
                    unsafe {
                        message_box("已保存", "配置已保存到 data/launcher.json 和 data/session.key。", MB_ICONINFORMATION);
                    }
                }
                Err(e) => {
                    unsafe { message_box("保存失败", &e.to_string(), MB_ICONERROR) };
                }
            }
        }
        BTN_START => {
            if !valid_key(&cfg) {
                unsafe {
                    message_box("密钥无效", "请先点击“生成密钥”并保存配置。", MB_ICONERROR);
                }
                return;
            }
            if let Err(e) = save_config(&cfg) {
                unsafe { message_box("保存失败", &e.to_string(), MB_ICONERROR) };
                return;
            }
            let root = root_dir();
            let exe = root.join("edu-resource-rs.exe");
            replace_exe_if_newer();
            if !exe.exists() {
                unsafe {
                    message_box("缺少程序", "当前目录未找到 edu-resource-rs.exe。", MB_ICONERROR);
                }
                return;
            }
            let mut cmd = Command::new(&exe);
            cmd.current_dir(&root)
                .env("PORT", &cfg.port)
                .env("SESSION_KEY", &cfg.session_key)
                .env("MEDIA_DIR", &cfg.media_dir)
                .env("ELIB_ROOT", &cfg.elib_root)
                .env("DATABASE_URL", root.join("data").join("edu.db"))
                .env("STATIC_DIR", root.join("static"))
                .env("UPLOAD_DIR", root.join("uploads"))
                .env("TLS_DIR", root.join("data").join("tls"))
                .env("RUST_LOG", "edu_resource_rs=info");
            cmd.creation_flags(CREATE_NO_WINDOW);
            match cmd.spawn() {
                Ok(_) => {
                    let _ = append_status(&format!(
                        "服务已启动（后台运行，无窗口）：https://localhost:{}",
                        cfg.port
                    ));
                }
                Err(e) => {
                    unsafe { message_box("启动失败", &e.to_string(), MB_ICONERROR) };
                }
            }
        }
        BTN_INSTALL => {
            if !is_admin() {
                unsafe {
                    message_box(
                        "需要管理员权限",
                        "请以“管理员身份运行”本程序后再安装服务。",
                        MB_ICONWARNING,
                    );
                }
                return;
            }
            if !valid_key(&cfg) {
                unsafe { message_box("密钥无效", "请先点击“生成密钥”并保存配置。", MB_ICONERROR) };
                return;
            }
            if let Err(e) = save_config(&cfg) {
                unsafe { message_box("保存失败", &e.to_string(), MB_ICONERROR) };
                return;
            }
            // 重装前先停旧服务、清理残留空壳键，释放 exe 占用，再用 .new 替换为主程序。
            let _ = run_hidden(&mut Command::new("sc.exe").args(["stop", SERVICE_NAME]));
            clean_orphan_service_key();
            replace_exe_if_newer();
            let root = root_dir();
            let exe = root.join("edu-resource-rs.exe");
            let mut installed = false;
            if let Ok(out) = run_hidden(&mut Command::new(&exe).arg("--install-service")) {
                let _ = append_status(&format!("服务安装：{}", out));
                installed = true;
            } else if let Ok(out) = run_hidden(&mut Command::new("sc.exe").args(["query", SERVICE_NAME])) {
                if out.contains(SERVICE_NAME) {
                    installed = true;
                }
            }
            if installed {
                if let Err(e) = write_service_environment(&cfg) {
                    unsafe { message_box("写入环境失败", &e.to_string(), MB_ICONERROR) };
                    return;
                }
                let _ = run_hidden(&mut Command::new("sc.exe").args(["config", SERVICE_NAME, "start=", "auto"]));
                match run_hidden(&mut Command::new("sc.exe").args(["start", SERVICE_NAME])) {
                    Ok(_) => {
                        if service_stable() {
                            let _ = append_status(&format!(
                                "服务 {} 已安装并启动（开机自启，无窗口）。\r\n访问 https://localhost:{}",
                                SERVICE_NAME, cfg.port
                            ));
                        } else {
                            let _ = append_status(&format!(
                                "服务 {} 启动后异常退出，请检查端口 {} 或迁移校验。",
                                SERVICE_NAME, cfg.port
                            ));
                        }
                    }
                    Err(e) => {
                        let _ = append_status(&format!("服务已安装但启动失败：{}", e));
                    }
                }
            } else {
                unsafe {
                    message_box("安装失败", "未能创建服务，请以管理员身份重试。", MB_ICONERROR);
                }
            }
        }
        BTN_UNINSTALL => {
            if !is_admin() {
                unsafe {
                    message_box("需要管理员权限", "请以“管理员身份运行”本程序后再卸载服务。", MB_ICONWARNING);
                }
                return;
            }
            let answer = unsafe {
                let t = to_wide("确认卸载");
                let b = to_wide("确定要停止并卸载 Windows 服务吗？\r\n数据文件不会被删除。");
                MessageBoxW(MAIN_HWND, b.as_ptr(), t.as_ptr(), MB_YESNO | MB_ICONWARNING)
            };
            if answer != IDYES {
                return;
            }
            let _ = run_hidden(&mut Command::new("sc.exe").args(["stop", SERVICE_NAME]));
            replace_exe_if_newer();
            let root = root_dir();
            let exe = root.join("edu-resource-rs.exe");
            match run_hidden(&mut Command::new(&exe).arg("--uninstall-service")) {
                Ok(out) => {
                    let _ = append_status(&format!("服务卸载：{}", out));
                }
                Err(e) => {
                    let _ = append_status(&format!("服务卸载：{}", e));
                }
            }
            delete_service_environment();
            clean_orphan_service_key();
            let _ = append_status("服务已卸载，环境变量已清理。");
        }
        BTN_ADMIN => {
            let pass = unsafe { get_text(GetDlgItem(MAIN_HWND, ID_PASS)) };
            if cfg.username.is_empty() || pass.len() < 8 {
                unsafe {
                    message_box("参数不足", "请填写用户名，密码至少 8 位。", MB_ICONWARNING);
                }
                return;
            }
            let root = root_dir();
            let seed = root.join("seed_admin.exe");
            if !seed.exists() {
                unsafe { message_box("缺少程序", "当前目录未找到 seed_admin.exe。", MB_ICONERROR) };
                return;
            }
            let mut seed_cmd = Command::new(&seed);
            seed_cmd
                .arg(&cfg.username)
                .arg(&pass)
                .current_dir(&root)
                .env("DATABASE_URL", root.join("data").join("edu.db"));
            match run_hidden(&mut seed_cmd) {
                Ok(out) => {
                    let _ = append_status(&format!("管理员创建结果：{}", out));
                    unsafe { set_text(GetDlgItem(MAIN_HWND, ID_PASS), "") };
                    unsafe {
                        message_box("完成", "管理员账号已创建，请查看状态栏输出。", MB_ICONINFORMATION);
                    }
                }
                Err(e) => {
                    unsafe { message_box("创建失败", &e.to_string(), MB_ICONERROR) };
                }
            }
        }
        BTN_OPEN => {
            let url = format!("https://localhost:{}", cfg.port);
            let op = to_wide("open");
            let u = to_wide(&url);
            unsafe {
                ShellExecuteW(
                    MAIN_HWND,
                    op.as_ptr(),
                    u.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    SW_SHOW,
                );
            }
        }
        BTN_QUIT => unsafe {
            PostQuitMessage(0);
        },
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    match msg {
        WM_CREATE => {
            MAIN_HWND = hwnd;
            let font_name = to_wide("Microsoft YaHei");
            let font = windows_sys::Win32::Graphics::Gdi::CreateFontW(
                -15,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                0x86, // GB2312_CHARSET
                0,
                0,
                0,
                0,
                font_name.as_ptr(),
            );
            FONT = font as HGDIOBJ;
            if FONT == 0 {
                FONT = GetStockObject(DEFAULT_GUI_FONT);
            }

            label("教学资源库 · Rust 版  一键启动管理器", 20, 18, 560, 26);
            label("所有参数可手工修改，也可自动读取/生成；修改后请点“保存配置”。", 20, 46, 560, 20);

            label("端口", 20, 82, 60, 20);
            edit(ID_PORT, "", 84, 78, 90, 24, 0);

            label("会话密钥（128 位 hex）", 190, 82, 170, 20);
            edit(ID_KEY, "", 364, 78, 430, 24, 0);
            button(BTN_GENKEY, "生成密钥", 806, 76, 110, 28);

            label("媒体目录（分类书 / 音频根目录）", 20, 120, 230, 20);
            edit(ID_MEDIA, "", 20, 142, 896, 24, 0);

            label("电子阅览室根目录（书架分类自动在 elibrary 下创建）", 20, 176, 420, 20);
            edit(ID_ELIB, "", 20, 198, 896, 24, 0);

            label("管理员用户名", 20, 234, 110, 20);
            edit(ID_USER, "", 132, 230, 160, 24, 0);
            label("密码（≥8 位，仅创建管理员时用）", 310, 234, 230, 20);
            edit(ID_PASS, "", 540, 230, 200, 24, ES_PASSWORD as u32);

            button(BTN_SAVE, "保存配置", 20, 268, 120, 34);
            button(BTN_START, "启动服务", 150, 268, 120, 34);
            button(BTN_INSTALL, "安装为服务", 280, 268, 130, 34);
            button(BTN_UNINSTALL, "卸载服务", 420, 268, 120, 34);
            button(BTN_ADMIN, "创建管理员", 550, 268, 130, 34);
            button(BTN_OPEN, "打开网页", 690, 268, 120, 34);
            button(BTN_QUIT, "退出", 820, 268, 96, 34);

            label("运行状态", 20, 320, 200, 20);
            make_control(
                "EDIT",
                "",
                WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_BORDER | (ES_MULTILINE as u32) | (ES_READONLY as u32),
                WS_EX_CLIENTEDGE,
                20,
                346,
                896,
                280,
                ID_STATUS,
            );

            // 自动读取配置并填入输入框
            let cfg = load_config();
            set_text(GetDlgItem(hwnd, ID_PORT), &cfg.port);
            set_text(GetDlgItem(hwnd, ID_KEY), &cfg.session_key);
            set_text(GetDlgItem(hwnd, ID_MEDIA), &cfg.media_dir);
            set_text(GetDlgItem(hwnd, ID_ELIB), &cfg.elib_root);
            set_text(GetDlgItem(hwnd, ID_USER), &cfg.username);
            append_status(&format!("启动器已就绪，访问地址：https://localhost:{}", cfg.port));
            append_status("提示：安装服务需以管理员身份运行本程序；启动/停止无需管理员。");
            0
        }
        WM_COMMAND => {
            let id = (wparam & 0xffff) as i32;
            on_command(id);
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let class_name = to_wide("EduResourceLauncher");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(ptr::null()),
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
            lpszMenuName: ptr::null(),
            lpszClassName: class_name.as_ptr(),
        };
        RegisterClassW(&wc);

        let title = to_wide("教学资源库 · 启动管理器");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            960,
            660,
            0,
            0,
            GetModuleHandleW(ptr::null()),
            ptr::null(),
        );
        if hwnd == 0 {
            return;
        }
        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);

        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
