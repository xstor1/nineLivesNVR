//! Live video that stands still: only key frames are sent, about a tenth of the
//! data and of the work for the browser. The rest waits here for a moment, so
//! that the picture moves at once when somebody wants it to.

use axum::body::Bytes;

/// More than between two key frames of usual cameras.
const MOST_PIECES: usize = 180;
const MOST_BYTES: usize = 4 << 20;
/// So often in a row key frames have to come in time before the picture stands still again.
const IN_TIME: u8 = 3;
const NOT_SYNC: u32 = 0x0001_0000;

fn number(bytes: &[u8], place: usize) -> Option<u32> {
    let four = bytes.get(place..place.checked_add(4)?)?;
    four.try_into().ok().map(u32::from_be_bytes)
}

/// Boxes of MP4 one after another: name and content.
pub fn boxes(mut rest: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = usize::try_from(number(rest, 0)?).ok()?;
        let (one, more) = rest.split_at_checked(size)?;
        let (name, content) = (one.get(4..8)?, one.get(8..)?);
        rest = more;
        Some((name, content))
    })
}

/// Flags of the first picture in a `traf` box.
fn flags(traf: &[u8]) -> Option<u32> {
    let mut found = None;
    for (name, content) in boxes(traf) {
        let has = number(content, 0)?;
        if name == b"tfhd" && has & 0x20 != 0 {
            // Everything before the flags is optional.
            let optional = [(0x1, 8), (0x2, 4), (0x8, 4), (0x10, 4)];
            let before = optional.iter().filter(|(bit, _)| has & bit != 0);
            found = number(content, 8 + before.map(|(_, size)| size).sum::<usize>());
        }
        if name == b"trun" && has & 0x4 != 0 {
            return number(content, if has & 0x1 != 0 { 12 } else { 8 });
        }
    }
    found
}

/// Whether decoding can begin with this piece. go2rtc sends one picture in each.
/// Unknown pieces count as if it could, then nothing is left out.
pub fn is_key(piece: &[u8]) -> bool {
    let moof = boxes(piece).find(|(name, _)| name == b"moof");
    let traf = moof.and_then(|(_, moof)| boxes(moof).find(|(name, _)| name == b"traf"));
    let flags = traf.and_then(|(_, traf)| flags(traf));
    flags.is_none_or(|flags| flags & NOT_SYNC == 0)
}

#[derive(Default)]
pub struct Still {
    still: bool,
    /// Since the last key frame.
    skipped: Vec<Bytes>,
    /// So many pieces and bytes have come since then, skipped or not.
    since: (usize, usize),
    /// Some cameras send key frames minutes apart. Their picture would look
    /// frozen, so it has to move all the time.
    rare: bool,
    /// How many times in a row a key frame was in time, while they count as rare.
    in_time: u8,
}

impl Still {
    pub fn new(still: bool) -> Self {
        Self {
            still,
            ..Self::default()
        }
    }

    /// Returns what has to be sent at once.
    pub fn set(&mut self, still: bool) -> Vec<Bytes> {
        self.still = still;
        if still {
            Vec::new()
        } else {
            std::mem::take(&mut self.skipped)
        }
    }

    /// Whether key frames are too rare to stand still.
    pub fn is_rare(&self) -> bool {
        self.rare
    }

    /// Takes the next piece and returns what is to be sent now.
    pub fn next(&mut self, piece: Bytes) -> Vec<Bytes> {
        let (pieces, bytes) = self.since;
        let long = pieces >= MOST_PIECES || bytes >= MOST_BYTES;
        if is_key(&piece) {
            self.skipped.clear();
            self.since = (0, 0);
            self.in_time = if long { 0 } else { self.in_time + 1 };
            if !self.rare || self.in_time >= IN_TIME {
                (self.rare, self.in_time) = (false, 0);
            }
            return vec![piece];
        }
        self.since = (pieces + 1, bytes + piece.len());
        if self.rare || !self.still {
            return vec![piece];
        }
        self.skipped.push(piece);
        let bytes: usize = self.skipped.iter().map(Bytes::len).sum();
        if self.skipped.len() < MOST_PIECES && bytes < MOST_BYTES {
            return Vec::new();
        }
        self.rare = true;
        std::mem::take(&mut self.skipped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let size = (content.len() as u32 + 8).to_be_bytes();
        [&size[..], name, content].concat()
    }

    fn hex(text: &str) -> Vec<u8> {
        let digits = text.as_bytes().chunks(2);
        digits
            .map(|d| u8::from_str_radix(std::str::from_utf8(d).unwrap(), 16).unwrap())
            .collect()
    }

    fn piece(tfhd: &str, trun: &str) -> Bytes {
        let traf = [make(b"tfhd", &hex(tfhd)), make(b"trun", &hex(trun))].concat();
        let moof = [make(b"mfhd", &[0; 8]), make(b"traf", &traf)].concat();
        Bytes::from([make(b"moof", &moof), make(b"mdat", &[7; 20])].concat())
    }

    // Taken from a real stream of go2rtc.
    const TRUN: &str = "00000001000000010000006c";
    fn key() -> Bytes {
        piece("00020038000000010000005b00014bcf02000000", TRUN)
    }
    fn other() -> Bytes {
        piece("0002003800000001000022cd0000205a01010000", TRUN)
    }

    #[test]
    fn key_frames_are_recognised() {
        assert!(is_key(&key()));
        assert!(!is_key(&other()));
        // Flags of the first picture count more than the default.
        let first = "00000005000000010000006c02000000";
        assert!(is_key(&piece("000200200000000101010000", first)));
        assert!(!is_key(&piece(
            "0002000000000001",
            "000000040000000101010000"
        )));
    }

    #[test]
    fn damaged_pieces_pass() {
        assert!(is_key(&[]));
        assert!(is_key(&[0; 100]));
        assert!(is_key(&[255; 100]));
        assert!(is_key(&piece("000200380000", TRUN)));
        let whole = other();
        for n in 0..whole.len() {
            is_key(&whole[..n]);
        }
    }

    #[test]
    fn the_video_goes_on_without_a_hole() {
        let mut still = Still::new(true);
        assert_eq!(still.next(key()), [key()]);
        assert!(still.next(other()).is_empty());
        assert!(still.next(other()).is_empty());
        assert_eq!(still.set(false), [other(), other()]);
        assert_eq!(still.next(other()), [other()]);
        // What was sent already is not sent again.
        assert!(still.set(true).is_empty());
        assert!(still.next(other()).is_empty());
        assert_eq!(still.set(false).len(), 1);
        assert!(still.set(true).is_empty());
        assert!(still.next(other()).is_empty());
        assert_eq!(still.next(key()), [key()]);
        assert!(still.set(false).is_empty());
        assert!(!still.is_rare());
    }

    #[test]
    fn one_late_key_frame_is_forgiven() {
        let mut still = Still::new(true);
        still.next(key());
        for _ in 0..=MOST_PIECES {
            still.next(other());
        }
        assert!(still.is_rare());
        for _ in 0..3 {
            assert!(still.is_rare(), "it may only have moved for a moment");
            still.next(key());
            for _ in 0..100 {
                still.next(other());
            }
        }
        still.next(key());
        assert!(!still.is_rare());
        assert!(still.next(other()).is_empty());
    }

    #[test]
    fn a_camera_with_rare_key_frames_moves_all_the_time() {
        let mut still = Still::new(true);
        assert_eq!(still.next(key()), [key()]);
        for _ in 1..MOST_PIECES {
            assert!(still.next(other()).is_empty());
        }
        assert!(!still.is_rare());
        // Nothing is lost, and nothing waits any more.
        assert_eq!(still.next(other()).len(), MOST_PIECES);
        assert!(still.is_rare());
        assert_eq!(still.next(other()), [other()]);
        assert!(still.set(true).is_empty());
        assert_eq!(still.next(other()), [other()]);
    }
}
