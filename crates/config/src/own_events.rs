//! What a camera notices itself and tells the recorder by ONVIF.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::Turning;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OwnEvent {
    /// Somebody pressed the button.
    Doorbell,
    Person,
    Vehicle,
    Animal,
    Motion,
    /// Somebody crossed a line that is drawn in the camera.
    Line,
    /// Something is in an area that is drawn in the camera.
    Area,
    Sound,
    /// A contact that is wired to the camera, such as of a door.
    Input,
    /// The camera thinks that it was covered or turned.
    Covered,
}

/// Who has marked such a moment, for people.
pub const OWN_EVENT_SOURCE: &str = "the camera";

impl OwnEvent {
    /// What the moment is called.
    pub fn text(self) -> &'static str {
        match self {
            Self::Doorbell => "Doorbell",
            Self::Person => "Person",
            Self::Vehicle => "Vehicle",
            Self::Animal => "Animal",
            Self::Motion => "Motion",
            Self::Line => "Line crossed",
            Self::Area => "Something in the area",
            Self::Sound => "Sound",
            Self::Input => "Alarm input",
            Self::Covered => "Camera covered",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OwnEvents {
    /// Where the camera is asked.
    pub at: Turning,
    /// Never empty.
    pub wanted: BTreeSet<OwnEvent>,
}
