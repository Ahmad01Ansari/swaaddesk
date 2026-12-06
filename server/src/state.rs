use crate::{
    config::{Config, DbConfig},
    db::Db,
    i18n::Lang,
    middleware::RateLimiter,
    settings::SettingsStore,
};
use std::{path::PathBuf, sync::Arc};

#[derive(Clone)]
pub struct AppState {
    pub cfg: Arc<Config>,
    pub db: Db,
    pub db_cfg: DbConfig,
    pub data_dir: PathBuf,
    pub tenant_id: Option<i64>,
    pub tenant_slug: Option<String>,
    pub settings: SettingsStore,
    pub lang: Lang,
    pub http: reqwest::Client,
    /// Serializes backup/restore jobs so two never run at once
    pub maintenance: Arc<tokio::sync::Mutex<()>>,
    pub limiter: RateLimiter,
}

impl AppState {
    pub fn uploads_dir(&self) -> PathBuf {
        self.data_dir.join("uploads")
    }
    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }
    pub fn lang_dir(&self) -> PathBuf {
        self.data_dir.join("lang")
    }
    pub fn tmp_dir(&self) -> PathBuf {
        self.data_dir.join("tmp")
    }

    /// Translate a server message into the app's language.
    pub async fn t(&self, key: &str) -> String {
        self.tp(key, &[]).await
    }

    pub async fn tp(&self, key: &str, params: &[(&str, &str)]) -> String {
        let s = self.settings.get().await;
        let locale = s.opt_str("app_locale").unwrap_or_else(|| "en".into());
        self.lang.t(&locale, key, params).await
    }

    /// Public URL of a stored upload ("avatar/abc.png" -> https://host/storage/avatar/abc.png)
    pub fn storage_url(&self, path: &str) -> String {
        let base = format!("{}/storage/{}", self.cfg.app_url, path.trim_start_matches('/'));
        match &self.tenant_slug {
            Some(slug) if !path.contains("tenant=") => format!("{base}?tenant={slug}"),
            _ => base,
        }
    }

    /// Public URL of a file shipped with the web app ("images/default/product.png")
    pub fn asset_url(&self, path: &str) -> String {
        format!("{}/{}", self.cfg.app_url, path.trim_start_matches('/'))
    }
}
