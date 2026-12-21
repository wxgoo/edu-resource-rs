use argon2::password_hash::{
    rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString,
};
use argon2::Argon2;
use axum::extract::FromRequestParts;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use cookie::time::Duration;
use cookie::{Cookie, CookieJar, Key};
use sqlx::Row;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use tera::Tera;

use crate::db::DbPool;
use crate::media::MediaConfig;
use crate::models::User;
use crate::upload::{UploadConfig, VirusScanner};

pub const SESSION_COOKIE: &str = "edu_session";

#[derive(Clone)]
pub struct AppState {
    pub pool: DbPool,
    pub signing_key: Arc<Key>,
    pub upload_config: Arc<UploadConfig>,
    pub scanner: Arc<dyn VirusScanner>,
    pub media_config: Arc<MediaConfig>,
    // 电子阅览室老界面（已完全并入本进程）。模板运行时加载，支持不重编译热更新。
    pub tera: Arc<RwLock<Tera>>,
    pub elib_root: Arc<PathBuf>,
}

// ---------- 密码哈希 ----------

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("密码哈希失败: {}", e))?;
    Ok(hash.to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

// ---------- 会话 Cookie ----------

pub fn make_session_cookie(user_id: i64, key: &Key) -> String {
    let mut jar = CookieJar::new();
    let mut cookie = Cookie::new(SESSION_COOKIE, user_id.to_string());
    cookie.set_path("/");
    cookie.set_http_only(true);
    cookie.set_same_site(cookie::SameSite::Lax);
    cookie.set_max_age(Duration::hours(24));
    jar.signed_mut(key).add(cookie);
    jar.get(SESSION_COOKIE).unwrap().to_string()
}

pub fn make_logout_cookie() -> String {
    let mut cookie = Cookie::new(SESSION_COOKIE, "");
    cookie.set_path("/");
    cookie.set_max_age(Duration::seconds(0));
    cookie.to_string()
}

pub fn user_id_from_headers(headers: &HeaderMap, key: &Key) -> Option<i64> {
    let cookie_header = headers.get(COOKIE)?.to_str().ok()?;
    let mut jar = CookieJar::new();
    for part in cookie_header.split(';') {
        let part = part.trim();
        if let Some((name, value)) = part.split_once('=') {
            jar.add_original(Cookie::new(name.to_string(), value.to_string()));
        }
    }
    let verified = jar.signed(key).get(SESSION_COOKIE)?;
    verified.value().parse::<i64>().ok()
}

pub fn with_session_cookie(headers: HeaderMap, cookie_value: String) -> HeaderMap {
    let mut headers = headers;
    if let Ok(v) = HeaderValue::from_str(&cookie_value) {
        headers.insert(SET_COOKIE, v);
    }
    headers
}

// ---------- 当前用户提取器 ----------

#[derive(Debug, Clone)]
pub struct CurrentUser(pub User);

#[axum::async_trait]
impl FromRequestParts<Arc<AppState>> for CurrentUser {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let uid = user_id_from_headers(&parts.headers, &state.signing_key)
            .ok_or(StatusCode::UNAUTHORIZED)?;

        let user = sqlx::query_as::<_, User>(
            "SELECT * FROM users WHERE id = ? AND account_valid = 1",
        )
        .bind(uid)
        .fetch_optional(&state.pool)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::UNAUTHORIZED)?;

        Ok(CurrentUser(user))
    }
}

// ---------- 权限检查 ----------

pub async fn has_permission(
    pool: &DbPool,
    user_id: i64,
    permission_code: &str,
) -> anyhow::Result<bool> {
    let row = sqlx::query(
        r#"
        SELECT COUNT(*) AS cnt
        FROM user_groups ug
        JOIN role_permissions rp ON rp.group_id = ug.group_id
        JOIN permissions p ON p.id = rp.permission_id
        WHERE ug.user_id = ? AND p.code = ?
        "#,
    )
    .bind(user_id)
    .bind(permission_code)
    .fetch_one(pool)
    .await?;

    let cnt: i64 = row.get("cnt");
    Ok(cnt > 0)
}
