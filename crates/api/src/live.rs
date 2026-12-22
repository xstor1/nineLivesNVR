//! Live view through go2rtc.
//!
//! Browsers never talk to go2rtc directly. Only the choice of codecs and the
//! video itself pass through here; its messages may contain camera addresses
//! including passwords.

use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use config::Config;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite;
use url::Url;

const PATIENCE: Duration = Duration::from_secs(15);

/// Configuration of go2rtc in JSON, which is also valid YAML. Contains camera
/// passwords.
pub fn go2rtc_config(config: &Config) -> String {
    let streams: serde_json::Map<String, Value> = config
        .cameras
        .iter()
        .map(|c| {
            let stream = c.sub.as_ref().unwrap_or(&c.main);
            let url = stream.url_with_credentials();
            (c.name.clone(), json!(url.reveal()))
        })
        .collect();
    let port = config.api.go2rtc.port().unwrap_or(80);
    let local = config
        .api
        .go2rtc
        .host_str()
        .is_none_or(|h| matches!(h, "127.0.0.1" | "localhost" | "[::1]"));
    let listen = if local {
        format!("127.0.0.1:{port}")
    } else {
        format!(":{port}")
    };
    let text = json!({
        // Everything else stays out, above all the module that runs programs.
        "app": { "modules": ["api", "ws", "rtsp", "mp4"] },
        "api": { "listen": listen },
        "rtsp": { "listen": "" },
        // Its messages may contain addresses with passwords.
        "log": { "level": "disabled" },
        "streams": streams,
    });
    format!("{text:#}\n")
}

/// What may pass from the browser: a list of codecs it can play.
fn request(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let codecs = value.get("value")?.as_str()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | ',' | '-' | ' ');
    (value.get("type")? == "mse" && codecs.len() < 1000 && codecs.chars().all(plain))
        .then(|| json!({ "type": "mse", "value": codecs }).to_string())
}

/// What may pass to the browser: the type of the video that follows.
fn reply(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let mime = value.get("value")?.as_str()?;
    (value.get("type")? == "mse" && mime.starts_with("video/mp4"))
        .then(|| json!({ "type": "mse", "value": mime }).to_string())
}

fn address(go2rtc: &Url, camera: &str) -> String {
    let host = go2rtc.host_str().unwrap_or("127.0.0.1");
    let port = go2rtc.port().unwrap_or(80);
    // Names are checked when the configuration is loaded, nothing to escape.
    format!("ws://{host}:{port}/api/ws?src={camera}")
}

pub async fn relay(mut browser: WebSocket, go2rtc: Url, camera: String) {
    if stream(&mut browser, &go2rtc, &camera).await.is_err() {
        let text = json!({ "type": "error", "value": "unavailable" }).to_string();
        let _ = browser.send(Message::Text(text.into())).await;
    }
    let _ = browser.send(Message::Close(None)).await;
}

async fn stream(browser: &mut WebSocket, go2rtc: &Url, camera: &str) -> Result<(), ()> {
    let first = timeout(PATIENCE, browser.recv()).await.map_err(drop)?;
    let Some(Ok(Message::Text(text))) = first else {
        return Ok(());
    };
    let request = request(&text).ok_or(())?;
    let connecting = tokio_tungstenite::connect_async(address(go2rtc, camera));
    let (mut server, _) = timeout(PATIENCE, connecting)
        .await
        .map_err(drop)?
        .map_err(drop)?;
    server
        .send(tungstenite::Message::Text(request.into()))
        .await
        .map_err(drop)?;
    loop {
        tokio::select! {
            message = timeout(PATIENCE, server.next()) => {
                let message = match message.map_err(drop)?.ok_or(())?.map_err(drop)? {
                    tungstenite::Message::Binary(data) => Message::Binary(data),
                    tungstenite::Message::Text(text) => {
                        Message::Text(reply(&text).ok_or(())?.into())
                    }
                    tungstenite::Message::Close(_) => return Err(()),
                    _ => continue,
                };
                // A browser that is too slow is cut off instead of piling up video.
                match timeout(PATIENCE, browser.send(message)).await {
                    Ok(Ok(())) => {}
                    _ => return Ok(()),
                }
            }
            message = browser.recv() => match message {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Ok(()),
                Some(Ok(_)) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_with_addresses_do_not_pass() {
        let error = r#"{"type":"error","value":"mse: dial rtsp://u:hunter2@10.0.0.1"}"#;
        assert_eq!(reply(error), None);
        let odd = r#"{"type":"mse","value":"rtsp://u:hunter2@10.0.0.1"}"#;
        assert_eq!(reply(odd), None);
        let good = r#"{"type":"mse","value":"video/mp4; codecs=\"avc1.640033\"","x":"y"}"#;
        let passed: Value = serde_json::from_str(&reply(good).unwrap()).unwrap();
        let expected = json!({ "type": "mse", "value": "video/mp4; codecs=\"avc1.640033\"" });
        assert_eq!(passed, expected);
    }

    #[test]
    fn browsers_can_only_ask_for_video() {
        assert!(request(r#"{"type":"mse","value":"avc1.640029,hvc1.1.6.L153.B0"}"#).is_some());
        for bad in [
            r#"{"type":"webrtc/offer","value":"x"}"#,
            r#"{"type":"mse","value":"a\"b"}"#,
            r#"{"type":"mse"}"#,
            "x",
        ] {
            assert_eq!(request(bad), None, "{bad}");
        }
    }

    #[test]
    fn go2rtc_gets_the_substream_and_only_harmless_modules() {
        let text = "[storage]\nrecordings='/r'\ndata='/d'\n\
            [[camera]]\nname='a'\nmain='rtsp://h/main'\nsub='rtsp://h/sub'\nusername='u'\npassword='p#w'\n\
            [[camera]]\nname='b'\nmain='rtsp://h/main'";
        let config = Config::parse(text, |_| None).unwrap();
        let value: Value = serde_json::from_str(&go2rtc_config(&config)).unwrap();
        assert_eq!(value["streams"]["a"], "rtsp://u:p%23w@h/sub");
        assert_eq!(value["streams"]["b"], "rtsp://h/main");
        assert_eq!(value["api"]["listen"], "127.0.0.1:1984");
        assert!(!value["app"]["modules"].to_string().contains("exec"));
    }
}
