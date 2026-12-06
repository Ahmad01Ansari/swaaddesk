//! Super Admin workspace invite links (`/api/v1/super/invites/*`).

use super::{auth::SuperAdminUser, mailer, provision::audit_log};
use crate::{
    auth::sha256_hex,
    config::Config,
    error::{AppError, AppResult},
    input::Input,
    master::MasterState,
    util,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{delete, get},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::Row;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/super/invites", get(list).post(create))
        .route("/super/invites/{uuid}", delete(revoke))
}

fn onboarding_url(cfg: &Config, raw_token: &str) -> String {
    if !cfg.app_url.is_empty() {
        return format!("{}/onboarding?invite={raw_token}", cfg.app_url.trim_end_matches('/'));
    }
    let port_suffix = if cfg.port == 80 || cfg.port == 443 {
        String::new()
    } else {
        format!(":{}", cfg.port)
    };
    format!("http://{}{port_suffix}/onboarding?invite={raw_token}", cfg.base_domain)
}

async fn list(State(master): State<MasterState>, _user: SuperAdminUser) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let rows = sqlx::query(
        "SELECT uuid, email, intended_name, plan, max_uses, used_count, expires_at, created_at
         FROM tenant_invites ORDER BY id DESC LIMIT 100",
    )
    .fetch_all(mdb)
    .await
    .map_err(anyhow::Error::from)?;

    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "uuid": r.try_get::<String, _>("uuid").unwrap_or_default(),
                "email": r.try_get::<Option<String>, _>("email").unwrap_or(None),
                "intended_name": r.try_get::<Option<String>, _>("intended_name").unwrap_or(None),
                "plan": r.try_get::<String, _>("plan").unwrap_or_default(),
                "max_uses": r.try_get::<u32, _>("max_uses").unwrap_or(1),
                "used_count": r.try_get::<u32, _>("used_count").unwrap_or(0),
                "expires_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("expires_at").ok().flatten().map(|d| d.to_string()),
                "created_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            })
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}

async fn create(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let email = input.str("email").map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty());
    let intended_name = input.str("intended_name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let plan = input.str("plan").unwrap_or_else(|| "standard".into());
    let max_uses = input.i64("max_uses").unwrap_or(1).clamp(1, 100) as u32;
    let expires_hours = input.i64("expires_hours").unwrap_or(72).clamp(1, 720);
    let send_email = if input.has("send_email") { input.bool("send_email") } else { true };

    let raw_token = util::random_string(32);
    let token_hash = sha256_hex(&raw_token);
    let uuid = util::uuid();

    sqlx::query(
        "INSERT INTO tenant_invites (uuid, token_hash, email, intended_name, plan, max_uses, used_count, expires_at, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?, 0, DATE_ADD(NOW(), INTERVAL ? HOUR), ?, NOW())",
    )
    .bind(&uuid)
    .bind(&token_hash)
    .bind(&email)
    .bind(&intended_name)
    .bind(&plan)
    .bind(max_uses)
    .bind(expires_hours)
    .bind(user.id)
    .execute(mdb)
    .await
    .map_err(anyhow::Error::from)?;

    let invite_url = onboarding_url(&master.cfg, &raw_token);
    let mut email_sent = false;
    if send_email {
        if let Some(to) = &email {
            let org_hint = crate::util::escape_html(intended_name.as_deref().unwrap_or("your restaurant or hotel"));
            let url_esc = crate::util::escape_html(&invite_url);
            let body = format!(
                "<p style='margin:0 0 18px'>You have been invited to set up a workspace for <strong style='color:#f8fafc'>{org_hint}</strong> on SwaadDesk.</p>
                 <div style='background-color:#0b1220;border:1px solid #1d4ed8;border-radius:10px;padding:16px 18px;margin:0 0 22px'>
                   <p style='margin:0 0 6px;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Invitation Link</strong></p>
                   <p style='margin:0 0 8px;font-size:13px'><a href='{url_esc}' style='color:#60a5fa;word-break:break-all'>{url_esc}</a></p>
                   <p style='margin:0;font-size:12px;color:#94a3b8'>Expires in {expires_hours} hours.</p>
                 </div>
                 <p style='margin:0'>
                   <a href='{url_esc}' style='display:inline-block;background:#2563eb;color:#ffffff;text-decoration:none;font-weight:600;font-size:14px;padding:11px 22px;border-radius:8px'>Create Workspace</a>
                 </p>"
            );
            let html = mailer::render_platform_email(&master.cfg, "You are invited to SwaadDesk", intended_name.as_deref(), &body);
            match mailer::send_platform_mail(&master.cfg, to, "Your SwaadDesk workspace invitation", &html).await {
                Ok(sent) => email_sent = sent,
                Err(e) => tracing::warn!(error = %e, "failed to send workspace invite email"),
            }
        }
    }

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        None,
        "invite.created",
        &format!("uuid={uuid} email={}", email.as_deref().unwrap_or("-")),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({
        "message": "Invitation created.",
        "uuid": uuid,
        "invite_url": invite_url,
        "email_sent": email_sent,
    })))
}

async fn revoke(State(master): State<MasterState>, user: SuperAdminUser, headers: HeaderMap, Path(uuid): Path<String>) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let res = sqlx::query("DELETE FROM tenant_invites WHERE uuid = ?")
        .bind(&uuid)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    if res.rows_affected() == 0 {
        return Err(AppError::not_found());
    }
    let ip = crate::activity::client_ip(&headers);
    audit_log(mdb, Some(user.id), None, "invite.revoked", &format!("uuid={uuid}"), Some(&ip)).await;
    Ok(Json(json!({ "message": "Invitation revoked." })))
}
