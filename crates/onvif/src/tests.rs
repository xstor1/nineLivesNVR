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

/// As different makers write it.
const NEWS: &str = "<p:NotificationMessage><p:Topic>tns1:RuleEngine/MyRuleDetector/Visitor</p:Topic><p:Message>\
    <tt:Message UtcTime=\"2020-01-05T01:02:03Z\" PropertyOperation=\"Changed\"><tt:Source><tt:SimpleItem Name=\"Source\" Value=\"0\"/></tt:Source>\
    <tt:Data><tt:SimpleItem Name=\"State\" Value=\"true\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage><p:Topic>tns1:Device/Trigger/DigitalInput</p:Topic><p:Message>\
    <tt:Message UtcTime=\"x\" PropertyOperation=\"Initialized\"><tt:Source><tt:SimpleItem Name=\"InputToken\" Value=\"1\"/></tt:Source>\
    <tt:Data><tt:SimpleItem Name=\"LogicalState\" Value=\"0\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage><p:Topic>tns1:RuleEngine/TPSmartEventDetector/TPSmartEvent</p:Topic><p:Message>\
    <tt:Message UtcTime=\"x\" PropertyOperation=\"Changed\">\
    <tt:Data><tt:SimpleItem Name=\"IsVehicle\" Value=\"True\"/><tt:SimpleItem Name=\"IsPet\" Value=\"false\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage><p:Topic>tns1:RuleEngine/LineDetector/Crossed</p:Topic><p:Message>\
    <tt:Message UtcTime=\"x\"><tt:Data><tt:SimpleItem Name=\"ObjectId\" Value=\"1\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage><p:Topic>tns1:RuleEngine/CellMotionDetector/Motion</p:Topic><p:Message>\
    <tt:Message UtcTime=\"x\" PropertyOperation=\"Deleted\"><tt:Data><tt:SimpleItem Name=\"IsMotion\" Value=\"true\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage><p:Topic>tns1:Monitoring/ProcessorUsage</p:Topic><p:Message>\
    <tt:Message UtcTime=\"x\"><tt:Data><tt:SimpleItem Name=\"Value\" Value=\"1\"/></tt:Data></tt:Message></p:Message></p:NotificationMessage>\
    <p:NotificationMessage/>";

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
            <tt:PTZ><tt:XAddr>http://10.0.0.9/onvif/ptz</tt:XAddr></tt:PTZ>\
            <tt:Events><tt:XAddr>http://10.0.0.9/onvif/events</tt:XAddr></tt:Events></tds:C>"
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
    if has("GetEventProperties") {
        return "<p:R xmlns:w=\"w\"><p:TopicSet><tt:RuleEngine><MyRule><Visitor w:topic=\"true\"/><Dust w:topic=\"true\"/></MyRule>\
            <Smart w:topic=\"true\"><tt:D><tt:SimpleItemDescription Name=\"IsPerson\"/><tt:SimpleItemDescription Name=\"IsMotion\"/></tt:D></Smart>\
            </tt:RuleEngine></p:TopicSet></p:R>".into();
    }
    if has("CreatePullPointSubscription") {
        return "<p:R><p:SubscriptionReference xmlns:a=\"urn:axis\"><p:Address>http://10.0.0.9/onvif/pull?id=7</p:Address>\
            <p:ReferenceParameters><a:Id>&lt;4&gt;</a:Id></p:ReferenceParameters></p:SubscriptionReference></p:R>"
            .into();
    }
    if has("PullMessages") {
        return format!("<p:PullMessagesResponse>{NEWS}</p:PullMessagesResponse>");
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
fn a_camera_tells_what_it_notices() {
    use config::OwnEvent::{Animal, Doorbell, Input, Line, Motion, Person, Vehicle};
    for digest in [false, true] {
        let (port, heard) = camera(digest);
        let device = Device::open("127.0.0.1", port, &eva()).unwrap();
        let offers = device.offers().unwrap();
        assert_eq!(offers.into_iter().collect::<Vec<_>>(), [Doorbell, Person]);
        let mut listener = device.listen().unwrap();
        let told = listener.news().unwrap();
        let short: Vec<_> = told.iter().map(|t| (t.what, t.on, t.known)).collect();
        assert_eq!(
            short,
            [
                (Doorbell, Some(true), false),
                (Input, Some(false), true),
                (Vehicle, Some(true), false),
                (Animal, Some(false), false),
                (Line, None, false),
                (Motion, Some(false), false),
            ]
        );
        assert_ne!(told[0].source, told[1].source);
        let last = || heard.lock().unwrap().last().unwrap().clone();
        // It is asked where it is, but hears its own words.
        let asked = last();
        assert!(asked.starts_with("POST /onvif/pull?id=7 "), "{asked}");
        assert!(asked.contains(">http://10.0.0.9/onvif/pull?id=7</To>"));
        assert!(asked.contains("<Id xmlns=\"urn:axis\">&lt;4&gt;</Id>"));
        drop(listener);
        assert!(last().contains("<Unsubscribe "));
    }
}

/// A camera that answers everything with this, and counts the logins it was sent.
fn always(answer: String) -> (u16, Arc<Mutex<usize>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let logins = Arc::new(Mutex::new(0));
    let count = logins.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut question = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            // The question ends without the end of a line.
            while !question.contains("</s:Envelope>") {
                let mut some = [0; 4096];
                let n = reader.read(&mut some).unwrap();
                question += std::str::from_utf8(&some[..n]).unwrap();
            }
            assert!(
                !question.contains("Basic "),
                "the password is not sent bare"
            );
            *count.lock().unwrap() += usize::from(question.contains("<Username>"));
            stream.write_all(answer.as_bytes()).unwrap();
        }
    });
    (port, logins)
}

#[test]
fn every_kind_of_refusal_is_known_and_costs_few_logins() {
    let http = |header: &str| {
        format!("HTTP/1.1 401 No\r\n{header}Content-Length: 0\r\nConnection: close\r\n\r\n")
    };
    let fault = |content: &str| {
        let xml = format!(
            "<s:Envelope xmlns:s=\"s\" xmlns:w=\"w\"><s:Body><s:Fault>{content}</s:Fault></s:Body></s:Envelope>"
        );
        let length = xml.len();
        format!("HTTP/1.1 400 No\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{xml}")
    };
    let digest = "WWW-Authenticate: Digest realm=\"cam\", nonce=\"abc\", qop=\"auth\"\r\n";
    let basic = "WWW-Authenticate: Basic realm=\"cam\"\r\n";
    // Many cameras lock out after five wrong ones, for the recording as well.
    for (answer, most) in [
        (http(""), 1),
        (http(basic), 1),
        (http(digest), 2),
        (http(&format!("{basic}{digest}")), 2),
        (
            fault(
                "<s:Code><s:Subcode><s:Value>w:FailedAuthentication</s:Value></s:Subcode></s:Code>",
            ),
            1,
        ),
        (fault("<faultcode>w:FailedCheck</faultcode>"), 1),
        (
            fault(
                "<s:Code><s:Value>s:Sender</s:Value></s:Code><s:Reason><s:Text>Sender not Authorized</s:Text></s:Reason>",
            ),
            1,
        ),
    ] {
        let (port, logins) = always(answer.clone());
        let problem = Device::open("127.0.0.1", port, &eva()).err().unwrap();
        assert!(is_refusal(&problem), "{answer}: {problem}");
        assert_eq!(*logins.lock().unwrap(), most, "{answer}");
    }
    let (port, _) = always(fault("<s:Code><s:Value>s:Receiver</s:Value></s:Code>"));
    let other = Device::open("127.0.0.1", port, &eva()).err().unwrap();
    assert!(!is_refusal(&other), "{other}");
}

#[test]
fn wrong_logins_are_explained() {
    let (port, _) = camera(false);
    let adam: Login = Some(("adam".into(), Secret::new("hunter2")));
    for login in [adam, None] {
        let problem = Device::open("127.0.0.1", port, &login).err().unwrap();
        assert!(is_refusal(&problem), "{problem}");
    }
    let nobody = Device::open("127.0.0.1", 1, &eva()).err().unwrap();
    assert!(!is_refusal(&nobody));
    assert!(nobody.contains("does not answer"), "{nobody}");
}
