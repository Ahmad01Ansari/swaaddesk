//! Super Admin authentication (`/api/v1/super/auth/*`).

use crate::{
    auth::{bearer, constant_time_eq, sha256_hex, verify_password},
    error::{AppError, AppResult},
    input::Input,
    master::MasterState,
    util,
};
use axum::{
    extract::{FromRequestParts, Path, State},
    http::{request::Parts, HeaderMap},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::Row;

#[derive(Debug, Clone)]
pub struct SuperAdminUser {
    pub id: i64,
    pub uuid: String,
    pub name: String,
    pub email: String,
    pub token_id: i64,
}

impl FromRequestParts<MasterState> for SuperAdminUser {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, master: &MasterState) -> Result<Self, Self::Rejection> {
        let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
        let raw = bearer(parts).ok_or_else(AppError::unauthenticated)?;
        let Some((id_str, secret)) = raw.split_once('|') else {
            return Err(AppError::unauthenticated());
        };
        let Ok(token_id) = id_str.parse::<i64>() else {
            return Err(AppError::unauthenticated());
        };
        let row = sqlx::query(
            "SELECT t.id AS token_id, t.token, t.expires_at, a.id, a.uuid, a.name, a.email, a.is_active
             FROM super_admin_tokens t
             JOIN super_admins a ON a.id = t.super_admin_id
             WHERE t.id = ? LIMIT 1",
        )
        .bind(token_id)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::unauthenticated)?;

        let stored_hash: String = row.try_get("token").map_err(anyhow::Error::from)?;
        let given_hash = sha256_hex(secret);
        if !constant_time_eq(stored_hash.as_bytes(), given_hash.as_bytes()) {
            return Err(AppError::unauthenticated());
        }
        let expires_at: Option<chrono::NaiveDateTime> = row.try_get("expires_at").ok().flatten();
        if let Some(exp) = expires_at {
            if exp < chrono::Utc::now().naive_utc() {
                return Err(AppError::unauthenticated());
            }
        }
        let active: i8 = row.try_get("is_active").unwrap_or(0);
        if active == 0 {
            return Err(AppError::forbidden("Account is disabled."));
        }
        let _ = sqlx::query("UPDATE super_admin_tokens SET last_used_at = NOW() WHERE id = ?")
            .bind(token_id)
            .execute(mdb)
            .await;

        Ok(SuperAdminUser {
            id: row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64,
            uuid: row.try_get("uuid").map_err(anyhow::Error::from)?,
            name: row.try_get("name").map_err(anyhow::Error::from)?,
            email: row.try_get("email").map_err(anyhow::Error::from)?,
            token_id,
        })
    }
}

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/super/auth/login", post(login))
        .route("/super/auth/logout", post(logout))
        .route("/super/auth/me", get(me))
        .route("/super/auth/change-password", post(change_password))
        .route("/super/admins", get(list_admins).post(create_admin))
        .route("/super/admins/{uuid}/toggle", post(toggle_admin))
        .route("/super/smtp-status", get(smtp_status))
        .route("/super/test-email", post(test_email))
}

async fn login(State(master): State<MasterState>, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let ip = crate::activity::client_ip(&headers);
    if !master.limiter.allow(&format!("super_login:{ip}"), 10) {
        return Err(AppError::Status(axum::http::StatusCode::TOO_MANY_REQUESTS, "Too many login attempts. Please wait a minute.".into()));
    }
    let email = input.str("email").unwrap_or_default().trim().to_ascii_lowercase();
    let password = input.str("password").unwrap_or_default();
    if email.is_empty() || password.is_empty() {
        return Err(AppError::field("email", "Email and password are required."));
    }

    let row = sqlx::query("SELECT id, uuid, name, email, password, is_active FROM super_admins WHERE email = ? LIMIT 1")
        .bind(&email)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(|| AppError::field("email", "Invalid super admin credentials."))?;

    let hash: String = row.try_get("password").map_err(anyhow::Error::from)?;
    if !verify_password(&password, &hash) {
        return Err(AppError::field("email", "Invalid super admin credentials."));
    }
    let active: i8 = row.try_get("is_active").unwrap_or(0);
    if active == 0 {
        return Err(AppError::forbidden("This super admin account is disabled."));
    }

    let admin_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let secret = util::random_string(40);
    let token_hash = sha256_hex(&secret);
    let res = sqlx::query("INSERT INTO super_admin_tokens (super_admin_id, token, created_at) VALUES (?, ?, NOW())")
        .bind(admin_id)
        .bind(&token_hash)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    let token = format!("{}|{secret}", res.last_insert_id());

    super::provision::audit_log(mdb, Some(admin_id), None, "super_admin.login", &email, Some(&ip)).await;

    Ok(Json(json!({
        "token": token,
        "user": {
            "id": admin_id,
            "uuid": row.try_get::<String, _>("uuid").unwrap_or_default(),
            "name": row.try_get::<String, _>("name").unwrap_or_default(),
            "email": email,
        }
    })))
}

async fn logout(State(master): State<MasterState>, user: SuperAdminUser) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    sqlx::query("DELETE FROM super_admin_tokens WHERE id = ?")
        .bind(user.token_id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(json!({ "message": "Signed out." })))
}

async fn me(user: SuperAdminUser) -> Json<Value> {
    Json(json!({
        "user": {
            "id": user.id,
            "uuid": user.uuid,
            "name": user.name,
            "email": user.email,
        }
    }))
}

async fn change_password(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let current = input.str("current_password").unwrap_or_default();
    let new_pw = input.str("new_password").unwrap_or_default();
    if new_pw.len() < 8 {
        return Err(AppError::field("new_password", "New password must be at least 8 characters."));
    }
    let row = sqlx::query("SELECT password FROM super_admins WHERE id = ? LIMIT 1")
        .bind(user.id)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;
    let hash: String = row.try_get("password").map_err(anyhow::Error::from)?;
    if !verify_password(&current, &hash) {
        return Err(AppError::field("current_password", "Current password is incorrect."));
    }
    let new_hash = crate::auth::hash_password(&new_pw)?;
    sqlx::query("UPDATE super_admins SET password = ?, updated_at = NOW() WHERE id = ?")
        .bind(&new_hash)
        .bind(user.id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    let ip = crate::activity::client_ip(&headers);
    super::provision::audit_log(mdb, Some(user.id), None, "super_admin.password_changed", &user.email, Some(&ip)).await;
    Ok(Json(json!({ "message": "Password updated." })))
}

async fn list_admins(State(master): State<MasterState>, _user: SuperAdminUser) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let rows = sqlx::query("SELECT id, uuid, name, email, is_active, created_at FROM super_admins ORDER BY id ASC")
        .fetch_all(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.try_get::<u64, _>("id").unwrap_or(0),
                "uuid": r.try_get::<String, _>("uuid").unwrap_or_default(),
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "email": r.try_get::<String, _>("email").unwrap_or_default(),
                "is_active": r.try_get::<i8, _>("is_active").unwrap_or(0) != 0,
                "created_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            })
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}

async fn create_admin(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let name = input.str("name").unwrap_or_default().trim().to_string();
    let email = input.str("email").unwrap_or_default().trim().to_ascii_lowercase();
    let password = input.str("password").unwrap_or_default();
    if name.is_empty() {
        return Err(AppError::field("name", "Name is required."));
    }
    if !email.contains('@') {
        return Err(AppError::field("email", "Valid email is required."));
    }
    if password.len() < 8 {
        return Err(AppError::field("password", "Password must be at least 8 characters."));
    }
    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM super_admins WHERE email = ?")
        .bind(&email)
        .fetch_one(mdb)
        .await
        .unwrap_or(0);
    if exists > 0 {
        return Err(AppError::field("email", "A super admin with this email already exists."));
    }
    let uuid = uuid::Uuid::new_v4().to_string();
    let hash = crate::auth::hash_password(&password)?;
    sqlx::query(
        "INSERT INTO super_admins (uuid, name, email, password, is_active, created_at, updated_at)
         VALUES (?, ?, ?, ?, 1, NOW(), NOW())",
    )
    .bind(&uuid)
    .bind(&name)
    .bind(&email)
    .bind(&hash)
    .execute(mdb)
    .await
    .map_err(anyhow::Error::from)?;

    let ip = crate::activity::client_ip(&headers);
    super::provision::audit_log(mdb, Some(user.id), None, "super_admin.created", &email, Some(&ip)).await;
    Ok(Json(json!({ "message": "Super admin added.", "uuid": uuid })))
}

async fn toggle_admin(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    Path(uuid): Path<String>,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    if uuid == user.uuid {
        return Err(AppError::unprocessable("You cannot disable your own account."));
    }
    let row = sqlx::query("SELECT id, email, is_active FROM super_admins WHERE uuid = ? LIMIT 1")
        .bind(&uuid)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;
    let id = row.try_get::<u64, _>("id").unwrap_or(0) as i64;
    let email: String = row.try_get("email").unwrap_or_default();
    let active: i8 = row.try_get("is_active").unwrap_or(0);
    let next = if active == 0 { 1 } else { 0 };
    sqlx::query("UPDATE super_admins SET is_active = ?, updated_at = NOW() WHERE id = ?")
        .bind(next)
        .bind(id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    let ip = crate::activity::client_ip(&headers);
    super::provision::audit_log(mdb, Some(user.id), None, "super_admin.toggled", &format!("{email} active={next}"), Some(&ip)).await;
    Ok(Json(json!({ "message": "Super admin updated.", "is_active": next != 0 })))
}

async fn smtp_status(State(master): State<MasterState>, _user: SuperAdminUser) -> Json<Value> {
    Json(json!({
        "configured": super::mailer::is_configured(&master.cfg),
        "host": master.cfg.platform_smtp_host,
        "port": master.cfg.platform_smtp_port,
        "from": master.cfg.platform_smtp_from,
    }))
}

async fn test_email(State(master): State<MasterState>, user: SuperAdminUser, input: Input) -> AppResult<Json<Value>> {
    let to = input.str("to").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| user.email.clone());
    let html = super::mailer::render_platform_email(
        &master.cfg,
        "Platform Email Test",
        None,
        "<div style='background-color:#0b1220;border:1px solid #1d4ed8;border-radius:10px;padding:16px 18px'>
           <p style='margin:0;color:#cbd5e1'>Your SwaadDesk platform email configuration is active and delivering properly.</p>
         </div>",
    );
    let sent = super::mailer::send_platform_mail(
        &master.cfg,
        &to,
        "SwaadDesk — Platform Email Test",
        &html,
    )
    .await
    .map_err(|e| AppError::unprocessable(&format!("SMTP send failed: {e}")))?;
    if !sent {
        return Err(AppError::unprocessable("Platform SMTP is not configured in .env."));
    }
    Ok(Json(json!({ "message": format!("Test email sent to {to}.") })))
}
