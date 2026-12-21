use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct User {
    pub id: i64,
    pub username: String,
    pub truename: String,
    #[serde(skip_serializing)]
    pub password_hash: String,
    pub account_valid: bool,
    pub is_system: bool,
    pub domain_id: i64,
    pub description: String,
    pub must_change_pwd: bool,
    pub created_at: NaiveDateTime,
    pub last_login_at: Option<NaiveDateTime>,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Group {
    pub id: i64,
    pub groupname: String,
    pub domain_id: i64,
    pub is_system: bool,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Resource {
    pub id: i64,
    pub sn: String,
    pub name: String,
    pub res_type: String,
    pub file_path: String,
    pub file_size: i64,
    pub subject: String,
    pub grade: String,
    pub edutype: String,
    pub knowledge_tag: String,
    pub keyword: String,
    pub author: String,
    pub description: String,
    pub download_count: i64,
    pub is_checked: bool,
    pub is_deleted: bool,
    pub owner_id: Option<i64>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct CodeItem {
    pub id: i64,
    pub category_id: i64,
    pub code: String,
    pub name: String,
    pub sort_order: i64,
}

/// 分类组（代码表），item_count 由查询时统计注入。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct CodeCategory {
    pub id: i64,
    pub code: String,
    pub name: String,
    pub item_count: i64,
}

/// 资源 + 图书扩展元数据的合并视图，供统一前端编辑/展示。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ResourceView {
    pub id: i64,
    pub sn: String,
    pub name: String,
    pub res_type: String,
    pub file_path: String,
    pub file_size: i64,
    pub subject: String,
    pub grade: String,
    pub edutype: String,
    pub knowledge_tag: String,
    pub keyword: String,
    pub author: String,
    pub description: String,
    pub download_count: i64,
    pub is_checked: bool,
    pub is_deleted: bool,
    pub owner_id: Option<i64>,
    pub created_at: NaiveDateTime,
    pub updated_at: NaiveDateTime,
    pub shelf: String,
    pub isbn: String,
    pub publisher: String,
    pub pages: i64,
    pub price: f64,
    pub introduce: String,
    pub file_ext: String,
    pub elib_file: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct Placard {
    pub id: i64,
    pub title: String,
    pub content: String,
    pub created_at: String,
}

// ---------- 请求载荷 ----------

#[derive(Debug, Deserialize)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    pub truename: String,
    pub password: String,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ChangePasswordRequest {
    pub old_password: String,
    pub new_password: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateResourceRequest {
    pub name: String,
    pub sn: String,
    pub res_type: String,
    pub file_path: Option<String>,
    pub file_size: Option<i64>,
    pub subject: Option<String>,
    pub grade: Option<String>,
    pub edutype: Option<String>,
    pub knowledge_tag: Option<String>,
    pub keyword: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UpdateResourceRequest {
    pub name: Option<String>,
    pub res_type: Option<String>,
    pub subject: Option<String>,
    pub grade: Option<String>,
    pub description: Option<String>,
    pub is_checked: Option<bool>,
    pub author: Option<String>,
    /// 书架分类名；Some("") 表示移出书架。
    pub shelf: Option<String>,
    pub isbn: Option<String>,
    pub publisher: Option<String>,
    pub pages: Option<i64>,
    pub price: Option<f64>,
    pub introduce: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CodeCategoryRequest {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Deserialize)]
pub struct CodeItemRequest {
    pub code: String,
    pub name: String,
    pub sort_order: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct ResourceQuery {
    pub q: Option<String>,
    pub res_type: Option<String>,
    pub subject: Option<String>,
    pub grade: Option<String>,
    pub page: Option<i64>,
    pub per_page: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ApiResponse<T> {
    pub ok: bool,
    pub data: Option<T>,
    pub error: Option<String>,
}

impl<T> ApiResponse<T> {
    pub fn success(data: T) -> Self {
        Self { ok: true, data: Some(data), error: None }
    }
    pub fn fail(msg: impl Into<String>) -> Self {
        Self { ok: false, data: None, error: Some(msg.into()) }
    }
}
