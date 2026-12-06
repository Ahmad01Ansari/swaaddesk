//! Cash registers ("cash books"): a till opens one with a float, orders taken
//! while it is open are linked to it, and it can be closed once every order
//! is finished. Only served when cash book mode is on.

use crate::master::MasterState;
use super::pos::{
    common,
    common::{d, ids_of, load_pos_customers, tx_exec, tx_row, Row},
    missing,
};
use crate::{
    activity,
    auth::AuthUser,
    db::RowExt,
    error::{AppError, AppResult},
    input::Input,
    query::{paged, Arg, Sql},
    state::AppState,
};
use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{get, patch},
    Json, Router,
};
use serde_json::{json, Value};
use std::collections::HashMap;

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/cashbooks", get(current).post(store))
        .route("/cashbooks/{cash_book}", patch(update))
        .route("/admin/cash-books", get(index))
        .route("/admin/cash-books/{cash_book}", get(show))
}

/// The routes only exist while cash book mode is on.
async fn enabled(state: &AppState) -> AppResult<()> {
    if state.settings.get().await.modes().cashbooks {
        Ok(())
    } else {
        Err(AppError::not_found())
    }
}

#[derive(Default)]
struct Totals {
    sales: f64,
    cash_sales: f64,
    digital_sales: f64,
    room_charge_sales: f64,
    discount: f64,
    tax: f64,
    profit: f64,
    items: f64,
    count: i64,
    in_progress: i64,
    completed: i64,
    cancelled: i64,
    expenses: f64,
}

pub fn classify_payment(title: Option<&str>, has_room: bool) -> &'static str {
    let lower = title.unwrap_or("").to_lowercase();
    if lower.contains("cash") {
        "cash"
    } else if has_room || lower.contains("room") || lower.contains("folio") {
        "room"
    } else {
        "digital"
    }
}

/// CashBookResource for each register row (sales and expenses loaded in batches).
async fn resources(state: &AppState, books: &[Row]) -> AppResult<Vec<Value>> {
    let s = state.settings.get().await;
    let ids = ids_of(books, "id");
    let users = super::pos::common::by_ids(&state.db, "users", ids_of(books, "user_id")).await?;
    let mut totals: HashMap<i64, Totals> = HashMap::new();
    let mut orders: HashMap<i64, Vec<Row>> = HashMap::new();
    if !ids.is_empty() {
        let mut q = Sql::new("SELECT * FROM sales WHERE 1=1");
        q.and_in("cash_book_id", ids.clone());
        q.push(" ORDER BY id");
        let sales = q.fetch_all(&state.db).await?;
        let pms = super::pos::common::by_ids(&state.db, "payment_methods", ids_of(&sales, "payment_method_id")).await?;
        for o in &sales {
            let t = totals.entry(o.i64("cash_book_id")).or_default();
            let cancelled = o.bool("is_cancelled") || o.opt_str("rejected_at").is_some();
            let done = o.opt_str("completed_at").is_some();
            if !cancelled {
                t.sales += o.f64("payable_after_all");
                t.discount += o.f64("discount_amount");
                t.tax += o.f64("tax_amount");
                t.profit += o.f64("profit_after_all");
                t.items += o.f64("cart_total_items");
                if done {
                    let pm_title = o.opt_i64("payment_method_id").and_then(|id| pms.get(&id)).and_then(|r| r.opt_str("title"));
                    let has_room = o.opt_i64("guest_room_reservation_id").is_some();
                    match classify_payment(pm_title.as_deref(), has_room) {
                        "cash" => t.cash_sales += o.f64("payable_after_all"),
                        "room" => t.room_charge_sales += o.f64("payable_after_all"),
                        _ => t.digital_sales += o.f64("payable_after_all"),
                    }
                }
            }
            t.count += 1;
            if !cancelled && !done {
                t.in_progress += 1;
            }
            if !cancelled && done {
                t.completed += 1;
            }
            if cancelled {
                t.cancelled += 1;
            }
        }
        for o in sales {
            orders.entry(o.i64("cash_book_id")).or_default().push(o);
        }
        let mut q = Sql::new("SELECT cash_book_id, SUM(amount) AS total FROM expenses WHERE 1=1");
        q.and_in("cash_book_id", ids.clone());
        q.push(" GROUP BY cash_book_id");
        for e in q.fetch_all(&state.db).await? {
            totals.entry(e.i64("cash_book_id")).or_default().expenses = e.f64("total");
        }
        let customers = load_pos_customers(state, orders.values().flatten().filter_map(|o| o.opt_i64("customer_id"))).await?;
        let mut built: HashMap<i64, Vec<Value>> = HashMap::new();
        for (book, list) in &orders {
            built.insert(
                *book,
                list.iter()
                    .map(|o| {
                        json!({
                            "id": o.val("id"),
                            "uuid": o.val("uuid"),
                            "tracking": o.val("tracking"),
                            "cart_total_price": o.val("cart_total_price"),
                            "cart_total_cost": o.val("cart_total_cost"),
                            "payable_after_all": o.val("payable_after_all"),
                            "discount_rate": o.val("discount_rate"),
                            "is_discount_in_percentage": super::pos::common::bool_col(o, "is_discount_in_percentage"),
                            "discount_amount": o.val("discount_amount"),
                            "profit_after_all": o.val("profit_after_all"),
                            "tax_amount": o.val("tax_amount"),
                            "customer": o.opt_i64("customer_id").and_then(|c| customers.get(&c)).cloned().unwrap_or(Value::Null),
                            "completed_at": o.val("completed_at"),
                            "created_at": d(&s, o, "created_at"),
                            "updated_at": d(&s, o, "updated_at"),
                        })
                    })
                    .collect(),
            );
        }
        return Ok(books
            .iter()
            .map(|b| resource(&s, b, &users, totals.get(&b.i64("id")), built.remove(&b.i64("id")).unwrap_or_default()))
            .collect());
    }
    Ok(vec![])
}

fn resource(s: &crate::settings::Settings, b: &Row, users: &HashMap<i64, Row>, t: Option<&Totals>, orders: Vec<Value>) -> Value {
    let empty = Totals::default();
    let t = t.unwrap_or(&empty);
    let n = crate::util::json_num;
    let final_amount = crate::util::round(b.f64("opening_amount") + t.cash_sales - t.expenses, 2);
    json!({
        "id": b.val("id"),
        "uuid": b.val("uuid"),
        "user": b.opt_i64("user_id").and_then(|u| users.get(&u)).map(|u| u.val("name")).unwrap_or(Value::Null),
        "opening_amount": b.val("opening_amount"),
        "closing_amount": b.val("closing_amount"),
        "cash_variance": b.val("cash_variance"),
        "closing_note": b.val("closing_note"),
        "closed": super::pos::common::bool_col(b, "closed"),
        "sales_amount": n(t.sales),
        "cash_sales_amount": n(t.cash_sales),
        "digital_sales_amount": n(t.digital_sales),
        "room_charge_sales_amount": n(t.room_charge_sales),
        "discount_amount": n(t.discount),
        "tax_amount": n(t.tax),
        "total_profit": n(t.profit),
        "sold_items": n(t.items),
        "sales": t.count,
        "in_progress": t.in_progress,
        "in_completed": t.completed,
        "in_cancelled": t.cancelled,
        "is_closable": t.completed + t.cancelled == t.count,
        "expenses_amount": n(t.expenses),
        "final_amount": n(final_amount),
        "orders": orders,
        "created_at": d(s, b, "created_at"),
        "updated_at": d(s, b, "updated_at"),
    })
}

async fn one(state: &AppState, row: Row) -> AppResult<Value> {
    Ok(resources(state, &[row]).await?.pop().unwrap_or(Value::Null))
}

async fn by_uuid(state: &AppState, uuid: &str) -> AppResult<Row> {
    let mut q = Sql::new("SELECT * FROM cash_books WHERE uuid = ?");
    q.args.push(uuid.into());
    q.fetch_optional(&state.db).await?.ok_or_else(AppError::not_found)
}

async fn current(state: AppState, user: AuthUser) -> AppResult<Json<Value>> {
    enabled(&state).await?;
    user.require(&["pos_portal"])?;
    let mut q = Sql::new("SELECT * FROM cash_books WHERE user_id = ?");
    q.args.push(user.id.into());
    q.push(" AND closed = 0 ORDER BY id LIMIT 1");
    match q.fetch_optional(&state.db).await? {
        Some(b) => Ok(common::reply(one(&state, b).await?)),
        None => Ok(common::reply(json!([]))),
    }
}

async fn store(state: AppState, user: AuthUser, headers: HeaderMap, input: Input) -> AppResult<Json<Value>> {
    enabled(&state).await?;
    user.require(&["pos_portal"])?;
    if missing(&input, "opening_amount") {
        return Err(AppError::field("opening_amount", "The opening amount field is required."));
    }
    let amount = input.f64("opening_amount").ok_or_else(|| AppError::field("opening_amount", "The opening amount must be a number."))?;
    if amount.abs() >= 1e8 {
        return Err(AppError::field("opening_amount", "The opening amount must be less than 100000000."));
    }
    let now = state.settings.get().await.now();
    let uuid = crate::util::uuid();
    let mut tx = state.db.begin().await?;
    // One open register per user: the user row serializes concurrent opens.
    tx_row(&mut tx, "SELECT id FROM users WHERE id = ? FOR UPDATE", vec![user.id.into()]).await?;
    if super::pos::common::open_register_id(&mut tx, user.id).await?.is_some() {
        return Err(AppError::unprocessable("You have already cash register opened"));
    }
    let id = tx_exec(
        &mut tx,
        "INSERT INTO cash_books (uuid, opening_amount, closed, user_id, created_at, updated_at) VALUES (?, ?, 0, ?, ?, ?)",
        vec![uuid.into(), Arg::Float(amount), user.id.into(), now.into(), now.into()],
    )
    .await?
    .last_insert_id() as i64;
    let date = now.date().format("%Y-%m-%d").to_string();
    let bd_exists = tx_row(
        &mut tx,
        "SELECT id FROM business_days WHERE business_date = ? LIMIT 1",
        vec![date.clone().into()],
    )
    .await?;
    if bd_exists.is_none() {
        let bd_uuid = crate::util::uuid();
        tx_exec(
            &mut tx,
            "INSERT INTO business_days (uuid, business_date, status, opened_by, opened_at, opening_cash, created_at, updated_at) VALUES (?, ?, 'open', ?, ?, ?, ?, ?)",
            vec![bd_uuid.into(), date.into(), user.id.into(), now.into(), Arg::Float(amount), now.into(), now.into()],
        )
        .await?;
    }
    tx.commit().await?;
    activity::log(&state, &user, &headers, &state.t("Cashbook register opened successfully").await, None).await;
    let row = {
        let mut q = Sql::new("SELECT * FROM cash_books WHERE id = ?");
        q.args.push(id.into());
        q
    }
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(AppError::not_found)?;
    // The fresh model is returned as built: the amount as sent, `closed` unset.
    let mut cashbook = one(&state, row).await?;
    if let Some(o) = cashbook.as_object_mut() {
        if o.contains_key("opening_amount") {
            o.insert("opening_amount".into(), input.val("opening_amount"));
        }
        if o.contains_key("closed") {
            o.insert("closed".into(), Value::Null);
        }
    }
    Ok(common::reply(json!({
        "message": state.t("Cash register opened successfully").await,
        "cashbook": cashbook,
    })))
}

async fn update(state: AppState, user: AuthUser, headers: HeaderMap, Path(uuid): Path<String>, input: Input) -> AppResult<Json<Value>> {
    enabled(&state).await?;
    user.require(&["pos_portal"])?;
    let book = by_uuid(&state, &uuid).await?;
    if book.opt_i64("user_id") != Some(user.id) && user.role_id >= 2 {
        return Err(AppError::forbidden("You have not permit to perform this request"));
    }
    let now = state.settings.get().await.now();
    let mut tx = state.db.begin().await?;
    tx_row(&mut tx, "SELECT id FROM cash_books WHERE id = ? FOR UPDATE", vec![book.i64("id").into()]).await?;
    let counts = tx_row(
        &mut tx,
        "SELECT COUNT(*) AS total, \
         COALESCE(SUM(is_cancelled = 0 AND rejected_at IS NULL AND completed_at IS NOT NULL), 0) AS completed, \
         COALESCE(SUM(is_cancelled = 1 OR rejected_at IS NOT NULL), 0) AS cancelled \
         FROM sales WHERE cash_book_id = ?",
        vec![book.i64("id").into()],
    )
    .await?
    .unwrap_or_default();
    if counts.i64("completed") + counts.i64("cancelled") != counts.i64("total") {
        return Err(AppError::unprocessable("Please clear all orders in progress before closing the register"));
    }
    let sales_rows = sqlx::query("SELECT s.payable_after_all, s.guest_room_reservation_id, pm.title AS pm_title FROM sales s LEFT JOIN payment_methods pm ON pm.id = s.payment_method_id WHERE s.cash_book_id = ? AND s.is_cancelled = 0 AND s.rejected_at IS NULL AND s.completed_at IS NOT NULL")
        .bind(book.i64("id"))
        .fetch_all(&mut *tx)
        .await?;
    let mut cash_sales = 0.0;
    for r in sales_rows {
        let pm: Option<String> = sqlx::Row::try_get(&r, "pm_title").ok().flatten();
        let has_room: Option<u64> = sqlx::Row::try_get(&r, "guest_room_reservation_id").ok().flatten();
        let payable: f64 = sqlx::Row::try_get(&r, "payable_after_all").unwrap_or(0.0);
        if classify_payment(pm.as_deref(), has_room.is_some()) == "cash" {
            cash_sales += payable;
        }
    }
    let exp_row = tx_row(&mut tx, "SELECT COALESCE(SUM(amount), 0) AS total FROM expenses WHERE cash_book_id = ?", vec![book.i64("id").into()])
        .await?
        .unwrap_or_default();
    let expected = crate::util::round(book.f64("opening_amount") + cash_sales - exp_row.f64("total"), 2);
    let counted = input.f64("closing_amount").map(|v| crate::util::round(v, 2));
    let variance = counted.map(|c| crate::util::round(c - expected, 2));
    let note = input.opt_str("closing_note").map(|s| s.chars().take(500).collect::<String>());
    sqlx::query(
        "UPDATE cash_books SET closed = 1, closing_amount = ?, cash_variance = ?, closing_note = ?, updated_at = ? WHERE id = ?",
    )
    .bind(counted)
    .bind(variance)
    .bind(note)
    .bind(now)
    .bind(book.i64("id"))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    activity::log(&state, &user, &headers, &state.t("Cashbook register closed successfully").await, None).await;
    Ok(common::reply(json!({ "message": state.t("Register has been closed").await })))
}

const SORT: [&str; 6] = ["id", "user_id", "opening_amount", "closed", "created_at", "updated_at"];

async fn index(state: AppState, user: AuthUser, input: Input) -> AppResult<Json<Value>> {
    enabled(&state).await?;
    user.require(&["cashbooks_report"])?;
    let (col, order) = input.sort(&SORT, "created_at", "asc");
    let q = Sql::new(format!("SELECT * FROM cash_books ORDER BY `{col}` {order}, id {order}"));
    let (rows, pagination) = q.paginate(&state.db, input.page(10)).await?;
    Ok(common::reply(paged(resources(&state, &rows).await?, pagination)))
}

async fn show(state: AppState, user: AuthUser, Path(uuid): Path<String>) -> AppResult<Json<Value>> {
    enabled(&state).await?;
    user.require(&["cashbooks_report"])?;
    let book = by_uuid(&state, &uuid).await?;
    Ok(common::reply(one(&state, book).await?))
}
