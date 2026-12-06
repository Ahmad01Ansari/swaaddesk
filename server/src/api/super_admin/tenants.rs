//! Super Admin dashboard, tenant provisioning, status management, and audit logs.

use super::{
    auth::SuperAdminUser,
    mailer,
    provision::{audit_log, provision_tenant, workspace_url, ProvisionRequest},
};
use crate::{
    error::{AppError, AppResult},
    input::Input,
    master::MasterState,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use sqlx::Row;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/super/dashboard", get(dashboard))
        .route("/super/tenants", get(list).post(create))
        .route("/super/tenants/{uuid}", get(detail).patch(update_tenant).delete(destroy_tenant))
        .route("/super/tenants/{uuid}/status", post(set_status))
        .route("/super/tenants/{uuid}/reset-admin-password", post(reset_admin_password))
        .route("/super/audit-logs", get(audit_logs))
}

async fn dashboard(State(master): State<MasterState>, _user: SuperAdminUser) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let total_tenants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants").fetch_one(mdb).await.unwrap_or(0);
    let active_tenants: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants WHERE status = 'active'").fetch_one(mdb).await.unwrap_or(0);
    let suspended_tenants: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM tenants WHERE status = 'suspended'").fetch_one(mdb).await.unwrap_or(0);
    let active_invites: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM tenant_invites WHERE used_count < max_uses AND (expires_at IS NULL OR expires_at > NOW())",
    )
    .fetch_one(mdb)
    .await
    .unwrap_or(0);

    let recent_rows = sqlx::query(
        "SELECT uuid, slug, name, status, plan, admin_email, created_at FROM tenants ORDER BY id DESC LIMIT 8",
    )
    .fetch_all(mdb)
    .await
    .map_err(anyhow::Error::from)?;

    let recent_tenants: Vec<Value> = recent_rows
        .iter()
        .map(|r| {
            let slug: String = r.try_get("slug").unwrap_or_default();
            json!({
                "uuid": r.try_get::<String, _>("uuid").unwrap_or_default(),
                "slug": slug,
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "status": r.try_get::<String, _>("status").unwrap_or_default(),
                "plan": r.try_get::<String, _>("plan").unwrap_or_default(),
                "admin_email": r.try_get::<Option<String>, _>("admin_email").unwrap_or(None),
                "workspace_url": workspace_url(&master.cfg, &slug),
                "created_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            })
        })
        .collect();

    let plan_rows = sqlx::query("SELECT plan, COUNT(*) AS cnt FROM tenants GROUP BY plan")
        .fetch_all(mdb)
        .await
        .unwrap_or_default();
    let mut plans = serde_json::Map::new();
    for r in plan_rows {
        let p: String = r.try_get("plan").unwrap_or_else(|_| "starter".to_string());
        let c: i64 = r.try_get("cnt").unwrap_or(0);
        plans.insert(p, json!(c));
    }

    Ok(Json(json!({
        "counts": {
            "total_tenants": total_tenants,
            "active_tenants": active_tenants,
            "suspended_tenants": suspended_tenants,
            "active_invites": active_invites,
        },
        "plans": plans,
        "recent_tenants": recent_tenants,
    })))
}

async fn list(State(master): State<MasterState>, _user: SuperAdminUser, input: Input) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let search = input.str("search").unwrap_or_default().trim().to_string();
    let like = format!("%{search}%");
    let rows = if search.is_empty() {
        sqlx::query(
            "SELECT id, uuid, slug, name, status, db_name, plan, admin_email, created_at FROM tenants ORDER BY id DESC",
        )
        .fetch_all(mdb)
        .await
    } else {
        sqlx::query(
            "SELECT id, uuid, slug, name, status, db_name, plan, admin_email, created_at FROM tenants
             WHERE name LIKE ? OR slug LIKE ? OR admin_email LIKE ? ORDER BY id DESC",
        )
        .bind(&like)
        .bind(&like)
        .bind(&like)
        .fetch_all(mdb)
        .await
    }
    .map_err(anyhow::Error::from)?;

    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            let slug: String = r.try_get("slug").unwrap_or_default();
            json!({
                "id": r.try_get::<u64, _>("id").unwrap_or(0),
                "uuid": r.try_get::<String, _>("uuid").unwrap_or_default(),
                "slug": slug,
                "name": r.try_get::<String, _>("name").unwrap_or_default(),
                "status": r.try_get::<String, _>("status").unwrap_or_default(),
                "db_name": r.try_get::<String, _>("db_name").unwrap_or_default(),
                "plan": r.try_get::<String, _>("plan").unwrap_or_default(),
                "admin_email": r.try_get::<Option<String>, _>("admin_email").unwrap_or(None),
                "workspace_url": workspace_url(&master.cfg, &slug),
                "created_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            })
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}

async fn detail(State(master): State<MasterState>, _user: SuperAdminUser, Path(uuid): Path<String>) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let row = sqlx::query(
        "SELECT id, uuid, slug, name, status, db_name, plan, admin_email, created_at, updated_at
         FROM tenants WHERE uuid = ? LIMIT 1",
    )
    .bind(&uuid)
    .fetch_optional(mdb)
    .await
    .map_err(anyhow::Error::from)?
    .ok_or_else(AppError::not_found)?;

    let slug: String = row.try_get("slug").unwrap_or_default();
    let status: String = row.try_get("status").unwrap_or_default();
    let mut stats = json!({
        "users_count": 0,
        "food_items_count": 0,
        "tables_count": 0,
        "orders_count": 0,
        "total_revenue": 0.0,
        "currency_symbol": "$",
        "last_order_at": null,
    });

    if status == "active" {
        if let Ok(app) = master
            .tenant_cache
            .get_or_load(mdb, &master.cfg, &master.http, &master.limiter, &slug)
            .await
        {
            let users_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM users WHERE status = 1")
                .fetch_one(&app.db)
                .await
                .unwrap_or(0);
            let food_items_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM food_items")
                .fetch_one(&app.db)
                .await
                .unwrap_or(0);
            let tables_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM service_tables")
                .fetch_one(&app.db)
                .await
                .unwrap_or(0);
            let orders_row = sqlx::query(
                "SELECT COUNT(*) AS cnt, COALESCE(SUM(payable_after_all), 0) AS rev, MAX(created_at) AS last_at
                 FROM sales WHERE is_cancelled = 0",
            )
            .fetch_optional(&app.db)
            .await
            .ok()
            .flatten();
            let s = app.settings.get().await;
            let sym = s.str("currency_symbol");
            if let Some(orow) = orders_row {
                let cnt: i64 = orow.try_get("cnt").unwrap_or(0);
                let rev: f64 = orow.try_get("rev").unwrap_or(0.0);
                let last_at: Option<chrono::NaiveDateTime> = orow.try_get("last_at").ok().flatten();
                stats = json!({
                    "users_count": users_count,
                    "food_items_count": food_items_count,
                    "tables_count": tables_count,
                    "orders_count": cnt,
                    "total_revenue": crate::util::round(rev, 2),
                    "currency_symbol": if sym.is_empty() { "$" } else { &sym },
                    "last_order_at": last_at.map(|d| d.to_string()),
                });
            }
        }
    }

    Ok(Json(json!({
        "tenant": {
            "id": row.try_get::<u64, _>("id").unwrap_or(0),
            "uuid": row.try_get::<String, _>("uuid").unwrap_or_default(),
            "slug": slug,
            "name": row.try_get::<String, _>("name").unwrap_or_default(),
            "status": status,
            "db_name": row.try_get::<String, _>("db_name").unwrap_or_default(),
            "plan": row.try_get::<String, _>("plan").unwrap_or_else(|_| "starter".to_string()),
            "admin_email": row.try_get::<Option<String>, _>("admin_email").unwrap_or(None),
            "workspace_url": workspace_url(&master.cfg, &slug),
            "created_at": row.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            "updated_at": row.try_get::<Option<chrono::NaiveDateTime>, _>("updated_at").ok().flatten().map(|d| d.to_string()),
        },
        "stats": stats,
    })))
}

async fn update_tenant(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    Path(uuid): Path<String>,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let row = sqlx::query("SELECT id, slug, name, plan, admin_email FROM tenants WHERE uuid = ? LIMIT 1")
        .bind(&uuid)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;

    let tenant_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let slug: String = row.try_get("slug").unwrap_or_default();
    let old_name: String = row.try_get("name").unwrap_or_default();
    let old_plan: String = row.try_get("plan").unwrap_or_else(|_| "starter".to_string());
    let old_email: Option<String> = row.try_get("admin_email").unwrap_or(None);

    let name = input.str("name").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or(old_name);
    let plan = match input.str("plan").as_deref() {
        Some("pro") => "pro".to_string(),
        Some("enterprise") => "enterprise".to_string(),
        Some("starter") => "starter".to_string(),
        _ => old_plan,
    };
    let admin_email = input.str("admin_email").map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).or(old_email);

    sqlx::query("UPDATE tenants SET name = ?, plan = ?, admin_email = ?, updated_at = NOW() WHERE id = ?")
        .bind(&name)
        .bind(&plan)
        .bind(&admin_email)
        .bind(tenant_id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        Some(tenant_id),
        "tenant.updated",
        &format!("slug={slug} plan={plan} name={name}"),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({ "message": "Organization updated.", "name": name, "plan": plan, "admin_email": admin_email })))
}

async fn reset_admin_password(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    Path(uuid): Path<String>,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let row = sqlx::query("SELECT id, slug, name, status FROM tenants WHERE uuid = ? LIMIT 1")
        .bind(&uuid)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;

    let tenant_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let slug: String = row.try_get("slug").unwrap_or_default();
    let org_name: String = row.try_get("name").unwrap_or_default();
    let status: String = row.try_get("status").unwrap_or_default();
    if status != "active" {
        return Err(AppError::unprocessable("Activate the workspace before resetting its admin password."));
    }

    let app = master
        .tenant_cache
        .get_or_load(mdb, &master.cfg, &master.http, &master.limiter, &slug)
        .await?;

    let admin_row = sqlx::query("SELECT id, name, email FROM users ORDER BY role_id ASC, id ASC LIMIT 1")
        .fetch_optional(&app.db)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(|| AppError::unprocessable("No admin user found in this workspace."))?;

    let admin_uid = admin_row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let admin_email: String = admin_row.try_get("email").unwrap_or_default();
    let temp_password = crate::util::random_string(12);
    let hash = crate::auth::hash_password(&temp_password)?;

    sqlx::query("UPDATE users SET password = ?, must_change_password = 1, updated_at = NOW() WHERE id = ?")
        .bind(&hash)
        .bind(admin_uid)
        .execute(&app.db)
        .await
        .map_err(anyhow::Error::from)?;

    let mut email_sent = false;
    if input.bool("send_email") {
        let e = crate::util::escape_html;
        let url = workspace_url(&master.cfg, &slug);
        let html = format!(
            "<h2>Password Reset — {}</h2>
             <p>A platform administrator has reset your workspace admin password.</p>
             <p><strong>Workspace URL:</strong> <a href=\"{}\">{}</a></p>
             <p><strong>Email:</strong> {}</p>
             <p><strong>Temporary Password:</strong> <code>{}</code></p>",
            e(&org_name),
            e(&url),
            e(&url),
            e(&admin_email),
            e(&temp_password)
        );
        email_sent = mailer::send_platform_mail(&master.cfg, &admin_email, &format!("Password reset for {org_name}"), &html)
            .await
            .unwrap_or(false);
    }

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        Some(tenant_id),
        "tenant.admin_password_reset",
        &format!("slug={slug} email={admin_email}"),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({
        "message": "Admin password reset.",
        "admin_email": admin_email,
        "temporary_password": temp_password,
        "email_sent": email_sent,
    })))
}

async fn destroy_tenant(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    Path(uuid): Path<String>,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let row = sqlx::query("SELECT id, slug, db_name FROM tenants WHERE uuid = ? LIMIT 1")
        .bind(&uuid)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;

    let tenant_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let slug: String = row.try_get("slug").unwrap_or_default();
    let db_name: String = row.try_get("db_name").unwrap_or_default();

    master.tenant_cache.invalidate(&slug);

    if let Ok(prov) = crate::db::connect_with_max(&master.cfg.provision_db, 1, 5).await {
        let safe_db = crate::db::ident(&db_name);
        if !safe_db.is_empty() {
            let _ = sqlx::query(&format!("DROP DATABASE IF EXISTS `{safe_db}`")).execute(&prov).await;
        }
    }

    let dir = crate::master::tenant_data_dir(&master.cfg, &slug);
    let _ = tokio::fs::remove_dir_all(&dir).await;

    sqlx::query("DELETE FROM tenants WHERE id = ?")
        .bind(tenant_id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        None,
        "tenant.deleted",
        &format!("slug={slug} db={db_name}"),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({ "message": "Organization permanently deleted." })))
}

async fn create(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let name = input.str("name").unwrap_or_default();
    let slug = input.str("slug").unwrap_or_default();
    let admin_email = input.str("admin_email").unwrap_or_default();
    let admin_name = input.str("admin_name").unwrap_or_else(|| "Administrator".into());
    let admin_password = input.str("admin_password");
    let has_custom_pw = admin_password.as_deref().is_some_and(|p| !p.trim().is_empty());
    let plan = input.str("plan").unwrap_or_else(|| "standard".into());
    let send_email = if input.has("send_email") { input.bool("send_email") } else { true };

    let provisioned = provision_tenant(
        &master,
        ProvisionRequest {
            name,
            slug,
            admin_email,
            admin_name,
            admin_password,
            plan,
            must_change_password: !has_custom_pw,
        },
    )
    .await?;

    let mut email_sent = false;
    if send_email {
        let e = crate::util::escape_html;
        let url_esc = e(&provisioned.workspace_url);
        let body = format!(
            "<p style='margin:0 0 18px'>Your workspace for <strong style='color:#f8fafc'>{}</strong> is ready.</p>
             <div style='background-color:#0b1220;border:1px solid #1d4ed8;border-radius:10px;padding:16px 18px;margin:0 0 22px'>
               <p style='margin:0 0 10px;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Workspace URL</strong><br /><a href='{url_esc}' style='color:#60a5fa;word-break:break-all'>{url_esc}</a></p>
               <p style='margin:0 0 10px;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Admin Email</strong><br /><span style='color:#f8fafc'>{}</span></p>
               <p style='margin:0;font-size:13px;color:#94a3b8'><strong style='color:#e2e8f0'>Temporary Password</strong><br /><code style='display:inline-block;margin-top:4px;background:#1e293b;color:#f8fafc;padding:4px 8px;border-radius:6px;font-family:monospace'>{}</code></p>
             </div>
             <p style='margin:0 0 18px'>
               <a href='{url_esc}' style='display:inline-block;background:#2563eb;color:#ffffff;text-decoration:none;font-weight:600;font-size:14px;padding:11px 22px;border-radius:8px'>Open Workspace</a>
             </p>
             <p style='margin:0;font-size:13px;color:#94a3b8'>Please sign in, complete your restaurant onboarding, and update your password.</p>",
            e(&provisioned.name),
            e(&provisioned.admin_email),
            e(&provisioned.admin_password)
        );
        let html = mailer::render_platform_email(&master.cfg, "Welcome to SwaadDesk", Some(&provisioned.name), &body);
        match mailer::send_platform_mail(
            &master.cfg,
            &provisioned.admin_email,
            &format!("Your {} workspace is ready", provisioned.name),
            &html,
        )
        .await
        {
            Ok(sent) => email_sent = sent,
            Err(e) => tracing::warn!(error = %e, "failed to send organization welcome email"),
        }
    }

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        Some(provisioned.id),
        "tenant.created",
        &format!("slug={} db={}", provisioned.slug, provisioned.db_name),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({
        "message": "Organization workspace created.",
        "tenant": {
            "id": provisioned.id,
            "uuid": provisioned.uuid,
            "slug": provisioned.slug,
            "name": provisioned.name,
            "db_name": provisioned.db_name,
            "admin_email": provisioned.admin_email,
            "workspace_url": provisioned.workspace_url,
            "status": "active",
        },
        "temporary_password": provisioned.admin_password,
        "email_sent": email_sent,
    })))
}

async fn set_status(
    State(master): State<MasterState>,
    user: SuperAdminUser,
    headers: HeaderMap,
    Path(uuid): Path<String>,
    input: Input,
) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let status = input.str("status").unwrap_or_default();
    if status != "active" && status != "suspended" {
        return Err(AppError::field("status", "Status must be 'active' or 'suspended'."));
    }

    let row = sqlx::query("SELECT id, slug FROM tenants WHERE uuid = ? LIMIT 1")
        .bind(&uuid)
        .fetch_optional(mdb)
        .await
        .map_err(anyhow::Error::from)?
        .ok_or_else(AppError::not_found)?;

    let tenant_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
    let slug: String = row.try_get("slug").map_err(anyhow::Error::from)?;

    sqlx::query("UPDATE tenants SET status = ?, updated_at = NOW() WHERE id = ?")
        .bind(&status)
        .bind(tenant_id)
        .execute(mdb)
        .await
        .map_err(anyhow::Error::from)?;

    master.tenant_cache.invalidate(&slug);

    let ip = crate::activity::client_ip(&headers);
    audit_log(
        mdb,
        Some(user.id),
        Some(tenant_id),
        "tenant.status_changed",
        &format!("slug={slug} status={status}"),
        Some(&ip),
    )
    .await;

    Ok(Json(json!({ "message": "Workspace status updated.", "status": status })))
}

async fn audit_logs(State(master): State<MasterState>, _user: SuperAdminUser) -> AppResult<Json<Value>> {
    let mdb = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let rows = sqlx::query(
        "SELECT l.id, l.action, l.details, l.ip, l.created_at, a.email AS admin_email, t.slug AS tenant_slug
         FROM platform_audit_logs l
         LEFT JOIN super_admins a ON a.id = l.super_admin_id
         LEFT JOIN tenants t ON t.id = l.tenant_id
         ORDER BY l.id DESC LIMIT 100",
    )
    .fetch_all(mdb)
    .await
    .map_err(anyhow::Error::from)?;

    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "id": r.try_get::<u64, _>("id").unwrap_or(0),
                "action": r.try_get::<String, _>("action").unwrap_or_default(),
                "details": r.try_get::<Option<String>, _>("details").unwrap_or(None),
                "ip": r.try_get::<Option<String>, _>("ip").unwrap_or(None),
                "admin_email": r.try_get::<Option<String>, _>("admin_email").unwrap_or(None),
                "tenant_slug": r.try_get::<Option<String>, _>("tenant_slug").unwrap_or(None),
                "created_at": r.try_get::<Option<chrono::NaiveDateTime>, _>("created_at").ok().flatten().map(|d| d.to_string()),
            })
        })
        .collect();

    Ok(Json(json!({ "items": items })))
}
