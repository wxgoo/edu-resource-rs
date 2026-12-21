//! 分类管理：代码表（含书架分类）的增删改，以及上传文件与 elibrary 分类目录的同步。
//!
//! 所有分类统一存于 code_categories / code_items。书架分类（code='shelf'）的名称
//! 同时作为 elibrary/<分类名>/ 目录名，因此改名/删除时需要同步维护目录与图书元数据。

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use std::path::Path as StdPath;
use std::sync::Arc;

use crate::auth::{has_permission, AppState, CurrentUser};
use crate::elib::{safe_dir_name, safe_file_name};
use crate::models::*;

type AppError = (StatusCode, Json<ApiResponse<()>>);
type AppResult<T> = Result<Json<ApiResponse<T>>, AppError>;

fn err(status: StatusCode, msg: impl Into<String>) -> AppError {
    (status, Json(ApiResponse::fail(msg)))
}

async fn require_edit(state: &AppState, user_id: i64) -> Result<(), AppError> {
    let ok = has_permission(&state.pool, user_id, "resource.edit")
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !ok {
        return Err(err(StatusCode::FORBIDDEN, "没有分类管理权限"));
    }
    Ok(())
}

fn clean(value: &str, label: &str) -> Result<String, AppError> {
    let v = value.trim().to_string();
    if v.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, format!("{}不能为空", label)));
    }
    if v.len() > 64 {
        return Err(err(StatusCode::BAD_REQUEST, format!("{}不能超过 64 字符", label)));
    }
    Ok(v)
}

// ---------- 分类组 ----------

pub async fn list_categories(
    State(state): State<Arc<AppState>>,
    _current: CurrentUser,
) -> AppResult<Vec<CodeCategory>> {
    let rows = sqlx::query_as::<_, CodeCategory>(
        r#"SELECT c.id, c.code, c.name,
                  (SELECT COUNT(*) FROM code_items i WHERE i.category_id = c.id) AS item_count
           FROM code_categories c ORDER BY c.id"#,
    )
    .fetch_all(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(rows)))
}

pub async fn create_category(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Json(payload): Json<CodeCategoryRequest>,
) -> AppResult<i64> {
    require_edit(&state, user.id).await?;
    let code = clean(&payload.code, "分类标识")?;
    let name = clean(&payload.name, "分类名称")?;
    let result = sqlx::query("INSERT INTO code_categories(code, name) VALUES (?, ?)")
        .bind(code)
        .bind(name)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("新增分类失败: {}", e)))?;
    Ok(Json(ApiResponse::success(result.last_insert_rowid())))
}

pub async fn update_category(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<i64>,
    Json(payload): Json<CodeCategoryRequest>,
) -> AppResult<()> {
    require_edit(&state, user.id).await?;
    let name = clean(&payload.name, "分类名称")?;
    let old: Option<(String, String)> = sqlx::query_as("SELECT code, name FROM code_categories WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some((code, old_name)) = old else {
        return Err(err(StatusCode::NOT_FOUND, "分类不存在"));
    };
    sqlx::query("UPDATE code_categories SET name = ? WHERE id = ?")
        .bind(&name)
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if code == "shelf" && old_name != name {
        let _ = sqlx::query("UPDATE resource_book_meta SET shelf = ? WHERE shelf = ?")
            .bind(&name)
            .bind(&old_name)
            .execute(&state.pool)
            .await;
        rename_shelf_dir(&state, &old_name, &name).await;
    }
    Ok(Json(ApiResponse::success(())))
}

pub async fn delete_category(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<i64>,
) -> AppResult<()> {
    require_edit(&state, user.id).await?;
    let code: Option<String> = sqlx::query_scalar("SELECT code FROM code_categories WHERE id = ?")
        .bind(id)
        .fetch_optional(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some(code) = code else {
        return Err(err(StatusCode::NOT_FOUND, "分类不存在"));
    };
    if code == "shelf" {
        ensure_fallback_shelf(&state).await;
        let shelves: Vec<(String,)> = sqlx::query_as(
            "SELECT DISTINCT ci.name FROM code_items ci \
             JOIN code_categories cc ON cc.id = ci.category_id WHERE cc.code = 'shelf' AND ci.name <> '未分类'",
        )
        .fetch_all(&state.pool)
        .await
        .unwrap_or_default();
        for (shelf,) in shelves {
            let _ = sqlx::query("UPDATE resource_book_meta SET shelf = '未分类' WHERE shelf = ?")
                .bind(&shelf)
                .execute(&state.pool)
                .await;
            move_shelf_files(&state, &shelf, "未分类").await;
        }
    }
    sqlx::query("DELETE FROM code_categories WHERE id = ?")
        .bind(id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(())))
}

// ---------- 分类项 ----------

pub async fn create_code_item(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(id): Path<i64>,
    Json(payload): Json<CodeItemRequest>,
) -> AppResult<i64> {
    require_edit(&state, user.id).await?;
    let code = clean(&payload.code, "分类项标识")?;
    let name = clean(&payload.name, "分类项名称")?;
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM code_categories WHERE id = ?)")
        .bind(id)
        .fetch_one(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if !exists {
        return Err(err(StatusCode::NOT_FOUND, "分类不存在"));
    }
    let sort = match payload.sort_order {
        Some(v) => v,
        None => sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(sort_order), 0) + 1 FROM code_items WHERE category_id = ?")
            .bind(id)
            .fetch_one(&state.pool)
            .await
            .unwrap_or(1),
    };
    let result = sqlx::query("INSERT INTO code_items(category_id, code, name, sort_order) VALUES (?, ?, ?, ?)")
        .bind(id)
        .bind(code)
        .bind(&name)
        .bind(sort)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("新增分类项失败: {}", e)))?;
    if let Ok((category_code,)) = sqlx::query_as::<_, (String,)>("SELECT code FROM code_categories WHERE id = ?")
        .bind(id)
        .fetch_one(&state.pool)
        .await
    {
        if category_code == "shelf" {
            let dir = state.elib_root.join("elibrary").join(safe_dir_name(&name));
            let _ = tokio::fs::create_dir_all(&dir).await;
        }
    }
    Ok(Json(ApiResponse::success(result.last_insert_rowid())))
}

pub async fn update_code_item(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(item_id): Path<i64>,
    Json(payload): Json<CodeItemRequest>,
) -> AppResult<()> {
    require_edit(&state, user.id).await?;
    let code = clean(&payload.code, "分类项标识")?;
    let name = clean(&payload.name, "分类项名称")?;
    let old: Option<(i64, String, String)> = sqlx::query_as(
        "SELECT i.category_id, i.name, c.code FROM code_items i JOIN code_categories c ON c.id = i.category_id WHERE i.id = ?",
    )
    .bind(item_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some((category_id, old_name, category_code)) = old else {
        return Err(err(StatusCode::NOT_FOUND, "分类项不存在"));
    };
    let sort = payload.sort_order.unwrap_or(0);
    sqlx::query("UPDATE code_items SET code = ?, name = ?, sort_order = ? WHERE id = ?")
        .bind(code)
        .bind(&name)
        .bind(sort)
        .bind(item_id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::BAD_REQUEST, format!("修改分类项失败: {}", e)))?;
    if category_code == "shelf" && old_name != name {
        let _ = sqlx::query("UPDATE resource_book_meta SET shelf = ? WHERE shelf = ?")
            .bind(&name)
            .bind(&old_name)
            .execute(&state.pool)
            .await;
        rename_shelf_dir(&state, &old_name, &name).await;
    }
    let _ = category_id;
    Ok(Json(ApiResponse::success(())))
}

pub async fn delete_code_item(
    State(state): State<Arc<AppState>>,
    CurrentUser(user): CurrentUser,
    Path(item_id): Path<i64>,
) -> AppResult<()> {
    require_edit(&state, user.id).await?;
    let old: Option<(String, String)> = sqlx::query_as(
        "SELECT i.name, c.code FROM code_items i JOIN code_categories c ON c.id = i.category_id WHERE i.id = ?",
    )
    .bind(item_id)
    .fetch_optional(&state.pool)
    .await
    .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let Some((name, category_code)) = old else {
        return Err(err(StatusCode::NOT_FOUND, "分类项不存在"));
    };
    if category_code == "shelf" {
        ensure_fallback_shelf(&state).await;
        if name != "未分类" {
            let _ = sqlx::query("UPDATE resource_book_meta SET shelf = '未分类' WHERE shelf = ?")
                .bind(&name)
                .execute(&state.pool)
                .await;
            move_shelf_files(&state, &name, "未分类").await;
        }
    }
    sqlx::query("DELETE FROM code_items WHERE id = ?")
        .bind(item_id)
        .execute(&state.pool)
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(ApiResponse::success(())))
}

// ---------- 书架目录同步 ----------

async fn ensure_fallback_shelf(state: &AppState) {
    let _ = sqlx::query(
        "INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order) \
         SELECT id, '未分类', '未分类', 9999 FROM code_categories WHERE code = 'shelf'",
    )
    .execute(&state.pool)
    .await;
    let dir = state.elib_root.join("elibrary").join(safe_dir_name("未分类"));
    let _ = tokio::fs::create_dir_all(&dir).await;
}

async fn rename_shelf_dir(state: &AppState, old: &str, new: &str) {
    let root = state.elib_root.join("elibrary");
    let from = root.join(safe_dir_name(old));
    let to = root.join(safe_dir_name(new));
    if from == to || !from.is_dir() {
        return;
    }
    if let Err(e) = tokio::fs::rename(&from, &to).await {
        tracing::warn!("重命名书架目录失败 {:?} -> {:?}: {}", from, to, e);
    }
}

/// 把某个书架目录下所有文件移动到另一书架目录（目标同名文件保留，不覆盖）。
async fn move_shelf_files(state: &AppState, from: &str, to: &str) {
    let root = state.elib_root.join("elibrary");
    let from_dir = if from.is_empty() { root.clone() } else { root.join(safe_dir_name(from)) };
    let to_dir = root.join(safe_dir_name(to));
    if !from_dir.is_dir() {
        return;
    }
    if let Err(e) = tokio::fs::create_dir_all(&to_dir).await {
        tracing::warn!("创建书架目录失败 {:?}: {}", to_dir, e);
        return;
    }
    let mut entries = match tokio::fs::read_dir(&from_dir).await {
        Ok(v) => v,
        Err(e) => {
            tracing::warn!("读取书架目录失败 {:?}: {}", from_dir, e);
            return;
        }
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let dest = to_dir.join(entry.file_name());
        if dest.exists() {
            continue;
        }
        if let Err(e) = tokio::fs::rename(&path, &dest).await {
            tracing::warn!("移动书架文件失败 {:?} -> {:?}: {}", path, dest, e);
        }
    }
}

/// 上传完成后把隔离存储中的文件同步一份到 elibrary/<书架分类>/，
/// 返回写入 elib_file 的文件名；同步失败返回空串（不影响上传主流程）。
pub async fn sync_upload_to_shelf(
    state: &AppState,
    shelf: &str,
    stored_name: &str,
    original_name: &str,
) -> String {
    if shelf.trim().is_empty() {
        return String::new();
    }
    let dir = state.elib_root.join("elibrary").join(safe_dir_name(shelf));
    if let Err(e) = tokio::fs::create_dir_all(&dir).await {
        tracing::warn!("创建书架目录失败 {:?}: {}", dir, e);
        return String::new();
    }
    let wanted = safe_file_name(original_name);
    let mut dest = dir.join(&wanted);
    let mut final_name = wanted.clone();
    if dest.exists() {
        let stem = StdPath::new(&wanted)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "未命名文件".to_string());
        let ext = StdPath::new(&wanted)
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        final_name = format!("{}_{}{}", stem, stamp, ext);
        dest = dir.join(&final_name);
    }
    let src = state.upload_config.dir.join(stored_name);
    let linked = tokio::fs::hard_link(&src, &dest).await.is_ok();
    if !linked && tokio::fs::copy(&src, &dest).await.is_err() {
        tracing::warn!("同步图书到书架失败: {:?} -> {:?}", src, dest);
        return String::new();
    }
    final_name
}

/// 删除资源或切换书架时，移除 elibrary 中的对应副本。
pub async fn remove_shelf_file(state: &AppState, shelf: &str, elib_file: &str) {
    if shelf.trim().is_empty() || elib_file.trim().is_empty() {
        return;
    }
    let path = state
        .elib_root
        .join("elibrary")
        .join(safe_dir_name(shelf))
        .join(safe_file_name(elib_file));
    let _ = tokio::fs::remove_file(&path).await;
}

/// 切换书架分类时移动 elibrary 中的副本。
pub async fn move_shelf_file(state: &AppState, old_shelf: &str, new_shelf: &str, elib_file: &str) {
    if elib_file.trim().is_empty() || old_shelf == new_shelf {
        return;
    }
    if new_shelf.trim().is_empty() {
        remove_shelf_file(state, old_shelf, elib_file).await;
        return;
    }
    let from = state
        .elib_root
        .join("elibrary")
        .join(safe_dir_name(old_shelf))
        .join(safe_file_name(elib_file));
    if !from.is_file() {
        return;
    }
    let to_dir = state.elib_root.join("elibrary").join(safe_dir_name(new_shelf));
    let _ = tokio::fs::create_dir_all(&to_dir).await;
    let to = to_dir.join(safe_file_name(elib_file));
    if let Err(e) = tokio::fs::rename(&from, &to).await {
        tracing::warn!("移动图书副本失败 {:?} -> {:?}: {}", from, to, e);
    }
}
