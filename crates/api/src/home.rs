//! Switches between home and away by itself: at times of the week, or by the
//! phones that are in the network at home.
//!
//! It only acts when its opinion changes. Whoever switches by hand is obeyed
//! until somebody comes or leaves, or until the next time in the plan.

use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::{Extension, Json};
use jiff::{Timestamp, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tracing::{info, warn};

use crate::log::Told;
use crate::settings::{Refusal, internal, refuse};
use crate::{Connection, Shared, now_ms};

/// Phones sleep and do not answer for minutes.
const GRACE_MS: i64 = 600_000;
const LOOK: Duration = Duration::from_secs(15);
/// The computer slept, or somebody has put its clock right.
const LONGEST_LOOK_MS: i64 = 60_000;
const MOST_PHONES: usize = 20;
const MOST_SPANS: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    #[default]
    Hand,
    Week,
    Phones,
}

/// Nobody is at home then. A night belongs to the day on which it begins.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Span {
    /// Monday is 0.
    days: Vec<i8>,
    from: String,
    to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Phone {
    name: String,
    /// The number of its network card, which stays while addresses change.
    mac: String,
    address: Ipv4Addr,
    seen_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Auto {
    by: By,
    week: Vec<Span>,
    timezone: String,
    phones: Vec<Phone>,
    /// What it thought the last time, unlike what somebody switched by hand.
    away: Option<bool>,
}

fn minutes(text: &str) -> Option<i32> {
    let time = jiff::civil::Time::strptime("%H:%M", text).ok()?;
    Some(i32::from(time.hour()) * 60 + i32::from(time.minute()))
}

impl Span {
    fn holds(&self, day: i8, minute: i32) -> bool {
        let (Some(from), Some(to)) = (minutes(&self.from), minutes(&self.to)) else {
            return false;
        };
        let on = |day: i8| self.days.contains(&day);
        if from < to {
            on(day) && (from..to).contains(&minute)
        } else {
            (on(day) && minute >= from) || (on((day + 6) % 7) && minute < to)
        }
    }
}

impl Auto {
    fn check(&self) -> Result<(), &'static str> {
        if self.week.len() > MOST_SPANS {
            return Err("these are too many times");
        }
        for span in &self.week {
            if span.days.is_empty() || span.days.iter().any(|d| !(0..=6).contains(d)) {
                return Err("choose at least one day for each time");
            }
            match (minutes(&span.from), minutes(&span.to)) {
                (Some(from), Some(to)) if from != to => {}
                (Some(_), Some(_)) => return Err("both times are the same"),
                _ => return Err("times are written as \"08:00\""),
            }
        }
        if !self.week.is_empty() && TimeZone::get(&self.timezone).is_err() {
            return Err("the timezone is not known");
        }
        Ok(())
    }

    /// Who is in the network now.
    fn meet(&mut self, now: i64, near: &[(Ipv4Addr, String)]) {
        for phone in &mut self.phones {
            phone.seen_ms = phone.seen_ms.min(now);
            if let Some((address, _)) = near.iter().find(|(_, mac)| *mac == phone.mac) {
                (phone.address, phone.seen_ms) = (*address, now);
            }
        }
    }

    /// Whether nobody is at home and since when, or `None` if that is not known.
    /// `steady_ms` is since when the network can be seen without a break.
    fn opinion(&self, now: i64, steady_ms: Option<i64>) -> Option<(bool, i64)> {
        match self.by {
            By::Hand => None,
            By::Week => {
                let zone = TimeZone::get(&self.timezone).ok()?;
                let time = Timestamp::from_millisecond(now).ok()?.to_zoned(zone);
                let day = time.weekday().to_monday_zero_offset();
                let minute = i32::from(time.hour()) * 60 + i32::from(time.minute());
                let away = self.week.iter().any(|s| s.holds(day, minute));
                (!self.week.is_empty()).then_some((away, now))
            }
            By::Phones => {
                let last = self.phones.iter().map(|p| p.seen_ms).max()?;
                if now - last < GRACE_MS {
                    return Some((false, now));
                }
                // Nobody has left only because the server could not see them.
                let steady = steady_ms.filter(|since| now - since >= GRACE_MS)?;
                Some((true, last.max(steady)))
            }
        }
    }

    /// The new state, if it is time to switch.
    fn turn(&mut self, now: i64, steady_ms: Option<i64>) -> Option<(bool, i64)> {
        let (away, since) = self.opinion(now, steady_ms)?;
        (self.away.replace(away) != Some(away)).then_some((away, since))
    }
}

/// Devices that answer in the local network: `/proc/net/arp`.
fn neighbours(table: &str) -> Vec<(Ipv4Addr, String)> {
    let line = |line: &str| {
        let mut words = line.split_whitespace();
        let address = words.next()?.parse().ok()?;
        let flags = u32::from_str_radix(words.nth(1)?.strip_prefix("0x")?, 16).ok()?;
        let mac = words.next()?.to_ascii_lowercase();
        // Without this flag it was asked and did not answer.
        (flags & 2 != 0 && mac != "00:00:00:00:00:00").then_some((address, mac))
    };
    table.lines().skip(1).filter_map(line).collect()
}

/// The way out of the local network: `/proc/net/route`.
fn router(table: &str) -> Option<Ipv4Addr> {
    table.lines().skip(1).find_map(|line| {
        let mut words = line.split_whitespace().skip(1);
        let (to, by) = (words.next()?, words.next()?);
        let by = u32::from_str_radix(by, 16).ok()?;
        (to == "00000000" && by != 0).then(|| Ipv4Addr::from(by.to_ne_bytes()))
    })
}

/// Without a cable there is no way out any more, or nobody answers there.
fn online(router: Option<Ipv4Addr>, near: &[(Ipv4Addr, String)]) -> bool {
    router.is_some_and(|r| near.iter().any(|(address, _)| *address == r))
}

fn near() -> Vec<(Ipv4Addr, String)> {
    neighbours(&std::fs::read_to_string("/proc/net/arp").unwrap_or_default())
}

fn way_out() -> Option<Ipv4Addr> {
    router(&std::fs::read_to_string("/proc/net/route").unwrap_or_default())
}

/// Makes the system ask whether they are still there. What is sent does not
/// matter, and nobody has to answer it.
fn call(addresses: impl Iterator<Item = Ipv4Addr>) {
    let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
        return;
    };
    for address in addresses {
        // Not reachable is an answer as well, which the table will show.
        let _ = socket.send_to(&[], (address, 9));
    }
}

pub struct Home {
    path: PathBuf,
    auto: Mutex<Auto>,
    /// Held while the disk is busy.
    changing: Mutex<()>,
}

impl Home {
    pub fn new(path: PathBuf) -> Self {
        let known = std::fs::read(&path).ok();
        let known = known.and_then(|text| serde_json::from_slice(&text).ok());
        Self {
            path,
            auto: Mutex::new(known.unwrap_or_default()),
            changing: Mutex::default(),
        }
    }

    fn now(&self) -> Auto {
        let auto = self.auto.lock().unwrap_or_else(PoisonError::into_inner);
        auto.clone()
    }

    pub fn by(&self) -> By {
        self.now().by
    }

    fn set(&self, auto: Auto) {
        *self.auto.lock().unwrap_or_else(PoisonError::into_inner) = auto;
    }

    fn change<T>(
        &self,
        change: impl FnOnce(&mut Auto) -> Result<T, &'static str>,
    ) -> Result<T, Refusal> {
        let _turn = self.changing.lock();
        let mut auto = self.now();
        let result = change(&mut auto).map_err(refuse)?;
        auto.check().map_err(refuse)?;
        config::write_private(&self.path, &json!(auto).to_string()).map_err(|e| {
            warn!("cannot remember who belongs home: {e}");
            Refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                vec!["it could not be remembered".into()],
            )
        })?;
        self.set(auto);
        Ok(result)
    }

    fn forget(&self) {
        let _turn = self.changing.lock();
        let mut auto = self.now();
        auto.away = None;
        self.set(auto);
    }

    /// One look at the clock and at the network.
    fn look(
        &self,
        now: i64,
        near: &[(Ipv4Addr, String)],
        steady_ms: Option<i64>,
    ) -> Option<(bool, i64)> {
        let _turn = self.changing.lock();
        let mut auto = self.now();
        auto.meet(now, near);
        let switch = auto.turn(now, steady_ms);
        if switch.is_some()
            && let Err(e) = config::write_private(&self.path, &json!(auto).to_string())
        {
            warn!("cannot remember whether somebody is at home: {e}");
        }
        self.set(auto);
        switch
    }
}

/// Since when the network can be seen.
#[derive(Default)]
struct Steady {
    since_ms: Option<i64>,
    last_ms: i64,
}

impl Steady {
    fn see(&mut self, now: i64, online: bool) -> Option<i64> {
        let awake = (0..=LONGEST_LOOK_MS).contains(&(now - self.last_ms));
        self.last_ms = now;
        self.since_ms = online.then(|| self.since_ms.filter(|_| awake).unwrap_or(now));
        self.since_ms
    }
}

pub async fn run(app: Shared) {
    let mut every = tokio::time::interval(LOOK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut steady = Steady::default();
    loop {
        every.tick().await;
        let by = app.home.by();
        if by == By::Hand {
            steady = Steady::default();
            continue;
        }
        let (mine, mut seen) = (app.clone(), std::mem::take(&mut steady));
        let look = tokio::task::spawn_blocking(move || {
            let now = now_ms();
            let mut found = Vec::new();
            if by == By::Phones {
                found = near();
                let router = way_out();
                seen.see(now, online(router, &found));
                let phones = mine.home.now().phones;
                call(phones.iter().map(|p| p.address).chain(router));
            }
            if let Some((away, since)) = mine.home.look(now, &found, seen.since_ms) {
                match mine.mode.turn(away, since, now) {
                    Ok(mode) => info!(mode = mode.name(), ?by, "switched by itself"),
                    Err(e) => {
                        warn!("cannot remember whether somebody is at home: {e}");
                        // The next look tries it again.
                        mine.home.forget();
                    }
                }
            }
            seen
        });
        steady = look.await.unwrap_or_default();
    }
}

/// The device that asks, if it does so itself. Another server in between, such
/// as one for HTTPS, would be at home for ever.
fn asking(connection: &Connection, headers: &HeaderMap) -> Option<Ipv4Addr> {
    let between = ["forwarded", "x-forwarded-for", "x-real-ip", "via"];
    if between.iter().any(|name| headers.contains_key(*name)) {
        return None;
    }
    let Extension(ConnectInfo(peer)) = connection.as_ref()?;
    match peer.ip().to_canonical() {
        IpAddr::V4(address) if !address.is_loopback() => Some(address),
        _ => None,
    }
}

fn shown(app: &Shared, peer: Option<Ipv4Addr>) -> Value {
    let (auto, now, near) = (app.home.now(), now_ms(), near());
    let mac = |address: Ipv4Addr| near.iter().find(|(a, _)| *a == address).map(|(_, m)| m);
    let mine = peer.and_then(mac);
    let phones = auto.phones.iter().map(|p| {
        json!({
            "name": p.name,
            "home": now - p.seen_ms < GRACE_MS,
            "seen_ms": p.seen_ms,
            "mine": mine == Some(&p.mac),
        })
    });
    json!({
        "by": auto.by,
        "week": auto.week,
        "timezone": auto.timezone,
        "phones": phones.collect::<Vec<_>>(),
        // Whether the device that asks could be added.
        "here": mine.is_some() && mine != way_out().and_then(mac),
        "mode": crate::mode::state(&app.config(), &app.mode.now(), auto.by),
    })
}

pub async fn state(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
) -> Json<Value> {
    Json(shown(&app, asking(&connection, &headers)))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    by: Option<By>,
    week: Option<Vec<Span>>,
    timezone: Option<String>,
}

async fn apply(
    app: Shared,
    peer: Option<Ipv4Addr>,
    work: impl FnOnce(&Shared) -> Result<(), Refusal> + Send + 'static,
) -> Result<Json<Value>, Refusal> {
    let done = tokio::task::spawn_blocking(move || {
        work(&app)?;
        Ok(Json(shown(&app, peer)))
    });
    done.await.map_err(|_| internal())?
}

pub async fn change(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
    Json(wanted): Json<Change>,
) -> Result<Json<Value>, Refusal> {
    let work = move |app: &Shared| {
        app.home.change(|auto| {
            auto.by = wanted.by.unwrap_or(auto.by);
            if let Some(week) = wanted.week {
                auto.week = week;
            }
            if let Some(timezone) = wanted.timezone {
                auto.timezone = timezone;
            }
            // What it finds out next counts, whatever was switched before.
            auto.away = None;
            Ok(())
        })?;
        info!(by = ?app.home.by(), "home and away was set up");
        Ok(())
    };
    apply(app, asking(&connection, &headers), work).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct New {
    name: String,
    /// Otherwise the device that asks.
    address: Option<Ipv4Addr>,
}

const ELSEWHERE: &str = "this device is not in the network of the server. Open this page in the Wi-Fi at home, \
     with the address of the server itself";

pub async fn add(
    State(app): State<Shared>,
    Extension(told): Extension<Told>,
    connection: Connection,
    headers: HeaderMap,
    Json(new): Json<New>,
) -> Result<Json<Value>, Refusal> {
    let own = asking(&connection, &headers);
    told.about(new.name.trim());
    let work = move |app: &Shared| {
        let address = new.address.or(own).ok_or_else(|| refuse(ELSEWHERE))?;
        let find = |address: Ipv4Addr| near().into_iter().find(|(a, _)| *a == address);
        let mut found = find(address);
        for _ in 0..5 {
            if found.is_some() || !address.is_private() {
                break;
            }
            call(std::iter::once(address));
            std::thread::sleep(Duration::from_millis(400));
            found = find(address);
        }
        let router = way_out().and_then(find).map(|(_, mac)| mac);
        let (_, mac) = found
            .filter(|(_, mac)| Some(mac) != router.as_ref())
            .ok_or_else(|| match new.address {
                Some(_) => refuse("no device answers at this address"),
                None => refuse(ELSEWHERE),
            })?;
        let name = new.name.trim().to_owned();
        app.home
            .change(|auto| join(auto, name, mac, address, now_ms()))
    };
    apply(app, asking(&connection, &headers), work).await
}

fn join(
    auto: &mut Auto,
    name: String,
    mac: String,
    address: Ipv4Addr,
    now: i64,
) -> Result<(), &'static str> {
    if !(1..=40).contains(&name.chars().count()) || name.chars().any(char::is_control) {
        return Err("the name needs 1 to 40 characters");
    }
    // The same phone gets a new name.
    auto.phones.retain(|p| p.mac != mac);
    if auto.phones.iter().any(|p| p.name == name) {
        return Err("there is already a phone with this name");
    }
    if auto.phones.len() >= MOST_PHONES {
        return Err("these are too many phones");
    }
    auto.phones.push(Phone {
        name,
        mac,
        address,
        seen_ms: now,
    });
    Ok(())
}

pub async fn remove(
    State(app): State<Shared>,
    connection: Connection,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Result<Json<Value>, Refusal> {
    let work = move |app: &Shared| {
        app.home.change(|auto| {
            auto.phones.retain(|p| p.name != name);
            Ok(())
        })
    };
    apply(app, asking(&connection, &headers), work).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: i64 = 60_000;
    /// 2026-12-23T22:36:40Z, a Wednesday.
    const T0: i64 = 1_798_065_400_000;
    const ANNA: &str = "aa:bb:cc:00:00:01";
    const BEN: &str = "aa:bb:cc:00:00:02";

    fn phones() -> Auto {
        let mut auto = Auto {
            by: By::Phones,
            ..Auto::default()
        };
        for (name, mac, n) in [("Anna", ANNA, 5), ("Ben", BEN, 6)] {
            let address = Ipv4Addr::new(192, 168, 1, n);
            join(&mut auto, name.into(), mac.into(), address, T0).unwrap();
        }
        auto
    }

    fn at(mac: &str, n: u8) -> (Ipv4Addr, String) {
        (Ipv4Addr::new(192, 168, 1, n), mac.into())
    }

    #[test]
    fn the_tables_of_the_system_are_read() {
        let arp = "IP address       HW type     Flags       HW address            Mask     Device\n\
                   192.168.1.1      0x1         0x2         AA:BB:CC:00:00:FF     *        eth0\n\
                   192.168.1.5      0x1         0x0         aa:bb:cc:00:00:01     *        eth0\n\
                   192.168.1.6      0x1         0x2         00:00:00:00:00:00     *        eth0\n\
                   nonsense\n";
        assert_eq!(neighbours(arp), [at("aa:bb:cc:00:00:ff", 1)]);
        let route = "Iface\tDestination\tGateway \tFlags\n\
                     eth0\t0001A8C0\t00000000\t0001\n\
                     eth0\t00000000\t0101A8C0\t0003\n";
        assert_eq!(router(route), Some(Ipv4Addr::new(192, 168, 1, 1)));
        assert_eq!((neighbours("").len(), router("")), (0, None));
    }

    #[test]
    fn away_begins_when_the_last_phone_has_left() {
        let mut auto = phones();
        let steady = Some(T0 - 60 * MINUTE);
        auto.meet(T0, &[at(ANNA, 5), at(BEN, 6)]);
        assert_eq!(auto.turn(T0, steady), Some((false, T0)));
        // Ben goes, then Anna. Her phone also sleeps for some minutes before.
        auto.meet(T0 + 9 * MINUTE, &[at(ANNA, 5)]);
        assert_eq!(auto.turn(T0 + 18 * MINUTE, steady), None);
        let gone = T0 + 19 * MINUTE;
        assert_eq!(auto.turn(gone, steady), Some((true, T0 + 9 * MINUTE)));
        assert_eq!(auto.turn(gone + MINUTE, steady), None, "only once");
        // Back at once, and with another address.
        auto.meet(gone + 2 * MINUTE, &[at(BEN, 77)]);
        let back = auto.turn(gone + 2 * MINUTE, steady);
        assert_eq!(back, Some((false, gone + 2 * MINUTE)));
        assert_eq!(auto.phones[1].address, Ipv4Addr::new(192, 168, 1, 77));
    }

    #[test]
    fn nobody_leaves_because_the_network_fails() {
        let mut auto = phones();
        assert_eq!(auto.turn(T0, None), Some((false, T0)));
        assert_eq!(auto.turn(T0 + 60 * MINUTE, None), None);
        // It works again, and the phones get time to answer.
        let again = T0 + 61 * MINUTE;
        assert_eq!(auto.turn(again + 9 * MINUTE, Some(again)), None);
        let later = auto.turn(again + 10 * MINUTE, Some(again));
        assert_eq!(later, Some((true, again)));

        let router = Ipv4Addr::new(192, 168, 1, 1);
        assert!(online(Some(router), &[at("aa:bb:cc:00:00:ff", 1)]));
        assert!(!online(Some(router), &[at(ANNA, 5)]), "it does not answer");
        assert!(!online(None, &[at(ANNA, 5)]), "the cable was pulled");

        let mut steady = Steady::default();
        assert_eq!(steady.see(T0, true), Some(T0));
        assert_eq!(steady.see(T0 + 15_000, true), Some(T0));
        assert_eq!(steady.see(T0 + 30_000, false), None);
        assert_eq!(steady.see(T0 + 45_000, true), Some(T0 + 45_000));
        // The computer was asleep.
        let morning = T0 + 500 * MINUTE;
        assert_eq!(steady.see(morning, true), Some(morning));
    }

    #[test]
    fn a_switch_that_was_not_kept_is_tried_again() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::new(dir.path().join("home.json"));
        home.set(phones());
        let near = [at(ANNA, 5)];
        assert_eq!(home.look(T0, &near, None), Some((false, T0)));
        assert_eq!(home.look(T0 + 1, &near, None), None);
        home.forget();
        assert_eq!(home.look(T0 + 2, &near, None), Some((false, T0 + 2)));
    }

    #[test]
    fn a_clock_that_was_wrong_keeps_nobody_at_home() {
        let mut auto = phones();
        auto.phones.iter_mut().for_each(|p| p.seen_ms = i64::MAX);
        auto.meet(T0, &[]);
        let steady = Some(T0 - 60 * MINUTE);
        assert_eq!(auto.turn(T0 + 10 * MINUTE, steady), Some((true, T0)));
    }

    #[test]
    fn without_phones_nothing_is_known() {
        let mut auto = Auto {
            by: By::Phones,
            ..Auto::default()
        };
        assert_eq!(auto.turn(T0, Some(0)), None);
        auto.by = By::Week;
        assert_eq!(auto.turn(T0, None), None);
    }

    #[test]
    fn the_week_is_that_of_the_place() {
        let span = |days: &[i8], from: &str, to: &str| Span {
            days: days.to_vec(),
            from: from.into(),
            to: to.into(),
        };
        let mut auto = Auto {
            by: By::Week,
            timezone: "Europe/Prague".into(),
            week: vec![span(&[2], "23:30", "06:00"), span(&[0], "08:00", "16:30")],
            ..Auto::default()
        };
        auto.check().unwrap();
        // 23:36 on Wednesday in Prague.
        assert_eq!(auto.turn(T0, None), Some((true, T0)));
        let mut away = |minutes: i64| auto.turn(T0 + minutes * MINUTE, None).map(|(away, _)| away);
        assert_eq!(away(6 * 60), None, "05:36 on Thursday");
        assert_eq!(away(6 * 60 + 24), Some(false));
        assert_eq!(away(24 * 60), None, "Thursday is not chosen");
        assert_eq!(away((4 * 24 + 9) * 60), Some(true), "Monday, 08:36");
        assert_eq!(away((4 * 24 + 17) * 60), Some(false));
        for wrong in [
            span(&[], "08:00", "09:00"),
            span(&[7], "08:00", "09:00"),
            span(&[1], "08:00", "08:00"),
            span(&[1], "8 o'clock", "09:00"),
        ] {
            auto.week = vec![wrong];
            assert!(auto.check().is_err());
        }
    }

    #[test]
    fn a_server_in_between_is_no_phone() {
        let from = |address: &str| Some(Extension(ConnectInfo(address.parse().unwrap())));
        let phone = Ipv4Addr::new(192, 168, 1, 5);
        let none = HeaderMap::new();
        assert_eq!(asking(&from("192.168.1.5:5000"), &none), Some(phone));
        assert_eq!(
            asking(&from("[::ffff:192.168.1.5]:5000"), &none),
            Some(phone)
        );
        assert_eq!(asking(&from("127.0.0.1:5000"), &none), None);
        assert_eq!(asking(&None, &none), None);
        let between = HeaderMap::from_iter([(
            axum::http::HeaderName::from_static("x-forwarded-for"),
            axum::http::HeaderValue::from_static("192.168.1.5"),
        )]);
        assert_eq!(asking(&from("192.168.1.5:5000"), &between), None);
    }

    #[test]
    fn a_phone_is_known_once() {
        let mut auto = phones();
        let place = Ipv4Addr::new(192, 168, 1, 5);
        join(&mut auto, "Anna 2".into(), ANNA.into(), place, T0).unwrap();
        assert_eq!(auto.phones.len(), 2);
        let other = "aa:bb:cc:00:00:03".to_owned();
        for name in ["Ben", "", "a\nb"] {
            assert!(join(&mut auto, name.into(), other.clone(), place, T0).is_err());
        }
    }
}
