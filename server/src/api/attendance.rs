//! Daily staff attendance & automatic labor cost calculation.
//! Staff can self check-in ("Working Today") when logging in, and managers
//! can mark Present / Absent for kitchen/waiter staff without a terminal.

use crate::{
    auth::AuthUser,
    db::RowExt,
    error::{AppError, AppResult},
    input::Input,
    master::MasterState,
    query::Sql,
    state::AppState,
};
use axum::{
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use uuid::Uuid;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/admin/attendance", get(index))
        .route("/admin/attendance/me", get(me))
        .route("/admin/attendance/check-in", post(check_in))
        .route("/admin/attendance/mark", post(mark))
}

fn work_date_str(s: &crate::settings::Settings, input: Option<&Input>) -> String {
    if let Some(d) = input.and_then(|i| i.opt_str("date")).filter(|d| d.len() == 10) {
        return d;
    }
    s.now().date().format("%Y-%m-%d").to_string()
}

pub async fn daily_labor_cost<'e, E>(exec: E, date: &str) -> AppResult<(f64, i64)>
where
    E: sqlx::Executor<'e, Database = sqlx::MySql>,
{
    let raw = sqlx::query(
        "SELECT COALESCE(SUM(daily_cost), 0) AS total_cost, COALESCE(SUM(status = 'present'), 0) AS present_count
         FROM staff_attendance WHERE work_date = ? AND status = 'present'",
    )
    .bind(date)
    .fetch_optional(exec)
    .await?;
    let row = raw.map(|r| crate::db::row_json(&r)).unwrap_or_default();
    Ok((crate::util::round(row.f64("total_cost"), 2), row.i64("present_count")))
}

async fn index(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    user.require(&["manage_users", "pos_portal"])?;
    let s = state.settings.get().await;
    let date = work_date_str(&s, Some(&input));

    let users = Sql::new(
        "SELECT u.id, u.name, u.email, u.salary_type, u.salary_amount, u.working_days_per_month, r.name AS role_name
         FROM users u
         LEFT JOIN user_roles r ON r.id = u.role_id
         WHERE u.status = 1
         ORDER BY u.name ASC",
    )
    .fetch_all(&state.db)
    .await?;

    let mut att_q = Sql::new("SELECT * FROM staff_attendance WHERE 1=1");
    att_q.and("work_date = ?", date.clone());
    let att_rows = att_q.fetch_all(&state.db).await?;
    let by_user: HashMap<i64, serde_json::Map<String, Value>> = att_rows.into_iter().map(|r| (r.i64("user_id"), r)).collect();

    let mut total_labor_cost = 0.0;
    let mut present_count = 0_i64;
    let mut staff = Vec::with_capacity(users.len());

    for u in users {
        let uid = u.i64("id");
        let salary_type = u.opt_str("salary_type").unwrap_or_else(|| "monthly".to_string());
        let salary_amount = u.f64("salary_amount");
        let working_days = u.opt_i64("working_days_per_month").unwrap_or(26).max(1);
        let per_day = super::users::per_day_salary(&salary_type, salary_amount, working_days);
        let att = by_user.get(&uid);
        let status = att.and_then(|a| a.opt_str("status")).unwrap_or_else(|| "absent".to_string());
        let daily_cost = if status == "present" {
            let snap = att.map(|a| a.f64("daily_cost")).unwrap_or(0.0);
            if snap > 0.0 { snap } else { per_day }
        } else {
            0.0
        };
        if status == "present" {
            present_count += 1;
            total_labor_cost += daily_cost;
        }
        staff.push(json!({
            "user_id": uid,
            "name": u.val("name"),
            "email": u.val("email"),
            "role_name": u.val("role_name"),
            "salary_type": salary_type,
            "salary_amount": salary_amount,
            "working_days_per_month": working_days,
            "per_day_salary": per_day,
            "status": status,
            "check_in_at": att.map(|a| s.fmt_value(&a.val("check_in_at"))).unwrap_or(Value::Null),
            "check_out_at": att.map(|a| s.fmt_value(&a.val("check_out_at"))).unwrap_or(Value::Null),
            "daily_cost": crate::util::round(daily_cost, 2),
            "notes": att.map(|a| a.val("notes")).unwrap_or(Value::Null),
        }));
    }

    Ok(Json(json!({
        "date": date,
        "total_labor_cost": crate::util::round(total_labor_cost, 2),
        "present_count": present_count,
        "staff": staff,
    })))
}

async fn me(state: AppState, user: AuthUser) -> AppResult<Json<Value>> {
    let s = state.settings.get().await;
    let date = work_date_str(&s, None);
    let mut q = Sql::new("SELECT * FROM staff_attendance WHERE 1=1");
    q.and("user_id = ?", user.id);
    q.and("work_date = ?", date.clone());
    q.push(" LIMIT 1");
    let att = q.fetch_optional(&state.db).await?;
    let status = att.as_ref().and_then(|a| a.opt_str("status")).unwrap_or_else(|| "absent".to_string());
    Ok(Json(json!({
        "date": date,
        "status": status,
        "checked_in": status == "present",
        "check_in_at": att.as_ref().map(|a| s.fmt_value(&a.val("check_in_at"))).unwrap_or(Value::Null),
        "check_out_at": att.as_ref().map(|a| s.fmt_value(&a.val("check_out_at"))).unwrap_or(Value::Null),
    })))
}

async fn check_in(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    let s = state.settings.get().await;
    let now = s.now();
    let date = work_date_str(&s, None);
    let action = input.opt_str("action").unwrap_or_else(|| "check_in".to_string());

    let mut uq = Sql::new("SELECT salary_type, salary_amount, working_days_per_month FROM users WHERE 1=1");
    uq.and("id = ?", user.id);
    uq.push(" LIMIT 1");
    let urow = uq
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(AppError::not_found)?;
    let salary_type = urow.opt_str("salary_type").unwrap_or_else(|| "monthly".to_string());
    let per_day = super::users::per_day_salary(
        &salary_type,
        urow.f64("salary_amount"),
        urow.opt_i64("working_days_per_month").unwrap_or(26),
    );

    if action == "check_out" {
        sqlx::query("UPDATE staff_attendance SET check_out_at = ?, updated_at = ? WHERE user_id = ? AND work_date = ?")
            .bind(now)
            .bind(now)
            .bind(user.id)
            .bind(&date)
            .execute(&state.db)
            .await?;
        return Ok(Json(json!({ "message": "Clocked out for today.", "status": "present", "checked_in": true })));
    }

    let uuid = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO staff_attendance (uuid, user_id, work_date, status, check_in_at, daily_cost, marked_by, created_at, updated_at)
         VALUES (?, ?, ?, 'present', ?, ?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE status = 'present', check_in_at = COALESCE(check_in_at, VALUES(check_in_at)), daily_cost = VALUES(daily_cost), updated_at = VALUES(updated_at)",
    )
    .bind(&uuid)
    .bind(user.id)
    .bind(&date)
    .bind(now)
    .bind(per_day)
    .bind(user.id)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "message": "Marked as working today.",
        "date": date,
        "status": "present",
        "checked_in": true,
        "daily_cost": per_day,
    })))
}

async fn mark(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    user.require(&["manage_users", "pos_portal"])?;
    let target_id = input.i64("user_id").ok_or_else(|| AppError::field("user_id", "The user_id field is required."))?;
    let status = match input.opt_str("status").as_deref() {
        Some("present") => "present",
        _ => "absent",
    };
    let s = state.settings.get().await;
    let now = s.now();
    let date = work_date_str(&s, Some(&input));
    let notes = input.opt_str("notes").map(|n| n.chars().take(255).collect::<String>());

    let mut uq = Sql::new("SELECT salary_type, salary_amount, working_days_per_month FROM users WHERE 1=1");
    uq.and("id = ?", target_id);
    uq.push(" LIMIT 1");
    let urow = uq
        .fetch_optional(&state.db)
        .await?
        .ok_or_else(AppError::not_found)?;
    let salary_type = urow.opt_str("salary_type").unwrap_or_else(|| "monthly".to_string());
    let per_day = super::users::per_day_salary(
        &salary_type,
        urow.f64("salary_amount"),
        urow.opt_i64("working_days_per_month").unwrap_or(26),
    );
    let daily_cost = if status == "present" { per_day } else { 0.0 };
    let check_in_at = if status == "present" { Some(now) } else { None };
    let uuid = Uuid::new_v4().to_string();

    sqlx::query(
        "INSERT INTO staff_attendance (uuid, user_id, work_date, status, check_in_at, daily_cost, notes, marked_by, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON DUPLICATE KEY UPDATE status = VALUES(status), check_in_at = COALESCE(check_in_at, VALUES(check_in_at)), daily_cost = VALUES(daily_cost), notes = VALUES(notes), marked_by = VALUES(marked_by), updated_at = VALUES(updated_at)",
    )
    .bind(&uuid)
    .bind(target_id)
    .bind(&date)
    .bind(status)
    .bind(check_in_at)
    .bind(daily_cost)
    .bind(notes)
    .bind(user.id)
    .bind(now)
    .bind(now)
    .execute(&state.db)
    .await?;

    Ok(Json(json!({
        "message": "Attendance updated.",
        "user_id": target_id,
        "date": date,
        "status": status,
        "daily_cost": daily_cost,
    })))
}
