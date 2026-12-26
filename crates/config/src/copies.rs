//! `[copies]`: where a second copy of what matters is kept.

use serde::Deserialize;

use crate::Secret;
use crate::notify::web_address;

/// A directory on another computer that speaks WebDAV.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Copies {
    #[serde(default = "crate::default_true")]
    pub enabled: bool,
    pub url: String,
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// Copies are deleted when they are older.
    #[serde(default = "default_keep_days")]
    pub keep_days: f64,
    /// So that others can still use the line to the internet.
    #[serde(default = "default_max_mbit")]
    pub max_mbit: f64,
}

pub(crate) fn default_keep_days() -> f64 {
    30.0
}

/// The recorder writes to the disk that is read from.
pub(crate) fn default_max_mbit() -> f64 {
    100.0
}

impl Copies {
    pub(crate) fn check(&self, problems: &mut Vec<String>) {
        let mut wrong = |text: &str| problems.push(format!("copies: {text}"));
        match web_address(&self.url) {
            None => wrong("url must be an address such as \"https://nas.example/dav/cameras\""),
            // Addresses are shown, so nothing secret belongs there.
            Some(url) if !url.username().is_empty() || url.password().is_some() => {
                wrong("the name and the password do not belong into url");
            }
            Some(url) if url.query().is_some() || url.fragment().is_some() => {
                wrong("url may not contain ? or #");
            }
            Some(_) => {}
        }
        let name = self.username.as_deref().unwrap_or("x");
        if name.is_empty() || name.contains(':') || name.chars().any(char::is_control) {
            wrong("username may not be empty or contain a colon");
        }
        if self.password.is_some() && self.username.is_none() {
            wrong("a password needs a username");
        }
        if !(0.01..=36_500.0).contains(&self.keep_days) {
            wrong("keep_days must be from 0.01 to 36500");
        }
        if !(0.1..=10_000.0).contains(&self.max_mbit) {
            wrong("max_mbit must be from 0.1 to 10000");
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Config;

    #[test]
    fn a_place_for_copies_is_checked() {
        let read = |lines: &str| {
            let text = format!("[storage]\nrecordings='/r'\ndata='/d'\n[copies]\n{lines}");
            Config::parse(&text, |_| None).map_err(|e| e.to_string())
        };
        let copies = read("url='http://nas/dav'\nusername='a'\npassword='hunter2'").unwrap();
        let copies = copies.copies.unwrap();
        assert_eq!((copies.keep_days, copies.max_mbit), (30.0, 100.0));
        assert!(!format!("{copies:?}").contains("hunter2"));
        assert!(
            read("url='http://nas/'\nenabled=false")
                .unwrap()
                .copies
                .is_none()
        );
        for (lines, problem) in [
            ("url='nas/dav'", "must be an address"),
            ("url='http://a:hunter2@nas/'", "do not belong"),
            ("url='http://nas/?a=b'", "may not contain ?"),
            ("url='http://nas/'\npassword='hunter2'", "needs a username"),
            ("url='http://nas/'\nusername='a:b'", "colon"),
            ("url='http://nas/'\nkeep_days=0", "keep_days"),
            ("url='http://nas/'\nmax_mbit=0", "max_mbit"),
        ] {
            let error = read(lines).map(|_| ()).unwrap_err();
            assert!(error.contains(problem), "{lines}: {error}");
            assert!(!error.contains("hunter2"), "{error}");
        }
    }
}
