//! A camera whose packets are sometimes nonsense, as seen on a real one that was
//! too busy to send everything.

// Clippy knows only functions marked as tests, not what helps them.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use config::{Stream, Transport};
use receive::{Failure, FrameFormat, Receiver, Sink, VideoFrame, VideoParameters};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::net::tcp::OwnedWriteHalf;

const SDP: &str = "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
    m=video 0 RTP/AVP 96\r\na=rtpmap:96 H264/90000\r\n\
    a=fmtp:96 packetization-mode=1;sprop-parameter-sets=Z00AM42NQB4AIfTcBAQFAAAOpgABX5AE,aO48gA==\r\n\
    a=control:video\r\n";
const KEY: &[u8] = &[0x65, 0x88, 0x11, 0x11];
const OTHER: &[u8] = &[0x41, 0x9a, 0x11, 0x11];
/// No NAL unit begins like this.
const NONSENSE: &[u8] = &[0xff, 0x11, 0x11, 0x11];
/// Sent as an extension of the header that is longer than the packet.
const RUINED: &[u8] = &[0x00, 0x00, 0xff, 0xff];
/// Sent on the channel for reports, where it is none.
const REPORT: &[u8] = &[0x80, 0xc8, 0xff, 0xff];
/// Sent as it is, so nobody knows any more where the next packet begins.
const TORN: &[u8] = &[0x00, 0x01, 0x02, 0x03, b'\r', b'\n', b'\r', b'\n'];

/// Payload and whether it ends a picture.
type Payload = (&'static [u8], bool);

async fn send(to: &mut OwnedWriteHalf, pictures: &[&[Payload]]) {
    let mut number = 0u16;
    for (i, picture) in (0u32..).zip(pictures) {
        for (payload, end) in *picture {
            if *payload == TORN || *payload == REPORT {
                let mut raw = Vec::new();
                if *payload == REPORT {
                    raw.extend([b'$', 1, 0, payload.len() as u8]);
                }
                raw.extend(*payload);
                if to.write_all(&raw).await.is_err() {
                    return;
                }
                continue;
            }
            let mut packet = vec![b'$', 0];
            packet.extend((12 + payload.len() as u16).to_be_bytes());
            let extended = u8::from(*payload == RUINED) << 4;
            packet.extend([0x80 | extended, 96 | (u8::from(*end) << 7)]);
            packet.extend(number.to_be_bytes());
            packet.extend((i * 3600).to_be_bytes());
            packet.extend(7u32.to_be_bytes());
            packet.extend(*payload);
            number += 1;
            if to.write_all(&packet).await.is_err() {
                return;
            }
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Sends the pictures to everybody who connects. Returns the address and the
/// number of connections so far.
async fn camera(pictures: &'static [&'static [Payload]]) -> (Stream, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("rtsp://{}/main", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicU32::new(0));
    let count = connections.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            count.fetch_add(1, Ordering::Relaxed);
            let (from, mut to) = socket.into_split();
            tokio::spawn(async move {
                let mut lines = BufReader::new(from).lines();
                let (mut method, mut number) = (String::new(), String::new());
                while let Ok(Some(line)) = lines.next_line().await {
                    if let Some(n) = line.strip_prefix("CSeq: ") {
                        number = n.to_owned();
                    } else if line.ends_with("RTSP/1.0") {
                        method = line.split(' ').next().unwrap_or_default().to_owned();
                    } else if line.is_empty() {
                        let (more, body) = match method.as_str() {
                            "DESCRIBE" => ("Content-Type: application/sdp\r\n", SDP),
                            "SETUP" => (
                                "Session: 1\r\nTransport: RTP/AVP/TCP;unicast;interleaved=0-1\r\n",
                                "",
                            ),
                            _ => ("Session: 1\r\n", ""),
                        };
                        let answer = format!(
                            "RTSP/1.0 200 OK\r\nCSeq: {number}\r\n{more}Content-Length: {}\r\n\r\n{body}",
                            body.len()
                        );
                        if to.write_all(answer.as_bytes()).await.is_err() {
                            return;
                        }
                        if method == "PLAY" {
                            send(&mut to, pictures).await;
                        }
                    }
                }
            });
        }
    });
    let stream = Stream {
        url: url.parse().unwrap(),
        credentials: None,
        transport: Transport::Tcp,
        relayed: None,
    };
    (stream, connections)
}

#[derive(Default)]
struct Seen {
    pictures: usize,
    wanted: usize,
    broken: usize,
    ended: Vec<String>,
}

impl Sink for Seen {
    fn connecting(&mut self) {}
    fn broken(&mut self) {
        self.broken += 1;
    }
    async fn frame(&mut self, _: VideoFrame, _: Option<&VideoParameters>) -> Result<(), Failure> {
        self.pictures += 1;
        if self.pictures == self.wanted {
            return Err(Failure::Stopped);
        }
        Ok(())
    }
    async fn ended(&mut self, reason: Option<&str>) -> Result<(), Failure> {
        self.ended.extend(reason.map(str::to_owned));
        Ok(())
    }
}

async fn receive(stream: &Stream, wanted: usize) -> Seen {
    let mut seen = Seen {
        wanted,
        ..Seen::default()
    };
    let receiver = Receiver {
        name: "cam",
        stream,
        format: FrameFormat::MP4,
        sound: false,
    };
    let _ = tokio::time::timeout(Duration::from_secs(8), receiver.run(&mut seen)).await;
    seen
}

#[tokio::test]
async fn a_broken_packet_costs_one_picture_and_not_the_connection() {
    const PICTURES: &[&[Payload]] = &[
        &[(KEY, true)],
        &[(OTHER, true)],
        &[(NONSENSE, true)],
        &[(OTHER, true)],
        // In the middle of a picture that is sent in parts.
        &[
            (&[0x5c, 0x81, 0x9a, 0x11], false),
            (NONSENSE, false),
            (&[0x5c, 0x01, 0x11, 0x11], false),
            (&[0x5c, 0x41, 0x11, 0x11], true),
        ],
        &[(OTHER, true)],
        &[(KEY, true)],
        &[(OTHER, true)],
    ];
    let (stream, connections) = camera(PICTURES).await;
    let seen = receive(&stream, 6).await;
    assert_eq!(seen.ended, Vec::<String>::new());
    assert_eq!((seen.pictures, seen.broken), (6, 2));
    assert_eq!(connections.load(Ordering::Relaxed), 1);
}

/// A real camera sent one of these, and connecting again cost three seconds.
#[tokio::test]
async fn a_ruined_header_costs_one_picture_and_not_the_connection() {
    const PICTURES: &[&[Payload]] = &[
        &[(KEY, true)],
        &[(OTHER, true)],
        &[(RUINED, true)],
        &[(OTHER, true)],
        &[(KEY, true)],
        &[(OTHER, true)],
    ];
    let (stream, connections) = camera(PICTURES).await;
    let seen = receive(&stream, 5).await;
    assert_eq!(seen.ended, Vec::<String>::new());
    assert_eq!((seen.pictures, seen.broken), (5, 1));
    assert_eq!(connections.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_report_that_cannot_be_read_costs_nothing() {
    const PICTURES: &[&[Payload]] = &[
        &[(KEY, true)],
        &[(REPORT, false), (OTHER, true)],
        &[(OTHER, true)],
    ];
    let (stream, connections) = camera(PICTURES).await;
    let seen = receive(&stream, 3).await;
    assert_eq!(seen.ended, Vec::<String>::new());
    assert_eq!((seen.pictures, seen.broken), (3, 0));
    assert_eq!(connections.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn nothing_but_broken_packets_is_a_reason_to_connect_again() {
    const PICTURES: &[&[Payload]] = &[&[(KEY, true)], &[(NONSENSE, true)], &[(NONSENSE, true)]];
    let (stream, connections) = camera(PICTURES).await;
    let seen = receive(&stream, 2).await;
    assert_eq!((seen.pictures, seen.broken), (2, 2));
    assert_eq!(connections.load(Ordering::Relaxed), 2);
    // The owner reads what is wrong, not only that nothing comes.
    assert!(seen.ended[0].contains("F bit"), "{:?}", seen.ended);
}

#[tokio::test]
async fn what_came_before_the_connection_broke_is_kept() {
    let (stream, connections) = camera(&[
        &[(KEY, true)],
        &[(OTHER, true)],
        &[(OTHER, true)],
        &[(TORN, true)],
    ])
    .await;
    // The fourth one is the first of the next connection.
    let seen = receive(&stream, 4).await;
    assert_eq!(seen.pictures, 4);
    assert_eq!(connections.load(Ordering::Relaxed), 2);
    assert_eq!(seen.ended.len(), 1);
    assert!(seen.ended[0].contains("framing error"), "{:?}", seen.ended);
}

/// A camera over UDP that goes away right after it was connected to. Returns the
/// address and how often it was asked for its stream.
async fn camera_that_goes_away() -> (Stream, Arc<AtomicU32>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let stream = Stream {
        url: format!("rtsp://{}/main", listener.local_addr().unwrap())
            .parse()
            .unwrap(),
        credentials: None,
        transport: Transport::Udp,
        relayed: None,
    };
    let asked = Arc::new(AtomicU32::new(0));
    let count = asked.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (from, mut to) = socket.into_split();
            let mut lines = BufReader::new(from).lines();
            let (mut method, mut number, mut ports) = <(String, String, String)>::default();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Some(n) = line.strip_prefix("CSeq: ") {
                    number = n.to_owned();
                } else if let Some((_, p)) = line.split_once("client_port=") {
                    ports = p.to_owned();
                } else if line.ends_with("RTSP/1.0") {
                    method = line.split(' ').next().unwrap_or_default().to_owned();
                } else if line.is_empty() {
                    if method == "DESCRIBE" {
                        count.fetch_add(1, Ordering::Relaxed);
                    }
                    if method == "TEARDOWN" || count.load(Ordering::Relaxed) > 1 {
                        break;
                    }
                    let udp = "RTP/AVP/UDP;unicast";
                    let (more, body) = match method.as_str() {
                        "DESCRIBE" => ("Content-Type: application/sdp\r\n".to_owned(), SDP),
                        "SETUP" => (
                            format!(
                                "Session: 1\r\nTransport: {udp};client_port={ports};server_port=9000-9001\r\n"
                            ),
                            "",
                        ),
                        _ => ("Session: 1\r\n".to_owned(), ""),
                    };
                    let length = body.len();
                    let answer = format!(
                        "RTSP/1.0 200 OK\r\nCSeq: {number}\r\n{more}Content-Length: {length}\r\n\r\n{body}"
                    );
                    if to.write_all(answer.as_bytes()).await.is_err() || method == "PLAY" {
                        break;
                    }
                }
            }
        }
    });
    (stream, asked)
}

#[tokio::test]
async fn an_old_session_is_waited_for_only_once() {
    let (stream, asked) = camera_that_goes_away().await;
    let receiver = Receiver {
        name: "cam",
        stream: &stream,
        format: FrameFormat::MP4,
        sound: false,
    };
    let mut seen = Seen::default();
    let _ = tokio::time::timeout(Duration::from_secs(10), receiver.run(&mut seen)).await;
    // Once five seconds for the old session, then an attempt every second.
    let asked = asked.load(Ordering::Relaxed);
    assert!(asked >= 4, "asked {asked} times: {:?}", seen.ended);
}
