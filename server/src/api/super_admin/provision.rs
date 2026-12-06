//! Shared tenant database provisioning helper used by both Super Admin
//! direct organization creation and self-service invite onboarding.

use crate::{
    bootstrap,
    config::{Config, DbConfig},
    db::{self, Db},
    error::{AppError, AppResult},
    master::{encrypt_secret, is_valid_slug, tenant_data_dir, MasterState},
    util,
};
use sqlx::mysql::MySqlPoolOptions;
use std::time::Duration;

pub struct ProvisionRequest {
    pub name: String,
    pub slug: String,
    pub admin_email: String,
    pub admin_name: String,
    pub admin_password: Option<String>,
    pub plan: String,
    pub must_change_password: bool,
}

pub struct ProvisionedTenant {
    pub id: i64,
    pub uuid: String,
    pub slug: String,
    pub name: String,
    pub db_name: String,
    pub admin_email: String,
    pub admin_password: String,
    pub workspace_url: String,
}

pub fn workspace_url(cfg: &Config, slug: &str) -> String {
    if !cfg.app_url.is_empty() && cfg.app_url.contains("://") {
        let base = cfg.app_url.trim_end_matches('/');
        let (scheme, rest) = base.split_once("://").unwrap_or(("https", &cfg.base_domain));
        let host_port = rest.split('/').next().unwrap_or(&cfg.base_domain);
        let host = host_port.split(':').next().unwrap_or(host_port);
        if host.eq_ignore_ascii_case(&cfg.base_domain) {
            if let Some((_, port)) = host_port.split_once(':') {
                return format!("{scheme}://{slug}.{}:{port}", cfg.base_domain);
            }
            return format!("{scheme}://{slug}.{}", cfg.base_domain);
        }
        return format!("{base}/auth/login?tenant={slug}");
    }
    let port_suffix = if cfg.port == 80 || cfg.port == 443 {
        String::new()
    } else {
        format!(":{}", cfg.port)
    };
    format!("http://{slug}.{}{port_suffix}", cfg.base_domain)
}

pub async fn provision_tenant(master: &MasterState, req: ProvisionRequest) -> AppResult<ProvisionedTenant> {
    let master_db = master.master_db.as_ref().ok_or_else(AppError::not_found)?;
    let slug = req.slug.trim().to_ascii_lowercase();
    if !is_valid_slug(&slug) {
        return Err(AppError::field(
            "slug",
            "Workspace slug must be 2-48 lowercase letters, numbers, or hyphens.",
        ));
    }
    let name = req.name.trim().to_string();
    if name.is_empty() {
        return Err(AppError::field("name", "Organization name is required."));
    }
    let admin_email = req.admin_email.trim().to_ascii_lowercase();
    if !admin_email.contains('@') {
        return Err(AppError::field("admin_email", "A valid admin email is required."));
    }

    let exists: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tenants WHERE slug = ?")
        .bind(&slug)
        .fetch_one(master_db)
        .await
        .map_err(anyhow::Error::from)?;
    if exists > 0 {
        return Err(AppError::field("slug", "This workspace slug is already taken."));
    }

    let db_name = format!("pos_tenant_{}", slug.replace('-', "_"));
    let prov = &master.cfg.provision_db;
    let server_pool = MySqlPoolOptions::new()
        .max_connections(2)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(db::connect_options_no_db(prov))
        .await
        .map_err(|e| anyhow::anyhow!("cannot connect to MariaDB for provisioning: {e}"))?;

    sqlx::query(&format!(
        "CREATE DATABASE IF NOT EXISTS `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"
    ))
    .execute(&server_pool)
    .await
    .map_err(|e| anyhow::anyhow!("cannot create tenant database {db_name}: {e}"))?;

    // Try creating a scoped DB user for this tenant; if the provision user lacks
    // CREATE USER privileges (common in local dev), fall back to provision_db creds.
    let candidate_user = format!("pt_{}", util::random_string(12).to_ascii_lowercase());
    let candidate_pass = util::random_string(24);
    let scoped_ok = async {
        for host in ["%", "localhost"] {
            sqlx::query(&format!("CREATE USER IF NOT EXISTS '{candidate_user}'@'{host}' IDENTIFIED BY '{candidate_pass}'"))
                .execute(&server_pool)
                .await?;
            sqlx::query(&format!("GRANT ALL PRIVILEGES ON `{db_name}`.* TO '{candidate_user}'@'{host}'"))
                .execute(&server_pool)
                .await?;
        }
        sqlx::query("FLUSH PRIVILEGES").execute(&server_pool).await?;
        Ok::<(), sqlx::Error>(())
    }
    .await
    .is_ok();
    server_pool.close().await;

    let (db_user, db_pass) = if scoped_ok {
        (candidate_user, candidate_pass)
    } else {
        (prov.username.clone(), prov.password.clone())
    };

    let tenant_db_cfg = DbConfig {
        host: prov.host.clone(),
        port: prov.port,
        database: db_name.clone(),
        username: db_user.clone(),
        password: db_pass.clone(),
    };

    let tenant_pool = db::connect_with_max(&tenant_db_cfg, 10, 5)
        .await
        .map_err(|e| anyhow::anyhow!("cannot connect to newly created tenant database: {e}"))?;

    let admin_password = req
        .admin_password
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| util::random_string(12));

    let mut tenant_cfg = (*master.cfg).clone();
    tenant_cfg.db = tenant_db_cfg.clone();
    tenant_cfg.data_dir = tenant_data_dir(&master.cfg, &slug);
    tenant_cfg.admin_name = if req.admin_name.trim().is_empty() {
        "Administrator".into()
    } else {
        req.admin_name.trim().to_string()
    };
    tenant_cfg.admin_email = admin_email.clone();
    tenant_cfg.admin_password = Some(admin_password.clone());

    for sub in ["uploads", "backups", "lang", "tmp"] {
        tokio::fs::create_dir_all(tenant_cfg.data_dir.join(sub))
            .await
            .map_err(anyhow::Error::from)?;
    }

    bootstrap::run(&tenant_pool, &tenant_cfg)
        .await
        .map_err(|e| anyhow::anyhow!("tenant schema bootstrap failed: {e}"))?;

    // Set organization name in settings and mark must_change_password if requested.
    sqlx::query("UPDATE settings SET app_name = ?, updated_at = NOW() WHERE id = 1")
        .bind(&name)
        .execute(&tenant_pool)
        .await
        .map_err(anyhow::Error::from)?;

    if req.must_change_password {
        let _ = sqlx::query("UPDATE users SET must_change_password = 1 WHERE email = ?")
            .bind(&admin_email)
            .execute(&tenant_pool)
            .await;
    }

    tenant_pool.close().await;

    let enc_pass = encrypt_secret(&master.cfg.master_encryption_key, &db_pass).map_err(anyhow::Error::from)?;
    let uuid = util::uuid();
    let plan = if req.plan.trim().is_empty() { "standard".into() } else { req.plan.trim().to_string() };

    let res = sqlx::query(
        "INSERT INTO tenants (uuid, slug, name, status, db_host, db_port, db_name, db_user, db_password_enc, plan, admin_email, created_at, updated_at)
         VALUES (?, ?, ?, 'active', ?, ?, ?, ?, ?, ?, ?, NOW(), NOW())",
    )
    .bind(&uuid)
    .bind(&slug)
    .bind(&name)
    .bind(&tenant_db_cfg.host)
    .bind(u32::from(tenant_db_cfg.port))
    .bind(&db_name)
    .bind(&db_user)
    .bind(&enc_pass)
    .bind(&plan)
    .bind(&admin_email)
    .execute(master_db)
    .await
    .map_err(anyhow::Error::from)?;

    let id = res.last_insert_id() as i64;
    let url = workspace_url(&master.cfg, &slug);

    Ok(ProvisionedTenant {
        id,
        uuid,
        slug,
        name,
        db_name,
        admin_email,
        admin_password,
        workspace_url: url,
    })
}

pub async fn audit_log(master_db: &Db, super_admin_id: Option<i64>, tenant_id: Option<i64>, action: &str, details: &str, ip: Option<&str>) {
    let _ = sqlx::query(
        "INSERT INTO platform_audit_logs (super_admin_id, tenant_id, action, details, ip, created_at)
         VALUES (?, ?, ?, ?, ?, NOW())",
    )
    .bind(super_admin_id)
    .bind(tenant_id)
    .bind(action)
    .bind(details)
    .bind(ip)
    .execute(master_db)
    .await;
}
