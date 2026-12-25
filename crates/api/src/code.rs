//! The second step of a login: a code that an app on a phone shows for half a minute
//! (RFC 6238), as many other services use it.

use std::collections::HashMap;

use anyhow::{Result, anyhow};
use config::Secret;
use data_encoding::BASE32_NOPAD;
use hmac::{Hmac, Mac};
use qrcodegen::{QrCode, QrCodeEcc};
use serde_json::{Value, json};
use sha1::Sha1;

const STEP_MS: i64 = 30_000;
/// The clocks of phone and server are never quite the same.
const AROUND: i64 = 1;
/// So far apart somebody is told that a clock is wrong, when the code is set up.
const LOST: i64 = 2 * 60 * 24;
/// So many wrong ones in a row, then nobody can try for a while. There are only a
/// million codes, and whoever gets here knows the password already.
const MOST_WRONG: u32 = 5;
const REST_MS: i64 = 10 * 60_000;

fn code_of(key: &[u8], step: i64) -> Option<String> {
    let mut mac = Hmac::<Sha1>::new_from_slice(key).ok()?;
    mac.update(&step.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let from = usize::from(hash.last()? & 15);
    let four: [u8; 4] = hash.get(from..from + 4)?.try_into().ok()?;
    let number = (u32::from_be_bytes(four) & 0x7fff_ffff) % 1_000_000;
    Some(format!("{number:06}"))
}

#[cfg(test)]
pub fn code_at(key: &Secret, ms: i64) -> Option<String> {
    let key = BASE32_NOPAD.decode(key.reveal().as_bytes()).ok()?;
    code_of(&key, ms.div_euclid(STEP_MS))
}

/// Which step the code belongs to, looking first at the nearest.
fn step_of(key: &Secret, code: &str, now_ms: i64, around: i64) -> Option<i64> {
    let key = BASE32_NOPAD.decode(key.reveal().as_bytes()).ok()?;
    let now = now_ms.div_euclid(STEP_MS);
    // Apps show it as "123 456".
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    (0..=around)
        .flat_map(|away| [now - away, now + away])
        .find(|step| code_of(&key, *step).is_some_and(|c| c == code))
}

#[derive(Debug, PartialEq)]
pub enum Fit {
    Good,
    Wrong,
    /// Right, but at another time: so many minutes the clocks are apart.
    Minutes(i64),
}

/// Whether the phone has understood the key. Only for setting it up.
pub fn fits(key: &Secret, code: &str, now_ms: i64) -> Fit {
    let Some(step) = step_of(key, code, now_ms, LOST) else {
        return Fit::Wrong;
    };
    let away = (step - now_ms.div_euclid(STEP_MS)).abs();
    if away <= AROUND {
        return Fit::Good;
    }
    // Among so many some fit by accident. Clocks are mostly wrong by little or by hours.
    match (away + 1) / 2 {
        minutes if minutes <= 15 || (minutes + 2) % 60 <= 4 => Fit::Minutes(minutes),
        _ => Fit::Wrong,
    }
}

/// What was tried by each person since the start.
#[derive(Default)]
pub struct Tried(HashMap<String, One>);

#[derive(Default)]
struct One {
    /// Each code opens once, so that somebody who saw it cannot use it as well.
    used: Option<i64>,
    wrong: u32,
    rest_until_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Checked {
    Right,
    Wrong,
    /// The password is right, but a code is needed.
    NeedsCode,
    WrongCode,
    /// There were too many wrong codes.
    Rest,
    /// Too many are waiting.
    TooMany,
}

impl Tried {
    pub fn check(&mut self, name: &str, key: &Secret, code: &str, now_ms: i64) -> Checked {
        let one = self.0.entry(name.to_owned()).or_default();
        // If the clock was put back, it does not rest for longer than it should.
        if (now_ms..=now_ms + REST_MS).contains(&one.rest_until_ms) {
            return Checked::Rest;
        }
        let step = step_of(key, code, now_ms, AROUND);
        // One from the future was used before the clock was put back.
        let now = now_ms.div_euclid(STEP_MS);
        let used = one.used.filter(|used| *used <= now + AROUND);
        if let Some(step) = step.filter(|s| used.is_none_or(|used| *s > used)) {
            *one = One {
                used: Some(step),
                ..One::default()
            };
            return Checked::Right;
        }
        one.wrong += 1;
        if one.wrong >= MOST_WRONG {
            one.wrong = 0;
            one.rest_until_ms = now_ms + REST_MS;
        }
        Checked::WrongCode
    }
}

/// A new key, and what a phone needs to take it over.
pub fn offer(name: &str) -> Result<Value> {
    let mut bytes = [0u8; 20];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no random numbers: {e}"))?;
    let key = BASE32_NOPAD.encode(&bytes);
    let mut address = url::Url::parse("otpauth://totp/")?;
    address
        .path_segments_mut()
        .map_err(|()| anyhow!("no address"))?
        .push(&format!("{}:{name}", config::TITLE));
    address
        .query_pairs_mut()
        .append_pair("secret", &key)
        .append_pair("issuer", config::TITLE);
    let code = QrCode::encode_text(address.as_str(), QrCodeEcc::Medium)
        .map_err(|_| anyhow!("the name is too long"))?;
    Ok(json!({ "key": key, "address": address, "size": code.size(), "path": path(&code) }))
}

/// The dark squares as a path of an SVG.
fn path(code: &QrCode) -> String {
    let all = (0..code.size()).flat_map(|y| (0..code.size()).map(move |x| (x, y)));
    all.filter(|(x, y)| code.get_module(*x, *y))
        .map(|(x, y)| format!("M{x} {y}h1v1h-1z"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Secret {
        Secret::new(BASE32_NOPAD.encode(b"12345678901234567890"))
    }

    fn at(ms: i64) -> String {
        code_of(b"12345678901234567890", ms.div_euclid(STEP_MS)).unwrap()
    }

    #[test]
    fn codes_are_those_of_the_standard() {
        // RFC 6238, appendix B. It shows eight digits, here are the last six.
        for (second, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (1_111_111_111, "050471"),
            (1_234_567_890, "005924"),
            (2_000_000_000, "279037"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(at(second * 1000), code);
        }
    }

    #[test]
    fn a_code_opens_once_and_for_a_short_time() {
        let now = 1_700_000_000_000;
        let mut tried = Tried::default();
        let mut check = |code: &str, now| tried.check("eva", &key(), code, now);
        assert_eq!(check(&at(now - 60_000), now), Checked::WrongCode);
        assert_eq!(check(&at(now + 60_000), now), Checked::WrongCode);
        let code = at(now - 30_000);
        let spaced = format!(" {} {} ", &code[..3], &code[3..]);
        assert_eq!(check(&spaced, now), Checked::Right);
        assert_eq!(check(&code, now), Checked::WrongCode);
        assert_eq!(check(&at(now), now), Checked::Right);
        // Also not the one before, which would still fit.
        assert_eq!(check(&code, now), Checked::WrongCode);
        // Nobody is locked out because the clock of the server was wrong.
        let before = now - 86_400_000;
        assert_eq!(check(&at(before), before), Checked::Right);
        for nothing in ["", "12345", "1234567", "abcdef"] {
            assert_eq!(check(nothing, now + 90_000), Checked::WrongCode);
        }
    }

    #[test]
    fn nobody_can_try_all_codes() {
        let now = 1_700_000_000_000;
        let mut tried = Tried::default();
        for _ in 0..MOST_WRONG {
            assert_eq!(tried.check("eva", &key(), "x", now), Checked::WrongCode);
        }
        let later = now + REST_MS - 1000;
        assert_eq!(tried.check("eva", &key(), &at(later), later), Checked::Rest);
        // Others are not concerned, and it ends.
        assert_eq!(tried.check("ben", &key(), &at(now), now), Checked::Right);
        let later = now + REST_MS + 1000;
        assert_eq!(
            tried.check("eva", &key(), &at(later), later),
            Checked::Right
        );
    }

    #[test]
    fn a_wrong_clock_is_told_when_the_phone_is_set_up() {
        let now = 1_700_000_000_000;
        assert_eq!(fits(&key(), &at(now), now), Fit::Good);
        assert_eq!(fits(&key(), &at(now + 300_000), now), Fit::Minutes(5));
        assert_eq!(fits(&key(), &at(now - 3_600_000), now), Fit::Minutes(60));
        assert_eq!(fits(&key(), "12345", now), Fit::Wrong);
        assert_eq!(fits(&Secret::new("not base32"), &at(now), now), Fit::Wrong);
    }

    #[test]
    fn a_phone_gets_a_key_of_its_own() {
        let (one, two) = (offer("Eva & Ben").unwrap(), offer("Eva & Ben").unwrap());
        assert_ne!(one["key"], two["key"]);
        let address = url::Url::parse(one["address"].as_str().unwrap()).unwrap();
        assert_eq!(
            (address.scheme(), address.host_str()),
            ("otpauth", Some("totp"))
        );
        assert!(address.path().ends_with(":Eva%20&%20Ben"), "{address}");
        let key = one["key"].as_str().unwrap();
        assert!(
            address
                .query_pairs()
                .any(|(k, v)| k == "secret" && v == key)
        );
        let key = Secret::new(key);
        let bytes = BASE32_NOPAD.decode(key.reveal().as_bytes()).unwrap();
        let now = 1_700_000_000_000;
        let code = code_of(&bytes, now / STEP_MS).unwrap();
        assert_eq!(fits(&key, &code, now), Fit::Good);
        assert!(one["size"].as_i64().unwrap() >= 21);
        assert!(one["path"].as_str().unwrap().starts_with("M0 0h1v1h-1z"));
    }
}
