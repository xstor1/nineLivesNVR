//! Live view through go2rtc.
//!
//! Browsers never talk to go2rtc directly. Only the choice of codecs and the
//! video itself pass through here; its messages may contain camera addresses
//! including passwords.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use axum::body::{Body, Bytes};
use axum::extract::ws::{Message, WebSocket};
use axum::http::{HeaderValue, header};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use config::{APP_NAME, Api, Camera, Secret, Stream};
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::handshake::client;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::Url;

use crate::order::Order;
use crate::still::Still;

const PATIENCE: Duration = Duration::from_secs(15);

/// How soon the picture ends after somebody logged out or was removed.
const ASK_EVERY: Duration = Duration::from_secs(3);

/// Programs are not asked what they can play. The names are those of go2rtc.
const ANY_CODEC: &str = "avc1.640029,hvc1.1.6.L153.B0,mp4a.40.2";
/// Pieces of video that wait for a program, one for each picture.
const WAITING: usize = 32;

type Server = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// The stream to show: the small one, unless the full picture is wanted.
pub fn source(camera: &Camera, want_full: bool) -> String {
    if want_full && camera.sub.is_some() {
        Camera::full(&camera.name)
    } else {
        camera.name.clone()
    }
}

/// Everything else stays out, above all what runs programs.
const MODULES: [&str; 8] = [
    "api", "ws", "rtsp", "mp4", "http", "rtmp", "dvrip", "bubble",
];

/// The password that go2rtc demands, as its configuration has it.
fn known_key(file: &Path) -> Option<Secret> {
    let text = std::fs::read_to_string(file).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    Some(Secret::new(value["api"]["password"].as_str()?))
}

/// The same, or a new one. It stays, because another one would interrupt the live
/// view.
pub fn go2rtc_key(file: &Path) -> Result<Secret> {
    match known_key(file) {
        Some(key) => Ok(key),
        None => Ok(Secret::new(crate::login::random()?)),
    }
}

/// What go2rtc wants to be told. Nothing if somebody else has configured it.
pub async fn login(file: Option<&Path>) -> Option<Secret> {
    let file = file?.to_owned();
    let key = tokio::task::spawn_blocking(move || known_key(&file)).await;
    let both = format!("{APP_NAME}:{}", key.ok()??.reveal());
    Some(Secret::new(format!(
        "Basic {}",
        BASE64_STANDARD.encode(both)
    )))
}

/// Configuration of go2rtc in JSON, which is also valid YAML. Contains camera
/// passwords. A camera is asked for a stream only while somebody watches it.
pub fn go2rtc_config(api: &Api, cameras: &[Camera], key: &Secret) -> String {
    let address = |s: &Stream| json!(s.url_with_credentials().reveal());
    let mut streams = serde_json::Map::new();
    for c in cameras {
        streams.insert(c.name.clone(), address(c.sub.as_ref().unwrap_or(&c.main)));
        if c.sub.is_some() {
            streams.insert(Camera::full(&c.name), address(&c.main));
        }
    }
    let port = api.go2rtc.port().unwrap_or(80);
    let local = api
        .go2rtc
        .host_str()
        .is_none_or(|h| matches!(h, "127.0.0.1" | "localhost" | "[::1]"));
    let listen = |port: u16| match local {
        true => format!("127.0.0.1:{port}"),
        false => format!(":{port}"),
    };
    let text = json!({
        "app": { "modules": MODULES },
        "api": {
            "listen": listen(port),
            "username": APP_NAME,
            "password": key.reveal(),
            // It would tell its configuration to everybody on the same computer.
            "local_auth": true,
        },
        "rtsp": { "listen": listen(api.relay("").port().unwrap_or(554)) },
        // Its messages may contain addresses with passwords.
        "log": { "level": "disabled" },
        "streams": streams,
    });
    format!("{text:#}\n")
}

/// What may pass from the browser: a list of codecs it can play. Sound only where
/// the owner wants it.
fn request(text: &str, sound: bool) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let codecs = value.get("value")?.as_str()?;
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | ',' | '-' | ' ');
    if value.get("type")? != "mse" || codecs.len() >= 1000 || !codecs.chars().all(plain) {
        return None;
    }
    let video = |c: &str| ["avc", "hvc", "hev"].iter().any(|v| c.starts_with(v));
    let list: Vec<_> = codecs
        .split(',')
        .map(str::trim)
        .filter(|c| sound || video(c))
        .collect();
    Some(json!({ "type": "mse", "value": list.join(",") }).to_string())
}

/// Whether the video should stand still, in the first message or in a later one.
fn stillness(text: &str) -> Option<bool> {
    let value: Value = serde_json::from_str(text).ok()?;
    value.get("still")?.as_bool()
}

/// What may pass to the browser: the type of the video that follows.
fn reply(text: &str) -> Option<String> {
    let value: Value = serde_json::from_str(text).ok()?;
    let mime = value.get("value")?.as_str()?;
    (value.get("type")? == "mse" && mime.starts_with("video/mp4"))
        .then(|| json!({ "type": "mse", "value": mime }).to_string())
}

fn address(go2rtc: &Url, source: &str) -> String {
    let host = go2rtc.host_str().unwrap_or("127.0.0.1");
    let port = go2rtc.port().unwrap_or(80);
    // Names are checked when the configuration is loaded, nothing to escape.
    format!("ws://{host}:{port}/api/ws?src={source}")
}

fn call(go2rtc: &Url, source: &str, login: Option<&Secret>) -> Result<client::Request> {
    let mut request = address(go2rtc, source).into_client_request()?;
    if let Some(login) = login {
        let mut login = HeaderValue::from_str(login.reveal())?;
        login.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, login);
    }
    Ok(request)
}

/// `welcome` tells whether the person may still watch.
pub async fn relay(
    mut browser: WebSocket,
    (go2rtc, login): (Url, Option<Secret>),
    source: String,
    sound: bool,
    welcome: impl Fn() -> bool,
) {
    let result = match call(&go2rtc, &source, login.as_ref()) {
        Ok(call) => watch(&mut browser, call, sound, welcome).await,
        Err(_) => Err(()),
    };
    if result.is_err() {
        let text = json!({ "type": "error", "value": "unavailable" }).to_string();
        sent(&mut browser, Message::Text(text.into())).await;
    }
    // Not without a limit: a page that stopped reading would keep its place.
    sent(&mut browser, Message::Close(None)).await;
}

async fn watch(
    browser: &mut WebSocket,
    call: client::Request,
    sound: bool,
    welcome: impl Fn() -> bool,
) -> Result<(), ()> {
    let watching = stream(browser, call, sound);
    let gone = async {
        while welcome() {
            tokio::time::sleep(ASK_EVERY).await;
        }
    };
    tokio::select! {
        result = watching => result,
        () = gone => Ok(()),
    }
}

async fn connect(call: client::Request, request: String) -> Result<Server, ()> {
    let connecting = tokio_tungstenite::connect_async(call);
    let (mut server, _) = timeout(PATIENCE, connecting)
        .await
        .map_err(drop)?
        .map_err(drop)?;
    server
        .send(tungstenite::Message::Text(request.into()))
        .await
        .map_err(drop)?;
    Ok(server)
}

/// The next piece of video, for whom its type does not matter.
async fn piece(server: &mut Server) -> Result<Bytes, ()> {
    loop {
        let message = timeout(PATIENCE, server.next()).await.map_err(drop)?;
        match message.ok_or(())?.map_err(drop)? {
            tungstenite::Message::Binary(data) => return Ok(data),
            // Anything else may contain an address.
            tungstenite::Message::Text(text) => drop(reply(&text).ok_or(())?),
            tungstenite::Message::Close(_) => return Err(()),
            _ => {}
        }
    }
}

/// The same as an endless MP4 file, for other programs. An error if the camera sends
/// nothing. `place` is given back when the program has left.
pub async fn endless(
    (go2rtc, login): (Url, Option<Secret>),
    source: String,
    sound: bool,
    place: impl Send + 'static,
    welcome: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<Body, ()> {
    let wanted = json!({ "type": "mse", "value": ANY_CODEC }).to_string();
    let request = request(&wanted, sound).ok_or(())?;
    let call = call(&go2rtc, &source, login.as_ref()).map_err(drop)?;
    let mut server = connect(call, request).await?;
    let mut order = Order::default();
    let mut next = order.pass(piece(&mut server).await?);
    let (sender, receiver) = mpsc::channel(WAITING);
    tokio::spawn(async move {
        let _place = place;
        let pass = async {
            // One that is too slow is cut off instead of piling up video.
            while let Ok(Ok(())) = timeout(PATIENCE, sender.send(next)).await {
                let Ok(piece) = piece(&mut server).await else {
                    return;
                };
                next = order.pass(piece);
            }
        };
        let gone = async {
            while welcome() {
                tokio::time::sleep(ASK_EVERY).await;
            }
        };
        tokio::select! {
            () = pass => {}
            () = gone => {}
            () = sender.closed() => {}
        }
    });
    Ok(Body::from_stream(futures::stream::unfold(
        receiver,
        async |mut receiver| {
            let piece = receiver.recv().await?;
            Some((Ok::<_, std::convert::Infallible>(piece), receiver))
        },
    )))
}

async fn stream(browser: &mut WebSocket, call: client::Request, sound: bool) -> Result<(), ()> {
    let first = timeout(PATIENCE, browser.recv()).await.map_err(drop)?;
    let Some(Ok(Message::Text(text))) = first else {
        return Ok(());
    };
    let request = request(&text, sound).ok_or(())?;
    // Sound cannot stand still, and its pieces look like key frames.
    let moves = sound && ["mp4a", "flac"].iter().any(|c| request.contains(c));
    let mut still = Still::new(!moves && stillness(&text) == Some(true));
    let mut order = Order::default();
    let mut server = connect(call, request).await?;
    loop {
        tokio::select! {
            message = timeout(PATIENCE, server.next()) => {
                let message = match message.map_err(drop)?.ok_or(())?.map_err(drop)? {
                    tungstenite::Message::Binary(data) => {
                        let before = still.is_rare();
                        let pieces = still.next(order.pass(data));
                        if still.is_rare() != before {
                            let kind = if before { "still" } else { "moving" };
                            let text = json!({ "type": kind }).to_string();
                            if !sent(browser, Message::Text(text.into())).await {
                                return Ok(());
                            }
                        }
                        for piece in pieces {
                            if !sent(browser, Message::Binary(piece)).await {
                                return Ok(());
                            }
                        }
                        continue;
                    }
                    tungstenite::Message::Text(text) => {
                        Message::Text(reply(&text).ok_or(())?.into())
                    }
                    tungstenite::Message::Close(_) => return Err(()),
                    _ => continue,
                };
                if !sent(browser, message).await {
                    return Ok(());
                }
            }
            message = browser.recv() => match message {
                Some(Ok(Message::Close(_)) | Err(_)) | None => return Ok(()),
                Some(Ok(Message::Text(text))) => {
                    let Some(wanted) = stillness(&text).filter(|_| !moves) else {
                        continue;
                    };
                    for piece in still.set(wanted) {
                        if !sent(browser, Message::Binary(piece)).await {
                            return Ok(());
                        }
                    }
                }
                Some(Ok(_)) => {}
            }
        }
    }
}

/// A browser that is too slow is cut off instead of piling up video.
async fn sent(browser: &mut WebSocket, message: Message) -> bool {
    matches!(timeout(PATIENCE, browser.send(message)).await, Ok(Ok(())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use config::Config;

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
        assert!(
            request(
                r#"{"type":"mse","value":"avc1.640029,hvc1.1.6.L153.B0"}"#,
                false
            )
            .is_some()
        );
        for bad in [
            r#"{"type":"webrtc/offer","value":"x"}"#,
            r#"{"type":"mse","value":"a\"b"}"#,
            r#"{"type":"mse"}"#,
            "x",
        ] {
            assert_eq!(request(bad, true), None, "{bad}");
        }
        let both = r#"{"type":"mse","value":"avc1.640029","still":true}"#;
        assert!(!request(both, false).unwrap().contains("still"));
        assert_eq!(stillness(both), Some(true));
        assert_eq!(stillness(r#"{"still":false}"#), Some(false));
        assert_eq!(stillness(r#"{"still":"yes"}"#), None);
    }

    #[test]
    fn nobody_can_listen_where_the_owner_does_not_want_it() {
        let text = r#"{"type":"mse","value":"avc1.640029, mp4a.40.2,flac"}"#;
        let value = |text: Option<String>| -> Value {
            let value: Value = serde_json::from_str(&text.unwrap()).unwrap();
            value["value"].clone()
        };
        assert_eq!(value(request(text, false)), "avc1.640029");
        assert_eq!(value(request(text, true)), "avc1.640029,mp4a.40.2,flac");
    }

    #[test]
    fn go2rtc_gets_the_streams_and_only_harmless_modules() {
        let text = "[storage]\nrecordings='/r'\ndata='/d'\n\
            [[camera]]\nname='a'\nmain='rtsp://h/main'\nsub='rtsp://h/sub'\nusername='u'\npassword='p#w'\n\
            [[camera]]\nname='b'\nmain='rtsp://h/main'";
        let config = Config::parse(text, |_| None).unwrap();
        let key = Secret::new("k");
        let value: Value =
            serde_json::from_str(&go2rtc_config(&config.api, &config.cameras, &key)).unwrap();
        assert_eq!(value["streams"]["a"], "rtsp://u:p%23w@h/sub");
        assert_eq!(value["streams"]["a.main"], "rtsp://u:p%23w@h/main");
        assert_eq!(value["streams"]["b"], "rtsp://h/main");
        assert_eq!(value["streams"].as_object().unwrap().len(), 3);
        let [a, b] = &config.cameras[..] else {
            panic!("two cameras")
        };
        assert_eq!(
            (source(a, false), source(a, true)),
            ("a".into(), "a.main".into())
        );
        assert_eq!(
            (source(b, false), source(b, true)),
            ("b".into(), "b".into())
        );
        assert_eq!(value["api"]["listen"], "127.0.0.1:1984");
        assert_eq!(value["rtsp"]["listen"], "127.0.0.1:11984");
        assert!(!value["app"]["modules"].to_string().contains("exec"));
    }

    #[tokio::test]
    async fn go2rtc_is_told_the_login_of_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("go2rtc.json");
        let url = Url::parse("http://127.0.0.1:1984").unwrap();
        let told = |login: Option<Secret>| {
            let request = call(&url, "a.main", login.as_ref()).unwrap();
            assert_eq!(request.uri(), "ws://127.0.0.1:1984/api/ws?src=a.main");
            let header = request.headers().get(header::AUTHORIZATION);
            header.map(|h| h.to_str().unwrap().to_owned())
        };
        // Somebody has a go2rtc of their own.
        assert_eq!(told(login(None).await), None);
        assert_eq!(told(login(Some(&file)).await), None);
        let new = go2rtc_key(&file).unwrap();
        assert_ne!(new.reveal(), go2rtc_key(&file).unwrap().reveal());
        std::fs::write(&file, r#"{"api":{"password":"abc"}}"#).unwrap();
        assert_eq!(go2rtc_key(&file).unwrap().reveal(), "abc");
        let expected = format!("Basic {}", BASE64_STANDARD.encode("nvr:abc"));
        assert_eq!(told(login(Some(&file)).await), Some(expected));
    }
}
