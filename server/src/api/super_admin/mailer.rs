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

/// Global branded HTML email layout for all SwaadDesk / Fayvion AI platform emails.
pub fn render_platform_email(title: &str, body_html: &str) -> String {
    let title_esc = crate::util::escape_html(title);
    format!(
        "<!DOCTYPE html>
<html lang=\"en\">
<head><meta charset=\"utf-8\" /><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\" /></head>
<body style=\"margin:0;padding:0;background-color:#f1f5f9;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#0f172a;\">
  <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"background-color:#f1f5f9;padding:32px 16px;\">
    <tr>
      <td align=\"center\">
        <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"max-width:580px;background-color:#ffffff;border-radius:16px;overflow:hidden;border:1px solid #e2e8f0;box-shadow:0 4px 12px rgba(15,23,42,0.05);\">
          <tr>
            <td style=\"background:linear-gradient(135deg,#0f172a 0%,#1e293b 100%);padding:24px 32px;text-align:center;\">
              <div style=\"font-size:22px;font-weight:700;letter-spacing:-0.02em;color:#ffffff;\">SwaadDesk</div>
              <div style=\"margin-top:4px;font-size:12px;color:#94a3b8;\">Restaurant &amp; Hospitality OS · Powered by Fayvion AI</div>
            </td>
          </tr>
          <tr>
            <td style=\"padding:32px;\">
              <h1 style=\"margin:0 0 16px;font-size:20px;font-weight:700;color:#0f172a;\">{title_esc}</h1>
              <div style=\"font-size:15px;line-height:1.6;color:#334155;\">
                {body_html}
              </div>
            </td>
          </tr>
          <tr>
            <td style=\"background-color:#f8fafc;border-top:1px solid #e2e8f0;padding:20px 32px;text-align:center;font-size:12px;color:#64748b;\">
              <div>Developed by <a href=\"https://www.fayvionai.com/\" style=\"color:#2563eb;text-decoration:none;font-weight:600;\">Fayvion AI</a></div>
              <div style=\"margin-top:6px;\">Need help? <a href=\"mailto:swaaddesk@fayvionai.com\" style=\"color:#475569;text-decoration:underline;\">swaaddesk@fayvionai.com</a> · <a href=\"https://www.fayvionai.com/\" style=\"color:#475569;text-decoration:underline;\">fayvionai.com</a></div>
            </td>
          </tr>
        </table>
      </td>
    </tr>
  </table>
</body>
</html>"
    )
}

pub async fn send_platform_mail(cfg: &Config, to: &str, subject: &str, html: &str) -> anyhow::Result<bool> {
    if !is_configured(cfg) {
        tracing::info!(to = %to, subject = %subject, "platform SMTP not configured; skipping email delivery");
        return Ok(false);
    }
    let host = cfg.platform_smtp_host.as_deref().unwrap_or_default().trim();
    let from_addr = cfg.platform_smtp_from.as_deref().unwrap_or_default().trim();

    if host.eq_ignore_ascii_case("smtp.resend.com") || host.eq_ignore_ascii_case("api.resend.com") {
        let api_key = cfg
            .platform_smtp_password
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .ok_or_else(|| anyhow!("missing Resend API key in PLATFORM_SMTP_PASSWORD"))?;
        let resp = reqwest::Client::new()
            .post("https://api.resend.com/emails")
            .bearer_auth(api_key)
            .json(&serde_json::json!({
                "from": from_addr,
                "to": [to.trim()],
                "subject": subject,
                "html": html,
            }))
            .send()
            .await
            .context("Resend API request failed")?;
        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().await.unwrap_or_default();
            return Err(anyhow!("Resend API error ({status}): {body}"));
        }
        return Ok(true);
    }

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
