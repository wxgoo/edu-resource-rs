mod auth;
mod db;
mod elib;
mod handlers;
mod media;
mod models;
mod protocols;
mod tls;
mod upload;

use axum::routing::{any, get, post};
use axum::Router;
use cookie::Key;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::ServeDir;
use tracing::info;

use auth::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "edu_resource_rs=info".into()),
        )
        .init();

    let tls_config = tls::TlsConfig::from_env()?;

    let db_path = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "data/edu.db".to_string());
    let pool = db::init_pool(&db_path).await?;

    // 生产环境请通过 SESSION_KEY 环境变量注入固定的 64 字节 hex 密钥，
    // 否则每次重启会话都会失效。
    let signing_key = match std::env::var("SESSION_KEY") {
        Ok(hex) => {
            let bytes = hex::decode(&hex)?;
            Key::from(&bytes)
        }
        Err(_) => {
            info!("未设置 SESSION_KEY，使用随机密钥（重启后需重新登录）");
            Key::generate()
        }
    };

    let upload_config = Arc::new(upload::UploadConfig::from_env());
    let scanner = upload::scanner_from_env();
    let media_config = Arc::new(media::MediaConfig::from_env());
    info!("上传目录: {:?}，扫描器: {}", upload_config.dir, scanner.name());
    info!("只读媒体目录: {:?}", media_config.root);

    let elib_root = Arc::new(PathBuf::from(
        std::env::var("ELIB_ROOT").unwrap_or_else(|_| "elib".to_string()),
    ));
    info!("电子阅览室根目录: {:?}", elib_root);
    elib::ensure_shelf_dirs(&pool, &elib_root).await;

    let state = Arc::new(AppState {
        pool,
        signing_key: Arc::new(signing_key),
        upload_config,
        scanner,
        media_config,
        tera: elib::init_tera(elib_root.as_path()),
        elib_root,
    });
    elib::spawn_template_reloader(state.clone());

    let api = Router::new()
        .route("/health", get(handlers::health_check))
        // 认证
        .route("/auth/login", post(handlers::login))
        .route("/auth/logout", post(handlers::logout))
        .route("/auth/me", get(handlers::me))
        .route("/auth/change-password", post(handlers::change_password))
        // 资源
        .route("/resources", get(handlers::list_resources).post(handlers::create_resource))
        // 文件上传
        .route("/upload", post(handlers::upload_file))
        .route(
            "/resources/:id",
            get(handlers::get_resource)
                .put(handlers::update_resource)
                .delete(handlers::delete_resource),
        )
        .route("/resources/:id/download", get(handlers::download_resource))
        // 用户
        .route("/users", get(handlers::list_users).post(handlers::create_user))
        // 只读媒体浏览器
        .route("/media", get(media::list_media))
        .route("/media/search", get(media::search_media))
        .route("/media/file", get(media::stream_media))
        // 公告（与 elib-rs 共享）
        .route("/placards", get(handlers::list_placards))
        // 代码表
        .route("/codes/:category", get(handlers::list_code_items));

    // OPDS / WebDAV：独立命名空间，必须放在 ServeDir 回退之前。
    let opds = Router::new()
        .route("/", get(protocols::opds_catalog))
        .route("/search", get(protocols::opds_search))
        .route("/file/*path", get(protocols::opds_file))
        .route("/*path", get(protocols::opds_catalog));
    let webdav = Router::new()
        .route("/webdav", any(protocols::webdav_dispatch))
        .route("/webdav/", any(protocols::webdav_dispatch))
        .route("/webdav/*path", any(protocols::webdav_dispatch));

    // 全局请求体限制：文件最大 UPLOAD_MAX_BYTES + 1MB 表单开销。
    // upload 模块内部还会按 max_bytes 二次校验真实文件大小。
    let body_limit = state.upload_config.max_bytes + 1024 * 1024;
    let app = Router::new()
        .nest("/api", api)
        .nest("/opds", opds)
        .route("/opds/", get(protocols::opds_catalog))
        .merge(webdav)
        .route("/elib/", get(elib::index))
        .nest("/elib", elib::router(state.clone()))
        .fallback_service(ServeDir::new("static"))
        .layer(axum::middleware::from_fn_with_state(state.clone(), elib::protect_static))
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .with_state(state);

    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(3100);
    let addr = format!("0.0.0.0:{}", port);
    if let Some(config) = tls_config {
        tls::serve(app, addr.parse()?, &config).await?;
    } else {
        let listener = tokio::net::TcpListener::bind(&addr).await?;
        info!("服务已启动: http://{}（未启用 HTTPS）", addr);
        axum::serve(listener, app).await?;
    }

    Ok(())
}
