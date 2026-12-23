//! Pictures from the recording. It has many times more pixels than the substream
//! in which objects are found.

use std::path::PathBuf;
use std::sync::Arc;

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

pub struct Recording {
    pub cuda: Arc<Cuda>,
    /// Database of the recorder.
    pub database: PathBuf,
    pub directory: PathBuf,
}

/// The frame that was on the screen at this time.
fn shown(frames: &[Stored], ms: i64) -> Option<i64> {
    frames.iter().map(|f| f.ms).filter(|t| *t <= ms).max()
}

impl Recording {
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
