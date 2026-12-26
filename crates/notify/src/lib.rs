//! Tells phones and other programs about events and troubles.
//!
//! It only reads what recording and analysis have stored, so nothing here can
//! disturb them. What cannot be sent is tried again for an hour.

mod daily;
mod follow;
mod mode;
mod mqtt;
mod rules;
mod send;
mod tls;

pub use daily::{AllTold, Day, Due, due, summed_up};
pub use follow::{Follower, News, What};
pub use mode::{LONGEST_PAUSE_MS, Mode};
pub use mqtt::{Link, Present};
pub use rules::{Detection, Message, Rules, Urgent, rehearse, trial};
pub use send::Sender;

use config::Object;

/// As it stands at the beginning of a title.
fn title(object: Object) -> String {
    let name = object.name();
    let mut letters = name.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}
