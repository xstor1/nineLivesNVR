//! Against a small camera made of a socket and a few answers.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use super::*;

const PROFILES: &str = "<trt:GetProfilesResponse>\
    <trt:Profiles token=\"big&amp;1\"><tt:Name>Main</tt:Name><tt:VideoEncoderConfiguration>\
    <tt:Encoding>H264</tt:Encoding><tt:Resolution><tt:Width>2560</tt:Width><tt:Height>1440</tt:Height></tt:Resolution>\
    </tt:VideoEncoderConfiguration><tt:PTZConfiguration token=\"p\"/></trt:Profiles>\
    <trt:Profiles token=\"small\"><tt:Name>Sub</tt:Name><tt:VideoEncoderConfiguration>\
    <tt:Encoding>H264</tt:Encoding><tt:Resolution><tt:Width>640</tt:Width><tt:Height>360</tt:Height></tt:Resolution>\
    </tt:VideoEncoderConfiguration></trt:Profiles></trt:GetProfilesResponse>";

fn answer(question: &str) -> String {
    let has = |name: &str| question.contains(&format!("<{name} "));
    if has("GetSystemDateAndTime") {
        return "<tds:R><tt:UTCDateTime><tt:Time><tt:Hour>1</tt:Hour><tt:Minute>2</tt:Minute><tt:Second>3</tt:Second></tt:Time>\
            <tt:Date><tt:Year>2020</tt:Year><tt:Month>1</tt:Month><tt:Day>5</tt:Day></tt:Date></tt:UTCDateTime></tds:R>".into();
    }
    if !question.contains("<Username>eva</Username>") {
        return "<s:Fault><s:Code><s:Value>s:Sender</s:Value><s:Subcode><s:Value>ter:NotAuthorized</s:Value></s:Subcode></s:Code></s:Fault>".into();
    }
    if has("GetCapabilities") {
        // Another host, as after a move to another network.
        return "<tds:C><tt:Media><tt:XAddr>http://10.0.0.9/onvif/media?x=1</tt:XAddr></tt:Media>\
            <tt:PTZ><tt:XAddr>http://10.0.0.9/onvif/ptz</tt:XAddr></tt:PTZ></tds:C>"
            .into();
    }
    if has("GetProfiles") {
        return PROFILES.into();
    }
    if has("GetStreamUri") {
        let name = if question.contains("big&amp;1") {
            "main"
        } else {
            "sub"
        };
        return format!(
            "<trt:R><trt:MediaUri><tt:Uri>rtsp://x:y@10.0.0.9:554/{name}?a=1&amp;b=2</tt:Uri></trt:MediaUri></trt:R>"
        );
    }
    if has("GetPresets") {
        return "<p:R><p:Preset token=\"1\"><tt:Name>Gate</tt:Name></p:Preset><p:Preset token=\"2\"/></p:R>".into();
    }
    "<p:R/>".into()
}

fn serve(mut stream: TcpStream, digest: bool, heard: &Mutex<Vec<String>>) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let (mut first, mut length, mut allowed) = (String::new(), 0, !digest);
    reader.read_line(&mut first).unwrap();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let line = line.trim().to_ascii_lowercase();
        if let Some(n) = line.strip_prefix("content-length:") {
            length = n.trim().parse().unwrap();
        }
        allowed |= line.starts_with("authorization: digest username=\"eva\"");
        if line.is_empty() {
            break;
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let body = String::from_utf8(body).unwrap();
    assert!(!body.contains("hunter2"), "the password itself is not sent");
    let (status, content) = if allowed {
        heard.lock().unwrap().push(format!("{first}{body}"));
        ("200 OK", answer(&body))
    } else {
        let status = "401 Unauthorized\r\nWWW-Authenticate: Digest realm=\"cam\", nonce=\"abc\", qop=\"auth\"";
        (status, String::new())
    };
    let xml = format!(
        "<s:Envelope xmlns:s=\"s\" xmlns:tt=\"tt\" xmlns:trt=\"trt\" xmlns:tds=\"tds\" xmlns:p=\"p\" xmlns:ter=\"ter\"><s:Body>{content}</s:Body></s:Envelope>"
    );
    let length = xml.len();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{xml}"
    )
    .unwrap();
}

fn camera(digest: bool) -> (u16, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let all = heard.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            serve(stream.unwrap(), digest, &all);
        }
    });
    (port, heard)
}

fn eva() -> Login {
    Some(("eva".into(), Secret::new("hunter2")))
}

#[test]
fn streams_are_found_where_the_camera_really_is() {
    for digest in [false, true] {
        let (port, heard) = camera(digest);
        let device = Device::open("127.0.0.1", port, &eva()).unwrap();
        let streams = device.streams().unwrap();
        let short: Vec<_> = streams.iter().map(|s| (s.width, s.url.as_str())).collect();
        assert_eq!(
            short,
            [
                (2560, "rtsp://127.0.0.1:554/main?a=1&b=2"),
                (640, "rtsp://127.0.0.1:554/sub?a=1&b=2")
            ]
        );
        let heard = heard.lock().unwrap();
        assert!(heard.last().unwrap().starts_with("POST /onvif/media?x=1 "));
        // The camera lives in 2020, and so does what it is told.
        assert!(heard.last().unwrap().contains(">2020-01-05T01:0"));
    }
}

#[test]
fn a_camera_is_turned() {
    let (port, heard) = camera(false);
    let device = Device::open("127.0.0.1", port, &eva()).unwrap();
    let movable = device.movable().unwrap();
    let speed = Speed {
        pan: -0.5,
        tilt: 7.0,
        zoom: 0.0,
    };
    movable.go(speed).unwrap();
    let last = || heard.lock().unwrap().last().unwrap().clone();
    let asked = last();
    assert!(asked.starts_with("POST /onvif/ptz "));
    assert!(asked.contains("<ProfileToken>big&amp;1</ProfileToken>"));
    assert!(asked.contains("x=\"-0.5\" y=\"1\"/>") && asked.contains("PT2S"));
    assert!(!asked.contains("<Zoom"), "it may have none");
    movable.stop().unwrap();
    assert!(last().contains("<Stop "));
    let presets = movable.presets().unwrap();
    let names: Vec<_> = presets.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["Gate", "2"]);
    movable.go_to("<1>").unwrap();
    assert!(last().contains("<PresetToken>&lt;1&gt;</PresetToken>"));
}

#[test]
fn wrong_logins_are_explained() {
    let (port, _) = camera(false);
    let adam: Login = Some(("adam".into(), Secret::new("hunter2")));
    for login in [adam, None] {
        let problem = Device::open("127.0.0.1", port, &login).err().unwrap();
        assert!(problem.contains("login"), "{problem}");
    }
    let nobody = Device::open("127.0.0.1", 1, &eva()).err().unwrap();
    assert!(nobody.contains("does not answer"), "{nobody}");
}
