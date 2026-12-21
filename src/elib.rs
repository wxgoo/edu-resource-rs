//! 电子阅览室老界面，已完全并入主进程。
//!
//! 数据直接读写规范模型（resources / resource_book_meta / code_items /
//! placards / users），不再依赖兼容视图与 INSTEAD OF 触发器。
//! 认证统一使用 edu_session 签名 Cookie 与 users 表。

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use axum::{
    extract::{Path as P, Query, Request, State},
    http::header::{HeaderName, HeaderValue, CONTENT_DISPOSITION, CONTENT_TYPE, X_CONTENT_TYPE_OPTIONS},
    http::HeaderMap,
    middleware::Next,
    response::{Html, IntoResponse, Redirect, Response},
    routing::get,
    Form, Router,
};
use sqlx::{FromRow, Pool, Sqlite};
use tera::{Context, Tera};
use tower_http::services::ServeDir;

use crate::auth::{self, AppState};

/// 图书查询的公共 FROM/WHERE 片段：规范表 + 左连接扩展元数据。
const BOOK_FROM: &str = "FROM resources r LEFT JOIN resource_book_meta m ON m.resource_id = r.id \
                         WHERE r.is_deleted = 0";

/// 书架分类直接读代码表。
const SHELVES: &str = "SELECT ci.id, ci.name FROM code_items ci \
                       JOIN code_categories cc ON cc.id = ci.category_id \
                       WHERE cc.code = 'shelf' ORDER BY ci.sort_order, ci.id";

/// 把代码表中的名称收敛为安全目录名，避免路径穿越或非法字符。
pub(crate) fn safe_dir_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "_".to_string()
    } else {
        cleaned
    }
}

/// 把原始文件名收敛为安全文件名（不含路径分隔符与控制字符）。
pub(crate) fn safe_file_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let cleaned: String = base
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            _ => c,
        })
        .collect();
    let cleaned = cleaned.trim().to_string();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "未命名文件".to_string()
    } else {
        cleaned
    }
}

/// 启动时按书架分类自动创建 elibrary 子目录。
pub async fn ensure_shelf_dirs(pool: &Pool<Sqlite>, elib_root: &Path) {
    let root = elib_root.join("elibrary");
    if let Err(e) = std::fs::create_dir_all(&root) {
        tracing::warn!("创建电子阅览室根目录失败 {:?}: {}", root, e);
        return;
    }
    let names: Vec<(String,)> = match sqlx::query_as::<_, (String,)>(
        "SELECT ci.name FROM code_items ci \
         JOIN code_categories cc ON cc.id = ci.category_id \
         WHERE cc.code = 'shelf' ORDER BY ci.sort_order, ci.id",
    )
    .fetch_all(pool)
    .await
    {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("读取书架分类失败: {}", e);
            return;
        }
    };
    for (name,) in names {
        let dir = root.join(safe_dir_name(&name));
        if let Err(e) = std::fs::create_dir_all(&dir) {
            tracing::warn!("创建书架目录失败 {:?}: {}", dir, e);
        }
    }
}

/// 公告 ptime 由 created_at 换算为 UTC 秒，保持老界面字段形状。
const PLACARD_SELECT: &str = "SELECT id, title, content, \
    CAST(strftime('%s', created_at) AS INTEGER) AS ptime FROM placards";

const TEMPLATE_NAMES: &[&str] = &[
    "login.html", "main.html", "left.html", "list.html", "more.html",
    "search.html", "search_show.html", "placard.html", "user_list.html",
    "user_add.html", "user_edit.html", "pla_list.html", "pla_add.html",
    "download.html", "help.html", "about.html", "error.html",
    "topbar.html", "reader.html",
];

/// 运行时从 ELIB_ROOT/templates 加载模板。
/// 目录缺失或模板不完整时回退到编译期内嵌副本，保证旧发布包同样可用。
pub fn init_tera(elib_root: &Path) -> Arc<RwLock<Tera>> {
    Arc::new(RwLock::new(build_tera(elib_root)))
}

fn build_tera(elib_root: &Path) -> Tera {
    let dir = elib_root.join("templates");
    let pattern = dir.join("*.html").to_string_lossy().replace('\\', "/");
    let from_disk = Tera::new(&pattern).ok().filter(|t| {
        TEMPLATE_NAMES
            .iter()
            .all(|name| t.get_template_names().any(|n| n == *name))
    });
    from_disk.unwrap_or_else(|| {
        let mut t = Tera::default();
        t.add_raw_templates(vec![
            ("login.html", include_str!("elib/templates/login.html")),
            ("main.html", include_str!("elib/templates/main.html")),
            ("left.html", include_str!("elib/templates/left.html")),
            ("list.html", include_str!("elib/templates/list.html")),
            ("more.html", include_str!("elib/templates/more.html")),
            ("search.html", include_str!("elib/templates/search.html")),
            ("search_show.html", include_str!("elib/templates/search_show.html")),
            ("placard.html", include_str!("elib/templates/placard.html")),
            ("user_list.html", include_str!("elib/templates/user_list.html")),
            ("user_add.html", include_str!("elib/templates/user_add.html")),
            ("user_edit.html", include_str!("elib/templates/user_edit.html")),
            ("pla_list.html", include_str!("elib/templates/pla_list.html")),
            ("pla_add.html", include_str!("elib/templates/pla_add.html")),
            ("download.html", include_str!("elib/templates/download.html")),
            ("help.html", include_str!("elib/templates/help.html")),
            ("about.html", include_str!("elib/templates/about.html")),
            ("error.html", include_str!("elib/templates/error.html")),
            ("topbar.html", include_str!("elib/templates/topbar.html")),
            ("reader.html", include_str!("elib/templates/reader.html")),
        ])
        .expect("tera embedded templates");
        t
    })
}

/// 模板目录签名（文件名 + 修改时间），用于检测热更新。
fn template_signature(elib_root: &Path) -> Vec<(String, u128)> {
    let dir = elib_root.join("templates");
    let mut sig = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("html") {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis())
                .unwrap_or(0);
            sig.push((entry.file_name().to_string_lossy().into_owned(), mtime));
        }
    }
    sig.sort();
    sig
}

/// 后台热重载：每 30 秒检查模板目录，变化则替换内存模板。
/// 老界面改 HTML 只需替换 elib/templates 下的文件，无需重编译或重启。
pub fn spawn_template_reloader(state: Arc<AppState>) {
    let root = state.elib_root.clone();
    let tera = state.tera.clone();
    let interval = std::env::var("TEMPLATE_RELOAD_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or(30);
    tokio::spawn(async move {
        let mut last = template_signature(&root);
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let current = template_signature(&root);
            if current == last {
                continue;
            }
            let rebuilt = build_tera(&root);
            match tera.write() {
                Ok(mut guard) => {
                    *guard = rebuilt;
                    tracing::info!("电子阅览室模板已热重载");
                    last = current;
                }
                Err(e) => tracing::warn!("模板热重载失败（锁污染）: {}", e),
            }
        }
    });
}

/// 统一认证：edu_session 签名 Cookie → users 表 → user.manage 权限。
async fn auth_user(state: &AppState, headers: &HeaderMap) -> Option<(String, bool)> {
    let uid = auth::user_id_from_headers(headers, &state.signing_key)?;
    let username: String = sqlx::query_scalar(
        "SELECT username FROM users WHERE id = ? AND account_valid = 1",
    )
    .bind(uid)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten()?;
    let admin = auth::has_permission(&state.pool, uid, "user.manage")
        .await
        .unwrap_or(false);
    Some((username, admin))
}

fn login_redirect() -> Response {
    Redirect::to("/elib/login").into_response()
}

/// 站点根路径：已登录直达阅览室，未登录进阅览室登录页，实现「阅览室为首开主页」。
pub async fn root_entry(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Response {
    if auth_user(&state, &headers).await.is_some() {
        Redirect::to("/elib/main").into_response()
    } else {
        Redirect::to("/elib/login").into_response()
    }
}

/// 阅览室登录页（统一前端管理界面仍可从顶栏「资源管理系统」进入）。
async fn get_login(State(state): State<Arc<AppState>>) -> Response {
    render(&state, "login.html", &Context::new())
}

/// 阅览室退出：清除统一 edu_session Cookie 后回到登录页。
async fn get_logout() -> Response {
    let mut resp = Redirect::to("/elib/login").into_response();
    let cookie = crate::auth::make_logout_cookie();
    if let Ok(v) = HeaderValue::from_str(&cookie) {
        resp.headers_mut().insert(axum::http::header::SET_COOKIE, v);
    }
    resp
}

/// 静态目录下的文件同样要求已登录，避免绕过会话直接取书。
pub async fn protect_static(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    // nest 后 URI 可能是完整路径，也可能已剥离 /elib 前缀，两种都兼容。
    // 只剥离一次完整前缀，避免 "/elibrary/" 被误当成 "/elib" 重复剥离。
    let raw = req.uri().path();
    let p = raw.strip_prefix("/elib/").unwrap_or(raw).trim_start_matches('/');
    let guarded = p.starts_with("elibrary/")
        || p.starts_with("static/tools/")
        || p.starts_with("images/")
        || p.starts_with("css/");
    if guarded && auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    // 兼容存量旧链接：老版本把图书地址生成为 /elib/elibrary/<文件名>（缺分类目录），
    // 而文件实际在 elibrary/<分类>/<文件名>，ServeDir 直取会 404。
    // 若根目录确实没有该文件，按文件名反查所属书架并重定向到正确路径，
    // 这样浏览器历史/缓存里的旧链接无需清理也能打开。
    if p.starts_with("elibrary/") {
        let rest = &p["elibrary/".len()..];
        // 仅处理单段文件名（无 '/'，即旧格式）；已带分类目录的新链接直接放行。
        if !rest.is_empty() && !rest.contains('/') {
            if let Ok(fname) = percent_encoding::percent_decode_str(rest).decode_utf8() {
                let root_file = state.elib_root.join("elibrary").join(fname.as_ref());
                if !root_file.is_file() {
                    let shelf: Option<(String,)> = sqlx::query_as(
                        "SELECT m.shelf FROM resource_book_meta m \
                         JOIN resources r ON r.id = m.resource_id \
                         WHERE r.is_deleted = 0 AND m.shelf <> '' \
                         AND (m.elib_file = ? OR r.name = ?) LIMIT 1",
                    )
                    .bind(fname.as_ref())
                    .bind(fname.as_ref())
                    .fetch_optional(&state.pool)
                    .await
                    .ok()
                    .flatten();
                    if let Some((shelf,)) = shelf {
                        let target = format!(
                            "/elib/elibrary/{}/{}",
                            encode_path(&shelf),
                            encode_path(fname.as_ref())
                        );
                        return Redirect::to(&target).into_response();
                    }
                }
            }
        }
    }
    // elibrary 下的 HTML/HTM 图书经 ServeDir 提供时同样强制附件下载，
    // 避免老界面链接在站点同源上下文中直接执行脚本。
    let is_html = matches!(
        Path::new(&p)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref(),
        Some("html") | Some("htm")
    );
    let mut response = next.run(req).await;
    if is_html && response.status().is_success() {
        let h = response.headers_mut();
        h.insert(CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
        h.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
        h.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        h.insert(
            HeaderName::from_static("content-security-policy"),
            HeaderValue::from_static("sandbox"),
        );
    }
    response
}

/// 路径可能含中文，Location 头只接受 ASCII，需按字节百分号编码。
fn encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn render(state: &AppState, name: &str, ctx: &Context) -> Response {
    let guard = state
        .tera
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match guard.render(name, ctx) {
        Ok(html) => Html(html).into_response(),
        Err(e) => (
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            format!("模板渲染失败: {e}"),
        )
            .into_response(),
    }
}

// ======== Handlers ========

pub async fn index() -> Response {
    Redirect::to("/elib/main").into_response()
}

async fn get_main(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((user, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    let cats: Vec<(i64, String)> = sqlx::query_as(SHELVES)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let book_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM resources WHERE is_deleted = 0")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    let pla_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM placards")
        .fetch_one(&state.pool)
        .await
        .unwrap_or(0);
    let mut ctx = Context::new();
    ctx.insert("user", &user);
    ctx.insert("admin", &admin);
    ctx.insert("cats", &cats);
    ctx.insert("book_count", &book_count);
    ctx.insert("pla_count", &pla_count);
    render(&state, "main.html", &ctx)
}

async fn get_left(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    let cats: Vec<(i64, String)> = sqlx::query_as(SHELVES)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("admin", &admin);
    ctx.insert("cats", &cats);
    render(&state, "left.html", &ctx)
}

async fn get_list(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let (user, admin) = match auth_user(&state, &headers).await {
        Some(v) => v,
        None => return login_redirect(),
    };
    let elib = params.get("elib").cloned().unwrap_or_default();
    let path = params.get("path").cloned().unwrap_or_default();
    let elibrary_root = state.elib_root.join("elibrary");
    let canonical_root =
        std::fs::canonicalize(&elibrary_root).unwrap_or_else(|_| elibrary_root.clone());
    // 路径穿越防护：path 只作为相对路径拼接，canonicalize 后必须仍在 elibrary 根内。
    let browse_path = if !path.is_empty() {
        match std::fs::canonicalize(elibrary_root.join(&path)) {
            Ok(p) if p.starts_with(&canonical_root) => p,
            _ => canonical_root.clone(),
        }
    } else if elib.is_empty() {
        elibrary_root.clone()
    } else {
        elibrary_root.join(safe_dir_name(&elib))
    };
    // 必须与 canonical_root 形态一致（Windows 上 canonicalize 会加 \\?\ 前缀），
    // 否则下方 strip_prefix 失败会回退成裸文件名，导致文件链接丢失分类目录而 404。
    let browse_path = std::fs::canonicalize(&browse_path).unwrap_or(browse_path);
    let mut files: Vec<(String, String, String)> = vec![];
    let mut dirs: Vec<(String, String)> = vec![];
    if browse_path.is_dir() {
        for entry in std::fs::read_dir(&browse_path)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
        {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let ft = match entry.file_type() {
                Ok(t) => t,
                Err(_) => continue,
            };
            if ft.is_symlink() {
                continue;
            }
            let rel = p
                .strip_prefix(&canonical_root)
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            if ft.is_dir() {
                dirs.push((name, rel));
            } else if ft.is_file() {
                let ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                // 统一走阅读页：能内嵌的浏览器内打开，不能的提供下载。
                files.push((name, format!("/elib/read/open?path={}", encode_path(&rel)), ext));
            }
        }
    }
    files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    let show_all_libs = elib.is_empty() && path.is_empty();
    let all_libraries: Vec<(String, String)> = if show_all_libs {
        sqlx::query_as::<_, (String,)>(
            "SELECT ci.name FROM code_items ci JOIN code_categories cc ON cc.id = ci.category_id \
             WHERE cc.code = 'shelf' ORDER BY ci.sort_order, ci.id",
        )
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|(n,)| {
            let dir = state.elib_root.join("elibrary").join(safe_dir_name(&n));
            if !dir.is_dir() {
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    tracing::warn!("创建书架目录失败 {:?}: {}", dir, e);
                }
            }
            let exists = dir.is_dir();
            (n, if exists { "dir" } else { "missing" }.to_string())
        })
        .collect()
    } else {
        vec![]
    };
    let cats: Vec<(i64, String)> = sqlx::query_as(SHELVES)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("user", &user);
    ctx.insert("admin", &admin);
    ctx.insert("cats", &cats);
    let current = if elib.is_empty() { path.clone() } else { elib.clone() };
    ctx.insert("current", &current);
    ctx.insert("elib", &elib);
    // 面包屑只显示相对于 elibrary 根的路径，不暴露磁盘盘符和 Windows \\?\ 设备前缀。
    let current_dir = browse_path
        .strip_prefix(&canonical_root)
        .map(|r| r.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    ctx.insert("current_dir", &current_dir);
    ctx.insert("files", &files);
    ctx.insert("dirs", &dirs);
    ctx.insert("show_all_libs", &show_all_libs);
    ctx.insert("all_libraries", &all_libraries);
    render(&state, "list.html", &ctx)
}

async fn get_read(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    let Some(code) = q.get("code") else {
        return Redirect::to("/elib/read/list").into_response();
    };
    // 统一打开入口：所有图书（无论上传还是目录浏览）都指向同一份 elibrary 文件，
    // 与目录浏览 get_list 生成的链接完全一致，由 ServeDir 提供、浏览器内打开。
    // 从规范表取书架分类与电子阅览室文件名，而不是用隔离存储的 UUID 存储名。
    let meta: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT r.id, COALESCE(m.shelf,''), COALESCE(m.elib_file,'') \
         FROM resources r LEFT JOIN resource_book_meta m ON m.resource_id = r.id \
         WHERE r.sn = ? AND r.is_deleted = 0",
    )
    .bind(code)
    .fetch_optional(&state.pool)
    .await
    .ok()
    .flatten();
    let Some((id, shelf, elib_file)) = meta else {
        let mut ctx = Context::new();
        ctx.insert("msg", &format!("无此图书 code: {}", code));
        return render(&state, "error.html", &ctx);
    };

    // 构造与目录浏览一致的 elibrary 相对路径：<分类>/<文件名>
    let rel = if !shelf.is_empty() && !elib_file.is_empty() {
        format!("{}/{}", shelf.trim_end_matches('/'), elib_file)
    } else {
        String::new()
    };

    // 若该副本真实存在，统一走 ServeDir（与目录浏览同一路径、同一打开行为）。
    if !rel.is_empty() {
        let full = state.elib_root.join("elibrary").join(&rel);
        if full.is_file() {
            let _ =
                sqlx::query("UPDATE resources SET download_count = download_count + 1 WHERE sn = ?")
                    .bind(code)
                    .execute(&state.pool)
                    .await;
            return Redirect::to(&format!("/elib/read/open?path={}", encode_path(&rel))).into_response();
        }
    }

    // 没有 elibrary 副本（如上传时选了“不放入书架”）：回退到统一下载接口。
    Redirect::to(&format!("/api/resources/{}/download", id)).into_response()
}

/// 统一阅读页：能内嵌的格式（PDF/图片/文本/音视频/EPUB）直接内嵌打开，
/// 专用格式（DOC/CAJ/PDG/WDL 等）给出提示并提供下载。
/// 参数 path 为相对 elibrary 根的路径，如 "教育图书馆/某书.pdf"。
async fn get_open(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some((user, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    let Some(rel) = q.get("path").cloned() else {
        return Redirect::to("/elib/read/list").into_response();
    };
    let elibrary_root = state.elib_root.join("elibrary");
    let canonical_root =
        std::fs::canonicalize(&elibrary_root).unwrap_or_else(|_| elibrary_root.clone());
    // 路径穿越防护：canonicalize 后必须仍在 elibrary 根内，且是真实文件。
    let full = match std::fs::canonicalize(elibrary_root.join(&rel)) {
        Ok(p) if p.starts_with(&canonical_root) && p.is_file() => p,
        _ => {
            let mut ctx = Context::new();
            ctx.insert("msg", "未找到该文件或路径无效");
            return render(&state, "error.html", &ctx);
        }
    };
    let name = full
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| rel.clone());
    let ext = Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    // 内嵌白名单：浏览器可原生显示的格式。
    const INLINE: &[&str] = &[
        "pdf", "jpg", "jpeg", "png", "gif", "bmp", "webp", "svg",
        "txt", "md", "csv",
        "mp3", "wav", "ogg", "m4a", "aac", "flac", "mp4", "webm", "ogv", "mov",
    ];
    let mode = if ext == "epub" {
        "epub"
    } else if INLINE.contains(&ext.as_str()) {
        "iframe"
    } else {
        "fallback"
    };

    // HTML/HTM 经 ServeDir 会被强制附件下载（防脚本执行），不能 iframe 内嵌。
    let mode = if matches!(ext.as_str(), "html" | "htm") {
        "fallback"
    } else {
        mode
    };

    let encoded_rel = encode_path(&rel);
    let file_url = format!("/elib/elibrary/{}", encoded_rel);
    let cats: Vec<(i64, String)> = sqlx::query_as(SHELVES)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("user", &user);
    ctx.insert("admin", &admin);
    ctx.insert("cats", &cats);
    ctx.insert("title", &name);
    ctx.insert("ext", &ext);
    ctx.insert("mode", mode);
    ctx.insert("file_url", &file_url);
    render(&state, "reader.html", &ctx)
}

#[derive(FromRow, serde::Serialize, serde::Deserialize, Clone)]
struct BookView {
    code: String,
    name: String,
    isbn: String,
    author: String,
    publisher: String,
    pages: i64,
    price: f64,
    usertime: i64,
    fenlei: String,
    introduce: String,
    #[sqlx(rename = "type")]
    #[serde(rename = "type")]
    type_: String,
    path: String,
}

const BOOK_VIEW_SELECT: &str = "SELECT r.sn AS code, r.name AS name, \
    COALESCE(m.isbn, '') AS isbn, r.author AS author, \
    COALESCE(m.publisher, '') AS publisher, COALESCE(m.pages, 0) AS pages, \
    COALESCE(m.price, 0) AS price, r.download_count AS usertime, \
    COALESCE(m.shelf, '') AS fenlei, COALESCE(m.introduce, '') AS introduce, \
    COALESCE(m.file_ext, '') AS type, r.file_path AS path";

async fn get_more(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    let Some(code) = q.get("code") else {
        return Redirect::to("/elib/").into_response();
    };
    let sql = format!("{BOOK_VIEW_SELECT} {BOOK_FROM} AND r.sn = ?");
    let row: Option<BookView> = sqlx::query_as::<_, BookView>(&sql)
        .bind(code)
        .fetch_optional(&state.pool)
        .await
        .ok()
        .flatten();
    let mut ctx = Context::new();
    if let Some(b) = row {
        ctx.insert("book", &b);
        render(&state, "more.html", &ctx)
    } else {
        ctx.insert("msg", &format!("无此图书 code: {}", code));
        render(&state, "error.html", &ctx)
    }
}

async fn get_search(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    let sql = format!(
        "SELECT DISTINCT COALESCE(m.file_ext, '') AS type {BOOK_FROM} \
         AND COALESCE(m.file_ext, '') <> '' ORDER BY type"
    );
    let types: Vec<(String,)> = sqlx::query_as(&sql)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("types", &types);
    render(&state, "search.html", &ctx)
}

#[derive(serde::Deserialize)]
struct SearchForm {
    #[serde(rename = "type")]
    stype: Option<String>,
    name: Option<String>,
    author: Option<String>,
    publisher: Option<String>,
    page: Option<i64>,
}
const PAGE_SIZE: i64 = 12;

async fn post_search_show(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Form(f): Form<SearchForm>,
) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    let page = f.page.unwrap_or(1).max(1);
    let name_q = f.name.clone().unwrap_or_default();
    let author_q = f.author.clone().unwrap_or_default();
    let publisher_q = f.publisher.clone().unwrap_or_default();
    let mut where_parts: Vec<String> = vec!["r.sn <> ''".into()];
    let mut args: Vec<String> = vec![];
    if let Some(t) = f.stype.filter(|s| !s.is_empty()) {
        where_parts.push("COALESCE(m.file_ext, '') = ?".into());
        args.push(t);
    }
    if !name_q.is_empty() {
        where_parts.push("r.name LIKE ?".into());
        args.push(format!("%{}%", name_q));
    }
    if !author_q.is_empty() {
        where_parts.push("r.author LIKE ?".into());
        args.push(format!("%{}%", author_q));
    }
    if !publisher_q.is_empty() {
        where_parts.push("COALESCE(m.publisher, '') LIKE ?".into());
        args.push(format!("%{}%", publisher_q));
    }
    let cond = where_parts.join(" AND ");
    let sql_count = format!("SELECT COUNT(*) {BOOK_FROM} AND {cond}");
    let sql_rows = format!(
        "SELECT r.sn, r.name, r.author, COALESCE(m.publisher, ''), COALESCE(m.file_ext, '') \
         {BOOK_FROM} AND {cond} ORDER BY r.name LIMIT ? OFFSET ?"
    );
    let total: i64 = {
        let mut q = sqlx::query_scalar::<_, i64>(&sql_count);
        for a in &args {
            q = q.bind(a);
        }
        q.fetch_one(&state.pool).await.unwrap_or(0)
    };
    let total_pages = (total + PAGE_SIZE - 1) / PAGE_SIZE;
    let offset = (page - 1) * PAGE_SIZE;
    let rows: Vec<(String, String, String, String, String)> = {
        let mut q = sqlx::query_as::<_, (String, String, String, String, String)>(&sql_rows);
        for a in &args {
            q = q.bind(a);
        }
        q.bind(PAGE_SIZE)
            .bind(offset)
            .fetch_all(&state.pool)
            .await
            .unwrap_or_default()
    };
    let mut ctx = Context::new();
    ctx.insert("rows", &rows);
    ctx.insert("page", &page);
    ctx.insert("total_pages", &total_pages.max(1));
    ctx.insert("total", &total);
    ctx.insert("name_q", &name_q);
    ctx.insert("author_q", &author_q);
    ctx.insert("publisher_q", &publisher_q);
    render(&state, "search_show.html", &ctx)
}

async fn get_placard(State(state): State<Arc<AppState>>) -> Response {
    let sql = format!("{PLACARD_SELECT} ORDER BY id DESC LIMIT 20");
    let items: Vec<(i64, String, String, i64)> = sqlx::query_as(&sql)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("items", &items);
    render(&state, "placard.html", &ctx)
}

// ======== 用户管理：直接读写 users ========

async fn get_users(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    let users: Vec<(String, String)> = sqlx::query_as(
        "SELECT username, CASE WHEN is_system = 1 THEN '系统' ELSE '普通' END \
         FROM users WHERE account_valid = 1 ORDER BY username",
    )
    .fetch_all(&state.pool)
    .await
    .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("users", &users);
    render(&state, "user_list.html", &ctx)
}

#[derive(serde::Deserialize)]
struct UserAddForm {
    username: String,
    passwd: String,
}
#[derive(serde::Deserialize)]
struct UserEditForm {
    old_username: String,
    new_username: String,
    passwd: String,
}
#[derive(serde::Deserialize)]
struct PlaForm {
    title: String,
    content: String,
}

async fn post_user_add(State(state): State<Arc<AppState>>, Form(f): Form<UserAddForm>) -> Response {
    if f.username.is_empty() || f.passwd.is_empty() {
        let mut ctx = Context::new();
        ctx.insert("error", &"用户名和密码不能为空");
        return render(&state, "user_add.html", &ctx);
    }
    let exists: i64 = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM users WHERE username = ?")
        .bind(&f.username)
        .fetch_optional(&state.pool)
        .await
        .unwrap_or(Some(0))
        .unwrap_or(0);
    if exists > 0 {
        let mut ctx = Context::new();
        ctx.insert("error", &"用户名已存在");
        return render(&state, "user_add.html", &ctx);
    }
    let Ok(hash) = auth::hash_password(&f.passwd) else {
        let mut ctx = Context::new();
        ctx.insert("error", &"密码哈希失败");
        return render(&state, "user_add.html", &ctx);
    };
    sqlx::query("INSERT INTO users(username, truename, password_hash) VALUES(?, ?, ?)")
        .bind(&f.username)
        .bind(&f.username)
        .bind(&hash)
        .execute(&state.pool)
        .await
        .ok();
    Redirect::to("/elib/manage/users").into_response()
}

async fn get_user_add(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    let mut ctx = Context::new();
    ctx.insert("error", &"");
    render(&state, "user_add.html", &ctx)
}

async fn post_user_edit(
    State(state): State<Arc<AppState>>,
    Form(f): Form<UserEditForm>,
) -> Response {
    if f.new_username.is_empty() {
        return Redirect::to("/elib/manage/users").into_response();
    }
    if f.passwd.is_empty() {
        sqlx::query("UPDATE users SET username = ? WHERE username = ? AND is_system = 0")
            .bind(&f.new_username)
            .bind(&f.old_username)
            .execute(&state.pool)
            .await
            .ok();
    } else if let Ok(hash) = auth::hash_password(&f.passwd) {
        sqlx::query(
            "UPDATE users SET username = ?, password_hash = ? WHERE username = ? AND is_system = 0",
        )
        .bind(&f.new_username)
        .bind(&hash)
        .bind(&f.old_username)
        .execute(&state.pool)
        .await
        .ok();
    }
    Redirect::to("/elib/manage/users").into_response()
}

async fn get_user_edit(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    let username = q.get("u").cloned().unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("old_username", &username);
    ctx.insert("error", &"");
    render(&state, "user_edit.html", &ctx)
}

async fn get_user_del(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    if let Some(u) = q.get("u") {
        sqlx::query("DELETE FROM users WHERE username = ? AND is_system = 0")
            .bind(u)
            .execute(&state.pool)
            .await
            .ok();
    }
    Redirect::to("/elib/manage/users").into_response()
}

// ======== 公告管理：直接读写 placards ========

async fn get_plas(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    let sql = format!("SELECT id, title, CAST(strftime('%s', created_at) AS INTEGER) AS ptime \
                       FROM placards ORDER BY id DESC");
    let items: Vec<(i64, String, i64)> = sqlx::query_as(&sql)
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
    let mut ctx = Context::new();
    ctx.insert("items", &items);
    render(&state, "pla_list.html", &ctx)
}

async fn get_pla_add(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    let mut ctx = Context::new();
    ctx.insert("error", &"");
    render(&state, "pla_add.html", &ctx)
}

async fn post_pla_add(State(state): State<Arc<AppState>>, Form(f): Form<PlaForm>) -> Response {
    sqlx::query("INSERT INTO placards(title, content) VALUES(?, ?)")
        .bind(&f.title)
        .bind(&f.content)
        .execute(&state.pool)
        .await
        .ok();
    Redirect::to("/elib/manage/plas").into_response()
}

async fn get_pla_del(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let Some((_u, admin)) = auth_user(&state, &headers).await else {
        return login_redirect();
    };
    if !admin {
        return Redirect::to("/elib/main").into_response();
    }
    if let Some(id) = q.get("id").and_then(|s| s.parse::<i64>().ok()) {
        sqlx::query("DELETE FROM placards WHERE id = ?")
            .bind(id)
            .execute(&state.pool)
            .await
            .ok();
    }
    Redirect::to("/elib/manage/plas").into_response()
}

async fn get_help(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    render(&state, "help.html", &Context::new())
}
async fn get_about(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    if auth_user(&state, &headers).await.is_none() {
        return login_redirect();
    }
    render(&state, "about.html", &Context::new())
}

async fn get_download(State(state): State<Arc<AppState>>, P(kind): P<String>) -> Response {
    let (title, desc, dl) = match kind.as_str() {
        "adobe" => (
            "Adobe Acrobat Reader",
            "下载 PDF 阅读器",
            "/elib/static/tools/AdbeRdr70_chs.exe",
        ),
        "caj" => (
            "CAJViewer 6.0",
            "下载 CAJ/NH 阅读器",
            "/elib/static/tools/CAJViewer6.0_OCR.msi",
        ),
        "apabi" => (
            "Apabi Reader",
            "下载方正阅读器",
            "/elib/static/tools/ApabiReader.exe",
        ),
        "ssreader" => (
            "超星 SSReader",
            "下载 PDG 阅读器",
            "/elib/static/tools/SSR38T(0707).exe",
        ),
        "ppt" => ("PPTView", "下载 PPT 阅读器", "/elib/static/tools/PPView.exe"),
        "wdl" => (
            "WDL 阅读器",
            "下载 WDL 阅读器",
            "/elib/static/tools/Reader_SC.exe",
        ),
        "doc" => (
            "WordView",
            "下载 DOC 阅读器",
            "/elib/static/tools/Wordview.exe",
        ),
        "flash" => (
            "Flash 播放器",
            "下载 Flash 插件",
            "/elib/static/tools/Flash6AX.exe",
        ),
        "play" => (
            "Media Player Classic",
            "下载音视频播放器",
            "/elib/static/tools/mympc.exe",
        ),
        _ => ("阅读器下载", "", ""),
    };
    let mut ctx = Context::new();
    ctx.insert("title", &title);
    ctx.insert("desc", &desc);
    ctx.insert("dl", &dl);
    render(&state, "download.html", &ctx)
}

/// 老界面整体挂在 /elib 命名空间，与 /api、/opds、/webdav 及根前端互不冲突。
pub fn router(state: Arc<AppState>) -> Router<Arc<AppState>> {
    let root = state.elib_root.as_ref().clone();
    Router::new()
        .route("/", get(index))
        .route("/login", get(get_login))
        .route("/logout", get(get_logout))
        .route("/main", get(get_main))
        .route("/left", get(get_left))
        .route("/read/list", get(get_list))
        .route("/read/read", get(get_read))
        .route("/read/open", get(get_open))
        .route("/read/more", get(get_more))
        .route("/read/search", get(get_search).post(post_search_show))
        .route("/help", get(get_help))
        .route("/about", get(get_about))
        .route("/placard", get(get_placard))
        .route("/dl/:kind", get(get_download))
        .route("/manage/users", get(get_users))
        .route("/manage/user/add", get(get_user_add).post(post_user_add))
        .route("/manage/user/edit", get(get_user_edit).post(post_user_edit))
        .route("/manage/user/del", get(get_user_del))
        .route("/manage/plas", get(get_plas))
        .route("/manage/pla/add", get(get_pla_add).post(post_pla_add))
        .route("/manage/pla/del", get(get_pla_del))
        .nest_service("/elibrary", ServeDir::new(root.join("elibrary")))
        .nest_service(
            "/static/tools",
            ServeDir::new(root.join("download").join("tools")),
        )
        .nest_service("/images", ServeDir::new(root.join("images")))
        .nest_service("/css", ServeDir::new(root.join("css")))
        .nest_service("/js", ServeDir::new(root.join("js")))
}
