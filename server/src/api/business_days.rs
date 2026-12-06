//! Business Day lifecycle (Open Day, live Z-Report metrics, Close for Today,
//! Cash Reconciliation, and automated End-of-Day HTML email to Admin).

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
    http::HeaderMap,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/admin/business-day/current", get(current))
        .route("/admin/business-day/open", post(open_day))
        .route("/admin/business-day/close", post(close_day))
        .route("/admin/business-day/history", get(history))
}

#[derive(Default)]
struct ZMetrics {
    date: String,
    order_count: i64,
    in_progress_orders: i64,
    total_sales: f64,
    cash_sales: f64,
    digital_sales: f64,
    room_charge_sales: f64,
    tax_amount: f64,
    discount_amount: f64,
    ingredient_cost: f64,
    expense_cost: f64,
    labor_cost: f64,
    present_staff_count: i64,
    open_registers_count: i64,
    registers_opening_sum: f64,
    dine_in_sales: f64,
    pickup_sales: f64,
    delivery_sales: f64,
    room_order_sales: f64,
}

fn day_bounds(date: &str) -> AppResult<(String, String)> {
    let d = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .map_err(|_| AppError::field("date", "Invalid business date."))?;
    let next = d.succ_opt().ok_or_else(|| AppError::field("date", "Invalid business date."))?;
    Ok((format!("{d} 00:00:00"), format!("{next} 00:00:00")))
}

async fn compute_metrics(conn: &mut sqlx::MySqlConnection, date: &str) -> AppResult<ZMetrics> {
    let mut m = ZMetrics { date: date.to_string(), ..Default::default() };
    let (start, end) = day_bounds(date)?;

    let sales = crate::db::rows_json(
        &sqlx::query(
            "SELECT s.payable_after_all, s.tax_amount, s.discount_amount, s.cart_total_cost,
                    s.order_type, s.completed_at, s.is_cancelled, s.rejected_at,
                    s.guest_room_reservation_id, pm.title AS pm_title
             FROM sales s
             LEFT JOIN payment_methods pm ON pm.id = s.payment_method_id
             WHERE s.created_at >= ? AND s.created_at < ?",
        )
        .bind(&start)
        .bind(&end)
        .fetch_all(&mut *conn)
        .await?,
    );

    for s in sales {
        let cancelled = s.bool("is_cancelled") || s.opt_str("rejected_at").is_some();
        if cancelled {
            continue;
        }
        let completed = s.opt_str("completed_at").is_some();
        if !completed {
            m.in_progress_orders += 1;
            continue;
        }
        m.order_count += 1;
        let payable = s.f64("payable_after_all");
        m.total_sales += payable;
        m.tax_amount += s.f64("tax_amount");
        m.discount_amount += s.f64("discount_amount");
        m.ingredient_cost += s.f64("cart_total_cost");

        let pm = s.opt_str("pm_title");
        let has_room = s.opt_i64("guest_room_reservation_id").is_some();
        match super::cashbooks::classify_payment(pm.as_deref(), has_room) {
            "cash" => m.cash_sales += payable,
            "room" => m.room_charge_sales += payable,
            _ => m.digital_sales += payable,
        }
        match s.opt_str("order_type").as_deref().unwrap_or("") {
            "dining" => m.dine_in_sales += payable,
            "pickup" => m.pickup_sales += payable,
            "delivery" => m.delivery_sales += payable,
            "room" => m.room_order_sales += payable,
            _ => {}
        }
    }

    let exp_raw = sqlx::query(
        "SELECT COALESCE(SUM(amount), 0) AS total FROM expenses WHERE created_at >= ? AND created_at < ?",
    )
    .bind(&start)
    .bind(&end)
    .fetch_optional(&mut *conn)
    .await?;
    let exp_row = exp_raw.map(|r| crate::db::row_json(&r)).unwrap_or_default();
    m.expense_cost = exp_row.f64("total");

    let (labor, present) = super::attendance::daily_labor_cost(&mut *conn, date).await?;
    m.labor_cost = labor;
    m.present_staff_count = present;

    let reg_raw = sqlx::query(
        "SELECT COALESCE(SUM(closed = 0), 0) AS open_cnt, COALESCE(SUM(opening_amount), 0) AS opening_sum
         FROM cash_books WHERE created_at >= ? AND created_at < ?",
    )
    .bind(&start)
    .bind(&end)
    .fetch_optional(&mut *conn)
    .await?;
    let reg_row = reg_raw.map(|r| crate::db::row_json(&r)).unwrap_or_default();
    m.open_registers_count = reg_row.i64("open_cnt");
    m.registers_opening_sum = reg_row.f64("opening_sum");

    Ok(m)
}

fn round2(v: f64) -> f64 {
    crate::util::round(v, 2)
}

fn fmt_money(s: &crate::settings::Settings, amount: f64) -> String {
    let sym = s.str("currency_symbol");
    let sym = if sym.is_empty() { "$" } else { &sym };
    let val = format!("{:.2}", amount);
    if s.flag("currency_symbol_on_left") {
        format!("{sym}{val}")
    } else {
        format!("{val}{sym}")
    }
}

async fn current(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    user.require(&["cashbooks_report", "overall_sale_report", "pos_portal"])?;
    let s = state.settings.get().await;
    let date = input
        .opt_str("date")
        .filter(|d| d.len() == 10)
        .unwrap_or_else(|| s.now().date().format("%Y-%m-%d").to_string());

    let mut dq = Sql::new("SELECT * FROM business_days WHERE 1=1");
    dq.and("business_date = ?", date.clone());
    dq.push(" LIMIT 1");
    let day = dq.fetch_optional(&state.db).await?;

    let mut conn = state.db.acquire().await?;
    let m = compute_metrics(&mut conn, &date).await?;
    let opening_cash = day
        .as_ref()
        .map(|d| d.f64("opening_cash"))
        .unwrap_or(m.registers_opening_sum);

    let total_cost = round2(m.ingredient_cost + m.expense_cost + m.labor_cost);
    let net_profit = round2(m.total_sales - total_cost);
    let expected_closing_cash = round2(opening_cash + m.cash_sales - m.expense_cost);

    let food_cost_pct = if m.total_sales > 0.0 { round2((m.ingredient_cost / m.total_sales) * 100.0) } else { 0.0 };
    let labor_cost_pct = if m.total_sales > 0.0 { round2((m.labor_cost / m.total_sales) * 100.0) } else { 0.0 };

    let sales_goal = s.row.f64("daily_sales_goal");
    let profit_goal = s.row.f64("daily_profit_goal");
    let food_limit = if s.row.f64("food_cost_limit_pct") > 0.0 { s.row.f64("food_cost_limit_pct") } else { 35.0 };
    let labor_limit = if s.row.f64("labor_cost_limit_pct") > 0.0 { s.row.f64("labor_cost_limit_pct") } else { 25.0 };

    let status = day.as_ref().and_then(|d| d.opt_str("status")).unwrap_or_else(|| "not_opened".to_string());

    Ok(Json(json!({
        "date": date,
        "status": status,
        "business_day": day.as_ref().map(|d| json!({
            "uuid": d.val("uuid"),
            "opened_at": s.fmt_value(&d.val("opened_at")),
            "closed_at": s.fmt_value(&d.val("closed_at")),
            "opening_cash": d.f64("opening_cash"),
            "counted_closing_cash": d.val("counted_closing_cash"),
            "expected_closing_cash": d.val("expected_closing_cash"),
            "cash_variance": d.val("cash_variance"),
            "notes": d.val("notes"),
            "report_emailed_at": s.fmt_value(&d.val("report_emailed_at")),
        })),
        "metrics": {
            "order_count": m.order_count,
            "in_progress_orders": m.in_progress_orders,
            "open_registers_count": m.open_registers_count,
            "opening_cash": round2(opening_cash),
            "expected_closing_cash": expected_closing_cash,
            "total_sales": round2(m.total_sales),
            "cash_sales": round2(m.cash_sales),
            "digital_sales": round2(m.digital_sales),
            "room_charge_sales": round2(m.room_charge_sales),
            "tax_amount": round2(m.tax_amount),
            "discount_amount": round2(m.discount_amount),
            "dine_in_sales": round2(m.dine_in_sales),
            "pickup_sales": round2(m.pickup_sales),
            "delivery_sales": round2(m.delivery_sales),
            "room_order_sales": round2(m.room_order_sales),
            "ingredient_cost": round2(m.ingredient_cost),
            "expense_cost": round2(m.expense_cost),
            "labor_cost": round2(m.labor_cost),
            "present_staff_count": m.present_staff_count,
            "total_cost": total_cost,
            "net_profit": net_profit,
            "food_cost_pct": food_cost_pct,
            "labor_cost_pct": labor_cost_pct,
        },
        "goals": {
            "daily_sales_goal": round2(sales_goal),
            "daily_profit_goal": round2(profit_goal),
            "food_cost_limit_pct": round2(food_limit),
            "labor_cost_limit_pct": round2(labor_limit),
            "eod_report_email": s.row.opt_str("eod_report_email"),
        }
    })))
}

async fn open_day(state: AppState, user: AuthUser, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    user.require(&["cashbooks_report", "pos_portal"])?;
    let s = state.settings.get().await;
    let now = s.now();
    let date = now.date().format("%Y-%m-%d").to_string();
    let opening_cash = round2(input.f64("opening_cash").unwrap_or(0.0).max(0.0));
    let notes = input.opt_str("notes").map(|n| n.chars().take(500).collect::<String>());
    let uuid = Uuid::new_v4().to_string();

    let mut exq = Sql::new("SELECT id, status FROM business_days WHERE 1=1");
    exq.and("business_date = ?", date.clone());
    exq.push(" LIMIT 1");
    if let Some(existing) = exq.fetch_optional(&state.db).await? {
        if existing.opt_str("status").as_deref() == Some("closed") {
            return Err(AppError::unprocessable("Today's business day is already closed."));
        }
        sqlx::query("UPDATE business_days SET opening_cash = ?, notes = ?, updated_at = ? WHERE id = ?")
            .bind(opening_cash)
            .bind(notes)
            .bind(now)
            .bind(existing.i64("id"))
            .execute(&state.db)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO business_days (uuid, business_date, status, opened_by, opened_at, opening_cash, notes, created_at, updated_at)
             VALUES (?, ?, 'open', ?, ?, ?, ?, ?, ?)",
        )
        .bind(&uuid)
        .bind(&date)
        .bind(user.id)
        .bind(now)
        .bind(opening_cash)
        .bind(notes)
        .bind(now)
        .bind(now)
        .execute(&state.db)
        .await?;
    }

    // Ensure the user's POS cash register is also opened with the same opening amount.
    let open_cb: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM cash_books WHERE user_id = ? AND closed = 0 ORDER BY id LIMIT 1",
    )
    .bind(user.id)
    .fetch_optional(&state.db)
    .await?;
    if open_cb.is_none() {
        let cb_uuid = Uuid::new_v4().to_string();
        sqlx::query(
            "INSERT INTO cash_books (uuid, opening_amount, closed, user_id, created_at, updated_at)
             VALUES (?, ?, 0, ?, ?, ?)",
        )
        .bind(&cb_uuid)
        .bind(opening_cash)
        .bind(user.id)
        .bind(now)
        .bind(now)
        .execute(&state.db)
        .await?;
    }

    crate::activity::log(&state, &user, &headers, "Opened business day", Some(&date)).await;
    Ok(Json(json!({ "message": "Business day opened.", "date": date, "opening_cash": opening_cash })))
}

async fn close_day(state: AppState, user: AuthUser, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    user.require(&["cashbooks_report", "pos_portal"])?;
    let s = state.settings.get().await;
    let now = s.now();
    let date = now.date().format("%Y-%m-%d").to_string();
    let (day_start, day_end) = day_bounds(&date)?;

    let mut tx = state.db.begin().await?;
    let existing = sqlx::query("SELECT * FROM business_days WHERE business_date = ? LIMIT 1 FOR UPDATE")
        .bind(&date)
        .fetch_optional(&mut *tx)
        .await?
        .map(|r| crate::db::row_json(&r));
    if existing.as_ref().and_then(|d| d.opt_str("status")).as_deref() == Some("closed") {
        return Err(AppError::unprocessable("Business day is already closed for today."));
    }

    let m = compute_metrics(&mut tx, &date).await?;
    if m.in_progress_orders > 0 {
        return Err(AppError::unprocessable(
            "Please complete or cancel all in-progress orders before closing for today.",
        ));
    }

    let opening_cash = existing
        .as_ref()
        .map(|d| d.f64("opening_cash"))
        .unwrap_or(m.registers_opening_sum);
    let expected_closing_cash = round2(opening_cash + m.cash_sales - m.expense_cost);
    let counted = input.f64("counted_closing_cash").map(round2);
    let cash_variance = counted.map(|c| round2(c - expected_closing_cash));
    let total_cost = round2(m.ingredient_cost + m.expense_cost + m.labor_cost);
    let net_profit = round2(m.total_sales - total_cost);
    let notes = input.opt_str("notes").map(|n| n.chars().take(500).collect::<String>());

    // Close any open cash registers for today so tills and business day stay in sync
    sqlx::query("UPDATE cash_books SET closed = 1, updated_at = ? WHERE closed = 0 AND created_at >= ? AND created_at < ?")
        .bind(now)
        .bind(&day_start)
        .bind(&day_end)
        .execute(&mut *tx)
        .await?;

    let uuid = existing
        .as_ref()
        .and_then(|d| d.opt_str("uuid"))
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    if let Some(ex) = existing {
        sqlx::query(
            "UPDATE business_days SET status = 'closed', closed_by = ?, closed_at = ?, opening_cash = ?,
             counted_closing_cash = ?, expected_closing_cash = ?, cash_variance = ?,
             total_sales = ?, cash_sales = ?, digital_sales = ?, room_charge_sales = ?,
             ingredient_cost = ?, expense_cost = ?, labor_cost = ?, net_profit = ?, notes = COALESCE(?, notes), updated_at = ?
             WHERE id = ?",
        )
        .bind(user.id)
        .bind(now)
        .bind(opening_cash)
        .bind(counted)
        .bind(expected_closing_cash)
        .bind(cash_variance)
        .bind(round2(m.total_sales))
        .bind(round2(m.cash_sales))
        .bind(round2(m.digital_sales))
        .bind(round2(m.room_charge_sales))
        .bind(round2(m.ingredient_cost))
        .bind(round2(m.expense_cost))
        .bind(round2(m.labor_cost))
        .bind(net_profit)
        .bind(&notes)
        .bind(now)
        .bind(ex.i64("id"))
        .execute(&mut *tx)
        .await?;
    } else {
        sqlx::query(
            "INSERT INTO business_days (uuid, business_date, status, opened_by, opened_at, closed_by, closed_at,
             opening_cash, counted_closing_cash, expected_closing_cash, cash_variance,
             total_sales, cash_sales, digital_sales, room_charge_sales,
             ingredient_cost, expense_cost, labor_cost, net_profit, notes, created_at, updated_at)
             VALUES (?, ?, 'closed', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&uuid)
        .bind(&date)
        .bind(user.id)
        .bind(now)
        .bind(user.id)
        .bind(now)
        .bind(opening_cash)
        .bind(counted)
        .bind(expected_closing_cash)
        .bind(cash_variance)
        .bind(round2(m.total_sales))
        .bind(round2(m.cash_sales))
        .bind(round2(m.digital_sales))
        .bind(round2(m.room_charge_sales))
        .bind(round2(m.ingredient_cost))
        .bind(round2(m.expense_cost))
        .bind(round2(m.labor_cost))
        .bind(net_profit)
        .bind(&notes)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;

    // Resolve recipient(s) for End-of-Day email
    let recipient = match s.row.opt_str("eod_report_email").filter(|e| !e.trim().is_empty()) {
        Some(e) => e,
        None => {
            let admin_email: Option<String> = sqlx::query_scalar(
                "SELECT email FROM users WHERE role_id = 1 AND status = 1 ORDER BY id ASC LIMIT 1",
            )
            .fetch_optional(&state.db)
            .await?;
            admin_email.unwrap_or_else(|| user.user.str("email"))
        }
    };

    let org_name = s.str("app_name");
    let food_pct = if m.total_sales > 0.0 { round2((m.ingredient_cost / m.total_sales) * 100.0) } else { 0.0 };
    let labor_pct = if m.total_sales > 0.0 { round2((m.labor_cost / m.total_sales) * 100.0) } else { 0.0 };
    let food_limit = if s.row.f64("food_cost_limit_pct") > 0.0 { s.row.f64("food_cost_limit_pct") } else { 35.0 };
    let labor_limit = if s.row.f64("labor_cost_limit_pct") > 0.0 { s.row.f64("labor_cost_limit_pct") } else { 25.0 };
    let sales_goal = s.row.f64("daily_sales_goal");
    let profit_goal = s.row.f64("daily_profit_goal");

    let variance_line = match (counted, cash_variance) {
        (Some(c), Some(v)) => format!(
            "<tr><td>Counted Closing Cash</td><td align='right'><strong>{}</strong></td></tr>
             <tr><td>Cash Variance (Over/Short)</td><td align='right'>{}</td></tr>",
            fmt_money(&s, c),
            fmt_money(&s, v)
        ),
        _ => String::new(),
    };

    let org_esc = crate::util::escape_html(&org_name);
    let closer_esc = crate::util::escape_html(&user.user.str("name"));
    let subject = format!("[{org_name}] End-of-Day Z-Report — {date}");
    let html = format!(
        "<div style='font-family:sans-serif;max-width:600px;margin:auto;color:#1e293b'>
          <h2>{org_esc} — End-of-Day Z-Report ({date})</h2>
          <p>Closed by <strong>{}</strong></p>
          <table width='100%' cellpadding='6' cellspacing='0' style='border-collapse:collapse;border:1px solid #e2e8f0'>
            <tr style='background:#f8fafc'><th align='left'>Revenue & Tenders</th><th align='right'>Amount</th></tr>
            <tr><td>Completed Orders</td><td align='right'>{}</td></tr>
            <tr><td>Cash Sales</td><td align='right'>{}</td></tr>
            <tr><td>UPI / Card / Digital Sales</td><td align='right'>{}</td></tr>
            <tr><td>Hotel Room Charges</td><td align='right'>{}</td></tr>
            <tr style='background:#f1f5f9'><td><strong>Total Sales</strong></td><td align='right'><strong>{}</strong></td></tr>
            <tr style='background:#f8fafc'><th align='left'>Costs & Labor</th><th align='right'>Amount</th></tr>
            <tr><td>Ingredient / COGS Cost ({food_pct:.1}% vs {food_limit:.0}% limit)</td><td align='right'>{}</td></tr>
            <tr><td>Operating Expenses</td><td align='right'>{}</td></tr>
            <tr><td>Staff Labor Cost ({} present · {labor_pct:.1}% vs {labor_limit:.0}% limit)</td><td align='right'>{}</td></tr>
            <tr style='background:#f1f5f9'><td><strong>Net Profit</strong></td><td align='right'><strong>{}</strong></td></tr>
            <tr style='background:#f8fafc'><th align='left'>Cash Drawer</th><th align='right'>Amount</th></tr>
            <tr><td>Opening Cash</td><td align='right'>{}</td></tr>
            <tr><td>Expected Closing Cash</td><td align='right'>{}</td></tr>
            {variance_line}
          </table>
          <p style='font-size:12px;color:#64748b;margin-top:12px'>
            Daily Sales Goal: {} | Daily Profit Goal: {}
          </p>
        </div>",
        closer_esc,
        m.order_count,
        fmt_money(&s, m.cash_sales),
        fmt_money(&s, m.digital_sales),
        fmt_money(&s, m.room_charge_sales),
        fmt_money(&s, m.total_sales),
        fmt_money(&s, m.ingredient_cost),
        fmt_money(&s, m.expense_cost),
        m.present_staff_count,
        fmt_money(&s, m.labor_cost),
        fmt_money(&s, net_profit),
        fmt_money(&s, opening_cash),
        fmt_money(&s, expected_closing_cash),
        fmt_money(&s, sales_goal),
        fmt_money(&s, profit_goal),
    );

    let mut emailed = false;
    for addr in recipient.split(',').map(str::trim).filter(|a| !a.is_empty()) {
        let sent = if crate::notify::send_mail(&state, addr, &subject, &html).await.is_ok() {
            true
        } else {
            super::super_admin::mailer::send_platform_mail(&state.cfg, addr, &subject, &html)
                .await
                .unwrap_or(false)
        };
        if sent {
            emailed = true;
        }
    }

    if emailed {
        let _ = sqlx::query("UPDATE business_days SET report_emailed_at = ? WHERE business_date = ?")
            .bind(now)
            .bind(&date)
            .execute(&state.db)
            .await;
    }

    crate::activity::log(&state, &user, &headers, "Closed business day", Some(&date)).await;
    Ok(Json(json!({
        "message": if emailed { "Business day closed and Z-Report emailed to Admin." } else { "Business day closed." },
        "date": date,
        "emailed": emailed,
        "recipient": recipient,
        "net_profit": net_profit,
    })))
}

async fn history(state: AppState, user: AuthUser) -> AppResult<Json<Value>> {
    user.require(&["cashbooks_report", "overall_sale_report", "pos_portal"])?;
    let s = state.settings.get().await;
    let rows = Sql::new("SELECT * FROM business_days ORDER BY business_date DESC LIMIT 30")
        .fetch_all(&state.db)
        .await?;
    let items: Vec<Value> = rows
        .into_iter()
        .map(|r| {
            json!({
                "uuid": r.val("uuid"),
                "business_date": r.val("business_date"),
                "status": r.val("status"),
                "opening_cash": r.f64("opening_cash"),
                "counted_closing_cash": r.val("counted_closing_cash"),
                "expected_closing_cash": r.val("expected_closing_cash"),
                "cash_variance": r.val("cash_variance"),
                "total_sales": r.f64("total_sales"),
                "cash_sales": r.f64("cash_sales"),
                "digital_sales": r.f64("digital_sales"),
                "room_charge_sales": r.f64("room_charge_sales"),
                "ingredient_cost": r.f64("ingredient_cost"),
                "expense_cost": r.f64("expense_cost"),
                "labor_cost": r.f64("labor_cost"),
                "net_profit": r.f64("net_profit"),
                "closed_at": s.fmt_value(&r.val("closed_at")),
                "report_emailed_at": s.fmt_value(&r.val("report_emailed_at")),
            })
        })
        .collect();
    Ok(Json(json!({ "items": items })))
}
