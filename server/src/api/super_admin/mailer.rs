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

/// Global branded dark-slate HTML email layout matching SwaadDesk / Fayvion AI's theme.
pub fn render_platform_email(cfg: &Config, title: &str, org_label: Option<&str>, body_html: &str) -> String {
    let title_esc = crate::util::escape_html(title);
    let base = cfg.app_url.trim_end_matches('/');
    let logo_url = if !base.is_empty() {
        format!("{base}/icons/icon-192.png")
    } else {
        "https://www.fayvionai.com/favicon.ico".to_string()
    };
    let logo_esc = crate::util::escape_html(&logo_url);
    let org_line = org_label
        .map(|o| {
            let esc = crate::util::escape_html(o);
            format!("<span style=\"color:#64748b;margin:0 6px;\">·</span><span style=\"color:#93c5fd;font-weight:600;\">{esc}</span>")
        })
        .unwrap_or_default();

    format!(
        "<!DOCTYPE html>
<html lang=\"en\">
<head><meta charset=\"utf-8\" /><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\" /></head>
<body style=\"margin:0;padding:0;background-color:#090d16;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#e2e8f0;\">
  <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"background:linear-gradient(180deg,#111d38 0%,#090d16 320px);background-color:#090d16;padding:36px 16px;\">
    <tr>
      <td align=\"center\">
        <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\" style=\"max-width:540px;\">
          <tr>
            <td style=\"padding:0 4px 18px;\">
              <table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\">
                <tr>
                  <td style=\"vertical-align:middle;padding-right:10px;\">
                    <img src=\"{logo_esc}\" alt=\"SwaadDesk\" width=\"28\" height=\"28\" style=\"display:block;border-radius:7px;\" />
                  </td>
                  <td style=\"vertical-align:middle;\">
                    <span style=\"font-size:16px;font-weight:700;letter-spacing:-0.01em;color:#ffffff;\">SwaadDesk</span>
                    <span style=\"font-size:12px;color:#94a3b8;margin-left:6px;\">by Fayvion AI</span>
                    {org_line}
                  </td>
                </tr>
              </table>
            </td>
          </tr>
          <tr>
            <td style=\"background-color:#111827;border:1px solid #1e293b;border-radius:14px;padding:32px;box-shadow:0 12px 32px rgba(0,0,0,0.45);\">
              <h1 style=\"margin:0 0 16px;font-size:22px;font-weight:700;line-height:1.3;color:#f8fafc;\">{title_esc}</h1>
              <div style=\"font-size:15px;line-height:1.65;color:#cbd5e1;\">
                {body_html}
              </div>
            </td>
          </tr>
          <tr>
            <td style=\"padding:20px 8px 0;text-align:center;font-size:12px;line-height:1.6;color:#64748b;\">
              <div>Developed by <a href=\"https://www.fayvionai.com/\" style=\"color:#60a5fa;text-decoration:none;font-weight:600;\">Fayvion AI</a></div>
              <div style=\"margin-top:4px;\">
                <a href=\"mailto:swaaddesk@fayvionai.com\" style=\"color:#94a3b8;text-decoration:underline;\">swaaddesk@fayvionai.com</a>
                <span style=\"margin:0 6px;color:#475569;\">·</span>
                <a href=\"https://www.fayvionai.com/\" style=\"color:#94a3b8;text-decoration:underline;\">fayvionai.com</a>
              </div>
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
