use crate::config::{AlertKind, Channel, Condition, Kind, exe_dir};
use anyhow::Result;
use chrono::{DateTime, Local, Utc};
use rust_decimal::Decimal;
use reqwest::header::HeaderValue;
use serde::Serialize;
use serde_json::Value;
use std::fs::{self, OpenOptions};
use std::io::Write;
use tauri_winrt_notification::Toast;

const MAX_LOG_BYTES: u64 = 1_000_000;

/// What a fired rule sends to push channels; also the webhook JSON body.
#[derive(Serialize, Debug)]
pub struct Alert {
    pub symbol: String,
    pub alert: AlertKind,
    pub kind: Kind,
    pub condition: Condition,
    pub value: Decimal,
    pub threshold: Decimal,
    pub message: String,
    pub time: DateTime<Utc>,
}

/// ntfy emoji tag.
pub fn alert_tag(a: AlertKind) -> &'static str {
    match a {
        AlertKind::Buy => "green_circle",
        AlertKind::Sell => "red_circle",
        AlertKind::Warn => "warning",
    }
}

/// Upper-case name for titles and the log.
pub fn alert_name(a: AlertKind) -> &'static str {
    match a {
        AlertKind::Buy => "BUY",
        AlertKind::Sell => "SELL",
        AlertKind::Warn => "WARN",
    }
}

/// Title of a toast / push: `TickWatch BUY`.
pub fn rule_title(a: AlertKind) -> String {
    format!("TickWatch {}", alert_name(a))
}

/// Webhook body of a single-rule alert: the alert plus `"type": "rule"`.
pub fn rule_payload(alert: &Alert) -> Value {
    let mut v = serde_json::to_value(alert).unwrap_or_default();
    v["type"] = "rule".into();
    v
}

/// Sends one notification to every configured channel (ntfy gets `text`, webhooks get `payload`);
/// a failing channel is logged and skipped.
pub async fn push(http: &reqwest::Client, channels: &[Channel], title: &str, text: &str, tag: &str, payload: &Value) {
    for ch in channels {
        let (name, req) = match ch {
            Channel::Ntfy { url, token } => {
                // from_bytes: header values from `&str` must be ASCII, list names may not be.
                let title = HeaderValue::from_bytes(title.as_bytes()).unwrap_or_else(|_| HeaderValue::from_static("TickWatch"));
                let mut req = http.post(url).header("Title", title).header("Tags", tag).body(text.to_string());
                if let Some(t) = token {
                    req = req.bearer_auth(t);
                }
                ("ntfy", req)
            }
            Channel::Webhook { url } => ("webhook", http.post(url).json(payload)),
        };
        let retry = req.try_clone();
        let mut result = send(req).await;
        if let (Err(e), Some(req)) = (&result, retry)
            && !e.status().is_some_and(|s| s.is_client_error())
        {
            // One retry: a few seconds of ntfy.sh downtime must not lose the alert for good. A 4xx (bad URL or token) won't heal.
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            result = send(req).await;
        }
        if let Err(e) = result {
            // without_url: topic names and webhook URLs are secrets, keep them out of the log.
            log(&format!("{name} push failed: {}", e.without_url()));
        }
    }
}

async fn send(req: reqwest::RequestBuilder) -> reqwest::Result<reqwest::Response> {
    req.send().await?.error_for_status()
}

/// Shows a toast under PowerShell's AppUserModelID, so no shortcut registration is needed.
pub fn notify(title: &str, body: &str) -> Result<()> {
    let when = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    Toast::new(Toast::POWERSHELL_APP_ID).title(title).text1(body).text2(&when).show()?;
    Ok(())
}

/// Appends to alerts.log next to the exe; rotates to alerts.log.1 past 1 MB.
pub fn log(msg: &str) {
    let line = format!("{} {msg}\n", Local::now().format("%Y-%m-%d %H:%M:%S"));
    if cfg!(debug_assertions) {
        eprint!("{line}");
    }
    let path = exe_dir().join("alerts.log");
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
        let _ = fs::rename(&path, path.with_extension("log.1"));
    }
    let _ = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| f.write_all(line.as_bytes()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn titles_and_tags_follow_the_alert_kind() {
        assert_eq!(rule_title(AlertKind::Sell), "TickWatch SELL");
        assert_eq!(alert_tag(AlertKind::Buy), "green_circle");
        assert_eq!(alert_tag(AlertKind::Sell), "red_circle");
        assert_eq!(alert_tag(AlertKind::Warn), "warning");
    }

    #[tokio::test]
    async fn ntfy_accepts_non_ascii_title() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/t", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = vec![0; 8192];
            let mut req = Vec::new();
            while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = sock.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
            }
            sock.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
            req
        });
        let ch = [Channel::Ntfy { url, token: None }];
        push(&reqwest::Client::new(), &ch, "TickWatch: Ações", "x", "tag", &Value::Null).await;
        let req = server.join().unwrap();
        assert!(req.windows("Ações".len()).any(|w| w == "Ações".as_bytes()), "title header was sent");
    }

    /// Serves `statuses` one connection each and returns how many requests it saw.
    fn serve(statuses: &'static [&'static str]) -> (String, std::thread::JoinHandle<usize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            for status in statuses {
                let (mut sock, _) = listener.accept().unwrap();
                let mut buf = vec![0; 8192];
                let mut req = Vec::new();
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = sock.read(&mut buf).unwrap();
                    req.extend_from_slice(&buf[..n]);
                }
                sock.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
            }
            statuses.len()
        });
        (url, server)
    }

    #[tokio::test]
    async fn failed_push_is_retried_once_unless_client_error() {
        let (url, server) = serve(&["500 Internal Server Error", "204 No Content"]);
        push(&reqwest::Client::new(), &[Channel::Webhook { url }], "t", "x", "tag", &Value::Null).await;
        assert_eq!(server.join().unwrap(), 2, "5xx then success: two requests");

        // A 4xx is not retried: the server only accepts one connection, so a retry would hang the test.
        let (url, server) = serve(&["404 Not Found"]);
        push(&reqwest::Client::new(), &[Channel::Webhook { url }], "t", "x", "tag", &Value::Null).await;
        assert_eq!(server.join().unwrap(), 1);
    }

    #[tokio::test]
    async fn webhook_posts_alert_json() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = vec![0; 8192];
            let mut req = String::new();
            // Read until the JSON body has arrived.
            while !req.contains('}') {
                let n = sock.read(&mut buf).unwrap();
                req.push_str(&String::from_utf8_lossy(&buf[..n]));
            }
            sock.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n").unwrap();
            req
        });
        let alert = Alert {
            symbol: "MU".into(),
            alert: AlertKind::Warn,
            kind: Kind::Rsi,
            condition: Condition::Below,
            value: Decimal::new(284, 1),
            threshold: Decimal::from(30),
            message: "MU RSI(14) crossed below 30 (Current: 28.4)".into(),
            time: Utc::now(),
        };
        let ch = [Channel::Webhook { url }];
        push(&reqwest::Client::new(), &ch, "t", &alert.message, "tag", &rule_payload(&alert)).await;
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /hook") && req.contains(r#""type":"rule""#) && req.contains(r#""alert":"warn""#));
        assert!(req.contains(r#""symbol":"MU""#) && req.contains(r#""kind":"rsi""#));
        assert!(req.contains(r#""condition":"below""#) && req.contains(r#""value":"28.4""#));
    }
}
