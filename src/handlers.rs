use axum::extract::{Multipart, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use std::sync::Arc;

use crate::auth::{
    hash_password, has_permission, make_logout_cookie, make_session_cookie, verify_password,
    with_session_cookie, AppState, CurrentUser,
};
use crate::models::*;
use crate::upload::{download_headers, UploadConfig, Validated};

type AppResult<T> = Result<Json<ApiResponse<T>>, (StatusCode, Json<ApiResponse<()>>)>;

fn err(status: StatusCode, msg: impl Into<String>) -> (StatusCode, Json<ApiResponse<()>>) {
    (status, Json(ApiResponse::fail(msg)))
}

// ============ 健康检查 ============

pub async fn health_check() -> &'static str {
    "ok"
}

// ============ 认证 ============

pub async fn login(
    State(state): State<Arc<AppState>>,
    Json(payload): Json<LoginRequest>,
) -> Result<(HeaderMap, Json<ApiResponse<serde_json::Value>>), (StatusCode, Json<ApiResponse<()>>)> {
    let user: Option<User> = sqlx::query_as("SELECT * FROM users WHERE username = ?")
        .bind(&payload.username)
        .fetch_optional(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let user = user.ok_or_else(|| err(StatusCode::UNAUTHORIZED, "用户名或密码错误"))?;

    if !user.account_valid {
        return Err(err(StatusCode::FORBIDDEN, "账号已被禁用"));
    }

    if !verify_password(&payload.password, &user.password_hash) {
        return Err(err(StatusCode::UNAUTHORIZED, "用户名或密码错误"));
    }

    sqlx::query("UPDATE users SET last_login_at = datetime('now') WHERE id = ?")
        .bind(user.id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let cookie = make_session_cookie(user.id, &state.signing_key);
    let headers = with_session_cookie(HeaderMap::new(), cookie);
    let data = serde_json::json!({
        "id": user.id,
        "username": user.username,
        "truename": user.truename,
        "must_change_password": user.must_change_pwd,
    });
    Ok((headers, Json(ApiResponse::success(data))))
}

pub async fn logout() -> HeaderMap {
    with_session_cookie(HeaderMap::new(), make_logout_cookie())
}

pub async fn me(CurrentUser(user): CurrentUser) -> Json<ApiResponse<User>> {
    Json(ApiResponse::success(user))
}

pub async fn change_password(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Json(payload): Json<ChangePasswordRequest>,
) -> AppResult<()> {
    if !verify_password(&payload.old_password, &user.password_hash) {
        return Err(err(StatusCode::BAD_REQUEST, "原密码不正确"));
    }
    if payload.new_password.len() < 8 {
        return Err(err(StatusCode::BAD_REQUEST, "新密码至少 8 位"));
    }
    let new_hash = hash_password(&payload.new_password)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    sqlx::query("UPDATE users SET password_hash = ?, must_change_pwd = 0 WHERE id = ?")
        .bind(new_hash)
        .bind(user.id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(())))
}

// ============ 文件上传 ============

/// 上传文件并创建资源记录。
///
/// 表单字段：
/// - `file`：文件（必需）
/// - `name` / `sn` / `res_type` / `subject` / `grade` / `description`：资源元数据（可选）
///
/// 安全流程见 upload 模块：危险扩展名 → 白名单 → 魔数 → 文本扫描 → UUID 重命名 → 隔离存储 → 病毒扫描。
pub async fn upload_file(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    mut multipart: Multipart,
) -> AppResult<serde_json::Value> {
    if !has_permission(&state.pool, user.id, "resource.upload")
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        return Err(err(StatusCode::FORBIDDEN, "没有上传权限"));
    }

    // 解析 multipart 字段。文件先读入内存（由 DefaultBodyLimit 限制总大小），
    // 校验通过后再由 upload 模块落盘。
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut original_name = String::new();
    let mut claimed_mime = String::new();
    let mut fields: std::collections::HashMap<String, String> = std::collections::HashMap::new();

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("解析上传数据失败: {}", e)))?
    {
        let name = field.name().unwrap_or("").to_string();
        if name == "file" {
            original_name = field.file_name().unwrap_or("").to_string();
            claimed_mime = field.content_type().unwrap_or("application/octet-stream").to_string();
            let bytes = field
                .bytes()
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, format!("读取文件失败: {}", e)))?;
            file_bytes = Some(bytes.to_vec());
        } else {
            let value = field
                .text()
                .await
                .map_err(|e| err(StatusCode::BAD_REQUEST, format!("读取字段失败: {}", e)))?;
            fields.insert(name, value.to_string());
        }
    }

    let bytes = file_bytes.ok_or_else(|| err(StatusCode::BAD_REQUEST, "缺少文件字段"))?;
    if original_name.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "文件名不能为空"));
    }

    let validated = Validated::check(&original_name, &claimed_mime, &bytes)
        .map_err(|e| err(e.status, e.message))?;

    let stored = state
        .upload_config
        .store(state.scanner.as_ref(), &validated, &bytes)
        .await
        .map_err(|e| err(e.status, e.message))?;

    // 元数据：名称默认用原始文件名，编号缺省用 UUID 前 8 位。
    let name = fields
        .get("name")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| stored.original_name.clone());
    let sn = fields
        .get("sn")
        .filter(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| stored.stored_name[..8].to_string());
    let owner_name = stored.original_name.clone();
    let file_path = stored.stored_name.clone();
    let file_size = stored.size;

    let result = sqlx::query(
        r#"
        INSERT INTO resources
          (sn, name, res_type, file_path, file_size, subject, grade, description, owner_id)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(sn)
    .bind(name)
    .bind(fields.get("res_type").cloned().unwrap_or_default())
    .bind(file_path)
    .bind(file_size)
    .bind(fields.get("subject").cloned().unwrap_or_default())
    .bind(fields.get("grade").cloned().unwrap_or_default())
    .bind(fields.get("description").cloned().unwrap_or_default())
    .bind(user.id)
    .execute(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let id = result.last_insert_rowid();
    let data = serde_json::json!({
        "id": id,
        "stored_name": stored.stored_name,
        "original_name": owner_name,
        "size": file_size,
        "scanner": state.scanner.name(),
    });
    Ok(Json(ApiResponse::success(data)))
}

// ============ 资源 ============

pub async fn list_resources(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
    Query(q): Query<ResourceQuery>,
) -> AppResult<Vec<Resource>> {
    let page = q.page.unwrap_or(1).max(1);
    let per_page = q.per_page.unwrap_or(20).clamp(1, 100);
    let offset = (page - 1) * per_page;

    // 动态构建查询（sqlx 不支持运行时拼接绑定，用 query_as + bind）
    let keyword = q.q.unwrap_or_default();
    let res_type = q.res_type.unwrap_or_default();
    let subject = q.subject.unwrap_or_default();
    let grade = q.grade.unwrap_or_default();

    let rows = sqlx::query_as::<_, Resource>(
        r#"
        SELECT * FROM resources
        WHERE is_deleted = 0
          AND (? = '' OR name LIKE '%' || ? || '%' OR keyword LIKE '%' || ? || '%')
          AND (? = '' OR res_type = ?)
          AND (? = '' OR subject = ?)
          AND (? = '' OR grade = ?)
        ORDER BY updated_at DESC
        LIMIT ? OFFSET ?
        "#,
    )
    .bind(&keyword)
    .bind(&keyword)
    .bind(&keyword)
    .bind(&res_type)
    .bind(&res_type)
    .bind(&subject)
    .bind(&subject)
    .bind(&grade)
    .bind(&grade)
    .bind(per_page)
    .bind(offset)
    .fetch_all(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(rows)))
}

pub async fn get_resource(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
    Path(id): Path<i64>,
) -> AppResult<Resource> {
    let row = sqlx::query_as::<_, Resource>("SELECT * FROM resources WHERE id = ? AND is_deleted = 0")
        .bind(id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or_else(|| err(StatusCode::NOT_FOUND, "资源不存在"))?;

    Ok(Json(ApiResponse::success(row)))
}

pub async fn create_resource(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Json(payload): Json<CreateResourceRequest>,
) -> AppResult<i64> {
    if !has_permission(&state.pool, user.id, "resource.upload")
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        return Err(err(StatusCode::FORBIDDEN, "没有上传权限"));
    }

    if payload.name.trim().is_empty() || payload.sn.trim().is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "名称和编号不能为空"));
    }

    let result = sqlx::query(
        r#"
        INSERT INTO resources
          (sn, name, res_type, file_path, file_size, subject, grade, edutype,
           knowledge_tag, keyword, author, description, owner_id)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        "#,
    )
    .bind(payload.sn)
    .bind(payload.name)
    .bind(payload.res_type)
    .bind(payload.file_path.unwrap_or_default())
    .bind(payload.file_size.unwrap_or(0))
    .bind(payload.subject.unwrap_or_default())
    .bind(payload.grade.unwrap_or_default())
    .bind(payload.edutype.unwrap_or_default())
    .bind(payload.knowledge_tag.unwrap_or_default())
    .bind(payload.keyword.unwrap_or_default())
    .bind(payload.author.unwrap_or_default())
    .bind(payload.description.unwrap_or_default())
    .bind(user.id)
    .execute(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(result.last_insert_rowid())))
}

pub async fn update_resource(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<i64>,
    Json(payload): Json<UpdateResourceRequest>,
) -> AppResult<()> {
    if !has_permission(&state.pool, user.id, "resource.edit")
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        return Err(err(StatusCode::FORBIDDEN, "没有编辑权限"));
    }

    sqlx::query(
        r#"
        UPDATE resources SET
          name        = COALESCE(?, name),
          res_type    = COALESCE(?, res_type),
          subject     = COALESCE(?, subject),
          grade       = COALESCE(?, grade),
          description = COALESCE(?, description),
          is_checked  = COALESCE(?, is_checked),
          updated_at  = datetime('now')
        WHERE id = ? AND is_deleted = 0
        "#,
    )
    .bind(payload.name)
    .bind(payload.res_type)
    .bind(payload.subject)
    .bind(payload.grade)
    .bind(payload.description)
    .bind(payload.is_checked)
    .bind(id)
    .execute(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(())))
}

pub async fn delete_resource(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<i64>,
) -> AppResult<()> {
    if !has_permission(&state.pool, user.id, "resource.delete")
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    {
        return Err(err(StatusCode::FORBIDDEN, "没有删除权限"));
    }

    sqlx::query("UPDATE resources SET is_deleted = 1, updated_at = datetime('now') WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(())))
}

pub async fn download_resource(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
    Path(id): Path<i64>,
) -> Result<(HeaderMap, axum::body::Body), (StatusCode, Json<ApiResponse<()>>)> {
    let row: (String, String) = sqlx::query_as(
        "SELECT file_path, name FROM resources WHERE id = ? AND is_deleted = 0",
    )
    .bind(id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .ok_or_else(|| err(StatusCode::NOT_FOUND, "资源不存在"))?;

    let (stored_name, display_name) = row;

    // 关键：file_path 必须是通过上传模块生成的 UUID 名，杜绝路径穿越
    // （例如数据库被篡改写入 ../../etc/passwd）。
    if !UploadConfig::is_safe_stored_name(&stored_name) {
        return Err(err(StatusCode::BAD_REQUEST, "文件路径无效"));
    }

    let path = state.upload_config.dir.join(&stored_name);
    let bytes = tokio::fs::read(&path)
        .await
        .map_err(|_| err(StatusCode::NOT_FOUND, "文件不存在"))?;

    sqlx::query("UPDATE resources SET download_count = download_count + 1 WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok((
        download_headers(&display_name),
        axum::body::Body::from(bytes),
    ))
}

// ============ 用户管理 ============

pub async fn list_users(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
) -> AppResult<Vec<User>> {
    let rows = sqlx::query_as::<_, User>("SELECT * FROM users ORDER BY id")
        .fetch_all(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(rows)))
}

pub async fn create_user(
    State(state): State<Arc<AppState>>,
    CurrentUser(_admin): CurrentUser,
    Json(payload): Json<CreateUserRequest>,
) -> AppResult<i64> {
    let hash = hash_password(&payload.password)
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let result = sqlx::query(
        "INSERT INTO users (username, truename, password_hash, description) VALUES (?, ?, ?, ?)",
    )
    .bind(payload.username)
    .bind(payload.truename)
    .bind(hash)
    .bind(payload.description.unwrap_or_default())
    .execute(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    Ok(Json(ApiResponse::success(result.last_insert_rowid())))
}

// ============ 公告（与 elib-rs 共享 placards 表） ============

pub async fn list_placards(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
) -> AppResult<Vec<Placard>> {
    let rows = sqlx::query_as::<_, Placard>(
        "SELECT id, title, content, created_at FROM placards ORDER BY id DESC LIMIT 50",
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(rows)))
}

// ============ 代码表 ============

pub async fn list_code_items(
    State(state): State<Arc<AppState>>,
    Path(category): Path<String>,
    _current: CurrentUser,
) -> AppResult<Vec<CodeItem>> {
    let rows = sqlx::query_as::<_, CodeItem>(
        r#"
        SELECT ci.* FROM code_items ci
        JOIN code_categories cc ON cc.id = ci.category_id
        WHERE cc.code = ? ORDER BY ci.sort_order
        "#,
    )
    .bind(category)
    .fetch_all(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(rows)))
}
