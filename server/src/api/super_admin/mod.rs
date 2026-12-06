//! Super Admin & Platform Onboarding APIs.

pub mod auth;
pub mod invites;
pub mod mailer;
pub mod onboarding;
pub mod provision;
pub mod tenants;

use crate::master::{is_super_admin_host, resolve_tenant_slug, MasterState};
use axum::{extract::State, http::HeaderMap, routing::get, Json, Router};
use serde_json::{json, Value};

pub fn router() -> Router<MasterState> {
    Router::new()
        .route("/platform-config", get(platform_config))
        .merge(auth::router())
        .merge(tenants::router())
        .merge(invites::router())
        .merge(onboarding::router())
}

async fn platform_config(State(master): State<MasterState>, headers: HeaderMap) -> Json<Value> {
    let saas = master.cfg.saas_mode;
    let is_super = saas && is_super_admin_host(&headers, &master.cfg);
    let tenant_slug = if saas { resolve_tenant_slug(&headers, &master.cfg) } else { None };
    let host_mode = if !saas {
        "tenant"
    } else if is_super {
        "super"
    } else if tenant_slug.is_some() {
        "tenant"
    } else {
        "platform"
    };
    Json(json!({
        "saas_mode": saas,
        "host_mode": host_mode,
        "base_domain": master.cfg.base_domain,
        "super_admin_domain": master.cfg.super_admin_domain,
        "tenant_slug": tenant_slug,
    }))
}
