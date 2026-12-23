//! For how long recordings are kept.

use std::fmt;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{Camera, Storage};

/// `"auto"` or a number of days.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Keep {
    /// Everything: until the space is needed. Motion and events: no longer than
    /// everything else.
    Auto,
    Days(f64),
}

impl Keep {
    pub fn days(self) -> Option<f64> {
        match self {
            Self::Auto => None,
            Self::Days(days) => Some(days),
        }
    }
}

impl<'de> Deserialize<'de> for Keep {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Read;
        impl Visitor<'_> for Read {
            type Value = Keep;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number of days or \"auto\"")
            }
            fn visit_str<E: de::Error>(self, v: &str) -> Result<Keep, E> {
                match v {
                    "auto" => Ok(Keep::Auto),
                    _ => Err(E::invalid_value(de::Unexpected::Str(v), &self)),
                }
            }
            fn visit_f64<E>(self, v: f64) -> Result<Keep, E> {
                Ok(Keep::Days(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Keep, E> {
                Ok(Keep::Days(v as f64))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Keep, E> {
                Ok(Keep::Days(v as f64))
            }
        }
        deserializer.deserialize_any(Read)
    }
}

impl Serialize for Keep {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Auto => serializer.serialize_str("auto"),
            Self::Days(days) => serializer.serialize_f64(*days),
        }
    }
}

/// What a section says. A camera that says nothing does as `[storage]` says.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct KeepRules {
    pub all: Option<Keep>,
    pub motion: Option<Keep>,
    pub events: Option<Keep>,
}

/// Days for one camera, `None` for no limit of its own.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Keeping {
    /// `None`: until the space is needed.
    pub all: Option<f64>,
    /// Recordings with motion or an event stay at least this long, if there is
    /// space. `None`: no longer than the rest.
    pub motion: Option<f64>,
    pub events: Option<f64>,
}

impl Keeping {
    fn new(own: KeepRules, common: KeepRules) -> Self {
        let days = |own: Option<Keep>, common: Option<Keep>| own.or(common).and_then(Keep::days);
        Self {
            all: days(own.all, common.all),
            motion: days(own.motion, common.motion),
            events: days(own.events, common.events),
        }
    }

    pub(crate) fn check(self, who: &str, problems: &mut Vec<String>) {
        let good = |v: f64| (0.0..=36_500.0).contains(&v);
        if self.all.is_some_and(|v| !good(v)) {
            problems.push(format!("{who}: keep_days must not be less than zero"));
        }
        for (name, days) in [
            ("keep_motion_days", self.motion),
            ("keep_events_days", self.events),
        ] {
            if days.is_some_and(|v| !good(v) || v == 0.0) {
                problems.push(format!("{who}: {name} must be greater than zero"));
            }
        }
        if self.all == Some(0.0) && self.motion.is_none() && self.events.is_none() {
            problems.push(format!(
                "{who}: with keep_days = 0 nothing would be kept; \
                 set keep_events_days or keep_motion_days, too"
            ));
        }
    }
}

impl Storage {
    /// Rules for a camera, or for one that is no longer configured.
    pub fn keeping(&self, camera: Option<&Camera>) -> Keeping {
        self.keeping_by(camera.map(|c| c.keep).unwrap_or_default())
    }

    /// The same for one that says this.
    pub fn keeping_by(&self, own: KeepRules) -> Keeping {
        Keeping::new(own, self.keep())
    }

    fn keep(&self) -> KeepRules {
        KeepRules {
            all: self.keep_days,
            motion: self.keep_motion_days,
            events: self.keep_events_days,
        }
    }
}
