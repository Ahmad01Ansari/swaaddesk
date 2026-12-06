//! Public invite-link workspace onboarding (`/api/v1/onboarding/*`).

use super::{
    mailer,
    provision::{audit_log, provision_tenant, ProvisionRequest},
};
use crate::{
    auth::sha256_hex,
    error::{AppError, AppResult},
    input::Input,
    master::{is_valid_slug, MasterState},
};
use axum::{
    extract::State,
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::Row;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/onboarding/validate", get(validate))
        .route("/onboarding/check-slug", get(check_slug))
        .route("/onboarding/register", post(register))
}

async fn validate(State(master): State<MasterState>, input: Input) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let token = input.str("invite").unwrap_or_default();
    if token.trim().is_empty() {
        return Err(AppError::field("invite", "An invitation token is required."));
    }
    let hash = sha256_hex(token.trim());
    let row = sqlx::query(
        "SELECT email, intended_name, plan, max_uses, used_count, expires_at
         FROM tenant_invites WHERE token_hash = ? LIMIT 1",
    )
    .bind(&hash)
    .fetch_optional(mdb)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(|| AppError::field("invite", "Invalid or expired invitation link."))?;

    let used: u32 = row.try_get("used_count").unwrap_or(0);
    let max: u32 = row.try_get("max_uses").unwrap_or(1);
    if used >= max {
        return Err(AppError::field("invite", "This invitation link has already been used."));
    }
    let expired: Option<chrono::NaiveDateTime> = row.try_get("expires_at").ok().flatten();
    if let Some(exp) = expired {
        if exp < chrono::Utc::now().naive_utc() {
            return Err(AppError::field("invite", "This invitation link has expired."));
        }
    }

    Ok(Json(json!({
        "valid": true,
        "email": row.try_get::<Option<String>, _>("email").unwrap_or(None),
        "intended_name": row.try_get::<Option<String>, _>("intended_name").unwrap_or(None),
        "plan": row.try_get::<String, _>("plan").unwrap_or_else(|_| "standard".into()),
        "base_domain": master.cfg.base_domain,
    })))
}

async fn check_slug(State(master): State<MasterState>, input: Input) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let slug = input.str("slug").unwrap_or_default().trim().to_ascii_lowercase();
    if !is_valid_slug(&slug) {
        return Ok(Json(json!({ "available": false, "reason": "Use 2-48 lowercase letters, numbers, or hyphens." })));
    }
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants WHERE slug = ?")
        .bind(&slug)
        .fetch_one(mdb)
        .await
        .map_err(anyhow::Error::from)?;
    Ok(Json(json!({ "available": count == 0 })))
}

async fn register(State(master): State<MasterState>, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let token = input.str("invite").unwrap_or_default();
    if token.trim().is_empty() {
        return Err(AppError::field("invite", "An invitation token is required."));
    }
    let hash = sha256_hex(token.trim());

    let invite_row = sqlx::query(
        "SELECT id, plan, max_uses, used_count, expires_at FROM tenant_invites WHERE token_hash = ? LIMIT 1",
    )
    .bind(&hash)
    .fetch_optional(mdb)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(|| AppError::field("invite", "Invalid invitation link."))?;

    let invite_id = invite_row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let used: u32 = invite_row.try_get("used_count").unwrap_or(0);
    let max: u32 = invite_row.try_get("max_uses").unwrap_or(1);
    if used >= max {
        return Err(AppError::field("invite", "This invitation link has already been used."));
    }
    let expired: Option<chrono::NaiveDateTime> = invite_row.try_get("expires_at").ok().flatten();
    if let Some(exp) = expired {
        if exp < chrono::Utc::now().naive_utc() {
            return Err(AppError::field("invite", "This invitation link has expired."));
        }
    }

    let plan: String = invite_row.try_get("plan").unwrap_or_else(|_| "standard".into());
    let name = input.str("name").unwrap_or_default();
    let slug = input.str("slug").unwrap_or_default();
    let admin_email = input.str("admin_email").unwrap_or_default();
    let admin_name = input.str("admin_name").unwrap_or_else(|| "Administrator".into());
    let admin_password = input
        .str("admin_password")
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| AppError::field("admin_password", "Password is required."))?;

    if admin_password.chars().count() < 8 {
        return Err(AppError::field("admin_password", "Password must be at least 8 characters."));
    }

    let claim = sqlx::query(
        "UPDATE tenant_invites SET used_count = used_count + 1
         WHERE id = ? AND used_count < max_uses AND (expires_at IS NULL OR expires_at >= UTC_TIMESTAMP())",
    )
    .bind(invite_id)
    .execute(mdb)
    .await
    .map_err(anyhow::Error::from)?;
    if claim.rows_affected() == 0 {
        return Err(AppError::field("invite", "This invitation link has already been used or expired."));
    }

    let provisioned = match provision_tenant(
        &master,
        ProvisionRequest {
            name,
            slug,
            admin_email,
            admin_name,
            admin_password: Some(admin_password),
            plan,
            must_change_password: false,
        },
    )
    .await
    {
        Ok(p) => p,
        Err(err) => {
            let _ = sqlx::query(
                "UPDATE tenant_invites SET used_count = CASE WHEN used_count > 0 THEN used_count - 1 ELSE 0 END WHERE id = ?",
            )
            .bind(invite_id)
            .execute(mdb)
            .await;
            return Err(err);
        }
    };

    let e = crate::util::escape_html;
    let url_esc = e(&provisioned.workspace_url);
    let body = format!(
        "<p style='margin:0 0 18px'>Your workspace <strong style='color:#f8fafc'>{}</strong> has been created and is ready to use.</p>
         <div style='background-color:#0b1220;border:1px solid #1d4ed8;border-radius:10px;padding:16px 18px;margin:0 0 22px'>
           <p style='margin:0 0 10px;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Workspace URL</strong><br /><a href='{url_esc}' style='color:#60a5fa;word-break:break-all'>{url_esc}</a></p>
           <p style='margin:0;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Admin Email</strong><br /><span style='color:#f8fafc'>{}</span></p>
         </div>
         <p style='margin:0'>
           <a href='{url_esc}' style='display:inline-block;background:#2563eb;color:#ffffff;text-decoration:none;font-weight:600;font-size:14px;padding:11px 22px;border-radius:8px'>Open Workspace</a>
         </p>",
        e(&provisioned.name),
        e(&provisioned.admin_email)
    );
    let html = mailer::render_platform_email(&master.cfg, "Welcome to SwaadDesk", Some(&provisioned.name), &body);
    let _ = mailer::send_platform_mail(
        &master.cfg,
        &provisioned.admin_email,
        &format!("Welcome to {} — Workspace Ready", provisioned.name),
        &html,
    )
    .await;

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        None,
        Some(provisioned.id),
        "tenant.onboarded",
        &format!("slug={} invite_id={invite_id}", provisioned.slug),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({
        "message": "Workspace created successfully.",
        "slug": provisioned.slug,
        "name": provisioned.name,
        "workspace_url": provisioned.workspace_url,
        "admin_email": provisioned.admin_email,
    })))
}
