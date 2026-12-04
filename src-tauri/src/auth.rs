use crate::database::{err, Database, Result, Session};
use serde::Serialize;
use sha2::{Digest, Sha256};
use sqlx::SqliteConnection;
use std::time::{Duration, Instant};
use std::{io::Write, path::Path};
use tauri::State;

const SESSION_SECONDS: i64 = 3 * 24 * 60 * 60;

pub async fn resume(c: &mut SqliteConnection, path: &Path) -> Result<Session> {
    let Ok(token) = std::fs::read(path.with_extension("session")) else {
        return Ok(Session::default());
    };
    if token.len() != 32 {
        return Ok(Session::default());
    }
    let digest = format!("{:x}", Sha256::digest(token));
    let row: Option<(i64,i64)> = sqlx::query_as("SELECT user_id,expires_at FROM remembered_session JOIN users ON users.id=user_id WHERE slot=1 AND digest=? AND expires_at>?")
        .bind(digest).bind(chrono::Utc::now().timestamp()).fetch_optional(c).await.map_err(err)?;
    Ok(row
        .map(|(id, expires_at)| Session {
            user: Some(id),
            expires_at,
            ..Default::default()
        })
        .unwrap_or_default())
}

async fn remember(c: &mut SqliteConnection, path: &Path, id: i64) -> Result<Session> {
    let mut token = [0u8; 32];
    getrandom::fill(&mut token).map_err(err)?;
    let expires_at = chrono::Utc::now().timestamp() + SESSION_SECONDS;
    let digest = format!("{:x}", Sha256::digest(token));
    sqlx::query(
        "INSERT OR REPLACE INTO remembered_session(slot,user_id,digest,expires_at) VALUES(1,?,?,?)",
    )
    .bind(id)
    .bind(digest)
    .bind(expires_at)
    .execute(c)
    .await
    .map_err(err)?;
    let mut file =
        tempfile::NamedTempFile::new_in(path.parent().ok_or("Lokasi profil tidak valid.")?)
            .map_err(err)?;
    file.write_all(&token)
        .and_then(|_| file.as_file().sync_all())
        .map_err(err)?;
    file.persist(path.with_extension("session")).map_err(err)?;
    Ok(Session {
        user: Some(id),
        expires_at,
        ..Default::default()
    })
}

#[derive(Serialize)]
pub struct User {
    id: i64,
    username: String,
    created_at: String,
}
async fn user(pool: &sqlx::SqlitePool, id: i64) -> Result<User> {
    let (id, username, created_at) =
        sqlx::query_as("SELECT id,username,created_at FROM users WHERE id=?")
            .bind(id)
            .fetch_one(pool)
            .await
            .map_err(err)?;
    Ok(User {
        id,
        username,
        created_at,
    })
}
#[derive(Serialize)]
pub struct Status {
    setup: bool,
    user: Option<User>,
    expires_at: Option<i64>,
}
#[tauri::command]
pub async fn auth_status(db: State<'_, Database>) -> Result<Status> {
    let session = db.session.read().await;
    let setup = sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM users)")
        .fetch_one(&db.pool)
        .await
        .map_err(err)?;
    let account = match session.active_user() {
        Some(id) => Some(user(&db.pool, id).await?),
        None => None,
    };
    Ok(Status {
        setup,
        expires_at: account.as_ref().map(|_| session.expires_at),
        user: account,
    })
}
fn legacy_default(s: &str) -> bool {
    format!("{:x}", Sha256::digest(s.as_bytes()))
        == "240be518fabd2724ddb6f04eeb1da5967448d7e831c08c8fa822809f74c720a9"
}
async fn hash(password: String) -> Result<String> {
    if password.chars().count() < 8 || password.len() > 72 || legacy_default(&password) {
        return Err("Gunakan kata sandi baru minimal 8 karakter, maksimal 72 byte.".into());
    }
    tauri::async_runtime::spawn_blocking(move || bcrypt::hash(password, bcrypt::DEFAULT_COST))
        .await
        .map_err(err)?
        .map_err(err)
}
#[tauri::command]
pub async fn create_account(
    db: State<'_, Database>,
    username: String,
    password: String,
    first: bool,
) -> Result<User> {
    let mut session = db.session.write().await;
    if !first && session.active_user().is_none() {
        return Err("Silakan masuk.".into());
    }
    let name = username.trim();
    if name.is_empty() {
        return Err("Nama pengguna diperlukan.".into());
    }
    let secret = hash(password).await?;
    let mut tx = db.pool.begin_with("BEGIN IMMEDIATE").await.map_err(err)?;
    if first
        && sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM users)")
            .fetch_one(&mut *tx)
            .await
            .map_err(err)?
    {
        return Err("Akun sudah tersedia.".into());
    }
    let id = sqlx::query("INSERT INTO users(username,password) VALUES(?,?)")
        .bind(name)
        .bind(secret)
        .execute(&mut *tx)
        .await
        .map_err(err)?
        .last_insert_rowid();
    let login = if first {
        Some(remember(&mut tx, &db.path, id).await?)
    } else {
        None
    };
    tx.commit().await.map_err(err)?;
    if let Some(login) = login {
        *session = login;
    }
    user(&db.pool, id).await
}
#[tauri::command]
pub async fn login(
    db: State<'_, Database>,
    username: String,
    password: String,
    new_password: Option<String>,
) -> Result<User> {
    authenticate(&db, username, password, new_password).await
}
pub async fn authenticate(
    db: &Database,
    username: String,
    password: String,
    new_password: Option<String>,
) -> Result<User> {
    let mut session = db.session.write().await;
    if session.retry_at.is_some_and(|t| Instant::now() < t) {
        return Err("Tunggu sebentar sebelum mencoba lagi.".into());
    }
    let data: Option<(i64, String)> =
        sqlx::query_as("SELECT id,password FROM users WHERE username=?")
            .bind(username.trim())
            .fetch_optional(&db.pool)
            .await
            .map_err(err)?;
    let legacy = legacy_default(&password);
    let id = if let Some((id, stored)) = data {
        let valid = tauri::async_runtime::spawn_blocking(move || {
            bcrypt::verify(&password, &stored).unwrap_or(false)
                || (legacy && legacy_default(&stored))
        })
        .await
        .map_err(err)?;
        valid.then_some(id)
    } else {
        None
    };
    let Some(id) = id else {
        session.failures = session.failures.saturating_add(1);
        if session.failures >= 5 {
            session.retry_at = Some(Instant::now() + Duration::from_secs(15));
        }
        return Err("Username atau password salah.".into());
    };
    if legacy {
        let replacement = hash(new_password.ok_or("PASSWORD_CHANGE_REQUIRED")?).await?;
        sqlx::query("UPDATE users SET password=? WHERE id=?")
            .bind(replacement)
            .bind(id)
            .execute(&db.pool)
            .await
            .map_err(err)?;
    }
    let mut tx = db.pool.begin().await.map_err(err)?;
    let login = remember(&mut tx, &db.path, id).await?;
    tx.commit().await.map_err(err)?;
    *session = login;
    user(&db.pool, id).await
}
#[tauri::command]
pub async fn logout(db: State<'_, Database>) -> Result<()> {
    forget(&db).await
}
pub async fn forget(db: &Database) -> Result<()> {
    let mut session = db.session.write().await;
    sqlx::query("DELETE FROM remembered_session")
        .execute(&db.pool)
        .await
        .map_err(err)?;
    *session = Session::default();
    // Revocation in SQLite also covers a missing or locked token file.
    let _ = std::fs::remove_file(db.path.with_extension("session"));
    Ok(())
}
#[tauri::command]
pub async fn delete_account(db: State<'_, Database>, id: i64) -> Result<bool> {
    let (_guard, actor) = db.authenticated().await?;
    if actor == id {
        return Err("Akun aktif tidak dapat dihapus.".into());
    }
    Ok(sqlx::query("DELETE FROM users WHERE id=?")
        .bind(id)
        .execute(&db.pool)
        .await
        .map_err(err)?
        .rows_affected()
        == 1)
}
