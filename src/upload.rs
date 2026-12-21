//! 安全文件上传模块。
//!
//! 原系统被植入的后门手法是「随机名 + 伪装扩展名」（.asp 文件伪装成 Access 数据库）。
//! 本模块针对该手法做纵深防御：
//!   1. 危险扩展名（asp/php/jsp/exe/js 等）一律拒绝，不看内容；
//!   2. 白名单扩展名 + 客户端 MIME 校验；
//!   3. 文件头魔数必须与扩展名匹配（防伪装）；
//!   4. 文本类内容扫描 webshell 特征；
//!   5. UUID 重命名，绝不落盘用户提供的文件名；
//!   6. 存入 Web 根目录之外的隔离目录，杜绝 URL 直接访问执行；
//!   7. 病毒扫描钩子，扫描失败一律拒绝上传（fail-closed）。

use anyhow::{bail, Result};
use async_trait::async_trait;
use axum::http::{header, HeaderMap, HeaderValue};
use serde::Serialize;
use std::fmt;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

// ---------------------------------------------------------------------------
// 配置
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct UploadConfig {
    /// 隔离存储目录（必须在 Web 静态目录之外）。
    pub dir: PathBuf,
    /// 单文件最大字节数。
    pub max_bytes: usize,
}

impl UploadConfig {
    pub fn from_env() -> Self {
        let dir = std::env::var("UPLOAD_DIR").unwrap_or_else(|_| "uploads".to_string());
        let max_bytes = std::env::var("UPLOAD_MAX_BYTES")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(20 * 1024 * 1024); // 默认 20 MiB
        Self {
            dir: PathBuf::from(dir),
            max_bytes,
        }
    }

    async fn ensure_dir(&self) -> Result<()> {
        tokio::fs::create_dir_all(&self.dir).await?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 错误类型
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub struct UploadError {
    pub status: axum::http::StatusCode,
    pub message: String,
}

impl UploadError {
    fn bad_request(msg: impl Into<String>) -> Self {
        Self {
            status: axum::http::StatusCode::BAD_REQUEST,
            message: msg.into(),
        }
    }
    fn payload_too_large(msg: impl Into<String>) -> Self {
        Self {
            status: axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            message: msg.into(),
        }
    }
    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            message: msg.into(),
        }
    }
}

impl fmt::Display for UploadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for UploadError {}

// ---------------------------------------------------------------------------
// 文件类型识别
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Png,
    Gif,
    Bmp,
    Webp,
    Pdf,
    Zip,
    Ole2,
    Rar,
    SevenZ,
    Mp3,
    Mp4,
    /// EPUB 是 ZIP 容器，首个条目固定为 mimetype（内容 application/epub+zip）。
    Epub,
    /// MOBI / AZW3（KF8）：Palm 数据库，偏移 60 处为 BOOKMOBI / TEXtREAd。
    Mobi,
    Wav,
    Ogg,
    Flac,
    Aac,
    /// Matroska 家族：WebM / MKV，以 EBML 头 1A 45 DF A3 开头。
    Ebml,
    Avi,
    Djvu,
    Chm,
    Rtf,
    /// PE / ELF 可执行文件魔数，任何情况下都拒绝。
    Executable,
    Text,
    Unknown,
}

fn starts(head: &[u8], sig: &[u8]) -> bool {
    head.len() >= sig.len() && &head[..sig.len()] == sig
}

fn sniff(head: &[u8]) -> Kind {
    if starts(head, &[0xFF, 0xD8, 0xFF]) {
        Kind::Jpeg
    } else if starts(head, b"\x89PNG\r\n\x1a\n") {
        Kind::Png
    } else if starts(head, b"GIF87a") || starts(head, b"GIF89a") {
        Kind::Gif
    } else if starts(head, b"BM") {
        Kind::Bmp
    } else if starts(head, b"RIFF") && head.get(8..12) == Some(b"WEBP") {
        Kind::Webp
    } else if starts(head, b"%PDF-") {
        Kind::Pdf
    } else if starts(head, b"PK\x03\x04") || starts(head, b"PK\x05\x06") || starts(head, b"PK\x07\x08") {
        // EPUB/OOXML 都是 ZIP 容器：靠内部条目区分，先识别再回退到普通 ZIP。
        if head.windows(9).any(|w| w == b"mimetype") {
            Kind::Epub
        } else if head.windows(17).any(|w| w == b"word/document.xml")
            || head.windows(17).any(|w| w == b"xl/workbook.xml")
            || head.windows(17).any(|w| w == b"ppt/presentation.xml")
        {
            Kind::Zip
        } else {
            Kind::Zip
        }
    } else if starts(head, &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]) {
        Kind::Ole2
    } else if starts(head, b"Rar!\x1a\x07") {
        Kind::Rar
    } else if starts(head, &[0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C]) {
        Kind::SevenZ
    } else if head.get(60..68) == Some(b"BOOKMOBI") || head.get(60..68) == Some(b"TEXtREAd") {
        Kind::Mobi
    } else if starts(head, b"ITSF") {
        Kind::Chm
    } else if starts(head, b"AT&TFORM") || head.get(0..4) == Some(b"FORM") && head.get(8..12) == Some(b"DJVU") {
        Kind::Djvu
    } else if starts(head, b"{\\rtf") {
        Kind::Rtf
    } else if starts(head, b"RIFF") && head.get(8..12) == Some(b"WAVE") {
        Kind::Wav
    } else if starts(head, b"OggS") {
        Kind::Ogg
    } else if starts(head, b"fLaC") {
        Kind::Flac
    } else if starts(head, &[0x1A, 0x45, 0xDF, 0xA3]) {
        Kind::Ebml
    } else if starts(head, &[0xFF, 0xF1]) || starts(head, &[0xFF, 0xF9]) {
        Kind::Aac
    } else if starts(head, b"ID3") || starts(head, &[0xFF, 0xFB]) || starts(head, &[0xFF, 0xF3]) {
        Kind::Mp3
    } else if head.get(4..8) == Some(b"ftyp") {
        Kind::Mp4
    } else if starts(head, b"MZ") || starts(head, &[0x7F, b'E', b'L', b'F']) {
        Kind::Executable
    } else if looks_like_text(head) {
        Kind::Text
    } else {
        Kind::Unknown
    }
}

fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() || head.contains(&0) {
        return false;
    }
    let printable = head
        .iter()
        .filter(|&&b| b >= 0x20 || matches!(b, b'\n' | b'\r' | b'\t'))
        .count();
    printable * 100 / head.len() >= 95
}

/// 危险扩展名：无论内容是什么都拒绝。
/// 特别包含所有服务端脚本、可执行文件，以及可内嵌脚本的 SVG/SHTML。
const DANGEROUS_EXTS: &[&str] = &[
    "asp", "aspx", "asa", "asax", "ashx", "asmx", "ascx", "cer", "php", "php3", "php4",
    "php5", "phtml", "phar", "jsp", "jspx", "jspa", "jsw", "jsv", "war", "cgi", "pl", "py",
    "rb", "sh", "bash", "bat", "cmd", "ps1", "exe", "dll", "com", "scr", "cpl", "msi",
    "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "htm", "html", "shtml", "shtm", "stm",
    "htaccess", "htpasswd", "config", "svg", "cfm", "cfml", "lua", "sql", "jar", "class",
];

/// 危险 MIME：客户端声称这类类型直接拒绝。
const DANGEROUS_MIMES: &[&str] = &[
    "text/html",
    "text/javascript",
    "application/javascript",
    "application/x-httpd-php",
    "application/x-asp",
    "application/x-shockwave-flash",
    "image/svg+xml",
    "text/x-script",
    "application/x-msdownload",
];

/// 文本文件里的 webshell 特征（大小写不敏感）。
const TEXT_WEBSHELL_MARKERS: &[&str] = &[
    "<%",
    "<?php",
    "<script",
    "wscript.shell",
    "scripting.filesystemobject",
    "cmd.exe",
    "powershell.exe",
    "execute(",
    "eval(",
    "executeglobal",
    "response.write",
    "request.form",
    "createobject(",
];

/// 电子书/文档类扩展名：魔数多样或私有格式，无法可靠嗅探，
/// 只要不是可执行文件/脚本（由 DANGEROUS_EXTS 与 sniff 的 Executable 拦截）即放行。
/// 这些文件一律以下载方式提供，不在浏览器内执行。
const EBOOK_LOOSE: &[Kind] = &[
    Kind::Unknown,
    Kind::Text,
    Kind::Zip,
    Kind::Rar,
    Kind::SevenZ,
    Kind::Ole2,
    Kind::Pdf,
    Kind::Epub,
    Kind::Mobi,
    Kind::Djvu,
    Kind::Chm,
    Kind::Rtf,
];

/// 扩展名 → 允许的真实类型（魔数必须落在其中）。
fn allowed_kinds(ext: &str) -> Option<&'static [Kind]> {
    match ext {
        "jpg" | "jpeg" => Some(&[Kind::Jpeg]),
        "png" => Some(&[Kind::Png]),
        "gif" => Some(&[Kind::Gif]),
        "bmp" => Some(&[Kind::Bmp]),
        "webp" => Some(&[Kind::Webp]),
        "pdf" => Some(&[Kind::Pdf]),
        // 电子书：魔数明确的走严格校验，私有格式走宽松集合。
        "epub" => Some(&[Kind::Epub, Kind::Zip]),
        "mobi" | "azw" | "azw3" | "prc" => Some(&[Kind::Mobi, Kind::Unknown, Kind::Zip, Kind::Ole2]),
        "djvu" | "djv" => Some(&[Kind::Djvu, Kind::Unknown]),
        "chm" => Some(&[Kind::Chm, Kind::Unknown, Kind::Ole2]),
        "cbz" => Some(&[Kind::Zip]),
        "cbr" => Some(&[Kind::Rar]),
        "rtf" => Some(&[Kind::Rtf, Kind::Text]),
        // 国产/私有 ebook 格式：无可靠魔数，宽松放行（可执行文件已被 sniff 拦截）。
        "caj" | "nh" | "kdh" | "teb" | "ebx" | "wdl" | "pdg" => Some(EBOOK_LOOSE),
        "doc" | "xls" | "ppt" => Some(&[Kind::Ole2]),
        "docx" | "xlsx" | "pptx" => Some(&[Kind::Zip]),
        "zip" => Some(&[Kind::Zip]),
        "rar" => Some(&[Kind::Rar]),
        "7z" => Some(&[Kind::SevenZ]),
        "mp3" => Some(&[Kind::Mp3]),
        "wav" => Some(&[Kind::Wav]),
        "ogg" => Some(&[Kind::Ogg]),
        "m4a" => Some(&[Kind::Mp4]),
        "flac" => Some(&[Kind::Flac]),
        "aac" => Some(&[Kind::Aac]),
        "mp4" => Some(&[Kind::Mp4]),
        "webm" | "mkv" => Some(&[Kind::Ebml]),
        "ogv" => Some(&[Kind::Ogg, Kind::Ebml]),
        "mov" => Some(&[Kind::Mp4]),
        "avi" => Some(&[Kind::Avi, Kind::Unknown]),
        "txt" | "md" | "csv" => Some(&[Kind::Text]),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// 校验与存储
// ---------------------------------------------------------------------------

/// 校验通过的文件元数据。
#[derive(Debug, Clone)]
pub struct Validated {
    pub original_name: String,
    pub ext: String,
}

/// 存储结果。
#[derive(Debug, Clone, Serialize)]
pub struct StoredFile {
    /// 落盘用的随机名（UUID.扩展名），不含任何用户输入。
    pub stored_name: String,
    /// 用户提供的原始文件名，仅用于下载时展示。
    pub original_name: String,
    pub size: i64,
}

impl Validated {
    /// 校验文件名、MIME 和文件头。只使用传入字节的前 512 字节做识别。
    pub fn check(original_name: &str, claimed_mime: &str, head: &[u8]) -> Result<Self, UploadError> {
        let head = &head[..head.len().min(512)];

        // 1) 清洗文件名：拒绝路径分隔符、控制字符、空字节。
        if original_name.is_empty() || original_name.len() > 255 {
            return Err(UploadError::bad_request("文件名无效"));
        }
        if original_name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\' || c == '\0')
        {
            return Err(UploadError::bad_request("文件名包含非法字符"));
        }
        // 防客户端伪造完整路径：取最后一段。
        let clean_name = original_name.rsplit(['/', '\\']).next().unwrap_or(original_name);
        let lower_name = clean_name.to_lowercase();

        // 2) 双重扩展名防护：evil.asp.jpg 也拒绝。
        let segments: Vec<&str> = lower_name.split('.').collect();
        if segments.len() < 2 {
            return Err(UploadError::bad_request("文件必须有扩展名"));
        }
        for seg in &segments[1..] {
            if DANGEROUS_EXTS.contains(seg) {
                return Err(UploadError::bad_request(format!(
                    "不允许上传类型为 .{} 的文件",
                    seg
                )));
            }
        }
        let ext = segments.last().copied().unwrap_or("");
        let allowed = allowed_kinds(ext)
            .ok_or_else(|| UploadError::bad_request(format!("不支持的文件类型 .{}", ext)))?;

        // 3) 客户端 MIME：危险类型直接拒绝。
        let mime_lower = claimed_mime.to_lowercase();
        let mime_base = mime_lower.split(';').next().unwrap_or("").trim();
        if DANGEROUS_MIMES.contains(&mime_base) {
            return Err(UploadError::bad_request(format!(
                "不允许的 MIME 类型 {}",
                mime_base
            )));
        }

        // 4) 魔数校验：真实类型必须与扩展名匹配。
        let detected = sniff(head);
        if !allowed.contains(&detected) {
            return Err(UploadError::bad_request(format!(
                "文件内容与扩展名不符（声明 .{}，实际为 {:?}），已拒绝",
                ext, detected
            )));
        }

        // 5) 文本类扫描 webshell 特征。
        if detected == Kind::Text {
            let text_head = String::from_utf8_lossy(head).to_lowercase();
            if let Some(marker) = TEXT_WEBSHELL_MARKERS
                .iter()
                .find(|m| text_head.contains(**m))
            {
                return Err(UploadError::bad_request(format!(
                    "文件内容包含疑似脚本特征（{}），已拒绝",
                    marker
                )));
            }
        }

        Ok(Self {
            original_name: clean_name.to_string(),
            ext: ext.to_string(),
        })
    }
}

impl UploadConfig {
    /// 校验通过后流式落盘，并经过病毒扫描；扫描失败一律删除文件并拒绝。
    pub async fn store(
        &self,
        scanner: &dyn VirusScanner,
        validated: &Validated,
        data: &[u8],
    ) -> Result<StoredFile, UploadError> {
        if data.len() > self.max_bytes {
            return Err(UploadError::payload_too_large(format!(
                "文件超过大小限制（{} 字节）",
                self.max_bytes
            )));
        }
        self.ensure_dir()
            .await
            .map_err(|e| UploadError::internal(format!("创建上传目录失败: {}", e)))?;

        // 关键：文件名只用 UUID，完全丢弃用户输入，杜绝路径穿越与伪装扩展名。
        let stored_name = format!("{}.{}", Uuid::new_v4(), validated.ext);
        let path = self.dir.join(&stored_name);

        let mut file = tokio::fs::File::create(&path)
            .await
            .map_err(|e| UploadError::internal(format!("写入文件失败: {}", e)))?;
        file.write_all(data)
            .await
            .map_err(|e| UploadError::internal(format!("写入文件失败: {}", e)))?;
        file.flush()
            .await
            .map_err(|e| UploadError::internal(format!("刷新文件失败: {}", e)))?;
        drop(file);

        // fail-closed：扫描失败（含扫描器不可用）一律拒绝上传。
        match scanner.scan(&path).await {
            Ok(ScanVerdict::Clean) => {}
            Ok(ScanVerdict::Infected(sig)) => {
                let _ = tokio::fs::remove_file(&path).await;
                return Err(UploadError::bad_request(format!(
                    "病毒扫描未通过：{}",
                    sig
                )));
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&path).await;
                return Err(UploadError::internal(format!("病毒扫描失败: {}", e)));
            }
        }

        Ok(StoredFile {
            stored_name,
            original_name: validated.original_name.clone(),
            size: data.len() as i64,
        })
    }

    /// 下载接口用：确认文件名是我们生成的 UUID 格式，杜绝路径穿越。
    pub fn is_safe_stored_name(name: &str) -> bool {
        if name.is_empty()
            || name.len() > 64
            || name.contains('/')
            || name.contains('\\')
            || name.contains("..")
            || name.contains('\0')
        {
            return false;
        }
        let (stem, ext) = match name.rsplit_once('.') {
            Some(pair) => pair,
            None => return false,
        };
        Uuid::parse_str(stem).is_ok()
            && !ext.is_empty()
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
    }
}

/// 下载响应头：强制附件下载 + nosniff，避免浏览器内联执行。
pub fn download_headers(original_name: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    // 原始名只保留安全字符，防止响应头注入。
    let safe: String = original_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' '))
        .take(120)
        .collect();
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename=\"{}\"", safe)) {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers
}

// ---------------------------------------------------------------------------
// 病毒扫描钩子
// ---------------------------------------------------------------------------

#[derive(Debug)]
pub enum ScanVerdict {
    Clean,
    Infected(String),
}

#[async_trait]
pub trait VirusScanner: Send + Sync {
    async fn scan(&self, path: &Path) -> Result<ScanVerdict>;
    fn name(&self) -> &'static str;
}

/// 默认扫描器：仅记录日志。生产环境应配置 ClamAV。
pub struct NoopScanner;

#[async_trait]
impl VirusScanner for NoopScanner {
    async fn scan(&self, _path: &Path) -> Result<ScanVerdict> {
        Ok(ScanVerdict::Clean)
    }
    fn name(&self) -> &'static str {
        "noop"
    }
}

/// 通过 ClamAV 的 clamd INSTREAM 协议扫描（走本地 socket / TCP）。
/// 配置 CLAMAV_HOST（默认 127.0.0.1）与 CLAMAV_PORT（默认 3310）即启用。
pub struct ClamAvScanner {
    host: String,
    port: u16,
}

impl ClamAvScanner {
    pub fn from_env() -> Option<Self> {
        let host = std::env::var("CLAMAV_HOST").unwrap_or_else(|_| "127.0.0.1".to_string());
        let port = std::env::var("CLAMAV_PORT")
            .ok()
            .and_then(|p| p.parse().ok())
            .unwrap_or(3310u16);
        Some(Self { host, port })
    }
}

#[async_trait]
impl VirusScanner for ClamAvScanner {
    async fn scan(&self, path: &Path) -> Result<ScanVerdict> {
        let data = tokio::fs::read(path).await?;
        let mut stream = TcpStream::connect((self.host.as_str(), self.port)).await?;

        // zINSTREAM\0 后跟 [4字节大端长度 + 数据] 分块，最后以 4 字节 0 结束。
        stream.write_all(b"zINSTREAM\0").await?;
        for chunk in data.chunks(8192) {
            stream.write_all(&(chunk.len() as u32).to_be_bytes()).await?;
            stream.write_all(chunk).await?;
        }
        stream.write_all(&0u32.to_be_bytes()).await?;
        stream.flush().await?;

        let mut buf = [0u8; 4096];
        let read = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            stream.read(&mut buf),
        )
        .await??;
        let response = String::from_utf8_lossy(&buf[..read]).to_string();

        if response.contains("FOUND") {
            let sig = response
                .split_whitespace()
                .find(|w| w.contains("FOUND"))
                .unwrap_or("unknown malware")
                .to_string();
            Ok(ScanVerdict::Infected(sig))
        } else if response.contains("OK") {
            Ok(ScanVerdict::Clean)
        } else {
            bail!("ClamAV 返回未知响应: {}", response.trim())
        }
    }

    fn name(&self) -> &'static str {
        "clamav"
    }
}

/// 根据环境变量构造扫描器。
pub fn scanner_from_env() -> std::sync::Arc<dyn VirusScanner> {
    if std::env::var("CLAMAV_HOST").is_ok() || std::env::var("CLAMAV_PORT").is_ok() {
        std::sync::Arc::new(ClamAvScanner::from_env().unwrap())
    } else {
        std::sync::Arc::new(NoopScanner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_dangerous_extensions() {
        for name in ["shell.asp", "shell.aspx", "evil.php", "x.jsp", "run.exe", "a.js"] {
            let err = Validated::check(name, "image/jpeg", b"\xff\xd8\xff\xe0rest");
            assert!(err.is_err(), "应该拒绝 {}", name);
        }
    }

    #[test]
    fn rejects_double_extension() {
        let err = Validated::check("shell.asp.jpg", "image/jpeg", b"\xff\xd8\xff\xe0rest");
        assert!(err.is_err(), "双重扩展名应被拒绝");
    }

    #[test]
    fn rejects_mismatched_magic() {
        // 扩展名是 png，内容却是 JPEG
        let err = Validated::check("pic.png", "image/png", b"\xff\xd8\xff\xe0rest");
        assert!(err.is_err(), "魔数不符应被拒绝");
    }

    #[test]
    fn rejects_webshell_in_text() {
        let content = b"<% eval(request(\"x\")) %>";
        let err = Validated::check("note.txt", "text/plain", content);
        assert!(err.is_err(), "文本中的 webshell 特征应被拒绝");
    }

    #[test]
    fn accepts_valid_png() {
        let head = b"\x89PNG\r\n\x1a\nrest";
        let ok = Validated::check("photo.png", "image/png", head).unwrap();
        assert_eq!(ok.ext, "png");
        assert_eq!(ok.original_name, "photo.png");
    }

    #[test]
    fn accepts_ebook_formats() {
        // EPUB：ZIP 容器，首个条目为 mimetype
        let epub = b"PK\x03\x04\x14\x00\x00\x00\x08\x00mimetypeapplication/epub+zip";
        assert_eq!(Validated::check("book.epub", "application/epub+zip", epub).unwrap().ext, "epub");
        // MOBI：偏移 60 处 BOOKMOBI
        let mut mobi = vec![0u8; 80];
        mobi[60..68].copy_from_slice(b"BOOKMOBI");
        assert_eq!(Validated::check("book.mobi", "application/x-mobipocket-ebook", &mobi).unwrap().ext, "mobi");
        // 私有格式（魔数多样）宽松放行
        assert_eq!(Validated::check("paper.caj", "application/octet-stream", b"CAJ\x01\x00data").unwrap().ext, "caj");
        let djvu = b"AT&TFORM\x00\x00\x00\x10DJVUdata";
        assert_eq!(Validated::check("book.djvu", "image/vnd.djvu", djvu).unwrap().ext, "djvu");
        let chm = b"ITSF\x03\x00\x00\x00data";
        assert_eq!(Validated::check("guide.chm", "application/octet-stream", chm).unwrap().ext, "chm");
        let rtf = b"{\\rtf1\\ansi hello}";
        assert_eq!(Validated::check("doc.rtf", "application/rtf", rtf).unwrap().ext, "rtf");
    }

    #[test]
    fn rejects_disguised_executable_as_ebook() {
        // 即便扩展名是宽松的电子书格式，可执行文件魔数仍须拒绝
        let pe = b"MZ\x90\x00\x03\x00\x00\x00";
        assert!(Validated::check("evil.caj", "application/octet-stream", pe).is_err());
        let elf = b"\x7fELF\x02\x01\x01\x00";
        assert!(Validated::check("evil.nh", "application/octet-stream", elf).is_err());
    }

    #[test]
    fn stored_name_validation() {
        assert!(UploadConfig::is_safe_stored_name(
            "550e8400-e29b-41d4-a716-446655440000.png"
        ));
        assert!(!UploadConfig::is_safe_stored_name("../../etc/passwd"));
        assert!(!UploadConfig::is_safe_stored_name("shell.asp"));
        assert!(!UploadConfig::is_safe_stored_name("normal-name.png"));
    }
}
