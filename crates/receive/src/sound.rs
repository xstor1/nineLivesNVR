//! Sound must never cost pictures: a camera that sends it in a broken way is
//! recorded without it.

use std::time::{Duration, Instant};

use retina::rtcp::ReceivedCompoundPacket;
use tracing::{info, warn};

/// Two faults of a connection with sound within this time may be its fault.
const SOON: Duration = Duration::from_secs(600);
/// Sound is left out for this long before it is tried again.
const SILENCE: Duration = Duration::from_secs(3600);

/// The track with sound that can be stored as it is, or why there is none.
pub fn choose(tracks: &[(&str, &str)]) -> Result<usize, String> {
    let sound = || {
        tracks
            .iter()
            .enumerate()
            .filter(|(_, (media, _))| *media == "audio")
    };
    if let Some((i, _)) = sound().find(|(_, (_, encoding))| *encoding == "mpeg4-generic") {
        return Ok(i);
    }
    Err(match sound().next() {
        Some((_, (_, encoding))) => format!(
            "the camera sends sound as {}, set it to AAC to have it recorded",
            encoding.to_ascii_uppercase()
        ),
        None => "the camera offers no sound in this stream".into(),
    })
}

/// A camera said that this timestamp of a track was at this time.
#[derive(Clone, Copy)]
struct Moment {
    pts: i64,
    rate: u32,
    /// Seconds in the upper half, parts of a second in the lower one.
    ntp: u64,
}

/// Says which sound belongs to which picture. Their timestamps begin anywhere;
/// only the reports that cameras send every few seconds connect them.
#[derive(Default)]
pub struct Together {
    video: Option<Moment>,
    sound: Option<Moment>,
}

impl Together {
    pub fn note(&mut self, packet: &ReceivedCompoundPacket, sound: bool) {
        let Some(pts) = packet.rtp_timestamp() else {
            return;
        };
        for part in packet.pkts() {
            if let Ok(Some(report)) = part.as_sender_report() {
                let moment = Some(Moment {
                    pts: pts.timestamp(),
                    rate: pts.clock_rate().get(),
                    ntp: report.ntp_timestamp().0,
                });
                if sound {
                    self.sound = moment;
                } else {
                    self.video = moment;
                }
            }
        }
    }

    /// The timestamp a picture would have together with this sound.
    pub fn picture(&self, sound: i64) -> Option<i64> {
        let (video, heard) = self.video.zip(self.sound)?;
        let since = (i128::from(sound) - i128::from(heard.pts)) << 32;
        let ntp = i128::from(heard.ntp) + since / i128::from(heard.rate.max(1));
        let since = (ntp - i128::from(video.ntp)) * i128::from(video.rate);
        i64::try_from(i128::from(video.pts) + (since >> 32)).ok()
    }
}

#[derive(Default)]
pub struct Hearing {
    fault: Option<Instant>,
    silent_until: Option<Instant>,
    /// What the log knows already.
    told: Option<String>,
}

impl Hearing {
    pub fn is_wanted(&self, now: Instant) -> bool {
        self.silent_until.is_none_or(|until| now >= until)
    }

    pub fn tell(&mut self, camera: &str, offered: &Result<usize, String>) {
        let text = match offered {
            Ok(_) => "sound is recorded".to_owned(),
            Err(why) => why.clone(),
        };
        if self.told.as_ref() != Some(&text) {
            info!(%camera, "{text}");
            self.told = Some(text);
        }
    }

    /// A connection with sound ended with a fault. One is usual when a network or
    /// a camera goes down.
    pub fn failed(&mut self, camera: &str, now: Instant) {
        let before = self.fault.replace(now);
        if before.is_some_and(|b| now.duration_since(b) < SOON) {
            self.give_up(camera, now);
        }
    }

    pub fn give_up(&mut self, camera: &str, now: Instant) {
        warn!(%camera, "sound may disturb the video, it is left out for an hour");
        self.fault = None;
        self.silent_until = Some(now + SILENCE);
        self.told = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_sound_that_fits_into_the_files_is_taken() {
        let video = ("video", "h264");
        assert_eq!(
            choose(&[video, ("audio", "pcma"), ("audio", "mpeg4-generic")]),
            Ok(2)
        );
        let why = choose(&[video, ("audio", "pcma")]).unwrap_err();
        assert!(why.contains("PCMA") && why.contains("AAC"), "{why}");
        assert!(choose(&[video]).unwrap_err().contains("no sound"));
    }

    #[test]
    fn reports_of_the_camera_connect_both_clocks() {
        let second = 1 << 32;
        let mut both = Together {
            video: Some(Moment {
                pts: 900_000,
                rate: 90_000,
                ntp: 100 * second,
            }),
            sound: None,
        };
        assert_eq!(both.picture(5), None);
        both.sound = Some(Moment {
            pts: 16_000,
            rate: 16_000,
            ntp: 102 * second,
        });
        assert_eq!(both.picture(16_000), Some(900_000 + 2 * 90_000));
        assert_eq!(both.picture(16_000 + 8_000), Some(900_000 + 225_000));
        assert_eq!(both.picture(0), Some(900_000 + 90_000));
        assert!(both.picture(i64::MIN).is_none() || both.picture(i64::MAX).is_none());
    }

    #[test]
    fn sound_that_breaks_connections_is_left_out_for_a_while() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut h = Hearing::default();
        assert!(h.is_wanted(at(0)));
        // A camera that restarts now and then keeps its sound.
        for hour in 0..5 {
            h.failed("gate", at(hour * 3600));
            assert!(h.is_wanted(at(hour * 3600)));
        }
        h.failed("gate", at(4 * 3600 + 60));
        assert!(!h.is_wanted(at(4 * 3600 + 61)));
        assert!(h.is_wanted(at(5 * 3600 + 60)));
        // One more try, not two faults at once.
        h.failed("gate", at(5 * 3600 + 70));
        assert!(h.is_wanted(at(5 * 3600 + 71)));
    }
}
