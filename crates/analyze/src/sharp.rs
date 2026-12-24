//! Pictures from the recording. It has many times more pixels than the substream
//! in which objects are found.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use anyhow::{Result, ensure};
use gpu::{Codec, Cuda, Decoder, Pool};
use index::Index;
use media::{Run, Stored};

use crate::thumbnail::Raw;

/// Cameras send a key frame every few seconds. Without a limit one that never
/// does would keep the card busy for long.
const MOST_FRAMES: usize = 900;
/// Of the clock of the decoder in a millisecond.
const TICKS: i64 = 90;

/// Shared by everybody who wants such pictures, see [`Turn`].
pub struct Recording {
    cuda: Arc<Cuda>,
    /// Database of the recorder.
    database: PathBuf,
    directory: PathBuf,
    turn: Turn,
}

/// Lets one picture be decoded at a time. Descriptions and recognising work beside
/// each other, and each decoder takes its memory of the card again.
#[derive(Default)]
struct Turn(Mutex<()>);

impl Turn {
    fn wait<T>(&self, work: impl FnOnce() -> T) -> T {
        // It protects no data, so one that failed leaves nothing broken behind.
        let _turn = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        work()
    }
}

/// The frame that was on the screen at this time.
fn shown(frames: &[Stored], ms: i64) -> Option<i64> {
    frames.iter().map(|f| f.ms).filter(|t| *t <= ms).max()
}

impl Recording {
    pub fn new(cuda: Arc<Cuda>, database: PathBuf, directory: PathBuf) -> Self {
        Self {
            cuda,
            database,
            directory,
            turn: Turn::default(),
        }
    }

    /// What the camera saw at this moment, or `None` if it was not recorded.
    ///
    /// The decoder exists only for this one picture: with 4K it takes over
    /// 100 MB of the card.
    pub fn picture(&self, camera: &str, ms: i64) -> Result<Option<Raw>> {
        let index = Index::open_read_only(&self.database)?;
        let segments = index.playable(camera, ms, ms + 1)?.into_iter();
        let segments: Vec<_> = segments.map(|s| (s.path(&self.directory), s)).collect();
        let Some(run) = Run::to(&segments, ms)? else {
            return Ok(None);
        };
        ensure!(run.frames.len() <= MOST_FRAMES, "key frames are too rare");
        self.turn.wait(|| self.decode(&run, ms))
    }

    fn decode(&self, run: &Run, ms: i64) -> Result<Option<Raw>> {
        let (Some(first), Some(wanted)) = (run.frames.first(), shown(&run.frames, ms)) else {
            return Ok(None);
        };
        let zero = first.ms;
        let codec = if run.h265 { Codec::H265 } else { Codec::H264 };
        let pool = Pool::new(&self.cuda, 1);
        let wanted = (wanted - zero) * TICKS;
        let mut decoder = Decoder::new(&self.cuda, codec, pool, move |time| time == wanted)?;
        let mut found = None;
        for (number, frame) in run.frames.iter().enumerate() {
            let mut data = frame.read()?;
            if number == 0 {
                data.splice(..0, run.parameters.iter().copied());
            }
            found = decoder
                .push(&data, (frame.ms - zero) * TICKS)?
                .pop()
                .or(found);
        }
        let found = match found {
            Some(picture) => Some(picture),
            // It may still wait for its turn.
            None => decoder.finish()?.pop(),
        };
        let Some(picture) = found else {
            return Ok(None);
        };
        Ok(Some(Raw {
            width: picture.image.width,
            height: picture.image.height,
            colour: picture.image.colour,
            stretch: 1.0,
            data: picture.image.download()?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn only_one_picture_is_decoded_at_a_time() {
        let (turn, inside, most) = (Turn::default(), AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    turn.wait(|| {
                        let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                        most.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(20));
                        inside.fetch_sub(1, Ordering::SeqCst);
                    });
                });
            }
        });
        assert_eq!(most.into_inner(), 1);
    }

    #[test]
    fn a_failed_picture_does_not_stop_the_next_ones() {
        let turn = Turn::default();
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            turn.wait(|| panic!("broken video"));
        }));
        assert!(failed.is_err());
        assert_eq!(turn.wait(|| 7), 7);
    }
}
