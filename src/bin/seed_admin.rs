//! 生成初始管理员账号。
//! 用法: cargo run --bin seed_admin -- <用户名> <密码>
//! 密码通过 Argon2 哈希后写入数据库，绝不明文存储。

use argon2::password_hash::{rand_core::OsRng, PasswordHasher, SaltString};
use argon2::Argon2;
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{Pool, Sqlite};
use std::str::FromStr;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("用法: seed_admin <用户名> <密码>");
        std::process::exit(1);
    }
    let username = &args[1];
    let password = &args[2];

    if password.len() < 8 {
        anyhow::bail!("密码至少 8 位");
    }

    let db_path = std::env::var("DATABASE_URL")
        .unwrap_or_else(|_| "data/edu.db".to_string());

    if let Some(parent) = std::path::Path::new(&db_path).parent() {
        std::fs::create_dir_all(parent)?;
    }

    let opts = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path))?
        .create_if_missing(true)
        .foreign_keys(true);
    let pool: Pool<Sqlite> = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(opts)
        .await?;

    // 确保 schema 已存在
    sqlx::migrate!("./migrations").run(&pool).await?;

    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)?
        .to_string();

    let exists: Option<(i64,)> =
        sqlx::query_as("SELECT id FROM users WHERE username = ?")
            .bind(username)
            .fetch_optional(&pool)
            .await?;

    if exists.is_some() {
        sqlx::query("UPDATE users SET password_hash = ?, account_valid = 1 WHERE username = ?")
            .bind(&hash)
            .bind(username)
            .execute(&pool)
            .await?;
        println!("已更新管理员 {} 的密码", username);
    } else {
        sqlx::query(
            "INSERT INTO users(username, truename, password_hash, is_system, must_change_pwd) \
             VALUES (?, ?, ?, 1, 0)",
        )
        .bind(username)
        .bind("系统管理员")
        .bind(&hash)
        .execute(&pool)
        .await?;
        println!("已创建管理员 {}", username);
    }

    let admin_id: i64 = sqlx::query_scalar("SELECT id FROM users WHERE username = ?")
        .bind(username)
        .fetch_one(&pool)
        .await?;

    // 创建超级管理员组（若不存在），并把该用户加入，赋予全部权限。
    // 否则 has_permission() 永远返回 false，管理员登录后无法做任何写操作。
    sqlx::query(
        "INSERT OR IGNORE INTO groups(groupname, domain_id, is_system, description) \
         VALUES ('超级管理员', 1, 1, '拥有全部权限')",
    )
    .execute(&pool)
    .await?;

    let group_id: i64 = sqlx::query_scalar("SELECT id FROM groups WHERE groupname = '超级管理员'")
        .fetch_one(&pool)
        .await?;

    sqlx::query("INSERT OR IGNORE INTO user_groups(user_id, group_id) VALUES (?, ?)")
        .bind(admin_id)
        .bind(group_id)
        .execute(&pool)
        .await?;

    sqlx::query(
        "INSERT OR IGNORE INTO role_permissions(group_id, permission_id) \
         SELECT ?, id FROM permissions",
    )
    .bind(group_id)
    .execute(&pool)
    .await?;

    println!("已为 {} 授予超级管理员组全部权限", username);

    Ok(())
}
