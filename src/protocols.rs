//! 只读 OPDS 1.2 / WebDAV 目录访问。
//!
//! 阅读器通常不能使用浏览器 Cookie，因此这两个协议额外支持 HTTP Basic：
//! 用户名/密码直接使用数据库账号，验证成功后立即返回 401，不创建长期凭据。

use axum::body::Body;
use axum::extract::{Path, RawQuery, State};
use axum::http::header::{
    ALLOW, AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE,
};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode};
use axum::response::Response;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine};
use chrono::Utc;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use std::sync::Arc;

use crate::auth::{user_id_from_headers, verify_password, AppState};
use crate::media::{
    allowed_ext, canonical_root, extension, media_type, normalize_rel_path, read_directory,
    resolve, search_directory, stream_file, MediaEntry,
};
use crate::models::User;

const OPDS_PROFILE: &str = "application/atom+xml;profile=opds-catalog;kind=acquisition;charset=utf-8";
const OPDS_NAV: &str = "application/atom+xml;profile=opds-catalog;kind=navigation;charset=utf-8";
const XML_PROPS: &str = "application/xml; charset=utf-8";
const DAV: HeaderName = HeaderName::from_static("dav");
const DEPTH: HeaderName = HeaderName::from_static("depth");
const PATH_ENCODE_SET: percent_encoding::AsciiSet = NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn empty(status: StatusCode) -> Response {
    Response::builder().status(status).body(Body::empty()).unwrap()
}

fn text_error(status: StatusCode, msg: &str) -> Response {
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Body::from(msg.to_string()))
        .unwrap()
}

fn unauthorized() -> Response {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header(WWW_AUTHENTICATE, "Basic realm=\"Edu Resource Library\", charset=\"UTF-8\"")
        .body(Body::from("需要用户名和密码"))
        .unwrap()
}

async fn basic_user(state: &AppState, headers: &HeaderMap) -> Option<User> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, encoded) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("Basic") {
        return None;
    }
    let decoded = BASE64.decode(encoded.trim()).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (username, password) = decoded.split_once(':')?;
    let user: User = sqlx::query_as("SELECT * FROM users WHERE username = ?")
        .bind(username)
        .fetch_optional(&state.pool)
        .await
        .ok()??;
    if !user.account_valid || !verify_password(password, &user.password_hash) {
        return None;
    }
    Some(user)
}

async fn authenticate(state: &AppState, headers: &HeaderMap) -> Option<i64> {
    if let Some(uid) = user_id_from_headers(headers, &state.signing_key) {
        let valid: Option<i64> = sqlx::query_scalar("SELECT id FROM users WHERE id = ? AND account_valid = 1")
            .bind(uid)
            .fetch_optional(&state.pool)
            .await
            .ok()
            .flatten();
        if valid.is_some() {
            return valid;
        }
    }
    basic_user(state, headers).await.map(|user| user.id)
}

fn public_base() -> String {
    std::env::var("PUBLIC_BASE_URL")
        .ok()
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_default()
}

fn encode_path(path: &str) -> String {
    path.split('/')
        .map(|part| {
            utf8_percent_encode(part, &PATH_ENCODE_SET)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn opds_url(path: &str) -> String {
    let base = public_base();
    if path.is_empty() {
        format!("{base}/opds")
    } else {
        format!("{base}/opds/{}", encode_path(path))
    }
}

fn opds_file_url(path: &str) -> String {
    format!("{}/opds/file/{}", public_base(), encode_path(path))
}

fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn acquisition_mime(entry: &MediaEntry) -> &'static str {
    match media_type(entry.ext.as_deref().unwrap_or("")) {
        "audio" => match entry.ext.as_deref() {
            Some("m4a") => "audio/mp4",
            Some("ogg") => "audio/ogg",
            Some("aac") => "audio/aac",
            Some("flac") => "audio/flac",
            Some("wav") => "audio/wav",
            _ => "audio/mpeg",
        },
        "video" => match entry.ext.as_deref() {
            Some("mp4" | "mov") => "video/mp4",
            Some("webm") => "video/webm",
            Some("ogv") => "video/ogg",
            _ => "video/x-matroska",
        },
        "pdf" => "application/pdf",
        "ebook" => match entry.ext.as_deref() {
            Some("epub") => "application/epub+zip",
            Some("mobi") => "application/x-mobipocket-ebook",
            Some("azw3") => "application/vnd.amazon.ebook",
            Some("djvu") => "image/vnd.djvu",
            Some("cbz") => "application/vnd.comicbook+zip",
            Some("cbr") => "application/vnd.comicbook-rar",
            _ => "application/octet-stream",
        },
        "document" => match entry.ext.as_deref() {
            Some("doc") => "application/msword",
            Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
            Some("ppt") => "application/vnd.ms-powerpoint",
            Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
            Some("rtf") => "application/rtf",
            // HTML/HTM 即使出现在 OPDS 目录里也只作为不可执行的附件。
            Some("html" | "htm") => "application/octet-stream",
            _ => "application/octet-stream",
        },
        "archive" => match entry.ext.as_deref() {
            Some("zip") => "application/zip",
            _ => "application/vnd.rar",
        },
        "text" => "text/plain;charset=utf-8",
        "image" => match entry.ext.as_deref() {
            Some("png") => "image/png",
            Some("gif") => "image/gif",
            Some("webp") => "image/webp",
            _ => "image/jpeg",
        },
        _ => "application/octet-stream",
    }
}

fn opds_entry(entry: &MediaEntry) -> String {
    let title = xml_escape(&entry.name);
    let path = xml_escape(&entry.path);
    let updated = entry.modified.clone().unwrap_or_else(|| Utc::now().to_rfc3339());
    if entry.kind == "dir" {
        format!(
            r#"<entry><id>urn:edu-resource:dir:{path}</id><title>{title}</title><updated>{updated}</updated><link rel="subsection" href="{}" type="{OPDS_NAV}"/></entry>"#,
            xml_escape(&opds_url(&entry.path))
        )
    } else {
        format!(
            r#"<entry><id>urn:edu-resource:file:{path}</id><title>{title}</title><updated>{updated}</updated><link rel="http://opds-spec.org/acquisition" href="{}" type="{}"{} /></entry>"#,
            xml_escape(&opds_file_url(&entry.path)),
            acquisition_mime(entry),
            entry.size.map(|n| format!(" length=\"{n}\"")).unwrap_or_default(),
        )
    }
}

fn feed(title: &str, rel: &str, entries: &[MediaEntry], nav: bool) -> Response {
    let updated = Utc::now().to_rfc3339();
    let self_url = opds_url(rel);
    let entries = entries.iter().map(opds_entry).collect::<String>();
    let profile = if nav { OPDS_NAV } else { OPDS_PROFILE };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
<id>urn:edu-resource:feed:{}</id><title>{}</title><updated>{updated}</updated>
<link rel="self" href="{}" type="{}"/>
<link rel="start" href="{}" type="{OPDS_NAV}"/>
{}
</feed>"#,
        xml_escape(rel),
        xml_escape(title),
        xml_escape(&self_url),
        profile,
        xml_escape(&opds_url("")),
        entries,
    );
    Response::builder()
        .header(CONTENT_TYPE, if nav { OPDS_NAV } else { OPDS_PROFILE })
        .header("Cache-Control", "private, no-cache")
        .body(Body::from(xml))
        .unwrap()
}

pub async fn opds_catalog(
    State(state): State<Arc<AppState>>,
    path: Option<Path<String>>,
    headers: HeaderMap,
) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    let path = path.map(|p| p.0).unwrap_or_default();
    let rel = match normalize_rel_path(&path) {
        Ok(rel) => rel,
        Err(status) => return empty(status),
    };
    let root = match canonical_root(&state.media_config.root).await {
        Ok(root) => root,
        Err(_) => return text_error(StatusCode::NOT_FOUND, "媒体目录不存在"),
    };
    match read_directory(&root, &rel).await {
        Ok(entries) => feed(&format!("媒体库 / {rel}"), &rel, &entries, false),
        Err((status, msg)) => text_error(status, &msg),
    }
}

#[derive(serde::Deserialize)]
struct OpdsSearch {
    q: String,
}

pub async fn opds_search(
    State(state): State<Arc<AppState>>,
    RawQuery(raw): RawQuery,
    headers: HeaderMap,
) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    let query = match serde_urlencoded::from_str::<OpdsSearch>(raw.as_deref().unwrap_or("")) {
        Ok(query) => query,
        Err(_) => return text_error(StatusCode::BAD_REQUEST, "缺少 q 搜索参数"),
    };
    let root = match canonical_root(&state.media_config.root).await {
        Ok(root) => root,
        Err(_) => return text_error(StatusCode::NOT_FOUND, "媒体目录不存在"),
    };
    match search_directory(&root, "", &query.q, 200).await {
        Ok(result) => feed(&format!("搜索：{}", result.query), "", &result.entries, false),
        Err((status, msg)) => text_error(status, &msg),
    }
}

pub async fn opds_file(
    State(state): State<Arc<AppState>>,
    path: Option<Path<String>>,
    headers: HeaderMap,
) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    let path = path.map(|p| p.0).unwrap_or_default();
    serve_file(&state, &path, &headers, false).await
}

async fn serve_file(state: &AppState, path: &str, headers: &HeaderMap, inline: bool) -> Response {
    let rel = match normalize_rel_path(path) {
        Ok(rel) => rel,
        Err(status) => return empty(status),
    };
    let root = match canonical_root(&state.media_config.root).await {
        Ok(root) => root,
        Err(_) => return text_error(StatusCode::NOT_FOUND, "媒体目录不存在"),
    };
    match stream_file(&root, &rel, !inline, headers).await {
        Ok(response) => response,
        Err((status, body)) => Response::builder()
            .status(status)
            .header(CONTENT_TYPE, "application/json; charset=utf-8")
            .body(Body::from(serde_json::to_string(&body.0).unwrap_or_default()))
            .unwrap(),
    }
}

// ------------------------------- WebDAV ----------------------------------

async fn webdav_options(state: Arc<AppState>, headers: HeaderMap) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    Response::builder()
        .header(ALLOW, "OPTIONS, GET, HEAD, PROPFIND")
        .header(DAV, "1")
        .header("MS-Author-Via", "DAV")
        .body(Body::empty())
        .unwrap()
}

pub async fn webdav_dispatch(
    State(state): State<Arc<AppState>>,
    path: Option<Path<String>>,
    headers: HeaderMap,
    method: Method,
    body: axum::body::Bytes,
) -> Response {
    if method.as_str() == "PROPFIND" {
        return webdav_propfind(state, path, headers, body).await;
    }
    webdav_file(state, path, headers, method).await
}

async fn webdav_propfind(
    state: Arc<AppState>,
    path: Option<Path<String>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    let depth = match headers.get(DEPTH).and_then(|v| v.to_str().ok()).unwrap_or("infinity") {
        "0" => 0,
        "1" => 1,
        "infinity" => return text_error(StatusCode::FORBIDDEN, "只读目录服务不支持 Depth: infinity，请使用 0 或 1"),
        _ => return text_error(StatusCode::BAD_REQUEST, "Depth 必须为 0 或 1"),
    };
    // 标准客户端通常请求 allprop/propname；返回完整属性集均兼容。
    // prop 请求也返回完整集合，避免遗漏阅读器需要的 contentlength/getlastmodified。
    let _ = body;
    let path = path.map(|p| p.0).unwrap_or_default();
    let rel = match normalize_rel_path(&path) {
        Ok(rel) => rel,
        Err(status) => return empty(status),
    };
    let root = match canonical_root(&state.media_config.root).await {
        Ok(root) => root,
        Err(_) => return text_error(StatusCode::NOT_FOUND, "媒体目录不存在"),
    };
    let abs = match resolve(&root, &rel).await {
        Ok(abs) => abs,
        Err(status) => return empty(status),
    };
    let meta = match tokio::fs::metadata(&abs).await {
        Ok(meta) => meta,
        Err(_) => return empty(StatusCode::NOT_FOUND),
    };
    let mut entries = Vec::new();
    if meta.is_file() {
        let name = abs.file_name().and_then(|s| s.to_str()).unwrap_or("file").to_string();
        if let Some(ext) = extension(&name).filter(|ext| allowed_ext(ext)) {
            entries.push(MediaEntry {
                name,
                ext: Some(ext.clone()),
                path: rel.clone(),
                kind: "file",
                size: Some(meta.len()),
                media_type: Some(media_type(&ext)),
                modified: meta.modified().ok().map(|t| {
                    chrono::DateTime::<Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                }),
            });
        } else {
            return empty(StatusCode::FORBIDDEN);
        }
    } else if meta.is_dir() {
        entries.push(MediaEntry {
            name: if rel.is_empty() { "媒体库".to_string() } else {
                abs.file_name().and_then(|s| s.to_str()).unwrap_or("媒体库").to_string()
            },
            path: rel.clone(),
            kind: "dir",
            size: None,
            ext: None,
            media_type: None,
            modified: meta.modified().ok().map(|t| {
                chrono::DateTime::<Utc>::from(t).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
            }),
        });
        if depth == 1 {
            match read_directory(&root, &rel).await {
                Ok(children) => entries.extend(children),
                Err((status, msg)) => return text_error(status, &msg),
            }
        }
    } else {
        return empty(StatusCode::NOT_FOUND);
    }
    let mut responses = String::new();
    for entry in entries {
        responses.push_str(&dav_response(&entry));
    }
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><d:multistatus xmlns:d="DAV:">{responses}</d:multistatus>"#
    );
    Response::builder()
        .status(StatusCode::MULTI_STATUS)
        .header(CONTENT_TYPE, XML_PROPS)
        .header(DAV, "1")
        .body(Body::from(xml))
        .unwrap()
}

fn dav_href(entry: &MediaEntry) -> String {
    let base = public_base();
    let encoded = encode_path(&entry.path);
    if entry.kind == "dir" && entry.path.is_empty() {
        format!("{base}/webdav/")
    } else if entry.kind == "dir" {
        format!("{base}/webdav/{encoded}/")
    } else {
        format!("{base}/webdav/{encoded}")
    }
}

fn dav_response(entry: &MediaEntry) -> String {
    let href = xml_escape(&dav_href(entry));
    let name = xml_escape(&entry.name);
    let size = entry.size.unwrap_or(0);
    let mime = entry.ext.as_deref().map(mime_guess::from_ext)
        .and_then(|m| m.first())
        .map(|m| m.to_string())
        .unwrap_or_else(|| "httpd/unix-directory".to_string());
    let modified = entry.modified.as_deref()
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| httpdate::fmt_http_date(dt.with_timezone(&Utc).into()))
        .unwrap_or_else(|| "Thu, 01 Jan 1970 00:00:00 GMT".to_string());
    let resource_type = if entry.kind == "dir" { "<d:collection/>" } else { "" };
    format!(
        r#"<d:response><d:href>{href}</d:href><d:propstat><d:prop>
<d:displayname>{name}</d:displayname><d:resourcetype>{resource_type}</d:resourcetype>
<d:getcontentlength>{size}</d:getcontentlength><d:getcontenttype>{mime}</d:getcontenttype>
<d:getlastmodified>{modified}</d:getlastmodified><d:creationdate>1970-01-01T00:00:00Z</d:creationdate>
<d:supportedlock></d:supportedlock>
</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"#
    )
}

async fn webdav_file(
    state: Arc<AppState>,
    path: Option<Path<String>>,
    headers: HeaderMap,
    method: Method,
) -> Response {
    if authenticate(&state, &headers).await.is_none() {
        return unauthorized();
    }
    if method == Method::OPTIONS {
        return webdav_options(state, headers).await;
    }
    if method != Method::GET && method != Method::HEAD {
        return Response::builder()
            .status(StatusCode::METHOD_NOT_ALLOWED)
            .header(ALLOW, "OPTIONS, GET, HEAD, PROPFIND")
            .body(Body::empty())
            .unwrap();
    }
    let path = path.map(|p| p.0).unwrap_or_default();
    let response = serve_file(&state, &path, &headers, true).await;
    if method == Method::HEAD {
        let (parts, _body) = response.into_parts();
        let mut builder = Response::builder().status(parts.status);
        for (name, value) in &parts.headers {
            if name != axum::http::header::TRANSFER_ENCODING {
                builder = builder.header(name, value);
            }
        }
        return builder.body(Body::empty()).unwrap();
    }
    response
}

