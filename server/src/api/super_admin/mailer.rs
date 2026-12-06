//! Platform-level email sender (used for Super Admin -> Organization Admin invites
//! and as an optional fallback when a tenant has not configured SMTP yet).

use crate::config::Config;
use anyhow::{anyhow, Context};
use lettre::{
    message::{header::ContentType, Mailbox},
    transport::smtp::authentication::Credentials,
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
};

pub fn is_configured(cfg: &Config) -> bool {
    cfg.platform_smtp_host.as_deref().is_some_and(|h| !h.trim().is_empty())
        && cfg.platform_smtp_from.as_deref().is_some_and(|f| !f.trim().is_empty())
}

pub async fn send_platform_mail(cfg: &Config, to: &str, subject: &str, html: &str) -> anyhow::Result<bool> {
    if !is_configured(cfg) {
        tracing::info!(to = %to, subject = %subject, "platform SMTP not configured; skipping email delivery");
        return Ok(false);
    }
    let host = cfg.platform_smtp_host.as_deref().unwrap_or_default().trim();
    let from_addr = cfg.platform_smtp_from.as_deref().unwrap_or_default().trim();
    let from: Mailbox = from_addr.parse().context("invalid PLATFORM_SMTP_FROM")?;
    let to_box: Mailbox = to.trim().parse().map_err(|_| anyhow!("invalid recipient email"))?;

    let email = Message::builder()
        .from(from)
        .to(to_box)
        .subject(subject)
        .header(ContentType::TEXT_HTML)
        .body(html.to_string())
        .context("cannot build email")?;

    let mut builder = if cfg.platform_smtp_port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(host).context("SMTP relay error")?
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host).context("SMTP starttls error")?
    }
    .port(cfg.platform_smtp_port);

    if let (Some(u), Some(p)) = (&cfg.platform_smtp_user, &cfg.platform_smtp_password) {
        if !u.is_empty() {
            builder = builder.credentials(Credentials::new(u.clone(), p.clone()));
        }
    }

    builder.build().send(email).await.context("platform SMTP send failed")?;
    Ok(true)
}
