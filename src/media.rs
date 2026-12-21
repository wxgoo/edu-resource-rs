//! 只读媒体浏览器。
//!
//! 通过 MEDIA_DIR 指向现有书籍/音频/视频目录，不经过上传流程。
//! 所有路径都会规范化并 canonicalize，确保不会越出媒体根目录。

use axum::body::Body;
use axum::extract::{Query, State};
use chrono::{DateTime, SecondsFormat, Utc};
use axum::http::header::{
    ACCEPT_RANGES, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, RANGE,
    X_CONTENT_TYPE_OPTIONS,
};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use axum::Json;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};
use tokio_util::io::ReaderStream;

use crate::auth::{AppState, CurrentUser};
use crate::models::ApiResponse;

const FILENAME_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'\\')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

pub(crate) type MediaResult<T> = Result<T, (StatusCode, Json<ApiResponse<()>>)>;

fn status_err(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiResponse<()>>) {
    (status, Json(ApiResponse::fail(msg)))
}

fn err<T>(status: StatusCode, msg: impl Into<String>) -> MediaResult<T> {
    Err(status_err(status, msg))
}

#[derive(Debug, Clone)]
pub struct MediaConfig {
    pub root: PathBuf,
}

impl MediaConfig {
    pub fn from_env() -> Self {
        let root = std::env::var("MEDIA_DIR").unwrap_or_else(|_| "media".to_string());
        Self {
            root: PathBuf::from(root),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaEntry {
    pub name: String,
    /// 相对媒体根目录的路径，统一使用 `/`。
    pub path: String,
    /// `dir` 或 `file`。
    pub kind: &'static str,
    pub size: Option<u64>,
    pub ext: Option<String>,
    pub media_type: Option<&'static str>,
    /// RFC 3339 修改时间；目录通常为空。
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaListing {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub entries: Vec<MediaEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MediaSearchResult {
    pub current_path: String,
    pub query: String,
    pub entries: Vec<MediaEntry>,
    /// 达到结果上限或目录扫描上限时为 true。
    pub truncated: bool,
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    #[serde(default)]
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    pub path: String,
    pub q: String,
    #[serde(default = "default_search_limit")]
    pub limit: usize,
}

fn default_search_limit() -> usize {
    200
}

#[derive(Debug, Deserialize)]
pub struct FileQuery {
    pub path: String,
    #[serde(default)]
    pub download: bool,
}

/// 只允许安全、常用的媒体与文档格式。
pub(crate) fn allowed_ext(ext: &str) -> bool {
    matches!(
        ext,
        "pdf" | "epub"
            | "mobi"
            | "azw3"
            | "mp3"
            | "wav"
            | "ogg"
            | "m4a"
            | "flac"
            | "aac"
            | "mp4"
            | "webm"
            | "ogv"
            | "mov"
            | "mkv"
            | "avi"
            | "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
        | "txt"
        | "md"
        // elib-rs 电子阅览室的老格式：只提供下载，不进入文本/媒体预览分支。
        | "caj" | "nh" | "kdh" | "teb" | "ebx" | "chm" | "wdl" | "pdg"
        | "djvu" | "cbz" | "cbr"         | "doc" | "docx" | "ppt" | "pptx"
        | "rtf" | "zip" | "rar"
        // HTML/HTM 仅作为附件下载，后端强制 attachment + nosniff + sandbox，
        // 因此不会在站点同源上下文中执行脚本。
        | "html" | "htm"
    )
}

pub(crate) fn media_type(ext: &str) -> &'static str {
    match ext {
        "pdf" => "pdf",
        "epub" | "mobi" | "azw3"
        | "caj" | "nh" | "kdh" | "teb" | "ebx" | "wdl" | "pdg"
        | "djvu" | "cbz" | "cbr" => "ebook",
        "mp3" | "wav" | "ogg" | "m4a" | "flac" | "aac" => "audio",
        "mp4" | "webm" | "ogv" | "mov" | "mkv" | "avi" => "video",
        "jpg" | "jpeg" | "png" | "gif" | "webp" => "image",
        "txt" | "md" => "text",
        "doc" | "docx" | "ppt" | "pptx" | "rtf" | "chm" | "html" | "htm" => "document",
        "zip" | "rar" => "archive",
        _ => "other",
    }
}

pub(crate) fn extension(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
}

/// 规范化用户输入的相对路径，拒绝绝对路径、盘符、父目录跳转等。
pub(crate) fn normalize_rel_path(raw: &str) -> Result<String, StatusCode> {
    let raw = raw.replace('\\', "/");
    let raw = raw.trim_matches('/');
    if raw.is_empty() {
        return Ok(String::new());
    }
    if raw.contains(':') || raw.contains('\0') {
        return Err(StatusCode::BAD_REQUEST);
    }

    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        match part {
            ".." => return Err(StatusCode::BAD_REQUEST),
            _ => parts.push(part),
        }
    }
    Ok(parts.join("/"))
}

fn join_rel(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        child.to_string()
    } else {
        format!("{}/{}", parent, child)
    }
}

fn parent_rel(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    match path.rsplit_once('/') {
        Some((parent, _)) => Some(parent.to_string()),
        None => Some(String::new()),
    }
}

pub(crate) async fn canonical_root(root: &Path) -> Result<PathBuf, StatusCode> {
    tokio::fs::canonicalize(root)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)
}

pub(crate) async fn resolve(root: &Path, rel: &str) -> Result<PathBuf, StatusCode> {
    let root = tokio::fs::canonicalize(root)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let candidate = if rel.is_empty() {
        root.clone()
    } else {
        root.join(rel)
    };
    let resolved = tokio::fs::canonicalize(candidate)
        .await
        .map_err(|_| StatusCode::NOT_FOUND)?;
    if !resolved.starts_with(&root) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(resolved)
}

fn is_safe_child(root: &Path, child: &Path) -> bool {
    child.starts_with(root)
}

fn content_disposition(name: &str, download: bool) -> Option<HeaderValue> {
    let fallback: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ' ') {
                c
            } else {
                '_'
            }
        })
        .take(120)
        .collect();
    let encoded = utf8_percent_encode(name, FILENAME_ENCODE_SET).to_string();
    let disposition = if download { "attachment" } else { "inline" };
    HeaderValue::from_str(&format!(
        "{}; filename=\"{}\"; filename*=UTF-8''{}",
        disposition, fallback, encoded
    ))
    .ok()
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

/// 读取一个目录；不跟随符号链接，仅返回白名单文件。
/// root 必须已 canonicalize。返回 (目录相对路径, 条目)。
pub(crate) async fn read_directory(
    root: &Path,
    rel: &str,
) -> Result<Vec<MediaEntry>, (StatusCode, String)> {
    let dir = resolve(root, rel).await.map_err(|s| (s, "媒体路径无效或不存在".into()))?;
    let meta = tokio::fs::metadata(&dir)
        .await
        .map_err(|_| (StatusCode::NOT_FOUND, "媒体目录不存在".into()))?;
    if !meta.is_dir() {
        return Err((StatusCode::BAD_REQUEST, "该路径不是目录".into()));
    }

    let mut read_dir = tokio::fs::read_dir(&dir)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("读取目录失败: {}", e)))?;
    let mut entries = Vec::new();
    while let Some(entry) = read_dir
        .next_entry()
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("读取目录失败: {}", e)))?
    {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || entries.len() >= 5000 {
            continue;
        }
        let ft = entry
            .file_type()
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("读取目录失败: {}", e)))?;
        if ft.is_symlink() {
            continue;
        }
        let path = join_rel(rel, &name);
        let canonical = match tokio::fs::canonicalize(entry.path()).await {
            Ok(p) => p,
            Err(_) => continue,
        };
        if !is_safe_child(root, &canonical) {
            continue;
        }
        if let Some(item) = make_entry(root, &path, name, ft.is_dir(), ft.is_file()).await {
            entries.push(item);
        }
    }
    entries.sort_by(|a, b| {
        let rank = |kind: &str| if kind == "dir" { 0 } else { 1 };
        rank(a.kind)
            .cmp(&rank(b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

async fn make_entry(
    root: &Path,
    rel: &str,
    name: String,
    is_dir: bool,
    is_file: bool,
) -> Option<MediaEntry> {
    if is_dir {
        return Some(MediaEntry {
            name,
            path: rel.to_string(),
            kind: "dir",
            size: None,
            ext: None,
            media_type: None,
            modified: None,
        });
    }
    if !is_file {
        return None;
    }
    let ext = extension(&name)?;
    if !allowed_ext(&ext) {
        return None;
    }
    let meta = tokio::fs::metadata(resolve(root, rel).await.ok()?).await.ok()?;
    let modified = meta.modified().ok().map(|time| {
        DateTime::<Utc>::from(time).to_rfc3339_opts(SecondsFormat::Secs, true)
    });
    Some(MediaEntry {
        name,
        path: rel.to_string(),
        kind: "file",
        size: Some(meta.len()),
        ext: Some(ext.clone()),
        media_type: Some(media_type(&ext)),
        modified,
    })
}

pub async fn list_media(
    State(state): State<Arc<AppState>>,
    CurrentUser(_user): CurrentUser,
    Query(query): Query<ListQuery>,
) -> MediaResult<Json<ApiResponse<MediaListing>>> {
    let rel = normalize_rel_path(&query.path).map_err(|s| status_err(s, "媒体路径无效"))?;
    let root = canonical_root(&state.media_config.root)
        .await
        .map_err(|_| status_err(StatusCode::NOT_FOUND, "媒体目录不存在"))?;
    let entries = read_directory(&root, &rel)
        .await
        .map_err(|(s, msg)| status_err(s, msg))?;
    Ok(Json(ApiResponse::success(MediaListing {
        parent_path: parent_rel(&rel),
        current_path: rel,
        entries,
    })))
}

/// 从当前目录开始递归搜索名称，最多 limit 条、扫描 20000 个目录。
pub(crate) async fn search_directory(
    root: &Path,
    rel: &str,
    keyword: &str,
    limit: usize,
) -> Result<MediaSearchResult, (StatusCode, String)> {
    let keyword = keyword.trim().to_lowercase();
    if keyword.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "搜索关键词不能为空".into()));
    }
    if keyword.chars().count() > 100 {
        return Err((StatusCode::BAD_REQUEST, "搜索关键词过长".into()));
    }
    let limit = limit.clamp(1, 500);
    let mut queue = VecDeque::from([rel.to_string()]);
    let mut visited = 0usize;
    let mut entries = Vec::new();
    let mut truncated = false;
    while let Some(current) = queue.pop_front() {
        if visited >= 20_000 {
            truncated = true;
            break;
        }
        visited += 1;
        let children = match read_directory(root, &current).await {
            Ok(children) => children,
            Err(_error) if current != rel => {
                // 搜索时跳过已删除或无权限的子目录，不中断整个搜索。
                continue;
            }
            Err(error) => return Err(error),
        };
        for child in children {
            let matches = child.name.to_lowercase().contains(&keyword);
            if matches {
                entries.push(child.clone());
                if entries.len() >= limit {
                    truncated = true;
                    break;
                }
            }
            if child.kind == "dir" {
                queue.push_back(child.path);
            }
        }
        if truncated {
            break;
        }
    }
    Ok(MediaSearchResult {
        current_path: rel.to_string(),
        query: keyword,
        entries,
        truncated,
    })
}

pub async fn search_media(
    State(state): State<Arc<AppState>>,
    CurrentUser(_user): CurrentUser,
    Query(query): Query<SearchQuery>,
) -> MediaResult<Json<ApiResponse<MediaSearchResult>>> {
    let rel = normalize_rel_path(&query.path).map_err(|s| status_err(s, "媒体路径无效"))?;
    let root = canonical_root(&state.media_config.root)
        .await
        .map_err(|_| status_err(StatusCode::NOT_FOUND, "媒体目录不存在"))?;
    let result = search_directory(&root, &rel, &query.q, query.limit)
        .await
        .map_err(|(s, msg)| status_err(s, msg))?;
    Ok(Json(ApiResponse::success(result)))
}

pub async fn stream_media(
    State(state): State<Arc<AppState>>,
    CurrentUser(_user): CurrentUser,
    Query(query): Query<FileQuery>,
    headers: HeaderMap,
) -> MediaResult<Response> {
    let rel = normalize_rel_path(&query.path).map_err(|s| status_err(s, "媒体路径无效"))?;
    let root = canonical_root(&state.media_config.root)
        .await
        .map_err(|_| status_err(StatusCode::NOT_FOUND, "媒体目录不存在"))?;
    stream_file(&root, &rel, query.download, &headers).await
}

/// 供 WebDAV GET/HEAD 复用，root 必须已 canonicalize。
pub(crate) async fn stream_file(
    root: &Path,
    rel: &str,
    download: bool,
    headers: &HeaderMap,
) -> MediaResult<Response> {
    if rel.is_empty() {
        return err(StatusCode::BAD_REQUEST, "缺少文件路径");
    }
    let path = resolve(root, rel)
        .await
        .map_err(|s| status_err(s, "文件不存在或路径无效"))?;
    let meta = tokio::fs::metadata(&path)
        .await
        .map_err(|_| status_err(StatusCode::NOT_FOUND, "文件不存在"))?;
    if !meta.is_file() {
        return err(StatusCode::BAD_REQUEST, "该路径不是文件");
    }

    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("download")
        .to_string();
    let ext = extension(&name).ok_or_else(|| status_err(StatusCode::FORBIDDEN, "不支持的文件类型"))?;
    if !allowed_ext(&ext) {
        return err(StatusCode::FORBIDDEN, "不支持的文件类型");
    }

    let size = meta.len();
    let mut file = File::open(&path)
        .await
        .map_err(|e| status_err(StatusCode::INTERNAL_SERVER_ERROR, format!("打开文件失败: {}", e)))?;
    // HTML/HTM 可能含脚本：即使请求“打开”也强制附件下载，
    // 以 octet-stream + nosniff + CSP sandbox 三重防护阻断同源执行。
    let download_only = matches!(ext.as_str(), "html" | "htm");
    let effective_download = download || download_only;
    let mime = if download_only {
        "application/octet-stream".to_string()
    } else {
        mime_guess::from_ext(&ext).first_or_octet_stream().to_string()
    };
    let mut builder = Response::builder()
        .header(CONTENT_TYPE, mime.as_str())
        .header(ACCEPT_RANGES, "bytes")
        .header(X_CONTENT_TYPE_OPTIONS, "nosniff");
    if download_only {
        builder = builder.header("content-security-policy", "sandbox");
    }
    if let Some(value) = content_disposition(&name, effective_download) {
        builder = builder.header(CONTENT_DISPOSITION, value);
    }

    if let Some(range_value) = headers.get(RANGE).and_then(|v| v.to_str().ok()) {
        match http_range_header::parse_range_header(range_value) {
            Ok(parsed) => match parsed.validate(size) {
                Ok(ranges) if ranges.len() == 1 => {
                    let start = *ranges[0].start();
                    let end = *ranges[0].end();
                    let length = end - start + 1;
                    file.seek(SeekFrom::Start(start))
                        .await
                        .map_err(|e| status_err(StatusCode::INTERNAL_SERVER_ERROR, format!("读取文件失败: {}", e)))?;
                    let stream = ReaderStream::new(file.take(length));
                    return builder
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(CONTENT_LENGTH, length)
                        .header(CONTENT_RANGE, format!("bytes {}-{}/{}", start, end, size))
                        .body(Body::from_stream(stream))
                        .map_err(|_| status_err(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败"));
                }
                _ => {}
            },
            Err(_) => {
                return builder
                    .status(StatusCode::RANGE_NOT_SATISFIABLE)
                    .header(CONTENT_RANGE, format!("bytes */{}", size))
                    .body(Body::empty())
                    .map_err(|_| status_err(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败"));
            }
        }
    }

    let stream = ReaderStream::new(file);
    builder
        .header(CONTENT_LENGTH, size)
        .body(Body::from_stream(stream))
        .map_err(|_| status_err(StatusCode::INTERNAL_SERVER_ERROR, "构建响应失败"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_rejects_traversal_and_absolute_paths() {
        assert_eq!(normalize_rel_path("books/audio").unwrap(), "books/audio");
        assert_eq!(normalize_rel_path("books\\audio").unwrap(), "books/audio");
        assert!(normalize_rel_path("../secret").is_err());
        assert!(normalize_rel_path("books/../../secret").is_err());
        assert!(normalize_rel_path("C:/Windows").is_err());
        assert!(normalize_rel_path("/etc/passwd").is_ok());
    }

    #[test]
    fn only_whitelisted_media_are_allowed() {
        assert!(allowed_ext("pdf"));
        assert!(allowed_ext("mp3"));
        assert!(allowed_ext("wav"));
        assert!(allowed_ext("mp4"));
        // elib 老格式：只读下载，不进入预览分支
        assert!(allowed_ext("caj"));
        assert!(allowed_ext("pdg"));
        assert!(allowed_ext("djvu"));
        assert!(allowed_ext("zip"));
        // HTML/HTM 可达，但 stream_file 强制 octet-stream + attachment + sandbox。
        assert_eq!(media_type("html"), "document");
        assert_eq!(media_type("htm"), "document");
        assert!(allowed_ext("html"));
        assert!(allowed_ext("htm"));
        assert_eq!(media_type("caj"), "ebook");
        assert_eq!(media_type("doc"), "document");
        assert!(!allowed_ext("asp"));
        assert!(!allowed_ext("exe"));
        assert!(!allowed_ext("js"));
    }

    #[test]
    fn parent_path_is_correct() {
        assert_eq!(parent_rel(""), None);
        assert_eq!(parent_rel("books"), Some(String::new()));
        assert_eq!(parent_rel("books/audio"), Some("books".to_string()));
    }
}
