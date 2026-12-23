mod auth;
mod category_admin;
mod db;
mod elib;
mod handlers;
mod lan;
mod media;
mod models;
mod protocols;
mod tls;
mod upload;

use axum::routing::{any, get, post};
use axum::Router;
use cookie::Key;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::ServeDir;
use tracing::info;

use auth::AppState;

#[cfg(windows)]
mod winsvc {
    use std::ffi::OsString;
    use std::time::Duration;
    use windows_service::{
        define_windows_service,
        service::{
            ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl,
            ServiceExitCode, ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
        },
        service_control_handler::{self, ServiceControlHandlerResult},
        service_dispatcher,
        service_manager::{ServiceManager, ServiceManagerAccess},
    };

    const SERVICE_NAME: &str = "EduResourceRs";
    const SERVICE_TYPE: ServiceType = ServiceType::OWN_PROCESS;

    define_windows_service!(ffi_service_main, service_main);

    pub fn run_dispatcher() -> windows_service::Result<()> {
        service_dispatcher::start(SERVICE_NAME, ffi_service_main)
    }

    pub fn install() -> anyhow::Result<()> {
        let manager = ServiceManager::local_computer(
            None::<&str>,
            ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
        )?;
        let info = ServiceInfo {
            name: OsString::from(SERVICE_NAME),
            display_name: OsString::from("教学资源库与管理系统"),
            service_type: SERVICE_TYPE,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: std::env::current_exe()?,
            launch_arguments: vec![OsString::from("--service")],
            dependencies: vec![],
            account_name: None,
            account_password: None,
        };
        let service = manager.create_service(&info, ServiceAccess::CHANGE_CONFIG)?;
        service.set_description("教学资源库与管理系统 Rust 版（内置 HTTPS）")?;
        Ok(())
    }

    pub fn uninstall() -> anyhow::Result<()> {
        let manager = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT)?;
        let service = manager.open_service(SERVICE_NAME, ServiceAccess::DELETE)?;
        service.delete()?;
        Ok(())
    }

    fn service_main(_arguments: Vec<OsString>) {
        if let Err(e) = run_service() {
            tracing::error!("Windows 服务运行失败: {}", e);
        }
    }

    fn service_status(state: ServiceState, accepts: ServiceControlAccept) -> ServiceStatus {
        ServiceStatus {
            service_type: SERVICE_TYPE,
            current_state: state,
            controls_accepted: accepts,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        }
    }

    fn run_service() -> anyhow::Result<()> {
        let (std_tx, std_rx) = std::sync::mpsc::channel::<()>();
        let handler = move |event| match event {
            ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
                let _ = std_tx.send(());
                ServiceControlHandlerResult::NoError
            }
            ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
            _ => ServiceControlHandlerResult::NotImplemented,
        };
        let status_handle = service_control_handler::register(SERVICE_NAME, handler)?;
        status_handle.set_service_status(service_status(
            ServiceState::Running,
            ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
        ))?;

        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        runtime.spawn_blocking(move || {
            let _ = std_rx.recv();
            let _ = tx.send(());
        });

        let result = runtime.block_on(crate::serve_app(async move {
            let _ = rx.await;
        }));

        let _ = status_handle.set_service_status(service_status(
            ServiceState::Stopped,
            ServiceControlAccept::empty(),
        ));
        result
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[cfg(windows)]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.iter().any(|a| a == "--service") {
            return winsvc::run_dispatcher().map_err(|e| anyhow::anyhow!(e.to_string()));
        }
        if args.iter().any(|a| a == "--install-service") {
            winsvc::install()?;
            return Ok(());
        }
        if args.iter().any(|a| a == "--uninstall-service") {
            winsvc::uninstall()?;
            return Ok(());
        }
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        let _ = tx.send(());
    });
    serve_app(async move { let _ = rx.await; }).await
}

async fn serve_app(shutdown: impl Future<Output = ()> + Send + 'static) -> anyhow::Result<()> {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "edu_resource_rs=info".into()),
        )
        .try_init();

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
    let static_dir = std::env::var("STATIC_DIR").unwrap_or_else(|_| "static".to_string());
    info!("电子阅览室根目录: {:?}，静态目录: {}", elib_root, static_dir);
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
        // 局域网手机扫码
        .route("/lan-info", get(lan::lan_info))
        .route("/lan-qr", get(lan::lan_qr))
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
        .route("/codes/:category", get(handlers::list_code_items))
        // 分类管理（含书架分类）
        .route(
            "/categories",
            get(category_admin::list_categories).post(category_admin::create_category),
        )
        .route(
            "/categories/:id",
            axum::routing::put(category_admin::update_category)
                .delete(category_admin::delete_category),
        )
        .route("/categories/:id/items", post(category_admin::create_code_item))
        .route(
            "/categories/items/:item_id",
            axum::routing::put(category_admin::update_code_item)
                .delete(category_admin::delete_code_item),
        );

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
        // 站点根路径即首开主页：已登录直达阅览室，未登录进阅览室登录页。
        .route("/", get(elib::root_entry))
        .route("/elib/", get(elib::index))
        .nest("/elib", elib::router(state.clone()))
        // 统一前端（资源管理系统）移到 /manage，仍复用同一份静态页与 API。
        .nest_service("/manage", ServeDir::new(&static_dir))
        .fallback_service(ServeDir::new(&static_dir))
        .layer(axum::middleware::from_fn_with_state(state.clone(), elib::protect_static))
        .layer(axum::extract::DefaultBodyLimit::max(body_limit))
        .with_state(state);

    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse::<u16>().ok())
        .unwrap_or(3100);
    let addr = format!("0.0.0.0:{}", port);
    if let Some(config) = tls_config {
        tls::serve(app, addr.parse()?, &config, shutdown).await?;
    } else {
        let listener = tokio::net::TcpListener::bind(&addr).await?;
        info!("服务已启动: http://{}（未启用 HTTPS）", addr);
        axum::serve(listener, app)
            .with_graceful_shutdown(shutdown)
            .await?;
    }

    Ok(())
}
