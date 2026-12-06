//! Multi-tenant SaaS Control Plane (`pos_master`), per-tenant pool cache,
//! AES-256-GCM secret encryption, and tenant resolution from Host / header.

use crate::{
    auth::hash_password,
    config::{Config, DbConfig},
    db::{self, Db},
    error::{AppError, AppResult},
    i18n::Lang,
    middleware::RateLimiter,
    settings::SettingsStore,
    state::AppState,
    util,
};
use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use anyhow::Context;
use axum::{
    extract::FromRequestParts,
    http::{request::Parts, HeaderMap},
};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use dashmap::DashMap;
use rand::RngCore;
use sqlx::{mysql::MySqlPoolOptions, Row};
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MASTER_SCHEMA: &str = include_str!("../sql/master_schema.sql");

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn is_valid_slug(s: &str) -> bool {
    let len = s.len();
    if !(2..=48).contains(&len) {
        return false;
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() || !bytes[len - 1].is_ascii_alphanumeric() {
        return false;
    }
    s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !matches!(s, "admin" | "www" | "app" | "api" | "master" | "super" | "onboarding")
}

pub fn encrypt_secret(key: &[u8; 32], plaintext: &str) -> anyhow::Result<String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| anyhow::anyhow!("cipher init: {e}"))?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| anyhow::anyhow!("encrypt failed: {e}"))?;
    let mut combined = Vec::with_capacity(12 + ciphertext.len());
    combined.extend_from_slice(&nonce_bytes);
    combined.extend_from_slice(&ciphertext);
    Ok(B64.encode(combined))
}

pub fn decrypt_secret(key: &[u8; 32], encoded: &str) -> anyhow::Result<String> {
    let raw = B64.decode(encoded.trim()).context("invalid encrypted secret")?;
    if raw.len() < 13 {
        anyhow::bail!("encrypted secret too short");
    }
    let (nonce_bytes, ciphertext) = raw.split_at(12);
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| anyhow::anyhow!("cipher init: {e}"))?;
    let plain = cipher
        .decrypt(Nonce::from_slice(nonce_bytes), ciphertext)
        .map_err(|_| anyhow::anyhow!("cannot decrypt tenant secret"))?;
    String::from_utf8(plain).context("decrypted secret is not utf8")
}

#[derive(Clone)]
struct CachedTenant {
    state: AppState,
    last_used: Arc<AtomicU64>,
}

#[derive(Clone, Default)]
pub struct TenantPoolCache {
    pools: Arc<DashMap<String, CachedTenant>>,
    locks: Arc<DashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}

impl TenantPoolCache {
    pub fn invalidate(&self, slug: &str) {
        if let Some((_, entry)) = self.pools.remove(slug) {
            let db = entry.state.db.clone();
            tokio::spawn(async move { db.close().await });
        }
    }

    pub async fn evict_idle(&self, max_idle_secs: u64) {
        let cutoff = now_secs().saturating_sub(max_idle_secs);
        let stale: Vec<String> = self
            .pools
            .iter()
            .filter(|e| e.value().last_used.load(Ordering::Relaxed) < cutoff)
            .map(|e| e.key().clone())
            .collect();
        for slug in stale {
            self.invalidate(&slug);
        }
    }

    pub async fn get_or_load(
        &self,
        master_db: &Db,
        cfg: &Arc<Config>,
        http: &reqwest::Client,
        limiter: &RateLimiter,
        slug: &str,
    ) -> AppResult<AppState> {
        if let Some(entry) = self.pools.get(slug) {
            entry.last_used.store(now_secs(), Ordering::Relaxed);
            return Ok(entry.state.clone());
        }

        let lock = self
            .locks
            .entry(slug.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone();
        let _guard = lock.lock().await;

        if let Some(entry) = self.pools.get(slug) {
            entry.last_used.store(now_secs(), Ordering::Relaxed);
            return Ok(entry.state.clone());
        }

        let row = sqlx::query(
            "SELECT id, slug, status, db_host, db_port, db_name, db_user, db_password_enc
             FROM tenants WHERE slug = ? LIMIT 1",
        )
        .bind(slug)
        .fetch_optional(master_db)
        .await
        .map_err(anyhow::Error::from)?;

        let Some(row) = row else {
            return Err(AppError::not_found());
        };

        let status: String = row.try_get("status").unwrap_or_default();
        if status == "suspended" {
            return Err(AppError::forbidden("This workspace has been suspended. Please contact support."));
        }
        if status != "active" {
            return Err(AppError::forbidden("This workspace is still provisioning."));
        }

        let tenant_id = row.try_get::<u64, _>("id").map_err(anyhow::Error::from)? as i64;
        let db_host: String = row.try_get("db_host").map_err(anyhow::Error::from)?;
        let db_port: u32 = row.try_get("db_port").map_err(anyhow::Error::from)?;
        let db_name: String = row.try_get("db_name").map_err(anyhow::Error::from)?;
        let db_user: String = row.try_get("db_user").map_err(anyhow::Error::from)?;
        let db_password_enc: String = row.try_get("db_password_enc").map_err(anyhow::Error::from)?;
        let db_password = decrypt_secret(&cfg.master_encryption_key, &db_password_enc).map_err(anyhow::Error::from)?;

        let db_cfg = DbConfig {
            host: db_host,
            port: u16::try_from(db_port).unwrap_or(3306),
            database: db_name,
            username: db_user,
            password: db_password,
        };

        let pool = db::connect_with_max(&db_cfg, 5, 5).await.map_err(anyhow::Error::from)?;
        crate::bootstrap::ensure_schema_upgrades(&pool).await.map_err(anyhow::Error::from)?;
        let data_dir = tenant_data_dir(cfg, slug);
        for sub in ["uploads", "backups", "lang", "tmp"] {
            tokio::fs::create_dir_all(data_dir.join(sub)).await.map_err(anyhow::Error::from)?;
        }

        let lang = Lang::new(data_dir.join("lang"));
        lang.init().await.map_err(anyhow::Error::from)?;
        let settings = SettingsStore::default();
        settings.reload(&pool).await.map_err(|e| anyhow::anyhow!("cannot read tenant settings: {e:?}"))?;

        let state = AppState {
            cfg: cfg.clone(),
            db: pool,
            db_cfg,
            data_dir,
            tenant_id: Some(tenant_id),
            tenant_slug: Some(slug.to_string()),
            settings,
            lang,
            http: http.clone(),
            maintenance: Default::default(),
            limiter: limiter.clone(),
        };

        // Double-checked insert so concurrent first requests don't leak a pool
        let entry = self
            .pools
            .entry(slug.to_string())
            .or_insert_with(|| CachedTenant { state: state.clone(), last_used: Arc::new(AtomicU64::new(now_secs())) });
        entry.last_used.store(now_secs(), Ordering::Relaxed);
        Ok(entry.state.clone())
    }
}

pub fn tenant_data_dir(cfg: &Config, slug: &str) -> PathBuf {
    cfg.data_dir.join("tenants").join(slug)
}

#[derive(Clone)]
pub struct MasterState {
    pub cfg: Arc<Config>,
    pub master_db: Option<Db>,
    pub default_tenant: Option<AppState>,
    pub tenant_cache: TenantPoolCache,
    pub http: reqwest::Client,
    pub limiter: RateLimiter,
}

impl MasterState {
    pub async fn resolve_tenant(&self, headers: &HeaderMap) -> AppResult<AppState> {
        if !self.cfg.saas_mode {
            return self
                .default_tenant
                .clone()
                .ok_or_else(AppError::not_found);
        }
        let Some(master_db) = &self.master_db else {
            return Err(AppError::not_found());
        };
        let Some(slug) = resolve_tenant_slug(headers, &self.cfg) else {
            return Err(AppError::not_found());
        };
        self.tenant_cache
            .get_or_load(master_db, &self.cfg, &self.http, &self.limiter, &slug)
            .await
    }
}

pub fn host_without_port(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(axum::http::header::HOST)?.to_str().ok()?.trim();
    let host = raw.split(':').next().unwrap_or(raw).trim().to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

pub fn resolve_tenant_slug(headers: &HeaderMap, cfg: &Config) -> Option<String> {
    let host = host_without_port(headers)?;
    if host == cfg.super_admin_domain {
        return None;
    }
    let suffix = format!(".{}", cfg.base_domain);
    if let Some(sub) = host.strip_suffix(&suffix) {
        if sub.contains('.') {
            return None;
        }
        return is_valid_slug(sub).then(|| sub.to_string());
    }
    if let Some(h) = headers.get("x-tenant-slug").and_then(|v| v.to_str().ok()) {
        let slug = h.trim().to_ascii_lowercase();
        if is_valid_slug(&slug) {
            return Some(slug);
        }
    }
    if let Some(ref_hdr) = headers.get(axum::http::header::REFERER).and_then(|v| v.to_str().ok()) {
        if let Some((_, q)) = ref_hdr.split_once('?') {
            for pair in q.split('&') {
                if let Some(("tenant", val)) = pair.split_once('=') {
                    let slug = val.trim().to_ascii_lowercase();
                    if is_valid_slug(&slug) {
                        return Some(slug);
                    }
                }
            }
        }
    }
    None
}

pub fn is_super_admin_host(headers: &HeaderMap, cfg: &Config) -> bool {
    let Some(host) = host_without_port(headers) else {
        return false;
    };
    host == cfg.super_admin_domain
}

impl FromRequestParts<MasterState> for AppState {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &MasterState) -> Result<Self, Self::Rejection> {
        if let Some(cached) = parts.extensions.get::<AppState>() {
            return Ok(cached.clone());
        }
        if let Ok(app) = state.resolve_tenant(&parts.headers).await {
            return Ok(app);
        }
        if let (Some(master_db), Some(q)) = (&state.master_db, parts.uri.query()) {
            for pair in q.split('&') {
                if let Some(("tenant", val)) = pair.split_once('=') {
                    let slug = val.trim().to_ascii_lowercase();
                    if is_valid_slug(&slug) {
                        return state
                            .tenant_cache
                            .get_or_load(master_db, &state.cfg, &state.http, &state.limiter, &slug)
                            .await;
                    }
                }
            }
        }
        Err(AppError::not_found())
    }
}

/// Connect to the DB server without a default database to ensure `pos_master` exists,
/// then create `master_schema.sql` tables and seed the initial Super Admin.
pub async fn master_bootstrap(cfg: &Config) -> anyhow::Result<Db> {
    let server_opts = db::connect_options_no_db(&cfg.provision_db);
    let server_pool = MySqlPoolOptions::new()
        .max_connections(3)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(server_opts)
        .await
        .context("cannot connect to MariaDB for master bootstrap")?;
    let db_ident = cfg.master_db.database.replace('`', "");
    sqlx::query(&format!(
        "CREATE DATABASE IF NOT EXISTS `{db_ident}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&server_pool)
    .await
    .context("cannot create master database")?;
    server_pool.close().await;

    let master_db = db::connect(&cfg.master_db, cfg.db_wait_secs).await?;
    for stmt in MASTER_SCHEMA.split(';') {
        let s = stmt.trim();
        if !s.is_empty() {
            sqlx::query(s).execute(&master_db).await?;
        }
    }

    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM super_admins").fetch_one(&master_db).await?;
    if count == 0 {
        let generated = cfg.super_admin_password.is_none();
        let password = cfg.super_admin_password.clone().unwrap_or_else(|| util::random_string(16));
        let hash = hash_password(&password).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let uuid = util::uuid();
        sqlx::query(
            "INSERT INTO super_admins (uuid, name, email, password, is_active, created_at, updated_at)
             VALUES (?, ?, ?, ?, 1, NOW(), NOW())",
        )
        .bind(&uuid)
        .bind(&cfg.super_admin_name)
        .bind(&cfg.super_admin_email)
        .bind(&hash)
        .execute(&master_db)
        .await?;
        if generated {
            tracing::warn!(
                "first start (SaaS): super admin {} created with password {} (change it after signing in)",
                cfg.super_admin_email,
                password
            );
        } else {
            tracing::info!("first start (SaaS): super admin {} created", cfg.super_admin_email);
        }
    }

    Ok(master_db)
}
