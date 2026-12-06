//! Staff accounts (People > Users) and the user JSON shared by the account
//! and sign-in routes.

use crate::master::MasterState;
pub mod rules;

use crate::{
    auth::AuthUser,
    db::RowExt,
    error::{AppError, AppResult, Errors},
    input::Input,
    query::{paged, Sql},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::get,
    Json, Router,
};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

pub fn router() -> Router<MasterState> {
    let demo = || axum::middleware::from_fn(crate::middleware::demo_mode);
    Router::new()
        .route("/admin/users", get(index).post(store))
        .route("/admin/users/user/roles", get(user_roles))
        .route("/admin/users/{id}", get(show))
        .route("/admin/users/{id}", axum::routing::put(update).patch(update).delete(destroy).route_layer(demo()))
        .route("/admin/users/{id}/resend-invite", axum::routing::post(resend_invite).route_layer(demo()))
}

const PERM: &[&str] = &["manage_users"];

pub fn gravatar(email: &str) -> String {
    format!("https://www.gravatar.com/avatar/{}?s=80&d=retro", rules::md5_hex(email.trim().to_lowercase().as_bytes()))
}

pub fn per_day_salary(salary_type: &str, salary_amount: f64, working_days: i64) -> f64 {
    if salary_amount <= 0.0 {
        return 0.0;
    }
    if salary_type == "daily" {
        crate::util::round(salary_amount, 2)
    } else {
        let days = working_days.max(1) as f64;
        crate::util::round(salary_amount / days, 2)
    }
}

fn user_json(state: &AppState, s: &crate::settings::Settings, u: &Map<String, Value>, role: Value) -> Value {
    let avatar = match u.opt_str("avatar").filter(|a| !a.is_empty()) {
        Some(a) => state.storage_url(&a),
        None => "gravatar".to_string(),
    };
    let salary_type = u.opt_str("salary_type").unwrap_or_else(|| "monthly".to_string());
    let salary_amount = u.f64("salary_amount");
    let working_days = u.opt_i64("working_days_per_month").unwrap_or(26).max(1);
    json!({
        "id": u.val("id"),
        "name": u.val("name"),
        "email": u.val("email"),
        "phone": u.val("phone"),
        "address": u.val("address"),
        "company_address": null,
        "company_name": null,
        "avatar": avatar,
        "gravatar": gravatar(&u.str("email")),
        "role": role,
        "role_id": u.val("role_id"),
        "status": u.bool("status"),
        "must_change_password": u.bool("must_change_password"),
        "salary_type": salary_type,
        "salary_amount": salary_amount,
        "working_days_per_month": working_days,
        "per_day_salary": per_day_salary(&salary_type, salary_amount, working_days),
        "created_at": s.fmt_value(&u.val("created_at")),
        "updated_at": s.fmt_value(&u.val("updated_at")),
    })
}

/// Users as JSON (never with password or tokens), roles loaded in one query.
pub async fn user_list(state: &AppState, rows: &[Map<String, Value>]) -> AppResult<Vec<Value>> {
    let s = state.settings.get().await;
    let mut role_ids: Vec<i64> = rows.iter().map(|r| r.i64("role_id")).collect();
    role_ids.sort_unstable();
    role_ids.dedup();
    let mut roles: HashMap<i64, Map<String, Value>> = HashMap::new();
    if !role_ids.is_empty() {
        let mut q = Sql::new("SELECT * FROM user_roles WHERE 1=1");
        q.and_in("id", role_ids.iter().copied());
        for r in q.fetch_all(&state.db).await? {
            roles.insert(r.i64("id"), r);
        }
    }
    let counts = super::roles::user_counts(state, &role_ids).await?;
    Ok(rows
        .iter()
        .map(|u| {
            let rid = u.i64("role_id");
            let role =
                roles.get(&rid).map(|r| super::roles::role_json(&s, r, counts.get(&rid).copied().unwrap_or(0))).unwrap_or(Value::Null);
            user_json(state, &s, u, role)
        })
        .collect())
}

pub async fn user_resource(state: &AppState, row: &Map<String, Value>) -> AppResult<Value> {
    Ok(user_list(state, std::slice::from_ref(row)).await?.pop().unwrap_or(Value::Null))
}

/// Fresh users row by id.
pub async fn load(state: &AppState, id: i64) -> AppResult<Map<String, Value>> {
    Sql::new("SELECT * FROM users WHERE id = ?").push_args("", [id]).fetch_optional(&state.db).await?.ok_or_else(AppError::not_found)
}

async fn find(state: &AppState, id: &str) -> AppResult<Map<String, Value>> {
    load(state, id.parse().map_err(|_| AppError::not_found())?).await
}

async fn index(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let s = state.settings.get().await;
    let mut q = Sql::new("SELECT * FROM users WHERE 1=1");
    if let Some(search) = input.opt_str("search") {
        let p = s.search_pattern(&search);
        q.push_args(" AND (name LIKE ? OR email LIKE ?)", [p.clone(), p]);
    }
    if let Some(role) = input.opt_str("role").or_else(|| input.opt_str("role_id")) {
        q.and("role_id = ?", role);
    }
    let (col, dir) = input.sort(
        &["id", "name", "email", "phone", "address", "status", "role_id", "email_verified_at", "created_at", "updated_at"],
        "created_at",
        "asc",
    );
    q.push(&format!(" ORDER BY `{col}` {dir}"));
    let (rows, p) = q.paginate(&state.db, input.page(10)).await?;
    Ok(Json(paged(user_list(&state, &rows).await?, p)))
}

async fn check_email(state: &AppState, input: &Input, e: &mut Errors, except: Option<i64>) -> AppResult<()> {
    match input.opt_str("email") {
        None => e.add("email", rules::required_msg("email")),
        Some(m) => {
            if !rules::is_email(&m) {
                e.add("email", rules::email_msg("email"));
            }
            if rules::len(&m) > 255 {
                e.add("email", rules::max_msg("email", 255));
            }
            if !e.has("email") && rules::taken(&state.db, "users", "email", &m, except).await? {
                e.add("email", rules::taken_msg("email"));
            }
        }
    }
    Ok(())
}

/// Checks of the create form (`except` = None) and the edit form, in the
/// field order of the previous API so the first message matches.
async fn check_fields(state: &AppState, input: &Input, except: Option<i64>) -> AppResult<()> {
    let mut e = Errors::default();
    match input.opt_str("name") {
        None => e.add("name", rules::required_msg("name")),
        Some(n) if rules::len(&n) > 255 => e.add("name", rules::max_msg("name", 255)),
        _ => {}
    }
    if except.is_some() {
        check_email(state, input, &mut e, except).await?;
    }
    match input.get("status") {
        None => e.add("status", rules::required_msg("status")),
        Some(v) if !rules::is_boolean(v) => e.add("status", "The status field must be true or false."),
        _ => {}
    }
    if except.is_none() && !input.bool("send_invite") {
        match input.str("password") {
            None => e.add("password", rules::required_msg("password")),
            Some(p) if rules::len(&p) < 6 => e.add("password", rules::min_msg("password", 6)),
            _ => {}
        }
    } else if except.is_none() {
        if let Some(p) = input.str("password").filter(|p| !p.is_empty()) {
            if rules::len(&p) < 6 {
                e.add("password", rules::min_msg("password", 6));
            }
        }
    }
    match input.opt_str("role_id") {
        None => e.add("role_id", rules::required_msg("role_id")),
        Some(r) => {
            let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM user_roles WHERE id = ?").bind(&r).fetch_one(&state.db).await?;
            if n == 0 {
                e.add("role_id", rules::invalid_msg("role_id"));
            }
        }
    }
    if except.is_none() {
        check_email(state, input, &mut e, None).await?;
    }
    e.check()
}

/// The unrestricted admin role, or a role marked as a system base role.
async fn protected_role(state: &AppState, role_id: i64) -> AppResult<bool> {
    if crate::auth::is_super_role(role_id) {
        return Ok(true);
    }
    let primary: Option<bool> =
        sqlx::query_scalar("SELECT is_primary FROM user_roles WHERE id = ?").bind(role_id).fetch_optional(&state.db).await?;
    Ok(primary.unwrap_or(false))
}

/// Only an admin may hand out, or manage holders of, a protected role.
async fn check_role_access(state: &AppState, user: &AuthUser, role_id: i64) -> AppResult<()> {
    if !user.is_super() && protected_role(state, role_id).await? {
        return Err(AppError::forbidden("You do not have permission to do this."));
    }
    Ok(())
}

fn input_role(input: &Input) -> i64 {
    input.str("role_id").and_then(|r| r.trim().parse().ok()).unwrap_or(0)
}

async fn send_employee_invite_email(
    state: &AppState,
    email: &str,
    name: &str,
    role_name: &str,
    temp_password: &str,
) -> bool {
    let s = state.settings.get().await;
    let org_name = s.str("app_name");
    let login_url = if let Some(slug) = &state.tenant_slug {
        super::super_admin::provision::workspace_url(&state.cfg, slug)
    } else {
        state.cfg.app_url.clone()
    };
    let e = crate::util::escape_html;
    let html = format!(
        "<h2>You have been invited to {}</h2>
         <p>Hello {},</p>
         <p>An administrator has created your staff account with the role <strong>{}</strong>.</p>
         <p><strong>Workspace Login:</strong> <a href=\"{}\">{}</a></p>
         <p><strong>Email:</strong> {}</p>
         <p><strong>Temporary Password:</strong> <code>{}</code></p>
         <p>Please sign in and update your password from My Account.</p>",
        e(&org_name),
        e(name),
        e(role_name),
        e(&login_url),
        e(&login_url),
        e(email),
        e(temp_password)
    );
    let subject = format!("Invitation to {org_name} ({role_name})");
    if crate::notify::send_mail(state, email, &subject, &html).await.is_ok() {
        return true;
    }
    super::super_admin::mailer::send_platform_mail(&state.cfg, email, &subject, &html)
        .await
        .unwrap_or(false)
}

async fn store(state: AppState, user: AuthUser, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    check_fields(&state, &input, None).await?;
    check_role_access(&state, &user, input_role(&input)).await?;
    let name = input.string("name");
    let email = input.string("email");
    let send_invite = input.bool("send_invite");
    let raw_password = input
        .str("password")
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| crate::util::random_string(12));
    let hash = crate::auth::hash_password(&raw_password)?;
    let must_change = if send_invite { 1 } else { 0 };
    let salary_type = match input.opt_str("salary_type").as_deref() {
        Some("daily") => "daily",
        _ => "monthly",
    };
    let salary_amount = input.f64("salary_amount").unwrap_or(0.0).max(0.0);
    let working_days = input.i64("working_days_per_month").unwrap_or(26).clamp(1, 31);
    let now = state.settings.get().await.now();
    let res = sqlx::query(
        "INSERT INTO users (name, email, password, role_id, status, must_change_password, salary_type, salary_amount, working_days_per_month, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&name)
    .bind(&email)
    .bind(&hash)
    .bind(input.string("role_id"))
    .bind(rules::bool_value(&input.val("status")))
    .bind(must_change)
    .bind(salary_type)
    .bind(salary_amount)
    .bind(working_days)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;
    crate::activity::log(&state, &user, &headers, &state.t("New user added successfully").await, Some(&name)).await;
    let row = load(&state, res.last_insert_id() as i64).await?;
    let user_val = user_resource(&state, &row).await?;
    let role_name = user_val
        .get("role")
        .and_then(|r| r.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Staff")
        .to_string();
    let email_sent = if send_invite {
        send_employee_invite_email(&state, &email, &name, &role_name, &raw_password).await
    } else {
        false
    };
    Ok(Json(json!({
        "message": state.t("Data saved successfully").await,
        "user": user_val,
        "email_sent": email_sent,
        "temporary_password": if send_invite { Value::String(raw_password) } else { Value::Null },
    })))
}

async fn resend_invite(state: AppState, user: AuthUser, headers: HeaderMap, Path(id): Path<String>) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let row = find(&state, &id).await?;
    let uid = row.i64("id");
    check_role_access(&state, &user, row.i64("role_id")).await?;
    let temp_password = crate::util::random_string(12);
    let hash = crate::auth::hash_password(&temp_password)?;
    let now = state.settings.get().await.now();
    sqlx::query("UPDATE users SET password = ?, must_change_password = 1, updated_at = ? WHERE id = ?")
        .bind(&hash)
        .bind(now)
        .bind(uid)
        .execute(&state.db)
        .await?;
    let user_val = user_resource(&state, &row).await?;
    let role_name = user_val
        .get("role")
        .and_then(|r| r.get("name"))
        .and_then(|n| n.as_str())
        .unwrap_or("Staff")
        .to_string();
    let email = row.str("email");
    let name = row.str("name");
    let email_sent = send_employee_invite_email(&state, &email, &name, &role_name, &temp_password).await;
    crate::activity::log(&state, &user, &headers, "Resent employee invitation", Some(&email)).await;
    Ok(Json(json!({
        "message": if email_sent { "Invitation email sent." } else { "Temporary password generated." },
        "email_sent": email_sent,
        "temporary_password": temp_password,
    })))
}

async fn show(state: AppState, user: AuthUser, Path(id): Path<String>) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let row = find(&state, &id).await?;
    if row.i64("id") == user.id {
        return Err(AppError::not_acceptable("Can not edit your user from the user manager"));
    }
    check_role_access(&state, &user, row.i64("role_id")).await?;
    Ok(Json(user_resource(&state, &row).await?))
}

async fn update(
    state: AppState,
    user: AuthUser,
    headers: HeaderMap,
    Path(id): Path<String>,
    input: Input,
) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let row = find(&state, &id).await?;
    let id = row.i64("id");
    check_role_access(&state, &user, row.i64("role_id")).await?;
    check_fields(&state, &input, Some(id)).await?;
    check_role_access(&state, &user, input_role(&input)).await?;
    let name = input.string("name");
    let status = rules::bool_value(&input.val("status"));
    let role_id = input.string("role_id");
    let salary_type = match input.opt_str("salary_type").as_deref() {
        Some("daily") => "daily",
        _ => "monthly",
    };
    let salary_amount = input.f64("salary_amount").unwrap_or(row.f64("salary_amount")).max(0.0);
    let working_days = input
        .i64("working_days_per_month")
        .unwrap_or_else(|| row.opt_i64("working_days_per_month").unwrap_or(26))
        .clamp(1, 31);
    let now = state.settings.get().await.now();
    let mut tx = state.db.begin().await?;
    sqlx::query("UPDATE users SET name = ?, email = ?, status = ?, role_id = ?, salary_type = ?, salary_amount = ?, working_days_per_month = ?, updated_at = ? WHERE id = ?")
        .bind(&name)
        .bind(input.string("email"))
        .bind(status)
        .bind(&role_id)
        .bind(salary_type)
        .bind(salary_amount)
        .bind(working_days)
        .bind(now)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    // Deactivating the user or changing their role signs them out everywhere
    if ends_sessions(&row, status, &role_id) {
        sqlx::query("DELETE FROM personal_access_tokens WHERE tokenable_type = ? AND tokenable_id = ?")
            .bind(crate::auth::TOKENABLE_USER)
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    crate::activity::log(&state, &user, &headers, &state.t("User updated successfully").await, Some(&name)).await;
    Ok(Json(json!({ "message": state.t("Data updated successfully").await })))
}

/// Whether saving the edit form must end the user's open sessions.
fn ends_sessions(old: &Map<String, Value>, status: bool, role_id: &str) -> bool {
    !status || role_id.trim().parse::<i64>().ok() != Some(old.i64("role_id"))
}

async fn destroy(state: AppState, user: AuthUser, headers: HeaderMap, Path(id): Path<String>) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let row = find(&state, &id).await?;
    let id = row.i64("id");
    if id == user.id {
        return Err(AppError::not_acceptable("You can not delete your own user"));
    }
    check_role_access(&state, &user, row.i64("role_id")).await?;
    let mut tx = state.db.begin().await?;
    let result: Result<(), sqlx::Error> = async {
        // The user's cash books go with the user, with the sales recorded in them
        sqlx::query("DELETE s FROM sales s JOIN cash_books c ON c.id = s.cash_book_id WHERE c.user_id = ?")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM cash_books WHERE user_id = ?").bind(id).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM personal_access_tokens WHERE tokenable_type = ? AND tokenable_id = ?")
            .bind(crate::auth::TOKENABLE_USER)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM users WHERE id = ?").bind(id).execute(&mut *tx).await?;
        Ok(())
    }
    .await;
    match result {
        Ok(()) => tx.commit().await?,
        Err(err) => {
            let _ = tx.rollback().await;
            let fk = err.as_database_error().map(|d| matches!(d.kind(), sqlx::error::ErrorKind::ForeignKeyViolation)).unwrap_or(false);
            if fk {
                return Err(AppError::not_acceptable(
                    "This user has orders or expenses recorded and can not be removed. Deactivate the user instead.",
                ));
            }
            return Err(err.into());
        }
    }
    crate::activity::log(&state, &user, &headers, &state.t("User removed successfully").await, Some(&row.str("name"))).await;
    Ok(Json(json!({ "message": state.t("Data removed successfully").await })))
}

async fn user_roles(state: AppState, user: AuthUser) -> AppResult<Json<Value>> {
    user.require(PERM)?;
    let rows = Sql::new("SELECT * FROM user_roles").fetch_all(&state.db).await?;
    Ok(Json(Value::Array(super::roles::role_list(&state, &rows).await?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_end_on_deactivation_or_role_change() {
        let old: Map<String, Value> = serde_json::from_value(json!({ "role_id": 3, "status": 1 })).unwrap();
        assert!(!ends_sessions(&old, true, "3"));
        assert!(ends_sessions(&old, false, "3"));
        assert!(ends_sessions(&old, true, "4"));
        assert!(ends_sessions(&old, true, ""));
    }
}
