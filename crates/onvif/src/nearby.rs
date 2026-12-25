//! Which cameras are in the network: a question to all (WS-Discovery) and whoever answers.
//!
//! It needs no login and changes nothing. Cameras behind a router do not hear it.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

use roxmltree::{Document, Node};
use serde::Serialize;
use url::Url;

use crate::soap::{all, text};

/// Where every device listens that knows WS-Discovery.
const GROUP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 3702);
/// A computer with containers has many networks.
const MOST_NETWORKS: usize = 32;
const MOST_FOUND: usize = 256;
const LONGEST_NAME: usize = 64;
/// UDP can get lost, and some cameras know only one of the two kinds.
const KINDS: [&str; 2] = [
    "<d:Types xmlns:n=\"http://www.onvif.org/ver10/network/wsdl\">n:NetworkVideoTransmitter</d:Types>",
    "<d:Types xmlns:n=\"http://www.onvif.org/ver10/device/wsdl\">n:Device</d:Types>",
];
const AGAIN: Duration = Duration::from_millis(700);

/// A camera that has answered.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Nearby {
    pub host: Ipv4Addr,
    /// Of ONVIF.
    pub port: u16,
    /// What it calls itself. Often only the maker.
    pub name: Option<String>,
    pub model: Option<String>,
}

/// Asks in all networks of this computer and waits so long for answers.
pub fn nearby(within: Duration) -> Result<Vec<Nearby>, String> {
    let table = std::fs::read_to_string("/proc/net/fib_trie").unwrap_or_default();
    let mut own = own_addresses(&table);
    own.truncate(MOST_NETWORKS);
    if own.is_empty() {
        own.push(Ipv4Addr::UNSPECIFIED);
    }
    ask_from(&own, GROUP.into(), within)
}

fn ask_from(own: &[Ipv4Addr], group: SocketAddr, within: Duration) -> Result<Vec<Nearby>, String> {
    let answers: Vec<_> = std::thread::scope(|s| {
        let asked = own
            .iter()
            .map(|ip| s.spawn(move || ask_once(*ip, group, within)));
        // All of them have to run before the first one is waited for.
        let asked: Vec<_> = asked.collect();
        asked.into_iter().flat_map(|t| t.join()).collect()
    });
    if answers.iter().all(Result::is_err) {
        return Err("this computer cannot ask in its network".into());
    }
    let found: BTreeMap<_, _> = answers.into_iter().flatten().flatten().collect();
    Ok(found.into_values().take(MOST_FOUND).collect())
}

/// The question leaves by the network to which `own` belongs.
fn ask_once(
    own: Ipv4Addr,
    group: SocketAddr,
    within: Duration,
) -> std::io::Result<BTreeMap<Ipv4Addr, Nearby>> {
    let socket = UdpSocket::bind((own, 0))?;
    let begun = Instant::now();
    let mut asked = 0;
    let mut found = BTreeMap::new();
    let mut buffer = vec![0; 1 << 16];
    while begun.elapsed() < within && found.len() < MOST_FOUND {
        if asked < 2 && begun.elapsed() >= AGAIN * asked {
            for kind in KINDS {
                socket.send_to(question(kind)?.as_bytes(), group)?;
            }
            asked += 1;
        }
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        // Nothing yet, or somebody refused an earlier question.
        let Ok((length, SocketAddr::V4(from))) = socket.recv_from(&mut buffer) else {
            continue;
        };
        let answer = buffer.get(..length).unwrap_or_default();
        if let Some(camera) = read(&String::from_utf8_lossy(answer), *from.ip()) {
            found.insert(camera.host, camera);
        }
    }
    Ok(found)
}

fn question(kind: &str) -> std::io::Result<String> {
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(std::io::Error::other)?;
    let id = u128::from_be_bytes(id);
    let part = |shift: u32, digits: u32| (id >> shift) & ((1u128 << (digits * 4)) - 1);
    Ok(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <e:Envelope xmlns:e=\"http://www.w3.org/2003/05/soap-envelope\" \
         xmlns:w=\"http://schemas.xmlsoap.org/ws/2004/08/addressing\" \
         xmlns:d=\"http://schemas.xmlsoap.org/ws/2005/04/discovery\"><e:Header>\
         <w:MessageID>uuid:{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}</w:MessageID>\
         <w:To e:mustUnderstand=\"true\">urn:schemas-xmlsoap-org:ws:2005:04:discovery</w:To>\
         <w:Action e:mustUnderstand=\"true\">http://schemas.xmlsoap.org/ws/2005/04/discovery/Probe</w:Action>\
         </e:Header><e:Body><d:Probe>{kind}</d:Probe></e:Body></e:Envelope>",
        part(96, 8),
        part(80, 4),
        part(64, 3),
        part(48, 3),
        part(0, 12),
    ))
}

/// What a device says about itself. Printers answer as well. The address is the one from
/// which the answer came: many cameras name one from another network.
fn read(answer: &str, from: Ipv4Addr) -> Option<Nearby> {
    let document = Document::parse(answer).ok()?;
    let mut matches = all(document.root_element(), "ProbeMatch");
    matches.find_map(|m| camera(m, from))
}

fn camera(answer: Node, from: Ipv4Addr) -> Option<Nearby> {
    let scopes = text(answer, "Scopes").unwrap_or_default();
    let types = text(answer, "Types").unwrap_or_default();
    if !types.contains("NetworkVideoTransmitter") && !scopes.contains("onvif://www.onvif.org") {
        return None;
    }
    let scope = |kind: &str| {
        let mut all = scopes.split_whitespace();
        let value = all.find_map(|s| {
            s.strip_prefix("onvif://www.onvif.org/")?
                .strip_prefix(kind)?
                .strip_prefix('/')
        })?;
        let value: String = config::decode(value)
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(LONGEST_NAME)
            .collect();
        Some(value.trim().to_owned()).filter(|v| !v.is_empty())
    };
    let addresses = text(answer, "XAddrs").unwrap_or_default();
    let addresses = addresses
        .split_whitespace()
        .filter_map(|a| Url::parse(a).ok());
    let addresses: Vec<_> = addresses.filter(|u| u.scheme() == "http").collect();
    let here = |u: &&Url| u.host_str().and_then(|h| h.parse().ok()) == Some(IpAddr::V4(from));
    let address = addresses.iter().find(here).or(addresses.first());
    Some(Nearby {
        host: from,
        port: address.and_then(|u| u.port()).unwrap_or(80),
        name: scope("name"),
        model: scope("hardware"),
    })
}

/// The addresses of this computer, one for each network: from `/proc/net/fib_trie`.
fn own_addresses(table: &str) -> Vec<Ipv4Addr> {
    let mut last = None;
    let mut found = Vec::new();
    for line in table.lines() {
        if let Some((_, address)) = line.split_once("|-- ") {
            last = address.trim().parse::<Ipv4Addr>().ok();
        } else if line.contains("/32 host LOCAL")
            && let Some(address) = last
            && !address.is_loopback()
            && !found.contains(&address)
        {
            found.push(address);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    const HERE: Ipv4Addr = Ipv4Addr::new(192, 168, 1, 20);

    fn answer(types: &str, scopes: &str, addresses: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><SOAP-ENV:Envelope xmlns:SOAP-ENV=\"e\" xmlns:d=\"d\"><SOAP-ENV:Body><d:ProbeMatches>\
             <d:ProbeMatch><d:Types>{types}</d:Types><d:Scopes>{scopes}</d:Scopes><d:XAddrs>{addresses}</d:XAddrs>\
             </d:ProbeMatch></d:ProbeMatches></SOAP-ENV:Body></SOAP-ENV:Envelope>"
        )
    }

    #[test]
    fn a_camera_tells_its_name_and_port() {
        let scopes = "onvif://www.onvif.org/type/video_encoder  onvif://www.onvif.org/hardware/DS-2CD2143\n\
                      onvif://www.onvif.org/name/Front%20door%0A";
        let addresses = "http://10.0.0.1:9000/x http://192.168.1.20:8000/onvif/device_service";
        let found = read(
            &answer("dn:NetworkVideoTransmitter", scopes, addresses),
            HERE,
        );
        let camera = Nearby {
            host: HERE,
            port: 8000,
            name: Some("Front door".into()),
            model: Some("DS-2CD2143".into()),
        };
        assert_eq!(found, Some(camera));
        // It has moved to another network and does not know it yet.
        let moved = read(
            &answer("dn:NetworkVideoTransmitter", "", "http://10.0.0.9/x"),
            HERE,
        );
        let moved = moved.unwrap();
        assert_eq!((moved.host, moved.port, moved.name), (HERE, 80, None));
        let long = format!("onvif://www.onvif.org/name/{}", "x".repeat(5000));
        let long = read(&answer("", &long, "nonsense"), HERE).unwrap();
        assert_eq!(long.name.unwrap().len(), LONGEST_NAME);
    }

    #[test]
    fn what_is_no_camera_is_left_out() {
        let printer = answer(
            "wsdp:Device wprt:PrintDeviceType",
            "",
            "http://192.168.1.20/",
        );
        for odd in [
            printer.as_str(),
            "",
            "<a",
            "<a/>",
            "<!DOCTYPE a [<!ENTITY b 'c'>]><a>&b;</a>",
        ] {
            assert_eq!(read(odd, HERE), None, "{odd}");
        }
    }

    #[test]
    fn every_network_of_the_computer_is_known() {
        let table = "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 0.0.0.0\n        /0 universe UNICAST\n\
             |-- 127.0.0.1\n        /32 host LOCAL\n     |-- 192.168.1.0\n        /24 link UNICAST\n\
             |-- 192.168.1.5\n        /32 host LOCAL\n     |-- 192.168.1.255\n        /32 link BROADCAST\n\
             Local:\n     |-- 192.168.1.5\n        /32 host LOCAL\n     |-- 10.0.0.1\n        /32 host LOCAL\n";
        let own = ["192.168.1.5", "10.0.0.1"].map(|a| a.parse::<Ipv4Addr>().unwrap());
        assert_eq!(own_addresses(table), own);
        assert!(own_addresses("").is_empty());
    }

    #[test]
    fn a_camera_that_answers_is_found_once() {
        let camera = UdpSocket::bind("127.0.0.1:0").unwrap();
        let group = camera.local_addr().unwrap();
        std::thread::spawn(move || {
            let mut buffer = [0; 4096];
            let mut ids = Vec::new();
            loop {
                let (length, from) = camera.recv_from(&mut buffer).unwrap();
                let question = String::from_utf8(buffer[..length].to_vec()).unwrap();
                let document = Document::parse(&question).unwrap();
                let id = all(document.root(), "MessageID").next().unwrap().text();
                let id = id.unwrap().to_owned();
                assert!(id.len() == 41 && !ids.contains(&id), "{id}");
                ids.push(id);
                // What is not XML must not end the search.
                camera.send_to(b"\xff\xfe<", from).unwrap();
                let types = "dn:NetworkVideoTransmitter";
                let text = answer(types, "", "http://127.0.0.1:8899/x");
                camera.send_to(text.as_bytes(), from).unwrap();
            }
        });
        let own = [Ipv4Addr::LOCALHOST, Ipv4Addr::new(192, 0, 2, 1)];
        let found = ask_from(&own, group, Duration::from_secs(1)).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].host, found[0].port), (Ipv4Addr::LOCALHOST, 8899));
        // This computer does not have such an address.
        assert!(ask_from(&own[1..], group, Duration::from_millis(1)).is_err());
    }
}
